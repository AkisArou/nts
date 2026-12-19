//! The bound every compiled test program runs under (`bounded_run.rs`) names
//! how a program ended: a spin by its CPU bound, a block by the hang guard, a
//! failing exit by its status beside its report. And a program whose main
//! thread waits on a busy thread or a busy child is not blocked.

use std::path::PathBuf;
use std::time::Duration;

use crate::bounded_run::{self, Ended};

/// The programs, built once per test into the test's own directory.
fn build(name: &str, source: &str) -> (crate::scratch::StdScratchDir, PathBuf) {
    let out = crate::scratch::StdScratchDir::in_std_target(&format!("nts-bounded-{name}"));
    let c = out.join(format!("{name}.c"));
    std::fs::write(&c, source).expect("the program's source");
    let binary = out.join(name);
    let compile = std::process::Command::new("clang")
        .args(["-std=c11", "-D_DEFAULT_SOURCE", "-O1", "-pthread", "-o"])
        .arg(&binary)
        .arg(&c)
        .output()
        .expect("clang should run");
    assert!(
        compile.status.success(),
        "{name} did not compile:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    (out, binary)
}

/// Spins on CPU time, `clock()`, until `seconds` of it are used; a negative
/// count spins forever. Deterministic in CPU, whatever the machine's load.
const SPIN: &str = r"
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
static void spin(double seconds) {
  volatile unsigned long n = 0;
  while (seconds < 0 || (double)clock() / CLOCKS_PER_SEC < seconds) n++;
}
";

#[test]
fn a_spinning_program_is_ended_by_its_cpu_bound() {
    let (_dir, binary) = build(
        "spin",
        &format!("{SPIN}int main(void) {{ printf(\"started\\n\"); spin(-1); return 0; }}\n"),
    );
    let run = bounded_run::command(&binary, 1).run();
    assert_eq!(
        run.ended,
        Ended::CpuBound { seconds: 1 },
        "{}",
        run.report()
    );
    assert!(
        run.report()
            .contains("killed by its CPU bound (1 CPU s, SIGXCPU)"),
        "{}",
        run.report()
    );
}

#[test]
fn a_program_asleep_with_no_cpu_used_is_ended_by_the_hang_guard() {
    let (_dir, binary) = build(
        "pause",
        "#include <unistd.h>\nint main(void) { pause(); return 0; }\n",
    );
    let run = bounded_run::command(&binary, 60)
        .hang_window(Duration::from_secs(1))
        .run();
    assert_eq!(
        run.ended,
        Ended::Blocked {
            window: Duration::from_secs(1)
        },
        "{}",
        run.report()
    );
    assert!(!run.success());
    assert!(
        run.report().starts_with("FAILED: killed by the hang guard"),
        "{}",
        run.report()
    );
}

#[test]
fn a_failing_exit_reports_its_status_and_its_report() {
    let (_dir, binary) = build(
        "disagree",
        "#include <stdio.h>\nint main(void) { printf(\"FAIL 2 + 2 is 5\\n\"); return 1; }\n",
    );
    let run = bounded_run::command(&binary, 60).run();
    assert_eq!(run.ended, Ended::Exited(1));
    let report = run.report();
    assert!(
        report.starts_with("exited with status 1") && report.contains("FAIL 2 + 2 is 5"),
        "{report}"
    );
}

/// The main thread sleeps in `pthread_join` while its worker spins for three
/// times the window: the program is busy, not blocked.
#[test]
fn a_main_thread_waiting_on_a_busy_thread_is_not_blocked() {
    let (_dir, binary) = build(
        "thread",
        &format!(
            "{SPIN}#include <pthread.h>\n\
             static void *work(void *unused) {{ (void)unused; spin(3); return 0; }}\n\
             int main(void) {{ pthread_t t; pthread_create(&t, 0, work, 0); \
             pthread_join(t, 0); printf(\"joined\\n\"); return 0; }}\n"
        ),
    );
    let run = bounded_run::command(&binary, 60)
        .hang_window(Duration::from_secs(1))
        .run();
    assert!(run.success(), "{}", run.report());
}

/// The same for a forked child: the parent sleeps in `waitpid`.
#[test]
fn a_process_waiting_on_a_busy_child_is_not_blocked() {
    let (_dir, binary) = build(
        "child",
        &format!(
            "{SPIN}#include <sys/wait.h>\n#include <unistd.h>\n\
             int main(void) {{ pid_t child = fork(); if (child == 0) {{ spin(3); _exit(0); }} \
             int status; waitpid(child, &status, 0); \
             return WIFEXITED(status) ? WEXITSTATUS(status) : 2; }}\n"
        ),
    );
    let run = bounded_run::command(&binary, 60)
        .hang_window(Duration::from_secs(1))
        .run();
    assert!(run.success(), "{}", run.report());
}
