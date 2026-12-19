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
//!   summed CPU time did not move. A thread that is runnable but starved by
//!   load is in state `R`, and one waiting on reclaim or I/O is in `D`: either
//!   restarts the window, so load can never fire the guard. A main thread
//!   parked in `waitpid` or `pthread_join` while its worker spins does not
//!   either. The guard's firing is a failure like any other non-pass.
//!
//! Every outcome names how the program ended ([`Ended`]), and a failing
//! caller prints it beside the program's output ([`Run::report`]).

use std::ffi::OsStr;
use std::ops::{Deref, DerefMut};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, Instant};

/// How long every thread may sleep with no CPU used before the guard fires.
pub(crate) const HANG_WINDOW: Duration = Duration::from_secs(60);

/// How often the child's exit is checked. Its threads are sampled every
/// [`SAMPLES_EVERY`] checks.
const POLL: Duration = Duration::from_millis(20);
const SAMPLES_EVERY: u32 = 10;

/// The unit of `/proc` CPU times, `sysconf(_SC_CLK_TCK)`: `USER_HZ`, 100 on
/// every Linux ABI. Only reported, since the guard compares raw readings.
const USER_HZ: u64 = 100;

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
}

/// The program at `program`, bounded at `cpu_seconds` of its own CPU time.
pub(crate) fn command(program: impl AsRef<OsStr>, cpu_seconds: u64) -> BoundedCommand {
    assert!(cpu_seconds > 0, "a CPU bound of zero seconds runs nothing");
    let mut command = Command::new("prlimit");
    command
        .arg(format!("--cpu={cpu_seconds}:{}", cpu_seconds + 1))
        .arg("--core=0")
        .arg("--")
        .arg(program);
    BoundedCommand {
        command,
        cpu_seconds,
        hang_window: HANG_WINDOW,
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
    /// It exited with this status.
    Exited(i32),
    /// It reached its CPU bound and the kernel ended it with `SIGXCPU`.
    CpuBound { seconds: u64 },
    /// Every thread of it slept for the whole window with no CPU used, and
    /// the hang guard killed it.
    Blocked { window: Duration },
    /// Another signal ended it: its own crash, an OOM kill or someone else's.
    Signal(i32),
}

/// A bounded program's output and how it ended.
pub(crate) struct Run {
    pub(crate) output: Output,
    pub(crate) ended: Ended,
    /// The program's CPU time at the last sample, all threads and live
    /// descendants together.
    pub(crate) cpu: Duration,
}

impl Run {
    /// Whether the program exited 0.
    pub(crate) fn success(&self) -> bool {
        self.ended == Ended::Exited(0)
    }

    /// The exit status, if it exited rather than being ended by a signal.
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

    /// One line naming how the program ended.
    pub(crate) fn describe(&self) -> String {
        let cpu = self.cpu.as_secs_f64();
        match self.ended {
            Ended::Exited(code) => format!("exited with status {code}"),
            Ended::CpuBound { seconds } => {
                format!("killed by its CPU bound ({seconds} CPU s, SIGXCPU)")
            }
            Ended::Blocked { window } => format!(
                "FAILED: killed by the hang guard: every thread slept for {} s with no CPU \
                 used ({cpu:.1} CPU s in all)",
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
        }
    }
}

impl BoundedCommand {
    /// The hang guard's window, for the helper's own tests.
    #[allow(dead_code)] // Only the C harness tests the guard.
    pub(crate) fn hang_window(&mut self, window: Duration) -> &mut Self {
        self.hang_window = window;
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
        let (status, blocked, cpu) = self.wait(&mut child);
        let output = Output {
            status,
            stdout: stdout.join().expect("stdout reader"),
            stderr: stderr.join().expect("stderr reader"),
        };
        let ended = if blocked {
            Ended::Blocked {
                window: self.hang_window,
            }
        } else {
            match (status.code(), status.signal()) {
                (Some(code), _) => Ended::Exited(code),
                (None, Some(SIGXCPU)) => Ended::CpuBound {
                    seconds: self.cpu_seconds,
                },
                // The hard limit, one second past the soft one, for a program
                // that ignored `SIGXCPU`: the last sample had reached the bound.
                (None, Some(SIGKILL)) if cpu.as_secs() >= self.cpu_seconds => Ended::CpuBound {
                    seconds: self.cpu_seconds,
                },
                (None, Some(signal)) => Ended::Signal(signal),
                (None, None) => unreachable!("a status is an exit or a signal"),
            }
        };
        Run { output, ended, cpu }
    }

    /// Wait for the child, sampling its threads for the hang guard. The child
    /// is killed, if at all, before it is reaped, so no pid is reused under it.
    fn wait(&self, child: &mut Child) -> (ExitStatus, bool, Duration) {
        let root = child.id();
        let mut last = Sample::take(root);
        let mut quiet_since = Instant::now();
        let mut polls = 0u32;
        loop {
            if let Some(status) = child.try_wait().expect("wait for the bounded program") {
                return (status, false, last.cpu);
            }
            std::thread::sleep(POLL);
            polls += 1;
            if !polls.is_multiple_of(SAMPLES_EVERY) {
                continue;
            }
            let sample = Sample::take(root);
            if !sample.asleep || sample.cpu != last.cpu {
                quiet_since = Instant::now();
            }
            last = sample;
            if quiet_since.elapsed() >= self.hang_window {
                // Descendants first: once the root is gone they are orphans
                // nobody waits for. Each pid was read from this child's own
                // `children` lists a moment ago, and every one of them is
                // asleep, so none has exited since.
                if !last.descendants.is_empty() {
                    let _ = Command::new("kill")
                        .arg("-KILL")
                        .arg("--")
                        .args(last.descendants.iter().map(u32::to_string))
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status();
                }
                let _ = child.kill();
                let status = child.wait().expect("reap the killed program");
                return (status, true, last.cpu);
            }
        }
    }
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
    /// Every thread read was asleep or a zombie. A process that ended between
    /// listing and reading it is skipped: its exit is the parent's to see.
    asleep: bool,
    cpu: Duration,
    descendants: Vec<u32>,
}

impl Sample {
    fn take(root: u32) -> Self {
        let mut sample = Sample {
            asleep: true,
            cpu: Duration::ZERO,
            descendants: Vec::new(),
        };
        let mut total = 0u64;
        let mut pending = vec![root];
        while let Some(process) = pending.pop() {
            if process != root {
                sample.descendants.push(process);
            }
            let Ok(tasks) = std::fs::read_dir(format!("/proc/{process}/task")) else {
                continue;
            };
            for task in tasks.flatten() {
                let path = task.path();
                if let Ok(stat) = std::fs::read_to_string(path.join("stat"))
                    && let Some((state, used)) = parse_stat(&stat)
                {
                    sample.asleep &= matches!(state, 'S' | 'Z');
                    total += used;
                }
                if let Ok(children) = std::fs::read_to_string(path.join("children")) {
                    pending.extend(
                        children
                            .split_whitespace()
                            .filter_map(|c| c.parse::<u32>().ok()),
                    );
                }
            }
        }
        sample.cpu = Duration::from_millis(total * (1000 / USER_HZ));
        sample
    }
}

/// A task's state and its `utime + stime` in clock ticks. The name field is
/// parenthesised and may hold spaces or parentheses, so fields are counted
/// from the last `)`.
fn parse_stat(stat: &str) -> Option<(char, u64)> {
    let rest = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let state = fields.first()?.chars().next()?;
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some((state, utime + stime))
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
