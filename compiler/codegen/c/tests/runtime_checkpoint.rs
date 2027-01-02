//! The runtime's own ordering suites, compiled and run.
//!
//! # Why it lives here
//!
//! `runtime/c/tests/checkpoint.c` is a C program, and it needs a cargo test to
//! run in the workspace gate. This crate already owns the C toolchain plumbing
//! and the runtime source constant, so it is the cheapest home rather than the
//! most obvious one. A `runtime` crate of its own would be tidier and would
//! mean editing the workspace manifest, which another session owns.
//!
//! # What it checks
//!
//! Ordering, which is the one part of the async stack where a wrong answer
//! looks exactly like a right one. Every expected sequence in the C file is
//! transcribed from node — the program that produced it is in the comment
//! beside it — so this is a differential with the oracle's answers written
//! down, not a test of what the implementation happens to do.

use crate::runtime_objects::RuntimeObjects as _;
use std::path::{Path, PathBuf};

use crate::node_deps;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// Compile one of the C suites and run it, returning what it printed.
///
/// `provider` is the memory provider to build against: the promise suite
/// measures live bytes, which only reference counting keeps.
fn run_suite(name: &str, provider: &[&str]) -> String {
    run_suite_with(name, provider, &["nts_test_host.c"], &[])
}

#[test]
fn a_sort_commits_a_permutation_without_counting_and_reconciles_mutations() {
    let report = run_suite(
        "array_sort",
        &[
            "-DNTS_PROVIDER_RC",
            "-DNTS_COUNT_OPERATIONS",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    );
    assert_eq!(
        checks(&report),
        23,
        "all permutation and mutation controls: {report}"
    );
}

/// The same, with extra runtime sources and linker flags.
///
/// The libuv host needs both, and it is the only suite that does: everything
/// else links the runtime and the deterministic host and nothing else, which
/// is the point of the deterministic host.
fn run_suite_with(name: &str, provider: &[&str], sources: &[&str], link: &[&str]) -> String {
    run_source_suite(
        name,
        &repository().join(format!("runtime/c/tests/{name}.c")),
        provider,
        &[sources, &["nts_runtime.c"]].concat(),
        link,
    )
}

fn run_source_suite(
    name: &str,
    fixture: &Path,
    provider: &[&str],
    sources: &[&str],
    link: &[&str],
) -> String {
    let root = repository();
    let runtime = root.join("runtime/c");
    // Keyed by the provider too: one suite runs under two (`rejections`), and
    // the tests of one process run concurrently.
    let flavour: String = provider
        .concat()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    let out = crate::scratch::StdScratchDir::path_in_std_target(&format!("nts-{name}{flavour}"));
    std::fs::create_dir_all(&out).expect("a build directory");
    let binary = out.join(name);
    let bundled = link
        .iter()
        .any(|flag| nts_build::node_deps::owned_library(flag))
        .then(node_deps::get);

    let compile = std::process::Command::new("clang")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1"])
        .args(provider)
        .arg("-I")
        .arg(&runtime)
        .arg("-o")
        .arg(&binary)
        .arg(fixture)
        .args(sources.iter().map(|source| runtime.join(source)))
        .arg("-lm")
        .args(bundled.iter().flat_map(|a| &a.include_flags))
        .args(bundled.iter().flat_map(|a| &a.link_flags))
        .args(
            link.iter()
                .filter(|flag| !nts_build::node_deps::owned_library(flag)),
        )
        .output_with_runtime_objects()
        .expect("clang should run");
    assert!(
        compile.status.success(),
        "the {name} suite did not compile:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    // Bounded, because a suite can fail by *hanging*. Sabotaging the erased
    // retain into a no-op frees a payload something still points at, and the
    // allocator then loops rather than crashing -- so the strongest sabotage of
    // the three produced no output, no failing exit, and no end. A harness that
    // waits forever cannot report that. The bound is the suite's own CPU time:
    // a wall bound killed a six-CPU-second suite beside a loaded gate and
    // reported the empty output as a disagreement.
    let run = crate::bounded_run::command(&binary, 120).run();
    assert!(
        run.success(),
        "the {name} suite did not pass: {}",
        run.report()
    );
    let report = run.stdout();
    // Removed once it passed, and kept when it did not, since the binary is
    // what a person reads next. Every run made one, per process, and none was
    // removed: 16,108 of them filled /tmp until javac reported "Disk quota
    // exceeded" in an unrelated test.
    let _ = std::fs::remove_dir_all(&out);
    report
}

/// How many checks a report says it ran.
///
/// Asserted against a floor, because a suite that stopped running its checks
/// would otherwise pass on an empty report -- which is the failure this whole
/// file exists to make impossible for the thing it tests.
fn checks(report: &str) -> usize {
    report
        .lines()
        .filter(|line| line.starts_with("ok "))
        .count()
}

#[test]
fn nonreturning_helper_outcomes_match_the_shared_contract() {
    use nts_core::hir::runtime::{self, Raising};
    use std::collections::BTreeSet;

    for flags in [vec![], vec!["-DNTS_PROVIDER_RC"]] {
        let report = run_suite("helper_outcomes", &flags);
        println!("provider={flags:?}\n{report}");
        let mut observed = BTreeSet::new();
        for row in report.lines() {
            let columns: Vec<_> = row.split('\t').collect();
            assert_eq!(columns.len(), 3, "{row}");
            let name = columns[0];
            assert!(observed.insert(name));
            assert_eq!(
                columns[1] == "transfer",
                runtime::has_exceptional_outcome(name),
                "actual runtime observation disagrees with {name}: {row}"
            );
        }
        let declared: BTreeSet<_> = runtime::helper_names()
            .filter(|name| {
                matches!(
                    runtime::raising(name),
                    Some(Raising::Diverges | Raising::Transfers)
                )
            })
            .collect();
        assert_eq!(
            observed, declared,
            "every nonreturning helper must be observed"
        );
    }
}

#[test]
fn typed_tracing_preserves_collector_and_holder_protocols() {
    for flags in [
        vec!["-DNTS_PROVIDER_RC"],
        vec![
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    ] {
        let report = run_suite("typed_trace", &flags);
        assert!(checks(&report) >= 26, "{report}");
    }
}

#[test]
fn typed_contents_cleanup_preserves_the_runtime_death_protocol() {
    for flags in [
        vec!["-DNTS_PROVIDER_RC"],
        vec![
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    ] {
        let report = run_suite("typed_release", &flags);
        assert!(checks(&report) >= 23, "{report}");
    }
}

#[test]
fn a_closed_pair_dies_at_the_release_that_closes_it() {
    let enabled = [
        "-DNTS_PROVIDER_RC",
        "-DNTS_COUNT_OPERATIONS",
        "-DNTS_CLOSED_PAIRS=1",
    ];
    let checked = [
        "-DNTS_POISON=1",
        "-fsanitize=address,undefined",
        "-fno-sanitize-recover=all",
    ];
    for flags in [enabled.to_vec(), [&enabled[..], &checked].concat()] {
        let report = run_suite("closed_pairs", &flags);
        assert_eq!(checks(&report), 18, "{report}");
    }
}

#[test]
fn reference_arrays_release_their_slots_through_the_shared_callback() {
    // ASan keeps its default main-thread stack: a recursive teardown of the
    // suite's million-deep chain would crash there rather than slow down.
    for flags in [
        vec!["-DNTS_PROVIDER_RC", "-DNTS_COUNT_OPERATIONS"],
        vec![
            "-DNTS_PROVIDER_RC",
            "-DNTS_COUNT_OPERATIONS",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    ] {
        let report = run_suite("reference_arrays", &flags);
        println!("provider={flags:?}\n{report}");
        assert_eq!(checks(&report), 25, "{report}");
        assert!(report.lines().any(|line| line.starts_with("peak rss ")));
    }
}

#[test]
fn runtime_string_arrays_are_never_cycle_candidates() {
    for flags in [
        vec!["-DNTS_PROVIDER_RC"],
        vec![
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    ] {
        let report = run_suite("string_arrays", &flags);
        assert_eq!(checks(&report), 10, "{report}");
    }
}

#[test]
fn collector_progress_and_candidate_indices() {
    for flags in [
        vec!["-DNTS_PROVIDER_RC"],
        vec![
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    ] {
        let report = run_suite("collector", &flags);
        // 15 admission and index checks, then a retained slice's backing
        // given back from a garbage cycle, or kept counted once when held
        // outside it, with their controls.
        assert!(checks(&report) >= 21, "{report}");
    }
}

#[test]
fn parse_shaped_iteration_rss_stays_bounded() {
    // Production allocator: ASan's quarantine deliberately retains freed blocks
    // and belongs to the separate candidate-index safety test above.
    let report = run_source_suite(
        "collector_parse_rss",
        &repository().join("tests/memory/collector_parse_rss.c"),
        &["-DNTS_PROVIDER_RC"],
        &["nts_test_host.c", "nts_runtime.c"],
        &[],
    );
    assert_eq!(
        checks(&report),
        if cfg!(target_os = "linux") { 3 } else { 2 },
        "{report}"
    );
}

#[test]
fn access_error_keys_describe_primitives_without_program_callbacks() {
    let report = run_suite(
        "access_keys",
        &["-DNTS_PROVIDER_RC", "-fsanitize=address,undefined"],
    );
    assert_eq!(checks(&report), 24, "{report}");
}

/// A C library's object in an erased value (`runtime/c/tests/handles.c`): the
/// tag block 8..15 is a pointer and never managed, counts through what its
/// family registered, answers `typeof` "object", and aborts in its own words
/// for every way it can go wrong -- before anything produces one. Containers
/// give their handles back as they die, a promise among them on both ways a
/// promise is freed: at a count of zero and found white by the collector.
/// Under the address sanitizer, so a slot given back twice or a block left
/// behind fails too.
#[test]
fn a_handle_value_counts_through_its_family() {
    let report = run_suite(
        "handles",
        &[
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    );
    assert!(report.contains("all handle checks passed"), "{report}");
    assert_eq!(checks(&report), 26, "every handle check ran: {report}");
}

#[test]
fn the_checkpoint_orders_ticks_microtasks_and_macrotasks_as_node_does() {
    let report = run_suite("checkpoint", &[]);
    assert!(
        checks(&report) >= 10,
        "expected at least 10 ordering checks, saw {}:\n{report}",
        checks(&report)
    );
}

#[test]
fn promise_join_stops_at_settlement_on_the_test_host() {
    let report = run_suite("promise_join", &["-DNTS_PROVIDER_RC"]);
    assert!(checks(&report) >= 16, "{report}");
}

#[test]
fn promise_join_stops_at_settlement_on_libuv() {
    let report = run_suite_with(
        "promise_join_uv",
        &["-DNTS_PROVIDER_RC"],
        &["nts_uv_host.c"],
        &["-luv"],
    );
    assert!(checks(&report) >= 21, "{report}");
}

/// An operation the program awaits holds the libuv loop until its completion
/// arrives from another thread (`nts_pending_begin`): a console program whose
/// only work left is a Windows Runtime operation's or a `URLSession` task's
/// completion exited before it came. The control arm begins nothing, and the
/// loop returns before the completion.
#[test]
fn an_outstanding_operation_holds_the_libuv_loop() {
    let report = run_suite_with(
        "pending_uv",
        &["-DNTS_PROVIDER_RC"],
        &["nts_uv_host.c"],
        &["-luv"],
    );
    assert!(checks(&report) >= 4, "{report}");
}

/// A foreign loop's pump consumes the wakeup a post from another thread left
/// in libuv's backend, with nothing else alive, and registers the handle's
/// descriptor before the first pump: a CoreFoundation run loop watching the
/// An unhandled rejection ends the process, and a handled one does not.
///
/// `runtime/c/tests/rejections.c` forks for the arms that report, because the
/// report is `exit(1)` by design: node ends an unhandled rejection exactly as it
/// ends an uncaught throw, and a suite that called it directly would end with it.
#[test]
fn an_unhandled_rejection_ends_the_process() {
    let report = run_suite("rejections", &[]);
    assert!(checks(&report) >= 10, "{report}");
}

/// The same suite under reference counting, for the arms that measure a
/// rejected promise released: under a host that owns checkpointing, nothing
/// released one until `nts_host_checkpoint_end`.
#[test]
fn a_rejection_is_released_at_a_host_checkpoints_end() {
    let report = run_suite("rejections", &["-DNTS_PROVIDER_RC"]);
    assert!(checks(&report) >= 12, "{report}");
}

/// descriptor for an edge otherwise slept with a completion queued. The
/// suite's own controls are the posts: each must make the descriptor readable.
#[test]
fn a_pump_consumes_a_cross_thread_wakeup() {
    let report = run_suite_with(
        "pump_uv",
        &["-DNTS_PROVIDER_RC"],
        &["nts_uv_host.c"],
        &["-luv"],
    );
    assert!(checks(&report) >= 9, "{report}");
}

/// An erased needle against an array of strings answers, rather than aborting.
///
/// `validateOneOf(value: unknown, name: string, oneOf: Choices)` is one of
/// node's most-called validators, and the lowering chose the string-specialised
/// helper from the array's element type alone -- handing `const NtsString *` an
/// `NtsValue`. Four modules' `program.c` stopped compiling the hour that
/// validator first became reachable.
///
/// The suite is here rather than in `tests/programs/` because the shape cannot be
/// written in a fixture: TypeScript will not typecheck `strings.includes(u)`
/// without a cast, and `as string` unerases *before* the call, so the bug is out
/// of reach. Only the generic instantiation node uses produces it, and a generic
/// function is refused by this compiler in a standalone fixture.
///
/// What it checks is the repair that would have been wrong. Unerasing the needle
/// aborts on a number; `SameValueZero` says a number is simply absent from an
/// array of strings, and node answers `false`. A suite that only passed strings
/// would agree with either repair, so most of these needles are not strings.
#[test]
fn an_erased_needle_answers_by_its_tag() {
    let report = run_suite("needles", &[]);
    assert!(
        checks(&report) >= 11,
        "expected at least 11 needle checks, saw {}:\n{report}",
        checks(&report)
    );
    assert!(
        report.contains("all needle checks passed"),
        "the needle suite reported a failure:\n{report}"
    );
}

#[test]
fn an_element_is_read_by_kind_and_not_by_width() {
    // Reference counting, because two of the checks are about the read *owning*
    // what it hands back: under NoGC a missing retain is invisible, since
    // nothing is ever reclaimed and the slot's string outlives everything by
    // accident.
    let report = run_suite("elements", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 18,
        "expected at least 18 element checks, saw {}:\n{report}",
        checks(&report)
    );
}

#[test]
fn a_view_is_a_window_onto_a_buffer() {
    // Reference counting, because a view owns its buffer and half of what this
    // asks is whether the ownership is real -- under NoGC nothing is reclaimed
    // and a missing release would read as correct.
    let report = run_suite("views", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 20,
        "expected at least 20 view checks, saw {}:\n{report}",
        checks(&report)
    );
}

#[test]
fn a_marked_buffer_is_rejected_before_native_allocation_or_detachment() {
    for provider in [&[][..], &["-DNTS_PROVIDER_RC"][..]] {
        let report = run_suite_with(
            "buffer_untransferable",
            provider,
            &["nts_test_host.c"],
            &["-Wl,--wrap=abort"],
        );
        assert!(
            checks(&report) >= 7,
            "marked and C-loan subjects, shrink and ordinary twins: {report}"
        );
    }
}

#[test]
fn a_process_wide_count_still_answers_for_the_process() {
    // Reference counting, because half the suite is about an object being
    // released in one environment and a total taken in another, and under
    // NoGC nothing is ever reclaimed so every count would agree by accident.
    let report = run_suite("environments", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 10,
        "expected at least 10 environment checks, saw {}:\n{report}",
        checks(&report)
    );
}

#[test]
fn promises_resolve_in_the_order_node_resolves_them() {
    // Reference counting, because one of the checks is that the reaction chain
    // gives its memory back, and under NoGC nothing does.
    let report = run_suite("promises", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 10,
        "expected at least 10 promise checks, saw {}:\n{report}",
        checks(&report)
    );
}

#[test]
fn an_erased_value_keeps_its_tag_across_a_promise() {
    // Reference counting, because half the suite is about what a promise
    // retains: under NoGC nothing is ever released and the counts it compares
    // would all be trivially equal.
    //
    // What it is really checking is that the tag survives. Five tags share two
    // payload slots, so a boolean and a number are both a double and a string
    // and an object are both a pointer -- and `typeof` on the far side of an
    // `await` is only right because the tag is recorded beside them.
    let report = run_suite("erased", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 20,
        "expected at least 20 erased-value checks, saw {}:\n{report}",
        checks(&report)
    );
}

#[test]
fn a_foreign_release_preserves_an_unrelated_pending_raise() {
    let report = run_suite(
        "pending_release",
        &["-DNTS_PROVIDER_RC", "-fsanitize=address,undefined"],
    );
    assert!(checks(&report) >= 56, "{report}");
}

#[test]
fn array_printers_forward_a_pending_throw_before_consuming_the_result() {
    let report = run_suite(
        "printer_raises",
        &["-DNTS_PROVIDER_RC", "-fsanitize=address,undefined"],
    );
    assert!(checks(&report) >= 161, "{report}");
}

#[test]
fn an_erased_bigint_keeps_value_semantics_and_owned_storage() {
    // Both providers: the boxes are the runtime's under either, and only
    // reference counting gives them back, which the suite checks under it.
    let counted = run_suite(
        "erased_bigint",
        &["-DNTS_PROVIDER_RC", "-fsanitize=address,undefined"],
    );
    assert!(checks(&counted) >= 135, "{counted}");
    let never_freed = run_suite("erased_bigint", &["-fsanitize=undefined"]);
    assert!(checks(&never_freed) >= 134, "{never_freed}");
}

#[test]
fn combinators_settle_in_the_order_node_settles_them() {
    // Reference counting, and the suite collects cycles before it measures:
    // a combinator, its slots and its result promise form one.
    let report = run_suite("combinators", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 7,
        "expected at least 7 combinator checks, saw {}:\n{report}",
        checks(&report)
    );
}

/// A frame or an adoption that gives its count to a promise's reaction closes a
/// cycle with no count falling, so the move itself offers it to the collector.
#[test]
fn a_suspended_state_is_offered_to_the_collector() {
    let report = run_suite(
        "suspended_cycles",
        &[
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    );
    assert_eq!(checks(&report), 10, "{report}");
}

/// The libuv host, on a real loop.
///
/// Skipped rather than failed where libuv is not installed: it is a system
/// dependency of the *host*, not of the compiler, and a machine without it can
/// still build and test everything else.
#[test]
fn the_libuv_host_keeps_the_same_contract_as_the_deterministic_one() {
    if !std::path::Path::new("/usr/include/uv.h").exists()
        && !std::path::Path::new("/usr/local/include/uv.h").exists()
    {
        eprintln!("skipping: libuv headers are not installed");
        return;
    }
    let report = run_suite_with(
        "uv_host",
        &[
            "-DNTS_PROVIDER_RC",
            "-Duv_default_loop=nts_probe_default_loop",
            "-Duv_mutex_lock=nts_probe_mutex_lock",
        ],
        &["nts_uv_host.c"],
        &["-luv"],
    );
    assert!(
        checks(&report) >= 46,
        "expected at least 46 host checks, saw {}:\n{report}",
        checks(&report)
    );
}

#[test]
fn timers_behave_as_the_capability_says() {
    // Reference counting, because the check that matters is that an interval
    // keeps its callback alive between rounds — under NoGC nothing is ever
    // released, so the bug it catches could not happen.
    let report = run_suite("timers", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 8,
        "expected at least 8 timer checks, saw {}:\n{report}",
        checks(&report)
    );
}

/// An erased value holding a reference, counted and traced.
///
/// Reference counting, because that is the whole subject: under `NoGC` nothing is
/// ever released, so every check here would pass against a runtime that had
/// never learned any of it. The differential harness runs `NoGC`, which is why
/// this cannot be an example.
#[test]
fn an_erased_reference_is_counted_and_traced() {
    let report = run_suite("erased_refs", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 10,
        "expected at least 10 erased-reference checks, saw {}:\n{report}",
        checks(&report)
    );
}

#[test]
fn a_grown_array_gives_its_elements_back() {
    // Reference counting, because the whole question is what reclamation
    // returns, and NoGC returns nothing on purpose.
    //
    // This one is not about ordering. It is here because the leak it covers
    // was invisible to every other measurement in the tree: `nts_live_bytes`
    // did not count an array's element block, so a program that leaked every
    // one it ever grew reported holding exactly what it should. The suite
    // asserts live bytes come back to their baseline, which is a claim the
    // accounting only supports since the block started being counted.
    let report = run_suite("storage", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 6,
        "expected at least 6 storage checks, saw {}:\n{report}",
        checks(&report)
    );
}

/// The census counts storage made, grown and given back on several threads at
/// once, as a platform host's completions and COM objects do, under
/// thread sanitizer: a race on its table fails the run, and the counts are
/// exact.
#[test]
fn the_census_counts_storage_from_every_thread() {
    let report = run_suite_with(
        "census_threads",
        &[
            "-DNTS_PROVIDER_RC",
            "-DNTS_MEMORY_CENSUS",
            "-g",
            "-fsanitize=thread",
        ],
        &[],
        &["-lpthread"],
    );
    assert_eq!(checks(&report), 6, "every census check ran: {report}");
}

/// The libuv host's foreign queue under the census: a worker posts past the
/// queue's first sixteen entries while the owner allocates, and the owner's
/// run frees the batch. Against a control that posts nothing, the queue is
/// exactly two unattributed allocations of 384 and 768 bytes, all given back,
/// under thread sanitizer.
#[test]
fn the_census_counts_the_libuv_foreign_queue_across_threads() {
    let report = run_suite_with(
        "census_uv_foreign",
        &[
            "-DNTS_PROVIDER_RC",
            "-DNTS_MEMORY_CENSUS",
            "-g",
            "-fsanitize=thread",
        ],
        &["nts_uv_host.c"],
        &["-luv"],
    );
    assert_eq!(checks(&report), 5, "every census check ran: {report}");
}

/// A date, whose whole content is a time value.
#[test]
fn a_date_normalises_its_argument() {
    // `TimeClip` is the whole of what a `Date` does to its argument, and every
    // expected value was read off node. Both halves are observable: truncation
    // toward zero makes `new Date(1.5).getTime()` 1, and the range check makes
    // `new Date(8.64e15 + 1).getTime()` NaN rather than a large number.
    //
    // One of those expectations was wrong when written -- I put `1900-03-01`
    // where node says `1900-02-28`, from memory, in a file whose own comment
    // claimed the values came from the oracle. The implementation had agreed
    // with node all along.
    let report = run_suite("dates", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 11,
        "expected at least 11 date checks, saw {}:\n{report}",
        checks(&report)
    );
}

/// A symbol, whose identity is the address of its cell.
#[test]
fn a_symbol_is_the_address_of_its_own_cell() {
    // Reference counting, because the interesting half is what the registry
    // holds: a registered symbol is reachable for the life of the runtime by
    // the specification's own rule, which is the whole difference between
    // `Symbol.for("a")` and `Symbol("a")`.
    //
    // The table cases cover cell identity, a reproducible creation hash,
    // and lookup before and after the table widens to erased keys.
    let report = run_suite("symbols", &["-DNTS_PROVIDER_RC"]);
    assert!(
        checks(&report) >= 20,
        "expected at least 20 symbol checks, saw {}:\n{report}",
        checks(&report)
    );
}

/// Every table hash is keyed by the process key, under each hash candidate.
///
/// The suite starts itself again to see what a process draws: two draws differ,
/// one `NTS_HASH_KEY` repeats, and on Linux a process denied `getrandom` by a
/// seccomp filter says so and runs nothing (Apple's `arc4random_buf` cannot
/// fail, so that check is Linux's alone). A process that hashes with only part
/// of a product's hash state is refused by name: before any start, or a
/// literal after a start that drew the key and installed no table. In one
/// process: both widths hash
/// alike, a literal hashes lazily into its word of the static-string hash
/// table like a fresh equal string, even from a program's first constructor
/// before the runtime's, as the runtime's own static string does into the
/// table's head, typed and erased tables agree, and a bigint's halves keep
/// their order.
#[test]
fn every_table_hash_is_keyed_by_the_process_key() {
    let expected = if cfg!(target_os = "linux") { 31 } else { 30 };
    for candidate in [
        "-DNTS_STRING_HASH_CANDIDATE=NTS_STRING_HASH_RAPIDHASH_V3",
        "-DNTS_STRING_HASH_CANDIDATE=NTS_STRING_HASH_SIPHASH_13",
    ] {
        let report = run_suite(
            "hash_keys",
            &[
                candidate,
                "-pthread",
                "-DNTS_PROVIDER_RC",
                "-DNTS_POISON=1",
                "-fsanitize=address,undefined",
                "-fno-sanitize-recover=all",
            ],
        );
        assert!(
            checks(&report) >= expected,
            "expected at least {expected} hash key checks under {candidate}, saw {}:\n{report}",
            checks(&report)
        );
    }
}

/// Two threads hashing one literal at once write its table word with the same
/// bits, as relaxed atomic stores: the thread sanitizer reports no race.
#[test]
fn a_literal_hashed_on_two_threads_is_race_free() {
    let report = run_suite("hash_keys", &["-pthread", "-fsanitize=thread"]);
    assert!(
        report.contains("ok a literal hashed on two threads at once is found by both"),
        "{report}"
    );
}

#[test]
fn the_map_table_agrees_with_node() {
    // Reference counting: half the suite is what the table retains and gives
    // back, and NoGC releases nothing.
    //
    // Every expected answer in it was transcribed from node rather than from
    // this implementation, which earned its keep immediately: `set` stored the
    // key it was given, and the spec normalizes `-0` to `+0` at insertion. Every
    // lookup still found it, so only the oracle could have said so.
    let report = run_suite(
        "hashmap",
        &[
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    );
    assert!(
        checks(&report) >= 30,
        "expected at least 30 map checks, saw {}:\n{report}",
        checks(&report)
    );
}

/// The cycle collector, on heap states built by hand.
///
/// Reference counting, necessarily: there is no collector without it.
///
/// The odd one out in this file, because it has no oracle to transcribe from —
/// node has no observable cycle collector. What it checks instead is the
/// property the whole provider rests on: memory comes back, and nothing that is
/// still pointed at goes away. Both checks are regressions of one ordering bug
/// that leaked a link out of every head-first list and, in a heap one shape
/// further along, freed an object a live candidate still held.
/// Runtime representation, storage, and ownership contracts.
///
/// Reference counting, because four of the six are about what a retain, a
/// release or a clear does — and under `NoGC` none of them does anything.
///
/// They are one suite because they share a shape rather than a subject: a
/// promise made in the header or a comment, kept by a line somewhere else, with
/// nothing asking whether the two still agree. An external audit found all six
/// at `ce2b57a`; every one was reproduced against this runtime before its
/// repair, and reverting any one of them fails this suite.
///
/// The string controls exercise backing ownership and address identity,
/// including slices that cross a C or storage-lifetime boundary.
#[test]
fn the_runtime_keeps_the_contracts_its_header_states() {
    let report = run_suite(
        "contracts",
        &[
            "-DNTS_PROVIDER_RC",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    );
    assert!(
        checks(&report) >= 20,
        "expected at least 20 contract checks, saw {}:\n{report}",
        checks(&report)
    );
}

/// Appends interleaved with a consumer of the growing string: each consumer
/// (a JSON quote, a C borrow, `isWellFormed`, `firstEscapeIndex`) leaves the
/// whole string proved, so the next scans only what was appended since, and
/// the appends keep writing in place. A settled (hashed) string's facts scan
/// reads each unit once however many consumers ask, counted.
#[test]
fn a_consumer_between_appends_scans_only_what_they_added() {
    let report = run_suite(
        "string_interleave",
        &[
            "-DNTS_PROVIDER_RC",
            "-DNTS_COUNT_OPERATIONS",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    );
    assert!(
        report.contains("string interleave checks passed"),
        "{report}"
    );
    assert_eq!(checks(&report), 26, "{report}");
}

#[test]
fn bigint_string_ordering_uses_the_integer_grammar_without_rounding() {
    let report = run_suite(
        "bigint_strings",
        &["-DNTS_PROVIDER_RC", "-fsanitize=address,undefined"],
    );
    assert!(report.contains("666 of 666 comparisons agree"), "{report}");
    assert!(report.contains("no retained bytes"), "{report}");
}

/// Each refusal aborts its process. The bigint endpoint triggered undefined
/// conversion before its guard. The C boundary must refuse an embedded zero
/// inside the text even when the backing units extend past the slice. An
/// inline release's debug check also rejects an actual slice.
#[test]
fn invalid_runtime_contracts_abort() {
    let root = repository();
    let runtime = root.join("runtime/c");
    let out = crate::scratch::StdScratchDir::path_in_std_target("nts-contracts-abort");
    std::fs::create_dir_all(&out).expect("a build directory");
    let binary = out.join("contracts");
    let compile = std::process::Command::new("clang")
        .args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-O1"])
        .arg("-DNTS_PROVIDER_RC")
        .arg("-DNTS_POISON=1")
        .arg("-I")
        .arg(&runtime)
        .arg("-o")
        .arg(&binary)
        .arg(runtime.join("tests/contracts.c"))
        .arg(runtime.join("nts_test_host.c"))
        .arg(runtime.join("nts_runtime.c"))
        .arg("-lm")
        .output_with_runtime_objects()
        .expect("clang should run");
    assert!(
        compile.status.success(),
        "the contracts suite did not compile:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    for (mode, expected) in [
        ("abort", "outside the 128 bits a bigint has"),
        ("nul-inline", "U+0000 at index 1"),
        ("nul-slice", "U+0000 at index 1"),
        ("nul-utf16-inline", "U+0000 at index 1"),
        ("nul-utf16-slice", "U+0000 at index 1"),
        ("inline-release-slice", "NTS_STRING_SLICE"),
    ] {
        let mut run = crate::bounded_run::command(&binary, 120);
        run.arg(mode);
        let run = run.run();
        // Refused by the runtime itself: a bound or a hang is no refusal.
        assert!(
            !run.success()
                && !matches!(
                    run.ended,
                    crate::bounded_run::Ended::CpuBound { .. }
                        | crate::bounded_run::Ended::Blocked { .. }
                )
                && run.stderr().contains(expected),
            "{mode} must refuse with {expected}: {}",
            run.report()
        );
    }
    // Only once both assertions held, as `run_suite_with` keeps a failing
    // suite's binary.
    let _ = std::fs::remove_dir_all(&out);
}

/// The ICU providers are C++17 and include the runtime header through
/// `nts_icu.h`, so what it declares must be C++ as well as C: a type defined
/// inside `offsetof`, which C allows, is an error there.
#[test]
fn the_runtime_header_is_cpp17_too() {
    let runtime = repository().join("runtime/c");
    let out = crate::scratch::StdScratchDir::path_in_std_target("nts-header-cpp17");
    std::fs::create_dir_all(&out).expect("a build directory");
    let source = out.join("header.cpp");
    std::fs::write(&source, "#include \"nts_runtime.h\"\n").expect("the source");
    let compile = std::process::Command::new("clang++")
        .args(["-std=c++17", "-fsyntax-only", "-Wall", "-Wextra", "-Werror"])
        .arg("-I")
        .arg(&runtime)
        .arg(&source)
        .output()
        .expect("clang++ should run");
    assert!(
        compile.status.success(),
        "nts_runtime.h is not C++17:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn the_collector_reclaims_a_chain_and_keeps_what_is_still_held() {
    for flags in [
        vec!["-DNTS_PROVIDER_RC"],
        vec![
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    ] {
        let report = run_suite("cycles", &flags);
        assert!(
            checks(&report) >= 3,
            "expected at least 3 collector checks, saw {}:\n{report}",
            checks(&report)
        );
    }
}

/// Bytes decode to the string node's `TextDecoder` makes of them: overlong
/// forms and encoded surrogates refused, one U+FFFD per ill-formed sequence,
/// the byte that broke it read again. `runtime/c/tests/utf8_decode.c` carries
/// 428 rows node generated, and the program that generated them.
#[test]
fn utf8_decoding_agrees_with_textdecoder() {
    let out = run_suite("utf8_decode", &[]);
    assert!(out.contains("428 of 428 rows agree"), "{out}");
}

#[test]
fn failed_hresult_clears_the_slot_and_success_preserves_it() {
    for provider in [&[][..], &["-DNTS_PROVIDER_RC"][..]] {
        let report = run_suite("hresult", provider);
        assert!(report.contains("20 HRESULT slot checks passed"), "{report}");
    }
}

/// `String(n)`'s digits, from zmij, against three things that are not zmij: the
/// text the specification gives from the C library's correctly rounded digits,
/// `strtod`, and the shortest-digits rule -- over a boundary set and three
/// million random doubles -- and the edge cases as node writes them.
#[test]
fn a_number_is_written_with_the_shortest_digits_that_read_back() {
    let report = run_suite("number_format", &["-DNTS_PROVIDER_RC"]);
    assert_eq!(checks(&report), 30, "{report}");
}

/// `Number(s)` and `parseFloat(s)`, through ffc: bit for bit what glibc's
/// correctly rounded `strtod` reads over every span the grammar admits --
/// random doubles written every way, random digits, the halfway and subnormal
/// cases, eight hundred digits, narrow and wide -- and the grammar as node
/// answers it.
#[test]
fn decimal_text_is_read_as_the_nearest_double() {
    let report = run_suite("number_parse", &["-DNTS_PROVIDER_RC"]);
    assert_eq!(checks(&report), 45, "{report}");
}

/// Call regions: while one is active, every object, string, grown array,
/// rehashed table and buffer comes from it and is immortal; a suspend puts
/// allocation back where it was; a reset brings the live counts and bytes back
/// -- across growth, nesting, resets out of order and a reset reached before
/// its suspend -- and a collection due inside the call waits for it; the
/// handle compiled code holds, whose death is the reset and gives back the
/// arguments it kept. Again under `NTS_POISON`, where a reset fills the blocks
/// it keeps.
#[test]
fn a_region_gives_back_everything_its_call_made() {
    let report = run_suite("regions", &["-DNTS_PROVIDER_RC"]);
    assert_eq!(checks(&report), 38, "{report}");
    let poisoned = run_suite("regions", &["-DNTS_PROVIDER_RC", "-DNTS_POISON=1"]);
    assert_eq!(checks(&poisoned), 39, "{poisoned}");
}

/// JSON's quoted strings against a reference written from `text.ts`, at every
/// edge of the kernel's 32-, 16- and 8-unit steps, narrow and wide, with
/// surrogates and drawn strings, then the appends' receivers and
/// `JSON.stringify`'s indent. On x86-64 the
/// baseline and AVX2 builds are joined by the word loop without SSE2 and the
/// scalar fallback selected on big-endian targets.
#[test]
fn a_json_string_is_quoted_as_text_ts_quotes_it_by_both_kernels() {
    let mut builds: Vec<&[&str]> = vec![&[]];
    if cfg!(target_arch = "x86_64") {
        builds.push(&["-march=x86-64-v3"]);
        builds.push(&["-U__SSE2__", "-U__AVX2__"]);
        // Exercise the endian guard's scalar branch on this host as well:
        // this selects the loop, without claiming to emulate another ABI.
        builds.push(&[
            "-U__SSE2__",
            "-U__AVX2__",
            "-U__BYTE_ORDER__",
            "-D__BYTE_ORDER__=__ORDER_BIG_ENDIAN__",
        ]);
    }
    for cpu in builds {
        let mut flags = vec!["-DNTS_PROVIDER_RC", "-fsanitize=address,undefined"];
        flags.extend_from_slice(cpu);
        let report = run_suite("json_quote", &flags);
        assert!(
            report.contains("json quote checks passed"),
            "{cpu:?}: {report}"
        );
        assert_eq!(checks(&report), 47, "{cpu:?}: {report}");
    }
}

/// A typed `JSON.parse`'s scan (`nts_json.c`): node's own `SyntaxError` text
/// for 400 texts, every read a generated reader makes, two-byte text, and a
/// million nested arrays, under `AddressSanitizer` and `UndefinedBehaviorSanitizer`
/// with counted references.
#[test]
fn a_json_tape_is_read_as_node_reads_its_text() {
    let report = run_suite_with(
        "json_scan",
        &["-DNTS_PROVIDER_RC", "-fsanitize=address,undefined"],
        &["nts_test_host.c", "nts_json.c"],
        &[],
    );
    assert!(report.contains("json scan checks passed"), "{report}");
    assert_eq!(checks(&report), 23, "{report}");
}

/// The appends that write a number, a unit or a slice into the string they
/// extend, on five receivers -- in place with room, a grown copy, shared, hashed
/// by a lookup, a table's key -- their non-consuming twins, which write none of
/// them, and each against its method's own rules; and an array's text past the
/// limit refused from its lengths alone, where node throws.
#[test]
fn an_append_writes_in_place_only_into_a_grown_string_nobody_else_holds() {
    let report = run_suite(
        "string_appends",
        &[
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-DNTS_COUNT_OPERATIONS",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ],
    );
    assert!(report.contains("string append checks passed"), "{report}");
    assert_eq!(checks(&report), 115, "{report}");
}

#[test]
fn an_open_records_membership_has_three_distinct_results() {
    for flags in [
        &["-O2"][..],
        &[
            "-O2",
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ][..],
    ] {
        let report = run_suite("table_membership", flags);
        assert!(
            report.contains("all record membership checks passed"),
            "{report}"
        );
    }
}

#[test]
fn entry_tokens_fall_back_after_mutation_with_a_live_cursor() {
    for flags in [
        &["-O2", "-DNTS_PROVIDER_RC"][..],
        &[
            "-O2",
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ][..],
    ] {
        let report = run_source_suite(
            "table_entry_tokens",
            &crate::repo_input::file("runtime/c/tests/table_entry_tokens.c"),
            flags,
            &["nts_test_host.c"],
            &[],
        );
        assert!(
            report.contains("all table entry token checks passed"),
            "{report}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn standard_stream_failures_and_terminal_state_follow_each_descriptor() {
    for provider in [&[][..], &["-DNTS_PROVIDER_RC"][..]] {
        let report = run_suite("standard_streams", provider);
        assert!(
            report.contains("standard stream failure and descriptor checks passed"),
            "{report}"
        );
    }
}

#[test]
fn string_search_positions_keep_their_numeric_boundaries() {
    assert_eq!(
        run_suite("string_positions", &[]),
        "string positions agree\n"
    );
}

/// Native Node primitives acquire the installed standalone host's loop, even
/// when their I/O bypasses the language scheduling helpers.
#[test]
fn native_node_io_activates_the_standalone_host() {
    let root = repository();
    let runtime = root.join("runtime/c");
    let native = root.join("runtime/node");
    let out = crate::scratch::StdScratchDir::path_in_std_target("nts-native-node-loop");
    std::fs::create_dir_all(&out).expect("a build directory");
    let main = out.join("main.c");
    std::fs::write(&main, nts_codegen_c::standalone_main(true)).expect("standalone runner");
    let fixture = runtime.join("tests/native_node_loop.c");
    let binary = out.join("native-node-loop");
    let deps = node_deps::native_io();
    let compile = std::process::Command::new("clang")
        .args([
            "-std=c11",
            "-D_GNU_SOURCE",
            "-O1",
            "-ffunction-sections",
            "-fdata-sections",
        ])
        .arg("-I")
        .arg(&runtime)
        .arg("-I")
        .arg(native.join("internal"))
        .args(&deps.include_flags)
        .arg(&main)
        .arg(&fixture)
        .arg(runtime.join("nts_runtime.c"))
        .arg(runtime.join("nts_uv_host.c"))
        .args(
            [
                "internal/loop.c",
                "internal/shared.c",
                "timers/timers.c",
                "fs/fs.c",
                "crypto/crypto.c",
            ]
            .iter()
            .map(|source| native.join(source)),
        )
        .arg("-Wl,--gc-sections")
        .args(&deps.link_flags)
        .arg("-lm")
        .arg("-o")
        .arg(&binary)
        .output_with_runtime_objects()
        .expect("clang should run");
    assert!(
        compile.status.success(),
        "native I/O fixture did not compile:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    for case in ["control", "timer", "fs", "crypto"] {
        let expected = std::process::Command::new("node")
            .arg(runtime.join("tests/native_node_loop.mjs"))
            .env("NTS_NATIVE_LOOP_CASE", case)
            .env("NTS_NATIVE_LOOP_FILE", &fixture)
            .output()
            .expect("node should run");
        assert!(
            expected.status.success(),
            "node {case}: {}",
            String::from_utf8_lossy(&expected.stderr)
        );
        let mut actual = crate::bounded_run::command(&binary, 120);
        actual
            .env("NTS_NATIVE_LOOP_CASE", case)
            .env("NTS_NATIVE_LOOP_FILE", &fixture);
        let actual = actual.run();
        assert!(actual.success(), "native {case}: {}", actual.report());
        assert_eq!(actual.output.stdout, expected.stdout, "native {case}");
    }
    let _ = std::fs::remove_dir_all(&out);
}
