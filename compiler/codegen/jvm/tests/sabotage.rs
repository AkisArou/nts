//! The plan's named sabotages, as tests rather than as things once run by hand.
//!
//! The integration plan asks for sabotage evidence for callback and storage
//! retirement, close races, and publication ordering, alongside the device
//! evidence beside them. All three had been *done* — by editing the runtime,
//! watching a driver go red, and editing it back — and none of them had been
//! checked in. That difference matters more than it sounds:
//!
//! - A sabotage run by hand is evidence about the tree on the afternoon it was
//!   run. It says nothing about the tree a month later, which is exactly when
//!   the property it protects gets optimised away.
//! - And a sabotage is only evidence at all if it breaks **the case it was
//!   aimed at**. Watching a suite go red does not establish that: one of the
//!   store's own sabotages turned out to throw before reaching the case it
//!   targeted, which reads identically to "the case caught it" if all you look
//!   at is an exit code.
//!
//! So each entry below names the cases it must break, and the names are matched
//! against the driver's own `FAIL` lines. An entry whose target has been
//! renamed fails on the match rather than quietly sabotaging nothing.
//!
//! # The publication one is the ARM item, in the half that is obtainable
//!
//! `docs/records/0181` is about an invariant that **cannot be falsified on
//! x86**: the inbox's publication edge is a `volatile` write, and x86-TSO does
//! not reorder stores, so the stress passes with or without the keyword. The
//! plan asks for sabotage evidence for ARM publication ordering and there is no
//! ARM host or device here — QEMU2 refuses an arm64 guest on an `x86_64` host.
//!
//! What *is* obtainable is the cause: `Stress` asserts by reflection that the
//! link is still volatile, and the sabotage below removes the keyword and
//! requires that assertion to fire. That is not the race. It is the guard that
//! would stop someone deleting the keyword on the machine they are sitting at,
//! and it is the strongest thing available without the hardware.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::time::{Duration, Instant};

use crate::bounded_run::Ended;
use common::{tool, with_sabotage, with_sabotage_within};

/// `(name, file, edits, driver, args, the cases that must break)`.
type Named = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

const NAMED: &[Named] = &[
    (
        // The plan's "callback/storage retirement". Nothing *inside* the
        // environment can retain anything once the environment itself is
        // unreachable, so the property is about what holds it from outside --
        // and the `ThreadLocal` is that. A closed environment left current
        // retains its queues and every callback they hold.
        "the runtime keeps a closed environment current",
        "nts/rt/NtsEnv.java",
        &[(
            "if (previous == null) { CURRENT.remove(); } else { CURRENT.set(previous); }",
            "CURRENT.set(env); // sabotaged: the closed environment stays current",
        )],
        "env/EnvTest.java",
        &[],
        &["after close, the runtime still retains "],
    ),
    (
        // The plan's "close races". Not the per-completion decrements -- close
        // overwrites `outstanding` with what it reclaims, so sabotaging those
        // changes nothing it can see, which took three attempts to learn. The
        // property is that **close waits for what is in flight**, and the
        // reclaim is where it waits.
        "close does not wait for what is in flight",
        "nts/rt/NtsEnv.java",
        &[(
            "NtsInbox.reclaim(env.inbox);",
            "// sabotaged: close does not wait",
        )],
        "env/CloseRaceTest.java",
        &["60"],
        &["close returned "],
    ),
    (
        // The plan's "ARM publication ordering", in the half an x86 host can
        // reach: not the race, but the keyword the race depends on.
        "the publication edge stops being volatile",
        "nts/rt/NtsInbox.java",
        &[("        volatile Slot next;", "        Slot next;")],
        "inbox/Stress.java",
        &["4", "50"],
        &["NtsInbox.Slot.next is not volatile: the publication edge is gone"],
    ),
    (
        // A post that never links its slot. The visibility spin reaches its
        // CPU bound and the bulk drain reports the missing completions once
        // every producer has returned.
        "a post never links its slot",
        "nts/rt/NtsInbox.java",
        &[(
            "        previous.next = slot;\n",
            "        // sabotaged: never linked\n",
        )],
        "inbox/Stress.java",
        &["4", "50"],
        &[
            "is still spinning after 2000 ms of its own CPU",
            "round 0 delivered 0 of 4",
        ],
    ),
    (
        // The queued read can report Aborted after close without ever having
        // blocked in the socket. Hold it until its own connection closes.
        "the cancellation read starts after close",
        "nts/rt/NtsSocket.java",
        &[
            (
                "    public static void close(double handle) {",
                "    private static volatile Connection cancellationRead;\n\
                    private static final java.util.concurrent.CountDownLatch cancellationClosed =\n\
                        new java.util.concurrent.CountDownLatch(1);\n\n\
                    public static void close(double handle) {",
            ),
            (
                "        if (c != null) { closeQuietly(c); }\n    }",
                "        if (c != null) {\n\
                            closeQuietly(c);\n\
                            if (c == cancellationRead) { cancellationClosed.countDown(); }\n\
                        }\n    }",
            ),
            (
                "        submit(env, slot, new Runnable() {\n            @Override public void run() {\n                try {\n                    int n = c.in.read(",
                "        for (StackTraceElement frame : Thread.currentThread().getStackTrace()) {\n\
                            if (frame.getClassName().equals(\"SocketTest\") && frame.getMethodName().equals(\"cancellation\")) {\n\
                                cancellationRead = c;\n\
                            }\n\
                        }\n\
                        submit(env, slot, new Runnable() {\n\
                            @Override public void run() {\n\
                                if (c == cancellationRead) {\n\
                                    try { cancellationClosed.await(); }\n\
                                    catch (InterruptedException error) { throw new AssertionError(error); }\n\
                                }\n\
                                try {\n\
                                    int n = c.in.read(",
            ),
        ],
        "socket/SocketTest.java",
        &[],
        &["the nts-io worker never reached a native socket read before close; expected"],
    ),
    (
        // Hold just this read until the network change has closed the socket.
        // It still settles Aborted after release, so a sleep before changing
        // the network let this ordering pass without a read in flight.
        "the read starts after the network transition",
        "nts/rt/NtsSocket.java",
        &[
            (
                "    public static double networkChanged() {",
                "    private static final java.util.concurrent.CountDownLatch changed = \
                    new java.util.concurrent.CountDownLatch(1);\n\n    public static double networkChanged() {",
            ),
            (
                "        return closed;",
                "        changed.countDown();\n        return closed;",
            ),
            (
                "        submit(env, slot, new Runnable() {\n            @Override public void run() {\n                try {\n                    int n = c.in.read(",
                "        boolean hold = false;\n\
                        for (StackTraceElement frame : Thread.currentThread().getStackTrace()) {\n\
                            if (frame.getClassName().equals(\"SocketTest\") && frame.getMethodName().equals(\"networkTransition\")) hold = true;\n\
                        }\n\
                        final boolean holdRead = hold;\n\
                        submit(env, slot, new Runnable() {\n\
                            @Override public void run() {\n\
                                if (holdRead) {\n\
                                    try { changed.await(); }\n\
                                    catch (InterruptedException error) { throw new AssertionError(error); }\n\
                                }\n\
                                try {\n\
                                    int n = c.in.read(",
            ),
        ],
        "socket/SocketTest.java",
        &[],
        &["the nts-io worker never reached a native socket read before the transition; expected"],
    ),
];

#[test]
fn every_named_sabotage_breaks_the_case_it_names() {
    let (Some(javac), Some(java)) = (tool("javac"), tool("java")) else {
        return;
    };
    let tests = crate::repo_input::directory("compiler/codegen/jvm/tests");

    for (name, file, edits, driver, args, must_fail) in NAMED {
        let args: Vec<String> = args.iter().map(|it| (*it).to_owned()).collect();
        let ran = with_sabotage(&javac, &java, name, file, edits, &tests.join(driver), &args);
        let failed = ran.failed();
        for one in *must_fail {
            assert!(
                failed.iter().any(|it| it.contains(one)),
                "`{name}` should have broken `{one}` and did not.\nstdout:\n{}\nstderr:\n{}",
                ran.said,
                ran.stderr
            );
        }
        // And it must be *reported*, not merely fatal. A sabotage that takes the
        // driver down before its cases run is a different failure mode wearing a
        // control's clothes: something still throws long after the property it
        // protects has gone. Reported means the driver ran to its end and exited
        // with its failure status, not that a bound or a signal stopped it.
        assert!(
            !failed.is_empty() && ran.code == Some(1),
            "`{name}` did not report a failing case and exit; it may have thrown first, or been \
             stopped by its bound.\nstdout:\n{}\nstderr:\n{}",
            ran.said,
            ran.stderr
        );
    }
}

/// And the drivers pass when the runtime is not sabotaged.
///
/// The other half of every entry above, and the reason the suite cannot be
/// satisfied by a driver that fails always: each is run once through the same
/// path with an empty edit list.
#[test]
fn every_driver_passes_against_an_unsabotaged_runtime() {
    let (Some(javac), Some(java)) = (tool("javac"), tool("java")) else {
        return;
    };
    let tests = crate::repo_input::directory("compiler/codegen/jvm/tests");

    for (name, file, _, driver, args, _) in NAMED {
        let args: Vec<String> = args.iter().map(|it| (*it).to_owned()).collect();
        let ran = with_sabotage(
            &javac,
            &java,
            &format!("{name} (control)"),
            file,
            &[],
            &tests.join(driver),
            &args,
        );
        assert!(
            ran.ok && ran.failed().is_empty(),
            "`{driver}` does not pass without a sabotage, so its red says nothing.\n\
             stdout:\n{}\nstderr:\n{}",
            ran.said,
            ran.stderr
        );
    }
    for (name, file, _, driver, finished) in BLOCKING {
        let ran = with_sabotage(
            &javac,
            &java,
            &format!("{name} (control)"),
            file,
            &[],
            &tests.join(driver),
            &[],
        );
        assert!(
            ran.ok && ran.failed().is_empty() && ran.said.contains(finished),
            "`{driver}` does not finish without a sabotage, so its block says nothing.\n\
             stdout:\n{}\nstderr:\n{}",
            ran.said,
            ran.stderr
        );
    }
}

/// `(name, file, edits, driver, the line a finished run prints)` for a sabotage
/// that blocks its driver for good.
type Blocking = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
    &'static str,
);

const BLOCKING: &[Blocking] = &[
    (
        // A credit returned after close drops the wakeup, so the closing owner
        // parks in `reclaim` with every credit back and nobody to tell it.
        "a late credit does not wake a closing owner",
        "nts/rt/NtsInbox.java",
        &[(
            "            held.credits.incrementAndGet();\n            wake(held);\n",
            "            held.credits.incrementAndGet(); // sabotaged: no wakeup\n",
        )],
        "env/CloseDelayTest.java",
        "close delay:",
    ),
    (
        // The same lost permit through `abandon`, the path `window(true)`
        // forces between reclaim's check and its park.
        "an abandoned credit does not wake a closing owner",
        "nts/rt/NtsInbox.java",
        &[(
            "        owner.credits.incrementAndGet();\n        wake(owner);\n",
            "        owner.credits.incrementAndGet(); // sabotaged: no wakeup\n",
        )],
        "inbox/CloseParkWindowTest.java",
        "close park window:",
    ),
    (
        // A transition that forgets the open connections: the in-flight read
        // stays blocked on a socket nobody closes, and the owner parks in
        // `drain` for a completion that never comes.
        "a network transition leaves its connections open",
        "nts/rt/NtsSocket.java",
        &[(
            "for (Connection c : gone) { closeQuietly(c); closed++; }",
            "for (Connection c : gone) { closed++; } // sabotaged: nothing closed",
        )],
        "socket/SocketTest.java",
        "socket:",
    ),
    (
        // A cancel that does not close the published socket: the running
        // connect stays in the held proxy's tunnel exchange, the connect
        // queued behind it never starts, and the owner parks in `drain`.
        // Only the close-under-the-worker path settles a connect cancelled
        // while it runs, so this is the control for `connectCancel`'s first
        // half.
        "a cancel leaves a running connect's socket open",
        "nts/rt/NtsSocket.java",
        &[(
            "        if (socket != null) { try { socket.close(); } catch (IOException ignored) { /* cancelling */ } }\n",
            "        // sabotaged: the running connect's socket is not closed\n",
        )],
        "socket/SocketTest.java",
        "socket:",
    ),
];

/// A lost wakeup or a stranded completion **blocks** a driver, and the harness
/// ends the block and names it.
///
/// The drivers wait on the events they test and carry no wall deadline, since
/// under load a deadline turned slowness into a failure (#1706). What bounds a
/// real hang is the harness's hang guard (`bounded_run.rs`), which fires only
/// when every thread of the JVM is asleep and its CPU time has stopped. So this
/// is the proof that a JVM blocked this way looks blocked to it: its GC, JIT
/// and housekeeping threads must sleep too, or the hang would run on.
///
/// The window is shorter than the default only to keep the test quick; it
/// still exceeds every driver's longest sleep (`CloseDelayTest`'s 2.2 s),
/// during which every thread is asleep too.
#[test]
fn every_blocking_sabotage_is_ended_by_the_hang_guard() {
    let (Some(javac), Some(java)) = (tool("javac"), tool("java")) else {
        return;
    };
    let tests = crate::repo_input::directory("compiler/codegen/jvm/tests");
    let window = Duration::from_secs(5);
    for (name, file, edits, driver, finished) in BLOCKING {
        let started = Instant::now();
        let ran = with_sabotage_within(
            &javac,
            &java,
            name,
            file,
            edits,
            &tests.join(driver),
            &[],
            window,
        );
        let took = started.elapsed();
        assert!(
            ran.ended == Ended::Blocked { window } && !ran.said.contains(finished),
            "`{name}` should block `{driver}` until the hang guard ends it.\n\
             stdout:\n{}\nstderr:\n{}",
            ran.said,
            ran.stderr
        );
        // Not a verdict: how long the block took to be named, the window plus
        // the guard's sampling, for a reader checking its latency.
        eprintln!(
            "`{name}`: the hang guard ended `{driver}` {took:.1?} after the sabotage started"
        );
    }
}
