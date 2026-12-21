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
//!   ends it. The guard measures CPU movement across a window and certifies
//!   a block only at a sample where every live program thread and its live
//!   descendants are asleep. [`QuietWindow`] defines the
//!   decision. A main thread parked in `waitpid` or `pthread_join` while its
//!   worker spins still uses CPU and cannot satisfy it. The guard's firing is
//!   a failure like any other non-pass.
//! - **Instrument waits:** a tracee awaiting a seccomp notification reply
//!   appears asleep to the scheduler. Its wait channel identifies the
//!   observer's wait. A sleeping state with a missing wait channel is also
//!   inconclusive. A separate inactivity window ends either persistent wait
//!   with an instrument diagnostic.
//! - **A runtime's own threads:** a language runtime keeps service threads of
//!   its own (a JVM's compilers, collector and periodic tasks) that wake now
//!   and then whatever the program does. Under load each wakeup is runnable
//!   for longer, and enough of them keep restarting the window that a blocked
//!   program is never ended. A caller that runs such a runtime names its
//!   service threads ([`RuntimeThread`], [`BoundedCommand::runtime_threads`]).
//!   The guard observes the other threads of the program and its
//!   descendants. The CPU total includes each process's own CPU, exited
//!   threads included, and the CPU of the children it has reaped. It subtracts
//!   the live named threads. A thread that worked and exited between two
//!   samples moves it, so a short-lived thread is seen; a named thread that
//!   exits moves it once too, which restarts the window once. Both are read
//!   in nanoseconds, the process's from its CPU-time clock and each thread's
//!   from its `schedstat`, the same scheduler counts, and the named threads
//!   are read on both sides of the process clock. Their totals before and
//!   after bound the program's CPU time at that clock reading. Opening the
//!   counters before taking those readings keeps file observation out of the
//!   bracket. A quiet window requires less than one tick of possible program
//!   CPU movement across the window, including measurement uncertainty. A thread is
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
//! `WNOWAIT`), including after a sample decides the hang window has elapsed.
//! Until it is reaped it is a zombie that holds both its pid and
//! its group's id, so nothing can reuse either while the group is listed and
//! killed. Its CPU time is read then, from the process's own `/proc` stat:
//! every thread's, the exited ones included, which is what `RLIMIT_CPU`
//! counts. A program that ignores `SIGXCPU` with many threads spinning can
//! cross from its soft limit to its hard one between two of the guard's
//! samples, so the samples never decide that.
//!
//! Every outcome names how the program ended ([`Ended`]), and a failing
//! caller prints it beside the program's output ([`Run::report`]).

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::File;
use std::io::Write;
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::FileExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

use nix::errno::Errno;
use nix::sys::signal::{Signal, kill, killpg};
use nix::sys::wait::{Id, WaitPidFlag, WaitStatus, waitid};
use nix::time::{clock_getcpuclockid, clock_gettime};
use nix::unistd::Pid;

/// How long the guard measures CPU movement before it can certify a block.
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

const CPU_TICK: Duration = Duration::from_millis(1000 / USER_HZ);

/// `PF_EXITING` in a task's `/proc` stat flags: the task has begun to exit.
const PF_EXITING: u64 = 0x4;

const SIGKILL: i32 = 9;
const SIGXCPU: i32 = 24;
const INSTRUMENT_DIR: &str = "NTS_RUST_TEST_INSTRUMENTS";

/// A program to run under a CPU bound of `cpu_seconds` and the hang guard.
///
/// Configure it as a [`Command`] (it dereferences to one), then [`run`] it.
///
/// [`run`]: BoundedCommand::run
pub(crate) struct BoundedCommand {
    command: Command,
    cpu_seconds: u64,
    hang_window: Duration,
    instrument_window: Duration,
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
        instrument_window: HANG_WINDOW,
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
    /// The guard found the program asleep after a window with less than one
    /// CPU tick of movement. Named service threads are excluded ([`RuntimeThread`]).
    Blocked { window: Duration },
    /// The file observer left a syscall notification waiting for a reply.
    ObserverStalled { window: Duration },
    /// Sleeping tasks could not supply a wait channel for the inactivity window.
    WaitChannelUnavailable { window: Duration },
    /// The process tree could not supply a complete CPU observation.
    TreeCpuUnavailable { window: Duration },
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
                "FAILED: killed by the hang guard: every thread{} was asleep after {} s \
                 with less than one tick of CPU movement ({cpu:.1} CPU s used by the program)",
                if self.runtime_threads {
                    " but its runtime's own"
                } else {
                    ""
                },
                window.as_secs()
            ),
            Ended::ObserverStalled { window } => format!(
                "file observer stalled: seccomp notification awaited a reply for {} s \
                 ({cpu:.1} CPU s used by the program)",
                window.as_secs()
            ),
            Ended::WaitChannelUnavailable { window } => format!(
                "wchan unavailable: Blocked not certifiable after {} s \
                 ({cpu:.1} CPU s used by the program)",
                window.as_secs()
            ),
            Ended::TreeCpuUnavailable { window } => format!(
                "process-tree CPU sample unavailable: Blocked not certifiable after {} s \
                 ({cpu:.1} CPU s used by the program)",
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

    /// The separate inactivity window for instrument tests.
    #[allow(dead_code)] // Only the C harness supplies an instrument fixture.
    pub(crate) fn instrument_window(&mut self, window: Duration) -> &mut Self {
        self.instrument_window = window;
        self
    }

    /// The runtime's service threads, which the hang guard does not count.
    #[allow(dead_code)] // Only the JVM harness names its runtime's threads.
    pub(crate) fn runtime_threads(&mut self, threads: &'static [RuntimeThread]) -> &mut Self {
        self.runtime_threads = threads;
        self
    }

    /// Run it to its end. An instrument failure makes the Rust case unmeasured
    /// before a product assertion can mistake it for a program outcome.
    pub(crate) fn run(&mut self) -> Run {
        let run = self.run_to_end();
        if matches!(
            run.ended,
            Ended::ObserverStalled { .. }
                | Ended::WaitChannelUnavailable { .. }
                | Ended::TreeCpuUnavailable { .. }
        ) {
            let reason = run.describe();
            if let Some(directory) = std::env::var_os(INSTRUMENT_DIR) {
                let thread = std::thread::current();
                let name = thread
                    .name()
                    .expect("a named Rust test owns the instrument report");
                assert_eq!(
                    Path::new(name).file_name(),
                    Some(OsStr::new(name)),
                    "invalid Rust test name for the instrument report"
                );
                let path = PathBuf::from(directory).join(name);
                File::options()
                    .create_new(true)
                    .write(true)
                    .open(&path)
                    .and_then(|mut report| report.write_all(reason.as_bytes()))
                    .unwrap_or_else(|error| {
                        panic!("NOT MEASURED: {reason}; write {}: {error}", path.display())
                    });
            }
            panic!("NOT MEASURED: {}", run.report());
        }
        run
    }

    /// The raw outcome, including instrument ends, for tests of the guard.
    pub(crate) fn run_to_end(&mut self) -> Run {
        let mut child = self
            .command
            .env_remove(INSTRUMENT_DIR)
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
        let (guard, descendants) = match self.watch(root) {
            WatchEnd::Completed => (None, None),
            WatchEnd::Guard(ended, descendants) => (Some(ended), Some(descendants)),
        };
        let (own, _) = process_ticks(root).unwrap_or_else(|| {
            panic!("bounded_run: no /proc stat for the unreaped program {root}")
        });
        let cpu = ticks(own);
        let (leftovers, guard_sent) = end_group(root, descendants.as_deref());
        let status = child.wait().expect("reap the bounded program");
        let output = Output {
            status,
            stdout: stdout.join().expect("stdout reader"),
            stderr: stderr.join().expect("stderr reader"),
        };
        let ended = classify_exit(
            status,
            if guard_sent { guard } else { None },
            cpu,
            self.cpu_seconds,
            !leftovers.is_empty(),
        );
        Run {
            output,
            ended,
            cpu,
            leftovers,
            runtime_threads: !self.runtime_threads.is_empty(),
        }
    }

    /// Wait for the program's end without reaping it, sampling its threads
    /// for the hang guard. A guard verdict carries the latest descendants
    /// if the program is still alive.
    fn watch(&self, root: u32) -> WatchEnd {
        let mut window = QuietWindow::new(
            Sample::take(root, self.runtime_threads),
            self.hang_window,
            self.instrument_window,
        );
        let start = Instant::now();
        let mut polls = 0u32;
        loop {
            if root_has_exited(root) {
                return WatchEnd::Completed;
            }
            std::thread::sleep(POLL);
            polls += 1;
            if !polls.is_multiple_of(SAMPLES_EVERY) {
                continue;
            }
            let sample = Sample::take(root, self.runtime_threads);
            if let Some(end) =
                window.observe_then_check_exit(sample, start.elapsed(), || root_has_exited(root))
            {
                return end;
            }
        }
    }
}

#[derive(Debug)]
enum WatchEnd {
    Completed,
    Guard(Ended, Vec<u32>),
}

fn root_has_exited(root: u32) -> bool {
    loop {
        match waitid(
            Id::Pid(pid(root)),
            WaitPidFlag::WEXITED | WaitPidFlag::WNOHANG | WaitPidFlag::WNOWAIT,
        ) {
            Ok(status) => return status != WaitStatus::StillAlive,
            Err(Errno::EINTR) => {}
            Err(error) => panic!("bounded_run: wait for the program {root}: {error}"),
        }
    }
}

fn classify_exit(
    status: ExitStatus,
    guard: Option<Ended>,
    cpu: Duration,
    cpu_seconds: u64,
    leftovers: bool,
) -> Ended {
    match (status.code(), status.signal()) {
        (Some(code), _) if leftovers => Ended::Leftover { code },
        (Some(code), _) => Ended::Exited(code),
        (None, Some(SIGXCPU)) => Ended::CpuBound {
            seconds: cpu_seconds,
        },
        // The hard limit, one second past the soft one, for a program that
        // ignored it: its own CPU time had passed the bound.
        (None, Some(SIGKILL)) => guard.unwrap_or(if cpu.as_secs() >= cpu_seconds {
            Ended::CpuBound {
                seconds: cpu_seconds,
            }
        } else {
            Ended::Signal(SIGKILL)
        }),
        (None, Some(signal)) => Ended::Signal(signal),
        (None, None) => unreachable!("a status is an exit or a signal"),
    }
}

/// Name the program's group's survivors, kill the group, and return once
/// none of it is alive. `root` is unreaped, so its group's id is still its
/// own. When the guard fired, `descendants` are those its last sample found.
/// Recheck and signal the root before cleaning up its descendants so cleanup
/// cannot cause the root to exit first. Signal the sampled descendants even
/// if they have left the group.
///
/// A member that shows no sign of the `SIGKILL` (still alive, not exiting,
/// nothing pending) means the bound did not hold: that panics, naming it,
/// rather than returning a run whose descendants still run.
fn end_group(root: u32, descendants: Option<&[u32]>) -> (Vec<Leftover>, bool) {
    let mut leftovers: Vec<Leftover> = group(root)
        .into_iter()
        .map(|member| member.leftover)
        .collect();
    let guard_sent = descendants.is_some() && !root_has_exited(root);
    if guard_sent {
        kill(pid(root), Signal::SIGKILL).unwrap_or_else(|error| {
            panic!("bounded_run: kill the blocked program {root}: {error}")
        });
    }
    for &pid in descendants.unwrap_or_default() {
        let _ = kill(self::pid(pid), Signal::SIGKILL);
    }
    killpg(pid(root), Signal::SIGKILL)
        .unwrap_or_else(|error| panic!("bounded_run: kill the program's group {root}: {error}"));
    let mut unsignalled = 0u32;
    loop {
        let members = group(root);
        if members.is_empty() {
            return (leftovers, guard_sent);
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

/// A process's own CPU ticks and the ticks of children that it reaped.
fn process_ticks(pid: u32) -> Option<(u64, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let stat = parse_stat(&stat)?;
    (!matches!(stat.state, 'X' | 'x')).then_some((stat.cpu, stat.waited_cpu))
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

/// A decision over elapsed time and observations, independent of how they
/// are collected. A tick of possible CPU movement in the tree total since
/// the start or a change in the named thread inventory resets the window.
/// A change between program, observer and unavailable-channel samples also
/// resets it. Other states such as uninterruptible sleep void it.
///
/// Runnable state can mean the task is queued for a CPU. It only vetoes
/// certifying `Blocked` at that sample, as does an incomplete CPU reading.
/// Certification needs readable program sleep after a full window with less
/// than one tick of possible CPU movement. Exited tasks give no sleep evidence.
/// Observer, unavailable channel and incomplete CPU readings each have an
/// instrument window. A completed exit takes precedence over every verdict.
struct QuietWindow {
    anchor: Sample,
    since: Duration,
    hang: Duration,
    instrument: Duration,
    incomplete_since: Option<Duration>,
}

impl QuietWindow {
    fn new(anchor: Sample, hang: Duration, instrument: Duration) -> Self {
        let incomplete_since = anchor.cpu.is_none().then_some(Duration::ZERO);
        Self {
            anchor,
            since: Duration::ZERO,
            hang,
            instrument,
            incomplete_since,
        }
    }

    fn observe(&mut self, sample: Sample, elapsed: Duration) -> Option<(Ended, Vec<u32>)> {
        if sample.cpu.is_none() {
            let since = *self.incomplete_since.get_or_insert(elapsed);
            let window = self.instrument;
            return (elapsed.saturating_sub(since) >= window)
                .then_some((Ended::TreeCpuUnavailable { window }, sample.descendants));
        }
        self.incomplete_since = None;
        if !sample.activity.shares_window_with(self.anchor.activity)
            || !sample.same_cpu(&self.anchor)
        {
            self.anchor = sample;
            self.since = elapsed;
            return None;
        }
        let window = self.instrument;
        let (limit, ended) = match sample.activity {
            Activity::Sleeping => (self.hang, Ended::Blocked { window: self.hang }),
            Activity::ObserverWait => (window, Ended::ObserverStalled { window }),
            Activity::UnknownWait => (window, Ended::WaitChannelUnavailable { window }),
            Activity::Exited | Activity::Runnable | Activity::Uncertified => return None,
        };
        (elapsed.saturating_sub(self.since) >= limit).then_some((ended, sample.descendants))
    }

    fn observe_then_check_exit(
        &mut self,
        sample: Sample,
        elapsed: Duration,
        exited: impl FnOnce() -> bool,
    ) -> Option<WatchEnd> {
        let verdict = self.observe(sample, elapsed);
        if exited() {
            return Some(WatchEnd::Completed);
        }
        verdict.map(|(ended, descendants)| WatchEnd::Guard(ended, descendants))
    }
}

/// One reading of the program's threads and those of its live descendants.
struct Sample {
    /// The strongest activity among the observed non-service threads.
    activity: Activity,
    /// Bounds on the tree's CPU, including exited threads and reaped child
    /// time, excluding named threads alive now. An unavailable observation
    /// cannot certify sleep.
    cpu: Option<CpuRange>,
    named: Vec<PathBuf>,
    descendants: Vec<u32>,
}

impl Sample {
    fn same_cpu(&self, anchor: &Self) -> bool {
        self.named == anchor.named
            && self
                .cpu
                .zip(anchor.cpu)
                .is_some_and(|(current, base)| current.within_tick(base))
    }

    fn take(root: u32, runtime: &[RuntimeThread]) -> Self {
        let mut sample = Sample {
            activity: Activity::Exited,
            cpu: None,
            named: Vec::new(),
            descendants: Vec::new(),
        };
        let mut cpu = CpuRange::default();
        let mut complete = true;
        let mut pending = vec![root];
        let mut seen = HashSet::new();
        while let Some(process) = pending.pop() {
            if !seen.insert(process) {
                continue;
            }
            if process != root {
                sample.descendants.push(process);
            }
            let Ok(tasks) = std::fs::read_dir(format!("/proc/{process}/task")) else {
                complete = false;
                continue;
            };
            let mut named = Vec::new();
            for task in tasks.flatten() {
                let path = task.path();
                if let Ok(stat) = std::fs::read_to_string(path.join("stat"))
                    && let Some(stat) = parse_stat(&stat)
                {
                    if runtime.iter().any(|thread| thread.names(stat.comm))
                        && let Ok(counter) = File::open(path.join("schedstat"))
                    {
                        named.push(counter);
                        sample.named.push(path.clone());
                    } else {
                        sample.activity =
                            sample.activity.max(Activity::of_thread(stat.state, &path));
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
            // Read waited ticks after the child lists. A child already reaped
            // is included there. If a listed child vanishes while we read the
            // tree, we cannot tell which snapshot owned its CPU this sample.
            let Some((own, waited)) = process_ticks(process) else {
                complete = false;
                continue;
            };
            let own = if runtime.is_empty() {
                Some(CpuRange::at(ticks(own)))
            } else {
                program_cpu(process, &named)
            };
            match own {
                Some(range) => cpu.add(range.with_waited(waited)),
                None => complete = false,
            }
        }
        sample.named.sort_unstable();
        sample.cpu = complete.then_some(cpu);
        sample
    }
}

/// The strongest evidence against certifying sleep at this sample.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Activity {
    Exited,
    Sleeping,
    Runnable,
    UnknownWait,
    ObserverWait,
    Uncertified,
}

impl Activity {
    fn of_thread(state: char, path: &Path) -> Self {
        match state {
            'S' => Self::of_wait_channel(std::fs::read_to_string(path.join("wchan"))),
            'Z' | 'X' | 'x' => Self::Exited,
            'R' => Self::Runnable,
            _ => Self::Uncertified,
        }
    }

    fn shares_window_with(self, start: Self) -> bool {
        match (self, start) {
            (Self::Exited | Self::Uncertified, _) | (_, Self::Exited | Self::Uncertified) => false,
            (Self::Sleeping, Self::Runnable) | (Self::Runnable, Self::Sleeping) => true,
            (current, start) => current == start,
        }
    }

    fn of_wait_channel(channel: std::io::Result<String>) -> Self {
        let Ok(channel) = channel else {
            return Self::UnknownWait;
        };
        match channel.trim() {
            "" | "0" => Self::UnknownWait,
            symbol if is_observer_wait(symbol) => Self::ObserverWait,
            _ => Self::Sleeping,
        }
    }
}

fn is_observer_wait(symbol: &str) -> bool {
    let mut parts = symbol.split('.');
    if parts.next() != Some("seccomp_do_user_notification") {
        return false;
    }
    while let Some(suffix) = parts.next() {
        match suffix {
            "cold" => {}
            "isra" | "constprop" | "part"
                if parts.next().is_some_and(|number| {
                    !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
                }) => {}
            _ => return false,
        }
    }
    true
}

#[test]
fn wait_channel_distinguishes_the_observer_from_program_sleep() {
    for symbol in [
        "seccomp_do_user_notification",
        "seccomp_do_user_notification.isra.0",
        "seccomp_do_user_notification.constprop.12.part.3.cold",
    ] {
        assert_eq!(
            Activity::of_wait_channel(Ok(symbol.to_owned())),
            Activity::ObserverWait
        );
    }
    for symbol in [
        "futex_do_wait",
        "seccomp_wait_unqueued",
        "seccomp_do_user_notification_extra",
        "seccomp_do_user_notification.isra",
        "seccomp_do_user_notification.isra.a",
        "seccomp_do_user_notification.unrelated.0",
    ] {
        assert_eq!(
            Activity::of_wait_channel(Ok(symbol.to_owned())),
            Activity::Sleeping
        );
    }
    for channel in [
        Ok("0\n".to_owned()),
        Ok(String::new()),
        Err(std::io::Error::from_raw_os_error(Errno::ENOENT as i32)),
        Err(std::io::Error::from_raw_os_error(Errno::ESRCH as i32)),
    ] {
        assert_eq!(Activity::of_wait_channel(channel), Activity::UnknownWait);
    }
}

#[derive(Clone, Copy, Default)]
struct CpuRange {
    lower: Duration,
    upper: Duration,
}

impl CpuRange {
    fn at(used: Duration) -> Self {
        Self {
            lower: used,
            upper: used,
        }
    }

    fn add(&mut self, other: Self) {
        self.lower += other.lower;
        self.upper += other.upper;
    }

    fn with_waited(mut self, waited: u64) -> Self {
        self.add(Self::at(ticks(waited)));
        self
    }

    fn within_tick(self, anchor: Self) -> bool {
        // Use the extremes from the start of the window. Comparing only to
        // the last sample would miss a spinner that uses less than a tick
        // per sample but a tick or more over the window.
        self.upper.saturating_sub(anchor.lower) < CPU_TICK
            && anchor.upper.saturating_sub(self.lower) < CPU_TICK
    }
}

#[test]
fn quiet_cpu_is_measured_across_the_window() {
    fn range(lower: u64, upper: u64) -> CpuRange {
        CpuRange {
            lower: Duration::from_micros(lower),
            upper: Duration::from_micros(upper),
        }
    }

    let anchor = range(40_000, 40_100);
    let middle = range(45_000, 45_100);
    let end = range(51_000, 51_100);
    assert!(anchor.within_tick(anchor));
    assert!(middle.within_tick(anchor));
    assert!(end.within_tick(middle));
    assert!(!end.within_tick(anchor));
    assert!(!range(49_900, 50_100).within_tick(anchor));
}

#[cfg(test)]
mod quiet_window_tests {
    use super::{
        Activity, CpuRange, Ended, POLL, QuietWindow, SAMPLES_EVERY, Sample, WatchEnd,
        classify_exit, ticks,
    };
    use Activity::{ObserverWait, Runnable, Sleeping, Uncertified, UnknownWait};
    use std::os::unix::process::ExitStatusExt;
    use std::path::Path;
    use std::process::ExitStatus;
    use std::time::Duration;

    const WINDOW: Duration = Duration::from_secs(3);

    fn verdict(
        polls: u32,
        reading: impl Fn(u32) -> (Activity, Duration),
    ) -> Option<(Duration, Ended)> {
        let sample = |poll| {
            let (activity, used) = reading(poll);
            observed(activity, Some(CpuRange::at(used)))
        };
        let mut window = QuietWindow::new(sample(0), WINDOW, WINDOW);
        (1..=polls).find_map(|poll| {
            let elapsed = POLL * SAMPLES_EVERY * poll;
            window
                .observe(sample(poll), elapsed)
                .map(|(ended, _)| (elapsed, ended))
        })
    }

    fn observed(activity: Activity, cpu: Option<CpuRange>) -> Sample {
        Sample {
            activity,
            cpu,
            named: Vec::new(),
            descendants: Vec::new(),
        }
    }

    fn tree(activity: Activity, processes: &[(u64, u64)]) -> Sample {
        let mut cpu = CpuRange::default();
        for &(own, waited) in processes {
            cpu.add(CpuRange::at(ticks(own)).with_waited(waited));
        }
        observed(activity, Some(cpu))
    }

    #[test]
    fn a_root_that_reaps_its_busy_child_and_exits_keeps_exit_zero() {
        let root_runnable = Activity::of_thread('R', Path::new(""));
        let root_zombie = Activity::of_thread('Z', Path::new(""));
        assert_eq!(root_zombie, Activity::Exited);

        let first = tree(root_runnable, &[(0, 0)]);
        let mut window = QuietWindow::new(first, WINDOW, WINDOW);
        let last = tree(root_zombie, &[(0, 299)]);
        let end = window.observe_then_check_exit(last, WINDOW, || true);
        let guard = match end {
            Some(WatchEnd::Completed) => None,
            Some(WatchEnd::Guard(ended, _)) => Some(ended),
            None => panic!("the final exit check missed the completed root"),
        };
        assert!(
            guard.is_none(),
            "the watcher must stop on the recorded exit"
        );
        assert_eq!(
            classify_exit(ExitStatus::from_raw(0), guard, Duration::ZERO, 60, false),
            Ended::Exited(0)
        );
    }

    #[test]
    fn a_completed_exit_supersedes_a_candidate_block() {
        let first = tree(Sleeping, &[(0, 0)]);
        let mut window = QuietWindow::new(first, WINDOW, WINDOW);
        // The root exits after the sampler reads its sleeping state.
        let latest = tree(Sleeping, &[(0, 0)]);
        let end = window.observe_then_check_exit(latest, WINDOW, || true);
        assert!(matches!(end, Some(WatchEnd::Completed)), "{end:?}");
        // This time the exit arrives after the final poll and beats group kill.
        assert_eq!(
            classify_exit(
                ExitStatus::from_raw(0),
                Some(Ended::Blocked { window: WINDOW }),
                Duration::ZERO,
                60,
                false
            ),
            Ended::Exited(0)
        );
    }

    #[test]
    fn reaped_child_cpu_restarts_the_window_of_a_still_sleeping_root() {
        let mut window = QuietWindow::new(tree(Runnable, &[(0, 0)]), WINDOW, WINDOW);
        assert!(
            window
                .observe(tree(Sleeping, &[(0, 299)]), WINDOW)
                .is_none()
        );
        assert_eq!(
            window.observe(tree(Sleeping, &[(0, 299)]), WINDOW * 2),
            Some((Ended::Blocked { window: WINDOW }, Vec::new()))
        );
    }

    #[test]
    fn reaping_an_observed_child_keeps_the_tree_cpu_total_continuous() {
        let first = tree(Sleeping, &[(0, 0), (50, 0)]);
        let mut window = QuietWindow::new(first, WINDOW, WINDOW);
        assert_eq!(
            window.observe(tree(Sleeping, &[(0, 50)]), WINDOW),
            Some((Ended::Blocked { window: WINDOW }, Vec::new()))
        );
    }

    #[test]
    fn one_incomplete_tree_sample_vetoes_only_that_sample() {
        let mut window = QuietWindow::new(tree(Sleeping, &[(0, 0)]), WINDOW, WINDOW);
        assert!(window.observe(observed(Sleeping, None), WINDOW).is_none());
        assert_eq!(
            window.observe(tree(Sleeping, &[(0, 0)]), WINDOW + POLL * SAMPLES_EVERY),
            Some((Ended::Blocked { window: WINDOW }, Vec::new()))
        );
    }

    #[test]
    fn an_incomplete_tree_throughout_the_instrument_window_is_unmeasured() {
        let mut window = QuietWindow::new(tree(Sleeping, &[(0, 0)]), WINDOW, WINDOW);
        for poll in 1..=15 {
            assert!(
                window
                    .observe(observed(Sleeping, None), POLL * SAMPLES_EVERY * poll)
                    .is_none()
            );
        }
        assert_eq!(
            window.observe(observed(Sleeping, None), WINDOW + POLL * SAMPLES_EVERY),
            Some((Ended::TreeCpuUnavailable { window: WINDOW }, Vec::new()))
        );
    }

    #[test]
    fn runnable_observations_every_two_seconds_do_not_restart_quiet() {
        // The 200 ms cadence catches each 2 s round runnable. The round
        // consumes a fraction of a tick, and each other sample sees sleep.
        let end = verdict(45, |poll| {
            let activity = if poll != 0 && poll.is_multiple_of(10) {
                Runnable
            } else {
                Sleeping
            };
            (activity, Duration::from_micros(300) * (poll / 10))
        });
        assert_eq!(end, Some((WINDOW, Ended::Blocked { window: WINDOW })));
    }

    #[test]
    fn a_runnable_sample_cannot_certify_blocked() {
        let end = verdict(20, |poll| {
            (if poll == 15 { Runnable } else { Sleeping }, Duration::ZERO)
        });
        assert_eq!(
            end,
            Some((
                WINDOW + POLL * SAMPLES_EVERY,
                Ended::Blocked { window: WINDOW }
            ))
        );
    }

    #[test]
    fn sub_tick_samples_that_accumulate_a_tick_restart_quiet() {
        let end = verdict(60, |poll| (Sleeping, Duration::from_millis(1) * poll));
        assert_eq!(end, None);
    }

    #[test]
    fn sub_tick_total_progress_certifies_blocked_at_readable_sleep() {
        let end = verdict(15, |poll| (Sleeping, Duration::from_micros(500) * poll));
        assert_eq!(end, Some((WINDOW, Ended::Blocked { window: WINDOW })));
    }

    #[test]
    fn a_loaded_spinner_with_growing_cpu_never_certifies_blocked() {
        let end = verdict(100, |poll| {
            let activity = if poll.is_multiple_of(5) {
                Sleeping
            } else {
                Runnable
            };
            (activity, Duration::from_micros(2250) * poll)
        });
        assert_eq!(end, None);
    }

    #[test]
    fn brief_rounds_restart_quiet_even_when_each_worker_exits_between_samples() {
        let end = verdict(45, |poll| {
            (Sleeping, Duration::from_millis(15) * (poll / 10))
        });
        assert_eq!(end, None);
    }

    #[test]
    fn a_retired_workers_cpu_restarts_quiet_once() {
        let end = verdict(30, |poll| {
            (
                Sleeping,
                Duration::from_millis(if poll < 10 { 0 } else { 15 }),
            )
        });
        assert_eq!(
            end,
            Some((Duration::from_secs(5), Ended::Blocked { window: WINDOW }))
        );
    }

    #[test]
    fn a_near_tick_pulse_restarts_quiet() {
        let end = verdict(60, |poll| {
            (Sleeping, Duration::from_millis(11) * (poll / 4))
        });
        assert_eq!(end, None);
    }

    #[test]
    fn an_uncertifiable_state_discards_the_in_progress_window() {
        let end = verdict(40, |poll| {
            (
                if poll == 10 { Uncertified } else { Sleeping },
                Duration::ZERO,
            )
        });
        assert_eq!(
            end,
            Some((
                Duration::from_millis(5200),
                Ended::Blocked { window: WINDOW }
            ))
        );
    }

    #[test]
    fn instrument_waits_start_their_own_window() {
        for (activity, ended) in [
            (ObserverWait, Ended::ObserverStalled { window: WINDOW }),
            (
                UnknownWait,
                Ended::WaitChannelUnavailable { window: WINDOW },
            ),
        ] {
            let end = verdict(30, |poll| {
                (if poll < 10 { Sleeping } else { activity }, Duration::ZERO)
            });
            assert_eq!(end, Some((Duration::from_secs(5), ended)));
        }
    }
}

/// Subtract the named threads' cumulative CPU time at the process clock
/// reading. Those counters are monotonic, so the two totals bracket it even
/// when a named thread runs throughout the sample.
fn program_cpu(process: u32, named: &[File]) -> Option<CpuRange> {
    let clock = clock_getcpuclockid(pid(process)).ok()?;
    let before = named.iter().map(run_time).sum::<Option<Duration>>()?;
    let own = Duration::from(clock_gettime(clock).ok()?);
    let after = named.iter().map(run_time).sum::<Option<Duration>>()?;
    (before <= after).then_some(CpuRange {
        lower: own.saturating_sub(after),
        upper: own.checked_sub(before)?,
    })
}

/// A task's time on a CPU, from its `schedstat`: the scheduler's count, in
/// nanoseconds, that the process's CPU clock sums.
fn run_time(schedstat: &File) -> Option<Duration> {
    let mut buffer = [0; 128];
    let bytes = schedstat.read_at(&mut buffer, 0).ok()?;
    let text = std::str::from_utf8(&buffer[..bytes]).ok()?;
    let nanos = text.split_once(' ')?.0.parse().ok()?;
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
    /// `cutime + cstime` in clock ticks, accumulated when a child is reaped.
    pub(crate) waited_cpu: u64,
}

/// A `/proc` stat line's fields. The name may hold spaces or parentheses, so
/// fields are counted from the last `)`.
pub(crate) fn parse_stat(stat: &str) -> Option<Stat<'_>> {
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let fields: Vec<&str> = stat.get(close + 1..)?.split_whitespace().collect();
    let cpu_field = |index: usize| fields.get(index)?.parse::<u64>().ok();
    Some(Stat {
        comm: stat.get(open + 1..close)?,
        state: fields.first()?.chars().next()?,
        pgrp: fields.get(2)?.parse().ok()?,
        flags: fields.get(6)?.parse().ok()?,
        cpu: cpu_field(11)? + cpu_field(12)?,
        waited_cpu: cpu_field(13)? + cpu_field(14)?,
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
