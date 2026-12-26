//! Which loop iterations a region could own (`hir::memory`'s cohorts), on
//! `tests/programs/loop-iterations-a-region-could-own`: the selected batch,
//! and beside it one control per route out of the iteration, each with the
//! obstacle the proof must name. The prepared program agrees: a function
//! makes a cohort's handle exactly when the report selected one of its sites.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, Memory, memory::Home};

fn prepared() -> hir::Prepared {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs/loop-iterations-a-region-could-own/tsconfig.json")
        .canonicalize_utf8()
        .expect("the cohort fixture is checked in");
    let snapshot = nts_frontend_ts::Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("the fixture typechecks");
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        roots: hir::reachable::Roots::EveryExport,
        ..hir::Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        )
    };
    let prepared = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
    prepared.check().expect("the prepared program verifies");
    prepared
}

/// Each considered site of `function`: `Ok` with its owner, or its obstacle.
fn verdicts(prepared: &hir::Prepared, function: &str) -> Vec<Result<String, String>> {
    let report = prepared.memory.as_ref().expect("requested report");
    assert!(report.failure.is_none(), "{:?}", report.failure);
    report
        .sites
        .iter()
        .filter(|site| site.id.function == function)
        .filter_map(|site| {
            let verdict = site.cohort.as_ref()?;
            Some(match verdict {
                Ok(witness) => {
                    assert_eq!(
                        site.home,
                        Home::Cohort {
                            owner: witness.owner.clone()
                        }
                    );
                    Ok(witness.owner.clone())
                }
                Err(why) => {
                    assert!(matches!(site.home, Home::Heap(_)), "{site:?}");
                    Err(why.clone())
                }
            })
        })
        .collect()
}

fn makes_a_handle(prepared: &hir::Prepared, function: &str) -> bool {
    prepared
        .program
        .funcs
        .iter()
        .filter(|func| func.name == function)
        .flat_map(|func| {
            func.blocks
                .iter()
                .flat_map(|block| block.ops.iter().map(|op| &func.values[op.0 as usize].kind))
        })
        .any(|kind| {
            matches!(kind, hir::OpKind::Call { callee: hir::Callee::External(name), .. }
                if name == "nts_region_cohort")
        })
}

/// Every considered site of `function` stays on the heap, at least one for
/// `obstacle`, and the function makes no handle.
fn refused(prepared: &hir::Prepared, function: &str, obstacle: &str) {
    let verdicts = verdicts(prepared, function);
    assert!(
        !verdicts.is_empty() && verdicts.iter().all(Result::is_err),
        "{function}: {verdicts:#?}"
    );
    assert!(
        verdicts
            .iter()
            .any(|verdict| verdict.as_ref().is_err_and(|why| why.contains(obstacle))),
        "{function} names `{obstacle}`: {verdicts:#?}"
    );
    assert!(!makes_a_handle(prepared, function), "{function}");
}

#[test]
fn a_batch_read_and_dropped_each_round_is_owned_by_its_round() {
    let prepared = prepared();
    let verdicts = verdicts(&prepared, "readsEachBatch");
    // The array, its backing, each pair and both leaves.
    assert_eq!(verdicts.len(), 5, "{verdicts:#?}");
    assert!(verdicts.iter().all(Result::is_ok), "{verdicts:#?}");
    assert!(makes_a_handle(&prepared, "readsEachBatch"));
}

#[test]
fn a_throw_out_of_a_batch_still_leaves_its_round_owned() {
    let prepared = prepared();
    let verdicts = verdicts(&prepared, "stopsInsideABatch");
    assert!(
        !verdicts.is_empty() && verdicts.iter().all(Result::is_ok),
        "{verdicts:#?}"
    );
    assert!(makes_a_handle(&prepared, "stopsInsideABatch"));
}

#[test]
fn every_route_out_of_the_iteration_keeps_its_site_on_the_heap() {
    let prepared = prepared();
    // Carried into the next round in a value.
    refused(&prepared, "carriesAPairOver", "into the next iteration");
    // Kept past the round in a module binding, a map made before the loop,
    // a field of an older object, a returned closure or a thrown value: each
    // leaves the frame or is held by what the iteration did not make.
    for function in [
        "keepsTheBatchInAModuleBinding",
        "keepsTheBatchInAMap",
        "keepsTheBatchInAnOlderField",
        "makesAReader",
        "throwsAPairOut",
    ] {
        let verdicts = verdicts(&prepared, function);
        assert!(
            verdicts.iter().all(Result::is_err),
            "{function}: {verdicts:#?}"
        );
        assert!(!makes_a_handle(&prepared, function), "{function}");
    }
    // Suspended across an await or a yield, a round would never reset.
    assert!(!makes_a_handle(&prepared, "awaitsInTheRound"));
    // A generator's round crosses its yield only in the generator's frame
    // object, which the iteration did not make.
    for function in ["roundsOf", "roundsOf__resume"] {
        let verdicts = verdicts(&prepared, function);
        assert!(
            verdicts.iter().all(Result::is_err),
            "{function}: {verdicts:#?}"
        );
        assert!(!makes_a_handle(&prepared, function), "{function}");
    }
    // Handed to the runtime: a comparator holding the round's pivot, and a
    // promise reaction reading a pair after the round.
    for function in ["sortsAroundARoundPivot", "reactsAfterEachRound"] {
        let verdicts = verdicts(&prepared, function);
        assert!(
            verdicts.iter().all(Result::is_err),
            "{function}: {verdicts:#?}"
        );
        assert!(!makes_a_handle(&prepared, function), "{function}");
    }
    // A leaf overwritten after it was made, a pair popped as it is read, a
    // pair dropped as it is made: the heap frees each sooner.
    refused(&prepared, "replacesALeaf", "operations write");
    refused(&prepared, "popsTheBatch", "may shrink, overwrite or grow");
    // Pairs dropped as they are made need no region: the frame holds each.
    let report = prepared.memory.as_ref().expect("requested report");
    assert!(
        report
            .placement()
            .iter()
            .filter(|decision| decision.id.function == "dropsEachPair")
            .all(|decision| decision.home == Home::Frame)
    );
    assert!(!makes_a_handle(&prepared, "dropsEachPair"));
    // A pair holding a leaf made before the loop.
    refused(&prepared, "holdsAnOlderLeaf", "made outside the cohort");
}

#[test]
fn a_function_a_cohort_owns_is_never_also_a_served_call() {
    let prepared = prepared();
    // The builder's own loop owns each batch.
    assert!(makes_a_handle(&prepared, "buildsAfterBatches"));
    // Its caller reads and drops its result, the shape a call region serves:
    // refused, since the round's handle would be made inside that region.
    let call = prepared
        .regions
        .calls
        .iter()
        .find(|call| call.caller == "readsAfterBatches" && call.callee == "buildsAfterBatches")
        .expect("the call is a call-region candidate");
    assert!(
        call.verdict
            .as_ref()
            .is_err_and(|refusal| refusal.reason.contains("nts_region_")),
        "{:?}",
        call.verdict
    );
    // No call region's clone holds a cohort's window: one owner per site.
    for func in &prepared.program.funcs {
        let windows = func.blocks.iter().flat_map(|block| &block.ops).any(|op| {
            matches!(&func.values[op.0 as usize].kind,
                    hir::OpKind::Call { callee: hir::Callee::External(name), .. }
                    if name == "nts_region_enter")
        });
        assert!(
            !(windows && func.name.contains("#region")),
            "{} is a call region's clone with a cohort window",
            func.name
        );
    }
}
