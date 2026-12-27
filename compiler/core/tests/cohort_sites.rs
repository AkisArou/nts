//! Which loop iterations a region could own (`hir::memory`'s cohorts), on
//! `tests/programs/loop-iterations-a-region-could-own`: the selected batch,
//! and beside it one control per route out of the iteration, each with the
//! obstacle the proof must name. The prepared program agrees: a function
//! makes a cohort's handle exactly when the report selected one of its sites.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8PathBuf;

use crate::repo_input;
use nts_core::hir::{self, Memory, memory::Home};

fn prepared() -> hir::Prepared {
    prepared_for(hir::backend::Backend::C)
}

fn prepared_for(backend: hir::backend::Backend) -> hir::Prepared {
    let project = Utf8PathBuf::try_from(repo_input::project(
        "tests/programs/loop-iterations-a-region-could-own",
    ))
    .expect("a UTF-8 fixture path");
    let tsconfig = project.join("tsconfig.json");
    let snapshot = nts_frontend_ts::Frontend::new(project)
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("the fixture typechecks");
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        roots: hir::reachable::Roots::EveryExport,
        ..hir::Options::new(backend, hir::EntryUnwind::Terminal)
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

/// Whether an operation names a cohort's region as its home.
fn names_a_region(kind: &hir::OpKind) -> bool {
    match kind {
        hir::OpKind::ObjectNew { region, .. } | hir::OpKind::ArrayNew { region, .. } => {
            region.is_some()
        }
        hir::OpKind::Call {
            callee: hir::Callee::External(name),
            ..
        } => hir::regions::REGION_APPENDS
            .iter()
            .any(|(_, grows_in)| grows_in == name),
        _ => false,
    }
}

/// For each body of `function`: how many allocations and how many appends
/// name its cohort's region. No operation anywhere switches where other
/// allocations go: the ambient region is the call regions' alone.
fn homes(prepared: &hir::Prepared, function: &str) -> Vec<(usize, usize)> {
    prepared
        .program
        .funcs
        .iter()
        .filter(|func| func.name == function || func.name.starts_with(&format!("{function}#")))
        .map(|func| {
            let kinds = || {
                func.blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .map(|op| &func.values[op.0 as usize].kind)
                    .filter(|kind| names_a_region(kind))
            };
            let appends = kinds()
                .filter(|kind| matches!(kind, hir::OpKind::Call { .. }))
                .count();
            (kinds().count() - appends, appends)
        })
        .collect()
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

/// Every site of `function` stays on the heap before the cohort proof: an
/// obligation names `outcome`, and the function makes no handle.
fn unsealed(prepared: &hir::Prepared, function: &str, outcome: &str) {
    let report = prepared.memory.as_ref().expect("requested report");
    let sites: Vec<_> = report
        .sites
        .iter()
        .filter(|site| site.id.function == function)
        .collect();
    assert!(
        !sites.is_empty() && sites.iter().all(|site| matches!(site.home, Home::Heap(_))),
        "{function}: {sites:#?}"
    );
    assert!(
        sites
            .iter()
            .any(|site| site.obligations.iter().any(|reason| {
                matches!(reason, hir::memory::Reason::MissingOutcome(why) if why.contains(outcome))
            })),
        "{function} names `{outcome}`: {sites:#?}"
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
    // Each member names the region it is made in: the array, each pair and
    // both leaves, and the append that grows the array.
    let homes = homes(&prepared, "readsEachBatch");
    assert!(!homes.is_empty(), "{homes:?}");
    assert!(homes.iter().all(|home| *home == (4, 1)), "{homes:?}");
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
    let homes = homes(&prepared, "stopsInsideABatch");
    assert!(!homes.is_empty(), "{homes:?}");
    assert!(homes.iter().all(|&(made, _)| made > 0), "{homes:?}");
}

#[test]
fn every_repeated_instance_needs_a_guaranteed_store_into_its_batch() {
    for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
        let prepared = prepared_for(backend);
        assert!(makes_a_handle(&prepared, "readsEachBatch"));
        refused(&prepared, "skipsOneLeafStore", "may be skipped");
        // A raise caught inside the iteration continues the batch past the
        // skipped append: the shared outcome analysis leaves the frame's
        // frontier unsealed, so no site of the batch is even a candidate.
        unsealed(
            &prepared,
            "catchesBeforeStore",
            "unsealed body outcome: beforeStore",
        );
        // The fence is beforeStore's: rejectsOddIndex raises, and its outcome
        // reaches the loop through that transitive direct call.
        refused(
            &prepared,
            "catchesAfterTheRounds",
            "can skip the retaining store: unsealed body outcome: beforeStore",
        );
        refused(
            &prepared,
            "joinsBeforeStore",
            "outside the allocation's straight-line block",
        );
        refused(
            &prepared,
            "dropsIndependentBatches",
            "independent batch arrays",
        );
    }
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
    // No call region's clone allocates in a cohort's region: one owner per
    // site.
    for func in &prepared.program.funcs {
        let named = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .any(|op| names_a_region(&func.values[op.0 as usize].kind));
        assert!(
            !(named && func.name.contains("#region")),
            "{} is a call region's clone with a cohort's allocation",
            func.name
        );
    }
}
