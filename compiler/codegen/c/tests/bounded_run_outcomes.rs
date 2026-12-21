//! The bound every compiled test program runs under (`bounded_run.rs`) names
//! how a program ended: a spin by its CPU bound, a block by the hang guard, a
//! failing exit by its status beside its report. And a program whose main
//! thread waits on a busy thread or a busy child is not blocked. Its whole
//! process group ends with it, and a process it leaves behind is a failure.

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
fn a_pipe_read_and_a_futex_certify_program_sleep() {
    let pipe = r"
#include <unistd.h>
int main(void) {
    int pair[2];
    char byte;
    if (pipe(pair)) return 2;
    return read(pair[0], &byte, 1) == 1 ? 0 : 3;
}
";
    let futex = r"
#include <pthread.h>
int main(void) {
    pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
    pthread_cond_t ready = PTHREAD_COND_INITIALIZER;
    if (pthread_mutex_lock(&lock)) return 2;
    while (pthread_cond_wait(&ready, &lock) == 0) {}
    return 3;
}
";
    let window = Duration::from_secs(1);
    for (name, source) in [("pipe_read", pipe), ("futex_wait", futex)] {
        let (_dir, binary) = build(name, source);
        let run = bounded_run::command(&binary, 60).hang_window(window).run();
        assert_eq!(
            run.ended,
            Ended::Blocked { window },
            "{name} must supply a readable program wait channel: {}",
            run.report()
        );
    }
}

#[test]
fn a_withheld_seccomp_reply_is_an_observer_stall() {
    let (_dir, binary) = build(
        "withheld_reply",
        r#"
#include <errno.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <stddef.h>
#include <stdio.h>
#include <sys/ioctl.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#include <unistd.h>
int main(void) {
    struct sock_filter filter[] = {
        BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
        BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_getppid, 0, 1),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_USER_NOTIF),
        BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
    };
    struct sock_fprog program = {sizeof(filter) / sizeof(filter[0]), filter};
    if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0)) { perror("no_new_privs"); return 2; }
    int listener = syscall(SYS_seccomp, SECCOMP_SET_MODE_FILTER,
                           SECCOMP_FILTER_FLAG_NEW_LISTENER, &program);
    if (listener < 0 && errno == EBUSY) return 77;
    if (listener < 0) { perror("seccomp listener"); return 3; }
    pid_t tracee = fork();
    if (tracee < 0) { perror("fork"); return 4; }
    if (tracee == 0) {
        close(listener);
        syscall(SYS_getppid);
        _exit(5);
    }
    struct seccomp_notif request = {0};
    if (ioctl(listener, SECCOMP_IOCTL_NOTIF_RECV, &request) < 0) {
        perror("receive notification");
        return 6;
    }
    puts("observer withheld notification");
    fflush(stdout);
    pause();
    return 7;
}
"#,
    );
    let window = Duration::from_secs(2);
    let run = bounded_run::command(&binary, 60)
        .hang_window(Duration::from_secs(1))
        .instrument_window(window)
        .run_to_end();
    // The Rust input observer already owns the listener on this syscall
    // filter tree. The untraced test and the external observer control each
    // exercise the stall with one listener.
    if run.code() == Some(77) && std::env::var_os("NTS_RUST_INPUT_TRACE").is_some() {
        eprintln!("withheld-reply fixture requires an independent seccomp listener");
        return;
    }
    assert_eq!(
        run.ended,
        Ended::ObserverStalled { window },
        "{}",
        run.report()
    );
    assert_eq!(
        run.stdout(),
        "observer withheld notification\n",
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

/// The main thread sleeps in `pthread_join` while its worker spins to the
/// CPU bound.
#[test]
fn a_main_thread_waiting_on_a_busy_thread_is_not_blocked() {
    let (_dir, binary) = build(
        "thread",
        &format!(
            "{SPIN}#include <pthread.h>\n\
             static void *work(void *unused) {{ (void)unused; spin(-1); return 0; }}\n\
             int main(void) {{ pthread_t t; pthread_create(&t, 0, work, 0); \
             pthread_join(t, 0); printf(\"joined\\n\"); return 0; }}\n"
        ),
    );
    let run = bounded_run::command(&binary, 3)
        .hang_window(Duration::from_secs(1))
        .run();
    assert_eq!(
        run.ended,
        Ended::CpuBound { seconds: 3 },
        "{}",
        run.report()
    );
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

/// Whether the process `pid` is gone: no longer in `/proc`, a zombie its new
/// parent has yet to reap, or its pid reused outside the group it led.
fn gone(pid: u32, group: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            bounded_run::parse_stat(&stat).map(|stat| stat.state == 'Z' || stat.pgrp != group)
        })
        .unwrap_or(true)
}

/// The pid a program printed on the line `{label} <pid>`.
fn printed_pid(run: &bounded_run::Run, label: &str) -> u32 {
    run.stdout()
        .lines()
        .find_map(|line| line.strip_prefix(label)?.trim().parse().ok())
        .unwrap_or_else(|| panic!("no `{label}` line: {}", run.report()))
}

/// The root spins to its CPU bound while its forked child sleeps in
/// `pause()` holding the stdout pipe. Before the group was killed, the run
/// waited on that pipe forever.
#[test]
fn a_cpu_bound_root_takes_its_blocked_child_with_it() {
    let (_dir, binary) = build(
        "blocked_child",
        &format!(
            "{SPIN}#include <unistd.h>\n\
             int main(void) {{ pid_t child = fork(); if (child == 0) {{ pause(); _exit(0); }} \
             printf(\"child %d\\nroot %d\\n\", (int)child, (int)getpid()); fflush(stdout); \
             spin(-1); return 0; }}\n"
        ),
    );
    let run = bounded_run::command(&binary, 1).run();
    assert_eq!(
        run.ended,
        Ended::CpuBound { seconds: 1 },
        "{}",
        run.report()
    );
    let child = printed_pid(&run, "child");
    let root = printed_pid(&run, "root");
    assert_eq!(
        run.leftovers,
        [bounded_run::Leftover {
            pid: child,
            comm: "blocked_child".into()
        }],
        "{}",
        run.report()
    );
    assert!(
        run.report()
            .contains(&format!("survivors were killed: {child} (blocked_child)")),
        "{}",
        run.report()
    );
    assert!(gone(child, root), "the child {child} outlived the run");
}

/// Control: the child exits and is waited for before the root spins to its
/// bound, so the group holds nothing else.
#[test]
fn a_cpu_bound_root_whose_child_exited_leaves_nothing() {
    let (_dir, binary) = build(
        "exited_child",
        &format!(
            "{SPIN}#include <sys/wait.h>\n#include <unistd.h>\n\
             int main(void) {{ pid_t child = fork(); if (child == 0) _exit(0); \
             waitpid(child, 0, 0); spin(-1); return 0; }}\n"
        ),
    );
    let run = bounded_run::command(&binary, 1).run();
    assert_eq!(
        run.ended,
        Ended::CpuBound { seconds: 1 },
        "{}",
        run.report()
    );
    assert!(run.leftovers.is_empty(), "{}", run.report());
}

/// A program that ignores `SIGXCPU` with `threads` threads spinning until
/// the hard limit's `SIGKILL`.
fn ignoring_sigxcpu(name: &str, threads: usize) -> bounded_run::Run {
    let (_dir, binary) = build(
        name,
        &format!(
            "{SPIN}#include <pthread.h>\n#include <signal.h>\n\
             static void *work(void *unused) {{ (void)unused; spin(-1); return 0; }}\n\
             int main(void) {{ signal(SIGXCPU, SIG_IGN); pthread_t t[{threads}]; \
             for (int i = 0; i < {threads}; i++) pthread_create(&t[i], 0, work, 0); \
             for (int i = 0; i < {threads}; i++) pthread_join(t[i], 0); return 0; }}\n"
        ),
    );
    bounded_run::command(&binary, 1).run()
}

/// Eight threads cross from the soft limit to the hard one in an eighth of a
/// second, between two of the guard's samples: the end is still read as the
/// CPU bound, from the process's own CPU time.
#[test]
fn eight_spinning_threads_ignoring_sigxcpu_are_cpu_bound() {
    let run = ignoring_sigxcpu("eight_threads", 8);
    assert_eq!(
        run.ended,
        Ended::CpuBound { seconds: 1 },
        "{}",
        run.report()
    );
    assert!(
        run.report()
            .contains("SIGXCPU ignored, SIGKILL at the hard limit"),
        "{}",
        run.report()
    );
}

/// Control: one thread, the same program otherwise.
#[test]
fn one_spinning_thread_ignoring_sigxcpu_is_cpu_bound() {
    let run = ignoring_sigxcpu("one_thread", 1);
    assert_eq!(
        run.ended,
        Ended::CpuBound { seconds: 1 },
        "{}",
        run.report()
    );
}

/// A `SIGKILL` well short of the bound is not read as the bound.
#[test]
fn a_sigkill_short_of_the_bound_is_a_signal() {
    let (_dir, binary) = build(
        "killed",
        "#include <signal.h>\nint main(void) { raise(SIGKILL); return 0; }\n",
    );
    let run = bounded_run::command(&binary, 60).run();
    assert_eq!(run.ended, Ended::Signal(9), "{}", run.report());
    assert!(
        run.report().contains("short of its CPU bound"),
        "{}",
        run.report()
    );
}

/// The root exits 0 and leaves its forked child asleep: the run fails,
/// naming the child, and the child is gone.
#[test]
fn an_exit_that_leaves_a_process_behind_fails() {
    let (_dir, binary) = build(
        "leaves_child",
        "#include <stdio.h>\n#include <unistd.h>\n\
         int main(void) { pid_t child = fork(); if (child == 0) { pause(); _exit(0); } \
         printf(\"child %d\\nroot %d\\n\", (int)child, (int)getpid()); return 0; }\n",
    );
    let run = bounded_run::command(&binary, 60).run();
    assert_eq!(run.ended, Ended::Leftover { code: 0 }, "{}", run.report());
    assert!(!run.success() && run.code().is_none());
    let child = printed_pid(&run, "child");
    let root = printed_pid(&run, "root");
    assert!(
        run.report().starts_with(&format!(
            "FAILED: exited with status 0 but left processes of its group running, killed: \
             {child} (leaves_child)"
        )),
        "{}",
        run.report()
    );
    assert!(gone(child, root), "the child {child} outlived the run");
}

/// Control: the same child, ended and waited for before the root exits.
#[test]
fn an_exit_after_waiting_for_its_child_passes() {
    let (_dir, binary) = build(
        "waits_child",
        "#include <signal.h>\n#include <sys/wait.h>\n#include <unistd.h>\n\
         int main(void) { pid_t child = fork(); if (child == 0) { pause(); _exit(0); } \
         kill(child, SIGKILL); waitpid(child, 0, 0); return 0; }\n",
    );
    let run = bounded_run::command(&binary, 60).run();
    assert!(run.success(), "{}", run.report());
    assert!(run.leftovers.is_empty(), "{}", run.report());
}

/// The program's CPU time is read from its own stat, which counts threads
/// that already exited: four threads each spin a third of a CPU second,
/// report their own thread clock and exit, and the reading covers their sum.
#[test]
fn the_cpu_reading_counts_exited_threads() {
    let (_dir, binary) = build(
        "exited_threads",
        "#include <pthread.h>\n#include <stdio.h>\n#include <time.h>\n\
         static double thread_cpu(void) { struct timespec t; \
         clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t); return t.tv_sec + t.tv_nsec / 1e9; }\n\
         static void *work(void *out) { volatile unsigned long n = 0; \
         while (thread_cpu() < 0.34) n++; *(double *)out = thread_cpu(); return 0; }\n\
         int main(void) { pthread_t t[4]; double used[4]; \
         for (int i = 0; i < 4; i++) pthread_create(&t[i], 0, work, &used[i]); \
         double sum = 0; for (int i = 0; i < 4; i++) { pthread_join(t[i], 0); sum += used[i]; } \
         printf(\"threads %.0f\\n\", sum * 1000); return 0; }\n",
    );
    let run = bounded_run::command(&binary, 60).run();
    assert!(run.success(), "{}", run.report());
    let threads_ms: u64 = run
        .stdout()
        .strip_prefix("threads ")
        .and_then(|ms| ms.trim().parse().ok())
        .unwrap_or_else(|| panic!("no thread total: {}", run.report()));
    // Utime and stime are each cut to whole ticks.
    let slack = Duration::from_millis(2 * 1000 / bounded_run::USER_HZ);
    assert!(
        run.cpu + slack >= Duration::from_millis(threads_ms),
        "read {:?} of the program's CPU, its exited threads used {threads_ms} ms",
        run.cpu
    );
}

#[test]
fn a_stat_line_parses_whatever_the_name_holds() {
    let line = "4242 (a (b) c) S 1 4242 4242 0 -1 4194372 120 0 0 0 37 5 200 99 20 0 3 0 \
                900 1000 50 18446744073709551615 1 1 0 0 0 0 0 0 0 0 0 0 17 3 0 0 0 0 0\n";
    assert_eq!(
        bounded_run::parse_stat(line),
        Some(bounded_run::Stat {
            comm: "a (b) c",
            state: 'S',
            pgrp: 4242,
            flags: 4_194_372,
            cpu: 42,
            waited_cpu: 299,
        })
    );
    assert_eq!(bounded_run::parse_stat("4242 (cut"), None);
}

/// `SIGKILL` pending to the task or to its process reads as pending. The
/// blocked mask, which names `SIGKILL` here, is not a pending one.
#[test]
fn a_pending_sigkill_is_read_from_either_mask() {
    const KILL: &str = "0000000000000100";
    const NONE: &str = "0000000000000000";
    let pending = |own: &str, shared: &str| {
        bounded_run::kill_pending(&format!(
            "Name:\tx\nSigPnd:\t{own}\nShdPnd:\t{shared}\nSigBlk:\t{KILL}\n"
        ))
    };
    assert!(pending(KILL, NONE));
    assert!(pending(NONE, "0000000000000101"));
    assert!(!pending(NONE, NONE));
    assert!(!pending("0000000000000080", NONE));
}
