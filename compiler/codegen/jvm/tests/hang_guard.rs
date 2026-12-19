//! The hang guard on a JVM (`compiler/test-support/bounded_run.rs`). The JVM's
//! own service threads ([`HOTSPOT_THREADS`]) wake now and then however long
//! the program sleeps; under load, their wakeups kept a blocked JVM's window
//! from ever completing. Left out by name, they no longer decide it: a JVM
//! whose own threads all sleep is ended within the window, and one whose
//! thread spins is not, nor one whose short-lived threads spin between two
//! samples. The name is all the guard reads, so a program thread named as a
//! service thread is left out too: the rule's known limit.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::bounded_run::{Ended, RuntimeThread};
use crate::common::{HOTSPOT_THREADS, bounded_java_within, tool};

/// Short, because nothing a test asserts waits on it: a window that
/// completes, completes in about this time once the JVM has started.
const WINDOW: Duration = Duration::from_secs(5);

/// The window for `brief` and `quiet`, whose short-lived threads start two
/// seconds apart: longer than that, so a spin in each falls inside it, and
/// short, so the quiet program's own moments of work, which cross a tick of
/// CPU now and then, rarely fall inside it.
const ROUND_WINDOW: Duration = Duration::from_secs(3);

/// `HangGuard.java`, built into the test's own directory.
fn build(javac: &Path, mode: &str) -> (crate::scratch::StdScratchDir, PathBuf) {
    let out = crate::scratch::StdScratchDir::in_std_target(&format!("nts-hang-guard-{mode}"));
    let built = nts_jvm_emitter::toolchain::command(javac)
        .arg("-d")
        .arg(&*out)
        .arg(crate::repo_input::file(
            "compiler/codegen/jvm/tests/hang_guard/HangGuard.java",
        ))
        .output()
        .expect("javac should run");
    assert!(
        built.status.success(),
        "HangGuard.java did not compile:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let classes = out.to_path_buf();
    (out, classes)
}

/// `HangGuard <mode>` under a CPU bound of `cpu_seconds` and [`WINDOW`].
fn run(mode: &str, cpu_seconds: u64) -> Option<crate::bounded_run::Run> {
    run_within(mode, cpu_seconds, WINDOW)
}

/// [`run`] with the hang guard's window set.
fn run_within(mode: &str, cpu_seconds: u64, window: Duration) -> Option<crate::bounded_run::Run> {
    let (Some(javac), Some(java)) = (tool("javac"), tool("java")) else {
        return None;
    };
    let (_dir, classes) = build(&javac, mode);
    let started = Instant::now();
    let mut command = bounded_java_within(&java, cpu_seconds);
    command
        .hang_window(window)
        .arg("-cp")
        .arg(&classes)
        .arg("HangGuard")
        .arg(mode);
    let ran = command.run();
    eprintln!(
        "HangGuard {mode}: {} after {:.1} s",
        ran.describe(),
        started.elapsed().as_secs_f64()
    );
    Some(ran)
}

#[test]
fn a_blocked_jvm_is_ended_by_the_hang_guard() {
    let Some(ran) = run("block", 60) else {
        return;
    };
    assert_eq!(
        ran.ended,
        Ended::Blocked { window: WINDOW },
        "{}",
        ran.report()
    );
    assert_eq!(ran.stdout(), "block\n", "{}", ran.report());
    assert!(
        ran.describe()
            .contains("every thread but its runtime's own slept"),
        "{}",
        ran.report()
    );
}

/// The control: one thing differs, the main thread spins, and the guard
/// never fires however long the run.
#[test]
fn a_spinning_jvm_is_not_blocked() {
    let Some(ran) = run("spin", 8) else {
        return;
    };
    assert_eq!(
        ran.ended,
        Ended::CpuBound { seconds: 8 },
        "{}",
        ran.report()
    );
}

/// A program thread that spins briefly and exits between two samples, while
/// every other thread sleeps, restarts the window: the CPU the guard compares
/// counts threads that have exited. The program ends on its own.
#[test]
fn a_short_lived_thread_that_spins_restarts_the_window() {
    let Some(ran) = run_within("brief", 60, ROUND_WINDOW) else {
        return;
    };
    assert_eq!(ran.ended, Ended::Exited(0), "{}", ran.report());
}

/// The control: the same program with the spin removed reads as blocked. Its
/// main thread's moment of work each round stays far below the tick the
/// guard compares in.
#[test]
fn a_short_lived_thread_that_does_nothing_is_asleep() {
    let Some(ran) = run_within("quiet", 60, ROUND_WINDOW) else {
        return;
    };
    assert_eq!(
        ran.ended,
        Ended::Blocked {
            window: ROUND_WINDOW
        },
        "{}",
        ran.report()
    );
}

/// The rule's known limit, documented rather than wanted: the guard knows a service
/// thread only by its name, and `C2 CompilerThread9` reads as
/// `C2 CompilerThre`, as the JVM's own compilers do. Its spinning is left out, and
/// the JVM, whose main thread sleeps in `join`, reads as blocked however
/// much CPU the spin gets. The CPU bound still counts every thread.
#[test]
fn a_program_thread_named_as_a_service_thread_is_left_out() {
    let Some(ran) = run("named", 60) else {
        return;
    };
    assert_eq!(
        ran.ended,
        Ended::Blocked { window: WINDOW },
        "{}",
        ran.report()
    );
}

/// A numbered thread is its prefix and decimal digits only.
#[test]
fn a_runtime_thread_is_named_exactly() {
    let gc = RuntimeThread::Numbered("GC Thread#");
    assert!(gc.names("GC Thread#0") && gc.names("GC Thread#12"));
    assert!(!gc.names("GC Thread#") && !gc.names("GC Thread#1a") && !gc.names("GC Thread"));
    let vm = RuntimeThread::Exact("VM Thread");
    assert!(vm.names("VM Thread") && !vm.names("VM Thread2") && !vm.names("VM"));
    assert!(!HOTSPOT_THREADS.iter().any(|thread| thread.names("java")));
}
