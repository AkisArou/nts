//! A test program run under its own bounds, never the machine's load.
//!
//! # The rule
//!
//! A case's verdict comes from what the program did, and a runaway is bounded
//! by the program's own CPU time. A wall-clock deadline is not a bound: the
//! gate runs dozens of test binaries side by side, so a suite that needs six
//! CPU seconds can take two minutes of wall time. Under coreutils `timeout 120`
//! that killed the `number_format` suite in a wide check, and with its output
//! still in a pipe's buffer the harness printed an empty "disagreement".
//!
//! # The bounds
//!
//! - **CPU:** `prlimit --cpu=S:S+1` sets `RLIMIT_CPU` on the program. The
//!   kernel sends `SIGXCPU` at `S` CPU seconds and `SIGKILL` one second later.
//!   The limit is per process and inherited: a descendant the program forks
//!   gets its own `S` seconds, counted from its own start. No core file is
//!   written (`--core=0`), since a deliberate crash or a `SIGXCPU` must not
//!   feed `systemd-coredump`.
//! - **Hang guard:** a program that blocks without spinning (a loop waiting in
//!   `epoll` for a wakeup that never comes) uses no CPU, so the CPU bound never
//!   ends it. The guard ends the program only when, for a whole window,
//!   **every thread of the program and of each of its live descendants** was
//!   asleep (state `S`, or a zombie not yet reaped) at every sample, and their
//!   CPU time did not move. A thread that is runnable but starved by load is
//!   in state `R`, and one waiting on reclaim or I/O is in `D`: either restarts
//!   the window, so load can never fire the guard. A main thread parked in
//!   `waitpid` or `pthread_join` while its worker spins does not either. The
//!   guard's firing is a failure like any other non-pass.
//! - **A runtime's own threads:** a language runtime keeps service threads of
//!   its own (a JVM's compilers, collector and periodic tasks) that wake now
//!   and then whatever the program does. Under load each wakeup is runnable
//!   for longer, and enough of them keep restarting the window that a blocked
//!   program is never ended. A caller that runs such a runtime names its
//!   service threads ([`RuntimeThread`], [`BoundedCommand::runtime_threads`]).
//!   The window then asks every *other* thread of the program and its
//!   descendants to be asleep at every sample, and the CPU compared is each
//!   process's own, exited threads included, less what its named threads
//!   alive now have run. A thread that worked and exited between two
//!   samples moves it, so a short-lived thread is seen; a named thread that
//!   exits moves it once too, which restarts the window once. Both are read
//!   in nanoseconds, the process's from its CPU-time clock and each thread's
//!   from its `schedstat`, the same scheduler counts, and the named threads
//!   are read on both sides of the process so that none of them ran between:
//!   `/proc` stat's ticks round each total separately, and a named thread's
//!   own work then moved their difference. The difference is compared in
//!   ticks, as the default compares the process's own, so a program thread
//!   that wakes now and then for a moment still reads as asleep. A thread is
//!   named by its `comm`, so a program thread that takes a service thread's
//!   name is left out too (the rule's known limit), and a runtime that
//!   renames a thread leaves it counted. With no names, the default, every
//!   thread counts. The CPU bound and how an end is read below never leave a
//!   thread out.
//! - **The group:** the program leads a process group of its own, and every
//!   descendant it forks joins that group. However the program ends, its
//!   group is killed before its output is collected, so no descendant holding
//!   the stdout or stderr pipe can keep the run from returning. A member still
//!   alive when the program ended is a *leftover*, named in the report; after
//!   an exit, a leftover makes the run fail ([`Ended::Leftover`]), since a
//!   program that leaks a process is a defect. A descendant that leaves the
//!   group (`setsid`, `setpgid`) is outside this bound.
//!
//! # How an end is read
//!
//! The program's end is observed without reaping it (`waitid` with
//! `WNOWAIT`). Until it is reaped it is a zombie that holds both its pid and
//! its group's id, so nothing can reuse either while the group is listed and
//! killed. Its CPU time is read then, from the process's own `/proc` stat:
//! every thread's, the exited ones included, which is what `RLIMIT_CPU`
//! counts. A program that ignores `SIGXCPU` with many threads spinning can
//! cross from its soft limit to its hard one between two of the guard's
//! samples, so the samples never decide that.
//!
//! Every outcome names how the program ended ([`Ended`]), and a failing
//! caller prints it beside the program's output ([`Run::report`]).

use std::ffi::OsStr;
use std::ops::{Deref, DerefMut};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use nix::errno::Errno;
use nix::sys::signal::{Signal, kill, killpg};
use nix::sys::wait::{Id, WaitPidFlag, WaitStatus, waitid};
use nix::time::{clock_getcpuclockid, clock_gettime};
use nix::unistd::Pid;

/// How long every thread may sleep with no CPU used before the guard fires.
pub(crate) const HANG_WINDOW: Duration = Duration::from_secs(60);

/// How often the program's end is checked. Its threads are sampled every
/// [`SAMPLES_EVERY`] checks.
const POLL: Duration = Duration::from_millis(20);
const SAMPLES_EVERY: u32 = 10;

/// How many checks, [`POLL`] apart, a group member may show no sign of the
/// `SIGKILL` sent to its group before the bound is declared broken. A task
/// shows one from the moment the signal is sent until it is gone, except for
/// the instant between taking the signal and starting to exit.
const KILL_SEEN_WITHIN: u32 = 10;

/// The unit of `/proc` CPU times, `sysconf(_SC_CLK_TCK)`: `USER_HZ`, 100 on
/// every Linux ABI.
pub(crate) const USER_HZ: u64 = 100;

/// How many times a sample reads a process's named threads around its CPU
/// clock before taking their running for activity.
const STABLE_READS: u32 = 3;

/// `PF_EXITING` in a task's `/proc` stat flags: the task has begun to exit.
const PF_EXITING: u64 = 0x4;

const SIGKILL: i32 = 9;
const SIGXCPU: i32 = 24;

/// A program to run under a CPU bound of `cpu_seconds` and the hang guard.
///
/// Configure it as a [`Command`] (it dereferences to one), then [`run`] it.
///
/// [`run`]: BoundedCommand::run
pub(crate) struct BoundedCommand {
    command: Command,
    cpu_seconds: u64,
    hang_window: Duration,
    runtime_threads: &'static [RuntimeThread],
}

/// A service thread of the program's language runtime, by its `comm` (its
/// name, cut to 15 bytes), which the hang guard leaves out of its window.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // Only the JVM harness names its runtime's threads.
pub(crate) enum RuntimeThread {
    /// A thread named exactly this.
    Exact(&'static str),
    /// A thread the runtime numbers: this prefix, then decimal digits only.
    Numbered(&'static str),
}

impl RuntimeThread {
    pub(crate) fn names(&self, comm: &str) -> bool {
        match *self {
            RuntimeThread::Exact(name) => comm == name,
            RuntimeThread::Numbered(prefix) => comm.strip_prefix(prefix).is_some_and(|number| {
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            }),
        }
    }
}

/// The program at `program`, bounded at `cpu_seconds` of its own CPU time.
pub(crate) fn command(program: impl AsRef<OsStr>, cpu_seconds: u64) -> BoundedCommand {
    assert!(cpu_seconds > 0, "a CPU bound of zero seconds runs nothing");
    let mut command = Command::new("prlimit");
    command
        .arg(format!("--cpu={cpu_seconds}:{}", cpu_seconds + 1))
        .arg("--core=0")
        .arg("--")
        .arg(program)
        // `prlimit` executes the program in its own place, so the program
        // leads this group and every descendant it forks joins it.
        .process_group(0);
    BoundedCommand {
        command,
        cpu_seconds,
        hang_window: HANG_WINDOW,
        runtime_threads: &[],
    }
}

impl Deref for BoundedCommand {
    type Target = Command;
    fn deref(&self) -> &Command {
        &self.command
    }
}

impl DerefMut for BoundedCommand {
    fn deref_mut(&mut self) -> &mut Command {
        &mut self.command
    }
}

/// How a bounded program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ended {
    /// It exited with this status, and nothing of its group outlived it.
    Exited(i32),
    /// It exited with this status, but processes of its group were still
    /// alive ([`Run::leftovers`]); they were killed. A failure.
    Leftover { code: i32 },
    /// It reached its CPU bound and the kernel ended it: `SIGXCPU` at the
    /// bound, or `SIGKILL` at the hard limit for a program that ignored it.
    CpuBound { seconds: u64 },
    /// Every thread of it slept for the whole window with no CPU used, and
    /// the hang guard killed it. Its runtime's named service threads are not
    /// counted ([`RuntimeThread`]).
    Blocked { window: Duration },
    /// Another signal ended it: its own crash, an OOM kill or someone else's.
    Signal(i32),
}

/// A process of the program's group that was alive when the program ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Leftover {
    pub(crate) pid: u32,
    /// Its `comm`: the executable's name, cut to 15 bytes.
    pub(crate) comm: String,
}

/// A bounded program's output and how it ended.
pub(crate) struct Run {
    pub(crate) output: Output,
    pub(crate) ended: Ended,
    /// The program's own CPU time at its end: every thread's, the exited ones
    /// included, which is what its CPU bound counts. Its descendants' is not.
    pub(crate) cpu: Duration,
    /// The processes of its group still alive when it ended, all killed.
    pub(crate) leftovers: Vec<Leftover>,
    /// The hang guard left its runtime's named threads out.
    runtime_threads: bool,
}

impl Run {
    /// Whether the program exited 0 and left nothing behind.
    pub(crate) fn success(&self) -> bool {
        self.ended == Ended::Exited(0)
    }

    /// The exit status, if it exited, leaving nothing behind, rather than
    /// being ended by a signal.
    pub(crate) fn code(&self) -> Option<i32> {
        match self.ended {
            Ended::Exited(code) => Some(code),
            _ => None,
        }
    }

    /// Its stdout, once it exited 0 and wrote nothing to stderr.
    #[allow(dead_code)] // Only the LLVM harness reads it.
    pub(crate) fn clean_stdout(self, what: impl std::fmt::Display) -> Vec<u8> {
        assert!(
            self.success() && self.output.stderr.is_empty(),
            "{what}: {}",
            self.report()
        );
        self.output.stdout
    }

    pub(crate) fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.output.stdout).into_owned()
    }

    pub(crate) fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.output.stderr).into_owned()
    }

    /// How it ended, then what it printed: what a failing assertion shows.
    pub(crate) fn report(&self) -> String {
        format!(
            "{}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            self.describe(),
            self.stdout(),
            self.stderr()
        )
    }

    /// One line naming how the program ended, and what of its group it left.
    pub(crate) fn describe(&self) -> String {
        let cpu = self.cpu.as_secs_f64();
        let ended = match self.ended {
            Ended::Exited(code) => format!("exited with status {code}"),
            Ended::Leftover { code } => {
                return format!(
                    "FAILED: exited with status {code} but left processes of its group \
                     running, killed: {}",
                    self.leftover_names()
                );
            }
            Ended::CpuBound { seconds } => format!(
                "killed by its CPU bound ({seconds} CPU s, {}) after {cpu:.1} CPU s",
                if self.output.status.signal() == Some(SIGKILL) {
                    "SIGXCPU ignored, SIGKILL at the hard limit"
                } else {
                    "SIGXCPU"
                }
            ),
            Ended::Blocked { window } => format!(
                "FAILED: killed by the hang guard: every thread{} slept for {} s with no CPU \
                 used ({cpu:.1} CPU s used by the program)",
                if self.runtime_threads {
                    " but its runtime's own"
                } else {
                    ""
                },
                window.as_secs()
            ),
            Ended::Signal(SIGKILL) => format!(
                "ended by signal 9 (SIGKILL) after {cpu:.1} CPU s, short of its CPU bound: \
                 an OOM kill or another process"
            ),
            Ended::Signal(signal) => format!(
                "ended by signal {signal} ({}) after {cpu:.1} CPU s",
                signal_name(signal)
            ),
        };
        if self.leftovers.is_empty() {
            ended
        } else {
            format!(
                "{ended}; its group's survivors were killed: {}",
                self.leftover_names()
            )
        }
    }

    fn leftover_names(&self) -> String {
        names(&self.leftovers)
    }
}

impl std::fmt::Display for Leftover {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.pid, self.comm)
    }
}

/// Processes as a report names them: `pid (comm)`, comma-separated.
fn names<'a>(leftovers: impl IntoIterator<Item = &'a Leftover>) -> String {
    leftovers
        .into_iter()
        .map(Leftover::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl BoundedCommand {
    /// The hang guard's window, for tests of the guard itself.
    #[allow(dead_code)] // The LLVM harness never sets it.
    pub(crate) fn hang_window(&mut self, window: Duration) -> &mut Self {
        self.hang_window = window;
        self
    }

    /// The runtime's service threads, which the hang guard does not count.
    #[allow(dead_code)] // Only the JVM harness names its runtime's threads.
    pub(crate) fn runtime_threads(&mut self, threads: &'static [RuntimeThread]) -> &mut Self {
        self.runtime_threads = threads;
        self
    }

    /// Run it to its end, collecting what it printed.
    pub(crate) fn run(&mut self) -> Run {
        let mut child = self
            .command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| panic!("{:?}: spawn: {error}", self.command));
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let root = child.id();
        // Until it is reaped below, the root holds its pid and its group's id:
        // a zombie once it ended, or alive and asleep when the guard fired.
        let guard = self.watch(root);
        let cpu = process_cpu(root).unwrap_or_else(|| {
            panic!("bounded_run: no /proc stat for the unreaped program {root}")
        });
        let leftovers = end_group(root, guard.as_deref());
        let status = child.wait().expect("reap the bounded program");
        let output = Output {
            status,
            stdout: stdout.join().expect("stdout reader"),
            stderr: stderr.join().expect("stderr reader"),
        };
        let ended = if guard.is_some() {
            Ended::Blocked {
                window: self.hang_window,
            }
        } else {
            match (status.code(), status.signal()) {
                (Some(code), _) if leftovers.is_empty() => Ended::Exited(code),
                (Some(code), _) => Ended::Leftover { code },
                (None, Some(SIGXCPU)) => Ended::CpuBound {
                    seconds: self.cpu_seconds,
                },
                // The hard limit, one second past the soft one, for a program
                // that ignored `SIGXCPU`: its own CPU time had passed the bound.
                (None, Some(SIGKILL)) if cpu.as_secs() >= self.cpu_seconds => Ended::CpuBound {
                    seconds: self.cpu_seconds,
                },
                (None, Some(signal)) => Ended::Signal(signal),
                (None, None) => unreachable!("a status is an exit or a signal"),
            }
        };
        Run {
            output,
            ended,
            cpu,
            leftovers,
            runtime_threads: !self.runtime_threads.is_empty(),
        }
    }

    /// Wait for the program's end without reaping it, sampling its threads
    /// for the hang guard. `None` once it ended; the descendants of the last
    /// sample once the guard fired, with the program still alive.
    fn watch(&self, root: u32) -> Option<Vec<u32>> {
        let mut last = Sample::take(root, self.runtime_threads);
        let mut quiet_since = Instant::now();
        let mut polls = 0u32;
        loop {
            match waitid(
                Id::Pid(pid(root)),
                WaitPidFlag::WEXITED | WaitPidFlag::WNOHANG | WaitPidFlag::WNOWAIT,
            ) {
                Ok(WaitStatus::StillAlive) | Err(Errno::EINTR) => {}
                Ok(_) => return None,
                Err(error) => panic!("bounded_run: wait for the program {root}: {error}"),
            }
            std::thread::sleep(POLL);
            polls += 1;
            if !polls.is_multiple_of(SAMPLES_EVERY) {
                continue;
            }
            let sample = Sample::take(root, self.runtime_threads);
            if !sample.asleep || !sample.settled || sample.cpu != last.cpu {
                quiet_since = Instant::now();
            }
            last = sample;
            if quiet_since.elapsed() >= self.hang_window {
                return Some(last.descendants);
            }
        }
    }
}

/// Name the program's group's survivors, kill the group, and return once
/// none of it is alive. `root` is unreaped, so its group's id is still its
/// own. When the guard fired, `descendants` are those its last sample found,
/// killed first: each was read from the program's own `children` lists a
/// moment ago and was asleep, so none has exited since, and one that left
/// the group is ended too.
///
/// A member that shows no sign of the `SIGKILL` (still alive, not exiting,
/// nothing pending) means the bound did not hold: that panics, naming it,
/// rather than returning a run whose descendants still run.
fn end_group(root: u32, descendants: Option<&[u32]>) -> Vec<Leftover> {
    let mut leftovers: Vec<Leftover> = group(root)
        .into_iter()
        .map(|member| member.leftover)
        .collect();
    for &pid in descendants.unwrap_or_default() {
        let _ = kill(self::pid(pid), Signal::SIGKILL);
    }
    killpg(pid(root), Signal::SIGKILL)
        .unwrap_or_else(|error| panic!("bounded_run: kill the program's group {root}: {error}"));
    let mut unsignalled = 0u32;
    loop {
        let members = group(root);
        if members.is_empty() {
            return leftovers;
        }
        // One forked between the listing above and the kill is named too.
        for member in &members {
            if !leftovers
                .iter()
                .any(|known| known.pid == member.leftover.pid)
            {
                leftovers.push(member.leftover.clone());
            }
        }
        if members.iter().all(|member| member.dying) {
            unsignalled = 0;
        } else {
            unsignalled += 1;
            assert!(
                unsignalled < KILL_SEEN_WITHIN,
                "bounded_run: the bound did not hold: {} of the program's group outlived \
                 SIGKILL to the group {root}",
                names(
                    members
                        .iter()
                        .filter(|member| !member.dying)
                        .map(|member| &member.leftover)
                )
            );
        }
        std::thread::sleep(POLL);
    }
}

/// A process id as the kernel's calls take it.
fn pid(raw: u32) -> Pid {
    Pid::from_raw(i32::try_from(raw).expect("a Linux pid fits an i32"))
}

/// A live process of the program's group other than the program itself.
struct Member {
    leftover: Leftover,
    /// Every live task of it has a `SIGKILL` pending or has begun to exit.
    dying: bool,
}

/// The live processes whose group is `root`'s, `root` itself left out: one
/// at least of whose tasks is not a zombie. Group membership is not listed
/// anywhere else, so every process's stat is read.
fn group(root: u32) -> Vec<Member> {
    let mut members = Vec::new();
    let processes = std::fs::read_dir("/proc").expect("bounded_run: list /proc");
    for process in processes.flatten() {
        let Some(pid) = process
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == root {
            continue;
        }
        // A process that ended between listing and reading is not alive.
        let Ok(stat) = std::fs::read_to_string(process.path().join("stat")) else {
            continue;
        };
        let Some(stat) = parse_stat(&stat) else {
            continue;
        };
        if stat.pgrp != root {
            continue;
        }
        let Ok(tasks) = std::fs::read_dir(process.path().join("task")) else {
            continue;
        };
        let mut alive = false;
        let mut dying = true;
        for task in tasks.flatten() {
            let path = task.path();
            let Some(task) = std::fs::read_to_string(path.join("stat"))
                .ok()
                .and_then(|stat| parse_stat(&stat).map(|stat| (stat.state, stat.flags)))
            else {
                continue;
            };
            if matches!(task.0, 'Z' | 'X') {
                continue;
            }
            alive = true;
            dying &= task.1 & PF_EXITING != 0
                || std::fs::read_to_string(path.join("status"))
                    .is_ok_and(|status| kill_pending(&status));
        }
        if alive {
            let leftover = Leftover {
                pid,
                comm: stat.comm.to_owned(),
            };
            members.push(Member { leftover, dying });
        }
    }
    members
}

/// The process's own CPU time, every thread's, the exited ones included.
fn process_cpu(pid: u32) -> Option<Duration> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    Some(ticks(parse_stat(&stat)?.cpu))
}

fn ticks(ticks: u64) -> Duration {
    Duration::from_millis(ticks * (1000 / USER_HZ))
}

fn drain(pipe: Option<impl std::io::Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
    let mut pipe = pipe.expect("a piped stream");
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        bytes
    })
}

/// One reading of the program's threads and those of its live descendants.
struct Sample {
    /// Every thread read was asleep or a zombie, a named runtime thread left
    /// out. A process that ended between listing and reading it is skipped:
    /// its exit is the parent's to see.
    asleep: bool,
    /// The processes' own CPU times summed, exited threads included, less
    /// what their named runtime threads alive now have run: compared between
    /// samples only.
    cpu: Duration,
    /// Every process's named threads read the same on both sides of its CPU
    /// clock ([`program_cpu`]). When one kept running, or exited, it did not,
    /// and the sample counts as activity.
    settled: bool,
    descendants: Vec<u32>,
}

impl Sample {
    fn take(root: u32, runtime: &[RuntimeThread]) -> Self {
        let mut sample = Sample {
            asleep: true,
            cpu: Duration::ZERO,
            settled: true,
            descendants: Vec::new(),
        };
        // Once runtime threads are named: the program's own CPU, exactly.
        let mut program = Duration::ZERO;
        let mut pending = vec![root];
        while let Some(process) = pending.pop() {
            if process != root {
                sample.descendants.push(process);
            }
            if runtime.is_empty() {
                sample.cpu += process_cpu(process).unwrap_or_default();
            }
            let Ok(tasks) = std::fs::read_dir(format!("/proc/{process}/task")) else {
                continue;
            };
            // The named threads' run-time counters. One whose counter cannot
            // be read is counted as the program's, which fails closed.
            let mut named = Vec::new();
            for task in tasks.flatten() {
                let path = task.path();
                if let Ok(stat) = std::fs::read_to_string(path.join("stat"))
                    && let Some(stat) = parse_stat(&stat)
                {
                    let counter = path.join("schedstat");
                    if runtime.iter().any(|thread| thread.names(stat.comm))
                        && run_time(&counter).is_some()
                    {
                        named.push(counter);
                    } else {
                        sample.asleep &= matches!(stat.state, 'S' | 'Z');
                    }
                }
                if let Ok(children) = std::fs::read_to_string(path.join("children")) {
                    pending.extend(
                        children
                            .split_whitespace()
                            .filter_map(|c| c.parse::<u32>().ok()),
                    );
                }
            }
            if !runtime.is_empty() {
                match program_cpu(process, &named) {
                    Some(cpu) => program += cpu,
                    None => sample.settled = false,
                }
            }
        }
        // In whole ticks, the resolution the default compares.
        let tick = Duration::from_millis(1000 / USER_HZ);
        sample.cpu +=
            tick * u32::try_from(program.as_nanos() / tick.as_nanos()).unwrap_or(u32::MAX);
        sample
    }
}

/// The process's own CPU time, every thread's, the exited ones included, less
/// what its `named` threads have run, in nanoseconds. `None` when a named
/// thread ran or exited between the two readings of it around the process's
/// clock, every time, or when the process has ended.
fn program_cpu(process: u32, named: &[PathBuf]) -> Option<Duration> {
    let clock = clock_getcpuclockid(pid(process)).ok()?;
    for _ in 0..STABLE_READS {
        let before = named
            .iter()
            .map(|it| run_time(it))
            .sum::<Option<Duration>>()?;
        let own = Duration::from(clock_gettime(clock).ok()?);
        let after = named
            .iter()
            .map(|it| run_time(it))
            .sum::<Option<Duration>>()?;
        if before == after {
            return Some(own.saturating_sub(before));
        }
    }
    None
}

/// A task's time on a CPU, from its `schedstat`: the scheduler's count, in
/// nanoseconds, that the process's CPU clock sums.
fn run_time(schedstat: &Path) -> Option<Duration> {
    let text = std::fs::read_to_string(schedstat).ok()?;
    let nanos = text.split_whitespace().next()?.parse().ok()?;
    Some(Duration::from_nanos(nanos))
}

/// The fields of a `/proc` stat line the bound reads.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stat<'a> {
    /// The executable's name, between the first `(` and the last `)`.
    pub(crate) comm: &'a str,
    pub(crate) state: char,
    pub(crate) pgrp: u32,
    pub(crate) flags: u64,
    /// `utime + stime` in clock ticks: the whole process's for a process's
    /// stat, the one thread's for a task's.
    pub(crate) cpu: u64,
}

/// A `/proc` stat line's fields. The name may hold spaces or parentheses, so
/// fields are counted from the last `)`.
pub(crate) fn parse_stat(stat: &str) -> Option<Stat<'_>> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let fields: Vec<&str> = stat.get(close + 1..)?.split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some(Stat {
        comm: stat.get(open + 1..close)?,
        state: fields.first()?.chars().next()?,
        pgrp: fields.get(2)?.parse().ok()?,
        flags: fields.get(6)?.parse().ok()?,
        cpu: utime + stime,
    })
}

/// Whether a task's `/proc` status shows `SIGKILL` pending, to it or to its
/// whole process.
pub(crate) fn kill_pending(status: &str) -> bool {
    const BIT: u64 = 1 << (SIGKILL - 1);
    status.lines().any(|line| {
        ["SigPnd:", "ShdPnd:"].iter().any(|field| {
            line.strip_prefix(field)
                .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
                .is_some_and(|mask| mask & BIT != 0)
        })
    })
}

fn signal_name(signal: i32) -> &'static str {
    match signal {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        7 => "SIGBUS",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        24 => "SIGXCPU",
        25 => "SIGXFSZ",
        31 => "SIGSYS",
        _ => "another signal",
    }
}
