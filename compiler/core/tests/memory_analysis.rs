//! Migration facts must be deterministic, conservative and observational.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{
    self, Memory,
    memory::{Analysis, ContextArrival, Home, LegacyVariant, Limits, Reason, Report},
};
use nts_frontend_ts::Frontend;

fn snapshot(case: &str) -> nts_semantic_schema::SemanticSnapshot {
    snapshot_at(&format!("tests/memory/{case}"))
}

fn snapshot_at(case: &str) -> nts_semantic_schema::SemanticSnapshot {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(format!("../../{case}/tsconfig.json"))
        .canonicalize_utf8()
        .expect("the control is checked in");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("the control captures");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    snapshot
}

fn assert_actual_arrival(
    program: &hir::Program,
    report: &Report,
    entry: &str,
    callee: &str,
    home: &str,
) -> (ContextArrival, String) {
    let context = report
        .context_views()
        .find(|context| context.root && context.function == entry)
        .expect("actual entry entry context");
    let arrivals = report
        .context_arrivals()
        .filter(|arrival| {
            arrival.parent == context.id
                && report
                    .context(arrival.child)
                    .is_some_and(|child| child.function == callee)
        })
        .collect::<Vec<_>>();
    assert_eq!(arrivals.len(), 1, "one actual {entry} -> {callee} arrival");
    let arrival = arrivals[0];
    let entry_body = program
        .funcs
        .iter()
        .find(|function| function.name == entry)
        .expect("actual surviving entry body");
    let hir::OpKind::Call {
        callee: hir::Callee::Direct(target),
        ..
    } = &entry_body.value(arrival.operation).kind
    else {
        panic!("the actual stable call operation must name its physical target");
    };
    if home == "call-region" {
        assert!(
            report
                .legacy_clones
                .iter()
                .any(|(variant, original)| variant == target && original == callee)
        );
    } else {
        assert_eq!(target, callee, "the retained entry keeps the original body");
    }
    let sites = report
        .sites
        .iter()
        .filter(|site| site.context_id == arrival.child && site.id.function == callee)
        .collect::<Vec<_>>();
    assert_eq!(sites.len(), 1, "the actual arriving allocation context");
    assert_eq!(sites[0].legacy, [home]);
    assert_eq!(
        sites[0].legacy_variants,
        [LegacyVariant {
            function: target.clone(),
            home: home.to_owned()
        }]
    );
    assert!(sites[0].legacy_unknown.is_none());
    (arrival, target.clone())
}

#[test]
fn legacy_homes_belong_to_the_actual_caller_context() {
    let snapshot = snapshot_at("tests/programs/calls-a-region-could-serve");
    let names = ["readsAList".to_owned(), "keepsAList".to_owned()];
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        roots: hir::reachable::Roots::Declared(&names),
        ..hir::Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        )
    };
    let mut prepared = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
    prepared
        .check()
        .expect("the actual legacy program verifies");
    let mut report = prepared.memory.take().expect("requested comparison");
    assert!(report.failure.is_none(), "{:?}", report.failure);
    let sites = report
        .sites
        .iter()
        .filter(|site| site.id.function == "build")
        .collect::<Vec<_>>();
    assert_eq!(
        sites.len(),
        2,
        "one allocation in each actual caller context"
    );
    for site in &sites {
        assert_eq!(
            site.legacy.len(),
            1,
            "another caller's clone/home contaminated this context: {site:?}"
        );
    }
    let homes = sites
        .iter()
        .flat_map(|site| site.legacy.iter().map(String::as_str))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(homes, ["call-region", "heap"].into_iter().collect());
    assert_actual_arrival(
        &prepared.program,
        &report,
        "readsAList",
        "build",
        "call-region",
    );
    assert_actual_arrival(&prepared.program, &report, "keepsAList", "build", "heap");
    // Swapping the callers used to satisfy the aggregate above. Prove that the
    // producer-owned arrival/actual-callee assertions reject that bad answer.
    let original = report
        .sites
        .iter()
        .filter(|site| site.id.function == "build")
        .map(|site| (site.legacy.clone(), site.legacy_variants.clone()))
        .collect::<Vec<_>>();
    for (site, (homes, variants)) in report
        .sites
        .iter_mut()
        .filter(|site| site.id.function == "build")
        .zip(original.into_iter().rev())
    {
        site.legacy = homes;
        site.legacy_variants = variants;
    }
    assert!(
        std::panic::catch_unwind(|| assert_actual_arrival(
            &prepared.program,
            &report,
            "readsAList",
            "build",
            "call-region"
        ))
        .is_err()
    );
}

#[test]
fn actual_recursive_region_arrivals_keep_their_physical_body() {
    let snapshot = snapshot_at("tests/programs/calls-a-region-could-serve");
    let names = ["readsARecursiveList".to_owned()];
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        roots: hir::reachable::Roots::Declared(&names),
        ..hir::Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        )
    };
    let prepared = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
    prepared
        .check()
        .expect("the actual recursive region program verifies");
    let report = prepared.memory.as_ref().expect("requested comparison");
    assert!(report.failure.is_none());
    let (entry, target) = assert_actual_arrival(
        &prepared.program,
        report,
        "readsARecursiveList",
        "buildDown",
        "call-region",
    );
    let recursive = report
        .context_arrivals()
        .filter(|arrival| arrival.parent == entry.child && arrival.child == entry.child)
        .collect::<Vec<_>>();
    assert_eq!(
        recursive.len(),
        1,
        "the actual recursive arrival is retained"
    );
    let body = prepared
        .program
        .funcs
        .iter()
        .find(|function| function.name == target)
        .expect("actual recursive physical body");
    assert!(
        matches!(&body.value(recursive[0].operation).kind, hir::OpKind::Call { callee: hir::Callee::Direct(next), .. } if next == &target)
    );
}

#[test]
fn three_preparations_have_byte_identical_reports_and_hir() {
    for case in ["traversal", "shared-tail"] {
        let snapshot = snapshot(case);
        let options = hir::Options {
            provider: Memory::ReferenceCounting,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::C,
                nts_core::hir::EntryUnwind::Terminal,
            )
        };
        let normal = hir::prepare_unverified(&snapshot, &options);
        assert!(
            normal.memory.is_none(),
            "normal preparation requests no report"
        );
        let prepare = || {
            hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
                .into_unverified_with_memory(&hir::PreparationOptions::from(&options))
        };
        let baseline = prepare();
        assert_eq!(
            format!("{:?}", normal.program),
            format!("{:?}", baseline.program)
        );
        let memory = baseline
            .memory
            .as_ref()
            .expect("diagnostics were requested");
        assert!(!memory.sites.is_empty(), "{case} must exercise allocation");
        assert!(memory.failure.is_none(), "{case}: {:?}", memory.failure);
        assert!(
            memory.sites.iter().all(|site| !site.legacy.is_empty()),
            "every source allocation must map to its emitted original or region clone"
        );
        for _ in 0..2 {
            let repeated = prepare();
            assert_eq!(
                memory.render(),
                repeated.memory.as_ref().expect("requested report").render(),
                "{case}"
            );
            assert_eq!(
                format!("{:?}", baseline.program),
                format!("{:?}", repeated.program),
                "{case}"
            );
        }
        let before = format!("{:?}", baseline.program);
        let observed = Analysis::of(&baseline.program, Memory::ReferenceCounting);
        assert!(std::ptr::eq(
            observed.program(),
            &raw const baseline.program
        ));
        drop(observed);
        assert_eq!(
            before,
            format!("{:?}", baseline.program),
            "analysis changes no operation"
        );
    }
}

/// Like number-strings, independent entries pass locals to a shared reader.
/// Only the alias limit changes between the two runs.
#[test]
fn widening_a_shared_reader_preserves_independent_entry_frames() {
    let source = "
interface Item { value: number }
function checksum(item: Item, rounds: number): number {
  if (rounds > 0) return checksum(item, rounds - 1);
  return item.value;
}
export function first(n: number): number {
  return checksum({value: n}, n)
       + checksum({value: n + 1}, n)
       + checksum({value: n + 2}, n);
}
export function second(n: number): number {
  return checksum({value: n}, n)
       + checksum({value: n + 1}, n)
       + checksum({value: n + 2}, n);
}
";
    let snapshot = inline_snapshot("widened-shared-reader", source);
    let program = hir::lower::lower(&snapshot).program;
    for (aliases_per_value, widened) in [(16, false), (1, true)] {
        let report = Analysis::with_limits(
            &program,
            Memory::NoGc,
            Limits {
                contexts_per_function: 1,
                aliases_per_value,
                ..Limits::default()
            },
        )
        .into_report();
        assert!(report.failure.is_none(), "{:?}", report.failure);
        for function in ["first", "second"] {
            let sites: Vec<_> = report
                .sites
                .iter()
                .filter(|site| site.id.function == function)
                .collect();
            assert_eq!(sites.len(), 3, "{sites:?}");
            let members = sites
                .iter()
                .filter(|site| weak_class_has_instances(&report, site, &["recent"]))
                .count();
            if widened {
                assert!(members >= 2, "{sites:?}");
            } else {
                assert_eq!(members, 0, "{sites:?}");
            }
            for site in sites {
                assert_eq!(site.home, Home::Frame, "{site:?}");
                assert_eq!(
                    site.retention_frontier,
                    format!("frame {function}:entry"),
                    "{site:?}"
                );
            }
        }
        let merged_reader: Vec<_> = report
            .values
            .iter()
            .filter(|value| {
                value.context.starts_with("checksum") && value.context.ends_with(":merged")
            })
            .collect();
        assert!(
            merged_reader.iter().any(|value| {
                ["first:entry", "second:entry"].iter().all(|origin| {
                    value.aliases.iter().any(|alias| {
                        alias.starts_with(origin)
                            || report.alias_classes.iter().any(|(class, members)| {
                                class == alias
                                    && members.iter().any(|member| member.starts_with(origin))
                            })
                    })
                })
            }),
            "the merged reader receives both activation partitions: {merged_reader:?}"
        );
    }
}

fn weak_class_has_instances(report: &Report, site: &hir::memory::Site, instances: &[&str]) -> bool {
    let prefix = format!("{}:%{}:{:?}:", site.context, site.id.value, site.id.storage);
    let labels: Vec<_> = instances
        .iter()
        .map(|instance| format!("{prefix}{instance}"))
        .collect();
    report
        .alias_classes
        .iter()
        .any(|(_, members)| labels.iter().all(|label| members.contains(label)))
}

#[test]
fn a_confined_object_under_the_alias_budget_keeps_its_frame() {
    let source =
        include_str!("../../../tests/memory/a-confined-object-under-the-alias-budget/src/main.ts");
    let (exports, _) = source.split_once("\nexport function work(").unwrap();
    let start = exports.find("export function eitherOr").unwrap();
    let end = exports.find("export function makeCounter").unwrap();
    let control = format!("{}{}", &exports[..start], &exports[end..]);
    let control = inline_snapshot("under-alias-budget-control", &control);
    let subject = snapshot("a-confined-object-under-the-alias-budget");
    for (snapshot, widened) in [(&subject, true), (&control, false)] {
        // The memory harness enters through work. Compare the original
        // exported functions here, so work adds no extra receiver context.
        let mut roots = [
            "scaled",
            "twoCounters",
            "makeCounter",
            "borrowChain",
            "chain",
        ]
        .map(str::to_owned)
        .to_vec();
        if widened {
            roots.push("eitherOr".to_owned());
        }
        for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
            for provider in [Memory::ReferenceCounting, Memory::NoGc] {
                let options = hir::Options {
                    provider,
                    roots: hir::reachable::Roots::Declared(&roots),
                    ..hir::Options::new(backend, hir::EntryUnwind::Terminal)
                };
                let prepared =
                    hir::RawProgram::lower(snapshot, options.entry_files, options.foreign)
                        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
                prepared.check().expect("the counter program verifies");
                let report = prepared.memory.unwrap();
                assert_eq!(report.failure, None);
                let sites: Vec<_> = report
                    .sites
                    .iter()
                    .filter(|site| {
                        site.context == "borrowChain:entry"
                            && site.id.function == "borrowChain"
                            && site.id.storage == hir::memory::Storage::Object
                    })
                    .collect();
                let [site] = sites.as_slice() else {
                    panic!("{backend:?} {provider:?}: {sites:?}");
                };
                assert_eq!(
                    weak_class_has_instances(&report, site, &["recent", "older"]),
                    widened,
                    "{backend:?} {provider:?}: {site:?}"
                );
                assert_eq!(site.home, Home::Frame, "{backend:?} {provider:?}: {site:?}");
                assert!(matches!(
                    site.multiplicity,
                    hir::memory::Multiplicity::One { .. }
                ));
            }
        }
    }
}

#[test]
fn exhausted_budget_has_no_partial_alias_payload_effect_or_home_permission() {
    let prepared = hir::prepare_unverified(
        &snapshot("shared-tail"),
        &hir::Options {
            provider: Memory::NoGc,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::C,
                nts_core::hir::EntryUnwind::Terminal,
            )
        },
    );
    let report = Analysis::with_limits(
        &prepared.program,
        Memory::NoGc,
        Limits {
            work_per_operation: 0,
            ..Limits::default()
        },
    )
    .into_report();
    assert!(
        !report.sites.is_empty(),
        "exhaustion must still inventory candidates"
    );
    assert_eq!(report.failure, Some(Reason::WorkBudget));
    assert!(
        report
            .sites
            .iter()
            .all(|site| site.home == Home::Heap(Reason::WorkBudget))
    );
    assert!(
        report
            .values
            .iter()
            .all(|value| value.aliases == ["unknown:budget"])
    );
    assert!(
        report
            .functions
            .iter()
            .all(|function| function.unknown_effects
                && function.may_change_length
                && function.may_suspend
                && function.may_reenter)
    );
}

#[test]
fn host_gc_never_publishes_native_placement_facts() {
    let snapshot = snapshot("no-escape");
    let options = hir::Options {
        provider: Memory::HostGc,
        ..hir::Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        )
    };
    let prepared = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
    assert!(prepared.memory.is_none());
}

#[test]
fn census_is_the_requested_graphs_sites_and_does_not_change_prepared_hir() {
    let snapshot = snapshot("traversal");
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        ..hir::Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        )
    };
    let normal = hir::prepare_unverified(&snapshot, &options);
    let observed = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
    let report = observed.memory.as_ref().unwrap();
    let before = format!("{:?}", observed.program);
    let census = report.census();
    assert!(!census.sites.is_empty());
    assert_eq!(
        census
            .sites
            .iter()
            .map(|site| site.contexts.len())
            .sum::<usize>(),
        report.sites.len()
    );
    for site in &census.sites {
        for context in &site.contexts {
            let original = report
                .sites
                .iter()
                .find(|row| {
                    row.id.function == site.id.function
                        && row.id.value == site.id.value
                        && row.context_id.0 == context.id
                })
                .unwrap();
            assert_eq!(site.origin.location.file, original.origin.location.file.0);
            assert_eq!(
                site.origin.location.start,
                original.origin.location.span.start
            );
            assert_eq!(context.retention_frontier, original.retention_frontier);
        }
    }
    assert_eq!(
        serde_json::to_string(&census).unwrap(),
        serde_json::to_string(&report.census()).unwrap()
    );
    assert_eq!(before, format!("{:?}", normal.program));
    assert_eq!(before, format!("{:?}", observed.program));
    assert!(
        Analysis::of(&hir::Program::default(), Memory::ReferenceCounting)
            .report()
            .census()
            .sites
            .is_empty()
    );
}

/// A benchmark case as `nts-bench` builds it: an executable rooted at `work`
/// and its module's evaluation, prepared for C under reference counting. A
/// case has no tsconfig of its own, so one is written beside the test's
/// output.
fn benchmark(case: &str) -> (hir::Prepared, hir::Prepared) {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .expect("the repository");
    let out = crate::scratch::ScratchDir::path_in_target(&format!("nts-memory-{case}"));
    std::fs::create_dir_all(&*out).expect("scratch");
    let tsconfig = out.join("tsconfig.json");
    std::fs::write(
        &tsconfig,
        format!(
            r#"{{"extends":"{root}/tsconfig.fixtures.json","include":["{root}/benchmarks/cases/{case}/"]}}"#
        ),
    )
    .expect("written config");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("the case captures");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    prepare_for_bench(&snapshot)
}

fn prepare_for_bench(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
) -> (hir::Prepared, hir::Prepared) {
    let roots = ["work".to_owned(), hir::lower::MODULE_INIT.to_owned()];
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        roots: hir::reachable::Roots::Entry(&roots),
        ..hir::Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        )
    };
    let normal = hir::prepare_unverified(snapshot, &options);
    let observed = hir::RawProgram::lower(snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
    (normal, observed)
}

fn json_parse() -> (hir::Prepared, hir::Prepared) {
    benchmark("json-parse")
}

/// json-parse's allocation sites by the role they play in the parser. The
/// names are this workload's; the compiler publishes only the facts below.
///
/// - `scratch`: dies inside one parse and is not part of its result.
/// - `frame`: a parser frame, kept in the frame stack and reopened per depth.
/// - `result`: part of the value the parse returns.
/// - `keys`: a key list, which a later sibling's frame may take as its template.
/// - `growth`: backing storage grown by a push or an append. A reference
///   slice's elements are part of its result allocation.
/// - `raised`: the error path's objects and messages.
/// - `module`: module constants, held by module slots for the whole run.
/// - `driver`: the benchmark's own input, built once at module evaluation.
const JSON_PARSE_SITES: &[(&str, u32, &str, &str)] = &[
    ("Frame#addKey", 11, "CallResult", "keys"),
    ("Frame#addKey", 17, "CallStorage", "growth"),
    ("Frame#finishedKeys", 11, "CallResult", "keys"),
    ("Frame#open", 7, "Array", "result"),
    ("Frame#open", 13, "Array", "result"),
    ("JsonValue.arrayValue", 3, "Object", "result"),
    ("JsonValue.booleanValue", 3, "Object", "result"),
    ("JsonValue.nullValue", 2, "Object", "result"),
    ("JsonValue.numberValue", 3, "Object", "result"),
    ("JsonValue.objectValue", 5, "Object", "result"),
    ("JsonValue.objectValue", 13, "Array", "scratch"),
    ("JsonValue.objectValue", 15, "Array", "scratch"),
    ("JsonValue.objectValue", 17, "Array", "scratch"),
    ("JsonValue.objectValue", 19, "Array", "scratch"),
    ("JsonValue.objectValue", 21, "Array", "scratch"),
    ("JsonValue.objectValue", 67, "CallResult", "scratch"),
    ("JsonValue.objectValue", 67, "CallStorage", "growth"),
    ("JsonValue.objectValue", 68, "CallStorage", "growth"),
    ("JsonValue.objectValue", 69, "CallStorage", "growth"),
    ("JsonValue.objectValue", 70, "CallStorage", "growth"),
    ("JsonValue.objectValue", 104, "CallResult", "scratch"),
    ("JsonValue.objectValue", 104, "CallStorage", "growth"),
    ("JsonValue.objectValue", 105, "CallStorage", "growth"),
    ("JsonValue.objectValue", 106, "CallStorage", "growth"),
    ("JsonValue.objectValue", 119, "Object", "result"),
    ("JsonValue.objectValue", 128, "Array", "keys"),
    ("JsonValue.objectValue", 130, "Array", "result"),
    ("JsonValue.objectValue", 139, "CallStorage", "growth"),
    ("JsonValue.objectValue", 141, "CallStorage", "growth"),
    ("JsonValue.objectValue", 151, "CallStorage", "growth"),
    ("JsonValue.objectValue", 153, "CallStorage", "growth"),
    ("JsonValue.objectValue", 156, "Object", "result"),
    ("JsonValue.plainObjectValue", 4, "Object", "result"),
    ("JsonValue.stringValue", 3, "Object", "result"),
    ("RangeError@toString", 10, "String", "raised"),
    ("Scanner#describe#into", 8, "CallResult", "raised"),
    ("Scanner#describe#into", 8, "CallStorage", "raised"),
    ("Scanner#describe#into", 11, "String", "raised"),
    ("Scanner#describe#into", 15, "String", "raised"),
    ("Scanner#describe#into", 18, "String", "raised"),
    // The RangeError a refused string throws, made only on its throw path:
    // one per function, which every guard of the function branches to.
    ("Scanner#expectWord", 14, "Object", "raised"),
    ("Scanner#readNumber", 19, "Object", "raised"),
    ("Scanner#readString", 11, "Object", "raised"),
    ("Scanner#readString", 35, "CallResult", "result"),
    ("Scanner#readString", 60, "CallResult", "result"),
    ("Scanner#readString", 85, "CallResult", "result"),
    ("Scanner#readString", 85, "CallStorage", "growth"),
    ("Scanner#readString", 108, "String", "result"),
    ("Scanner#readString", 114, "String", "result"),
    ("Scanner#readString", 120, "String", "result"),
    ("Scanner#readString", 126, "String", "result"),
    ("Scanner#readString", 132, "String", "result"),
    ("Scanner#readString", 138, "String", "result"),
    ("Scanner#readString", 144, "String", "result"),
    ("Scanner#readString", 150, "String", "result"),
    ("Scanner#readString", 195, "CallResult", "result"),
    ("Scanner#readString", 195, "CallStorage", "growth"),
    ("SyntaxError@toString", 10, "String", "raised"),
    ("ascendingByIndex", 3, "Array", "scratch"),
    ("ascendingByIndex", 9, "CallStorage", "growth"),
    ("ascendingByIndex", 15, "Array", "scratch"),
    ("ascendingByIndex", 22, "CallStorage", "growth"),
    ("buildSeen", 2, "CallResult", "scratch"),
    ("buildSeen", 13, "CallResult", "scratch"),
    ("buildSeen", 13, "CallStorage", "growth"),
    ("module#init", 1, "Array", "module"),
    ("module#init", 4, "Array", "module"),
    ("module#init", 7, "Array", "module"),
    ("module#init", 10, "Array", "module"),
    ("module#init", 13, "Array", "module"),
    ("module#init", 16, "Array", "module"),
    ("numberValueOf", 34, "CallResult", "scratch"),
    ("openFrame", 9, "Object", "frame"),
    ("openFrame", 32, "CallStorage", "growth"),
    ("parseJsonText", 1, "Object", "scratch"),
    ("readValue", 2, "Array", "scratch"),
    ("readValue", 75, "Object", "raised"),
    ("readValue", 100, "CallStorage", "growth"),
    ("readValue", 103, "CallStorage", "growth"),
    ("source", 1, "Array", "driver"),
    ("source", 17, "String", "driver"),
    ("source", 29, "Object", "driver"),
    ("source", 58, "CallResult", "driver"),
    ("source", 64, "String", "driver"),
    ("source", 67, "CallStorage", "driver"),
    ("source", 73, "CallResult", "driver"),
    ("source", 80, "String", "driver"),
    ("syntaxError", 2, "Object", "raised"),
    ("syntaxError", 4, "String", "raised"),
    ("syntaxError", 9, "Object", "raised"),
    ("syntaxError", 15, "CallResult", "raised"),
    ("syntaxError", 15, "CallStorage", "raised"),
];

/// A frontier relative to the site's own context and, where the workload has
/// one, the activation named by `anchor` that holds it (json-parse's parse),
/// so the `work` and `work#whole` arrivals read alike. An interval is folded
/// by the frame of the caller it is held in.
fn relative(frontier: &str, own: &str, anchor: Option<&str>) -> String {
    if let Some(label) = frontier.strip_prefix("interval ") {
        let caller = label.rsplit_once(":%").map_or(label, |(caller, _)| caller);
        return format!(
            "interval in {}",
            relative(&format!("frame {caller}"), own, anchor)
        );
    }
    let Some(frame) = frontier.strip_prefix("frame ") else {
        let reason = frontier.trim_start_matches("unknown frontier: ");
        let kind = reason.split(['(', '"']).next().unwrap_or(reason);
        let label = reason
            .split('"')
            .nth(1)
            .map(|label| {
                label
                    .split(" at ")
                    .next()
                    .unwrap_or(label)
                    .split(':')
                    .next()
                    .unwrap_or(label)
                    .to_owned()
            })
            .unwrap_or_default();
        return format!("outside {kind} {label}").trim_end().to_owned();
    };
    let parse = anchor.and_then(|anchor| {
        own.find(anchor).map(|at| {
            own[at + 1..]
                .find('/')
                .map_or(own, |next| &own[..at + 1 + next])
        })
    });
    let caller = parse
        .and_then(|parse| parse.rsplit_once('/'))
        .map(|(caller, _)| caller);
    if frame == own {
        "own".to_owned()
    } else if parse.is_some_and(|parse| frame == parse) {
        "parse".to_owned()
    } else if caller == Some(frame) {
        "caller of the parse".to_owned()
    } else if parse.is_some_and(|parse| frame.starts_with(&format!("{parse}/"))) {
        format!(
            "inside the parse: {}",
            frame.rsplit('/').next().unwrap_or(frame)
        )
    } else if anchor.is_none() && own.rsplit_once('/').is_some_and(|(up, _)| up == frame) {
        "caller".to_owned()
    } else if frame.ends_with(":merged") {
        format!("merged {frame}")
    } else {
        format!("frame {}", frame.rsplit('/').next().unwrap_or(frame))
    }
}

/// A site's holders, with a weak class member's taken from its class (the
/// report publishes those once), each marked whether it came from the class.
fn expanded_holders<'r>(
    report: &'r Report,
    site: &'r hir::memory::Site,
) -> Vec<(&'r hir::memory::Hold, bool)> {
    site.holders
        .iter()
        .flat_map(|hold| match &hold.holder {
            hir::memory::Holder::Class(label) => report
                .class_holders
                .iter()
                .filter(|(class, _)| class == label)
                .flat_map(|(_, holds)| holds.iter().map(|hold| (hold, true)))
                .collect::<Vec<_>>(),
            _ => vec![(hold, false)],
        })
        .collect()
}

fn holder_name(holder: &hir::memory::Holder) -> String {
    match holder {
        hir::memory::Holder::Site { id, .. } => {
            format!("{}%{}:{:?}", id.function, id.value, id.storage)
        }
        hir::memory::Holder::Class(_) => "weak-class".to_owned(),
        hir::memory::Holder::External(label) => {
            if label == "immortal" || label.starts_with("outside:") {
                label.clone()
            } else {
                "external".to_owned()
            }
        }
    }
}

/// Where a site's proof chain starts, with context keys folded.
fn root_text(site: &hir::memory::Site, anchor: Option<&str>) -> String {
    match &site.reached.root {
        hir::memory::Root::Scope(holder) => format!("scope of {}", holder_name(holder)),
        hir::memory::Root::Returned { context } => {
            format!(
                "returned to {}",
                relative(&format!("frame {context}"), &site.context, anchor)
            )
        }
        hir::memory::Root::Outside(label) => {
            format!(
                "outside {}",
                label
                    .split(" at ")
                    .next()
                    .unwrap_or(label)
                    .split(':')
                    .next()
                    .unwrap_or(label)
            )
        }
        hir::memory::Root::Unknown(reason) => format!("unknown {reason:?}"),
        hir::memory::Root::Joined(_) => "weak-class join".to_owned(),
    }
}

/// One line per source site: its role, and every distinct published answer
/// across its contexts, with context keys folded by `relative`.
fn site_table(report: &Report, sites: &[(&str, u32, &str, &str)], anchor: Option<&str>) -> String {
    use std::collections::{BTreeMap, BTreeSet};
    let roles: BTreeMap<_, _> = sites
        .iter()
        .map(|(function, value, storage, role)| ((*function, *value, *storage), *role))
        .collect();
    let mut rows: BTreeMap<(String, u32, String), (u32, BTreeSet<String>)> = BTreeMap::new();
    for site in &report.sites {
        let storage = format!("{:?}", site.id.storage);
        let role = roles
            .get(&(site.id.function.as_str(), site.id.value, storage.as_str()))
            .unwrap_or_else(|| panic!("unmapped site {:?}", site.id));
        let home = match &site.home {
            Home::Heap(reason) => format!(
                "heap {}",
                format!("{reason:?}").split('(').next().unwrap_or("")
            ),
            other => format!("{other:?}"),
        };
        let edge = match &site.reached.edge {
            hir::memory::Edge::Stored(hold) => {
                format!("stored in {} of {}", hold.slot, holder_name(&hold.holder))
            }
            other => format!("{other:?}").to_lowercase(),
        };
        let root = root_text(site, anchor);
        let holders: BTreeSet<_> = expanded_holders(report, site)
            .into_iter()
            .map(|(hold, class)| {
                format!(
                    "{} of {}{}",
                    hold.slot,
                    holder_name(&hold.holder),
                    if class { " (class)" } else { "" }
                )
            })
            .collect();
        let multiplicity = match &site.multiplicity {
            hir::memory::Multiplicity::One { .. } => "one",
            hir::memory::Multiplicity::Bounded { .. } => "bounded",
            hir::memory::Multiplicity::Unbounded { .. } => "unbounded",
        };
        let obligations: BTreeSet<_> = site
            .obligations
            .iter()
            .map(|reason| {
                format!("{reason:?}")
                    .split('(')
                    .next()
                    .unwrap_or("")
                    .to_owned()
            })
            .collect();
        let answer = format!(
            "{home}; frontier {}; {multiplicity}; {edge}; {root}; holders {holders:?}; obligations {obligations:?}; legacy {:?} {}",
            relative(&site.retention_frontier, &site.context, anchor),
            site.legacy,
            match site.legacy_agreement() {
                hir::memory::LegacyAgreement::Conservative(reason) => format!(
                    "conservative {}",
                    format!("{reason:?}").split('(').next().unwrap_or("")
                ),
                other => format!("{other:?}").to_lowercase(),
            },
        );
        let row = rows
            .entry((site.id.function.clone(), site.id.value, storage.clone()))
            .or_insert_with(|| (site.origin.location.span.start, BTreeSet::new()));
        row.1.insert(format!("{role}\t{answer}"));
    }
    let mut out = String::new();
    for ((function, value, storage), (start, answers)) in rows {
        for answer in answers {
            let (role, answer) = answer.split_once('\t').unwrap();
            let _ = std::fmt::Write::write_fmt(
                &mut out,
                format_args!("{role}\t{function}\t%{value}\t{storage}\t@{start}\t{answer}\n"),
            );
        }
    }
    out
}

/// Every json-parse site has a home and a proof, or a named failure: each
/// maps to an emitted variant, plays one named role, and publishes the same
/// answer three times. Normal preparation runs no solver and the observed
/// preparation is the same program.
#[test]
fn json_parse_sites_each_have_a_home_and_a_proof_or_a_named_failure() {
    let (normal, baseline) = json_parse();
    assert!(normal.memory.is_none());
    assert_eq!(
        format!("{:?}", normal.program),
        format!("{:?}", baseline.program),
        "the memory report changes no prepared operation"
    );
    let report = baseline.memory.as_ref().expect("requested report");
    assert!(report.failure.is_none(), "{:?}", report.failure);
    let mut seen = std::collections::BTreeSet::new();
    for site in &report.sites {
        assert!(
            !site.legacy.is_empty() && site.legacy_unknown.is_none(),
            "unmapped: {site:?}"
        );
        assert!(
            !matches!(
                site.legacy_agreement(),
                hir::memory::LegacyAgreement::Unmapped(_)
            ),
            "{site:?}"
        );
        match &site.home {
            Home::Heap(reason) => assert_eq!(site.obligations.first(), Some(reason), "{site:?}"),
            _ => assert!(site.obligations.is_empty(), "{site:?}"),
        }
        seen.insert((
            site.id.function.clone(),
            site.id.value,
            format!("{:?}", site.id.storage),
        ));
    }
    let table: std::collections::BTreeSet<_> = JSON_PARSE_SITES
        .iter()
        .map(|(function, value, storage, _)| {
            ((*function).to_owned(), *value, (*storage).to_owned())
        })
        .collect();
    assert_role_proofs(report);
    assert_eq!(seen, table, "every source site has exactly one role");
    let rendered = site_table(report, JSON_PARSE_SITES, Some("/parseJsonText:"));
    print!("{rendered}");
    assert_eq!(
        rendered,
        include_str!("memory_json_parse.tsv"),
        "json-parse's published answers moved"
    );

    let repeated = || {
        let prepared = json_parse().1;
        prepared.memory.expect("requested").render()
    };
    let first = report.render();
    for _ in 0..2 {
        assert_eq!(first, repeated(), "three byte-identical reports");
    }
}

/// The proofs each role owes, beside the table.
fn assert_role_proofs(report: &Report) {
    let contexts = |function: &'static str, value: u32| {
        report
            .sites
            .iter()
            .filter(move |site| site.id.function == function && site.id.value == value)
    };
    for scanner in contexts("parseJsonText", 1) {
        assert_eq!(
            scanner.retention_frontier,
            format!("frame {}", scanner.context)
        );
        assert!(scanner.holders.is_empty(), "nothing holds the scanner");
        assert!(
            matches!(scanner.multiplicity, hir::memory::Multiplicity::One { .. }),
            "the scanner has one instance per parse activation: {scanner:?}"
        );
    }
    for parser in report
        .functions
        .iter()
        .filter(|summary| summary.function == "parseJsonText")
    {
        assert!(!parser.may_reenter && !parser.unknown_effects, "{parser:?}");
    }
    for frames in contexts("readValue", 2) {
        assert_eq!(
            frames.retention_frontier,
            format!("frame {}", frames.context)
        );
    }
    for frame in contexts("openFrame", 9) {
        let stack = frame
            .context
            .rsplit_once('/')
            .expect("readValue's arrival")
            .0;
        assert_eq!(frame.retention_frontier, format!("frame {stack}"));
        assert!(
            frame.holders.iter().all(|hold| hold.slot == "Elements"
                && matches!(&hold.holder, hir::memory::Holder::Site { id, .. } if id.function == "readValue" && id.value == 2)),
            "only the frame stack holds a frame: {:?}",
            frame.holders
        );
    }

    // A key list is held both by a parser frame's template and by a result's
    // keys: the sharing the `keys` role names, which `result` arrays lack.
    let held_by = |site: &hir::memory::Site, field: &str, owner: Option<&str>| {
        expanded_holders(report, site).iter().any(|(hold, _)| {
            hold.slot.contains(&format!("\\\"{field}\\\""))
                && match (&hold.holder, owner) {
                    (hir::memory::Holder::Site { id, .. }, Some(owner)) => id.function == owner,
                    (hir::memory::Holder::Class(_), None) => true,
                    _ => false,
                }
        })
    };
    for (function, value, storage, role) in JSON_PARSE_SITES {
        for site in
            contexts(function, *value).filter(|site| format!("{:?}", site.id.storage) == *storage)
        {
            match *role {
                "keys" => assert!(
                    held_by(site, "template", Some("openFrame")) && held_by(site, "keys", None),
                    "{site:?}"
                ),
                "result" if *storage == "Array" => {
                    assert!(!held_by(site, "template", Some("openFrame")), "{site:?}");
                }
                _ => {}
            }
        }
    }
}

/// The controls for json-parse's result and key-list roles: `traversal`'s
/// chain head is returned and nothing else holds it, so it is held for one
/// arrival of its call, while `shared-tail`'s is held by both of its caller's
/// heads, for their frame.
#[test]
fn a_returned_chain_is_held_by_its_links_and_a_shared_tail_by_both_heads() {
    for (case, heads) in [("traversal", 0), ("shared-tail", 2)] {
        let snapshot = snapshot(case);
        let options = hir::Options {
            provider: Memory::ReferenceCounting,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::C,
                nts_core::hir::EntryUnwind::Terminal,
            )
        };
        let prepared = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
            .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
        let report = prepared.memory.as_ref().expect("requested report");
        let head = report
            .sites
            .iter()
            .find(|site| site.id.function == "chain" && site.id.value == 1)
            .expect("the chain's head");
        if heads == 0 {
            // Only the walk reads the list: it is held for one arrival of
            // `chain`'s call, and the proof starts where it was returned.
            assert_eq!(head.retention_frontier, "interval work:entry:%3", "{case}");
            assert!(
                matches!(&head.reached.root, hir::memory::Root::Returned { context } if context.ends_with("/chain:%3")),
                "{case}: {:?}",
                head.reached
            );
        } else {
            // `work`'s own heads hold the shared list, so it lives as long
            // as they do: the proof starts at a head's scope.
            assert_eq!(head.retention_frontier, "frame work:entry", "{case}");
            assert!(
                matches!(&head.reached.edge, hir::memory::Edge::Stored(hold) if hold.slot.contains("next"))
                    && matches!(&head.reached.root, hir::memory::Root::Scope(hir::memory::Holder::Site { id, .. }) if id.function == "work"),
                "{case}: {:?}",
                head.reached
            );
        }
        let holders: Vec<_> = head
            .holders
            .iter()
            .map(|hold| match &hold.holder {
                hir::memory::Holder::Site { id, .. } => (id.function.as_str(), id.value),
                other => panic!("{case}: {other:?}"),
            })
            .collect();
        assert_eq!(
            holders
                .iter()
                .filter(|(function, _)| *function == "work")
                .count(),
            heads,
            "{case}: {holders:?}"
        );
        assert!(
            holders.iter().all(|(function, _)| *function == "work"),
            "{case}: {holders:?}"
        );
    }
}

/// tree-teardown's allocation sites by the role they play in one tree.
///
/// - `node`: an inner node, holding two subtrees built by the recursive calls.
/// - `leaf`: a node at depth zero, with no children.
const TREE_TEARDOWN_SITES: &[(&str, u32, &str, &str)] = &[
    ("build", 4, "Object", "leaf"),
    ("build", 8, "Object", "node"),
];

/// A builder's tree: one arrival of the call that builds it in its caller
/// holds it, so its frontier is that interval. Inside the arrival its
/// instances overlap without bound (the builder recurses), but no arrival's
/// tree survives into the next. Only its own nodes' children hold a node, and
/// a reset at the interval's end still owes the collector's roots
/// (`RuntimeRootContract`) and a bound on what one tree holds
/// (`RepeatedInstances`), so its home is the heap, by name.
fn assert_tree_proof(report: &Report, site: &hir::memory::Site) {
    let owner = site
        .candidate_owner
        .as_deref()
        .expect("the builder has a caller");
    assert_eq!(
        site.retention_frontier,
        format!("interval {owner}"),
        "{site:?}"
    );
    assert_eq!(
        site.home,
        Home::Heap(Reason::OutlivesFrame(owner.to_owned())),
        "{site:?}"
    );
    assert_eq!(
        site.obligations,
        [
            Reason::OutlivesFrame(owner.to_owned()),
            Reason::RepeatedInstances,
            Reason::RuntimeRootContract
        ],
        "{site:?}"
    );
    let hir::memory::Multiplicity::Unbounded { witness } = &site.multiplicity else {
        panic!("one tree has many nodes: {site:?}");
    };
    assert!(
        witness.contains("is a recursive, reentrant or merged activation")
            && !witness.contains("reached more than once"),
        "only the builder's own recursion repeats within one arrival: {witness}"
    );
    assert!(
        matches!(&site.reached.root, hir::memory::Root::Returned { context } if *context == site.context),
        "{:?}",
        site.reached
    );
    assert!(
        site.holders.iter().all(|hold| {
            (hold.slot.contains("\\\"left\\\"") || hold.slot.contains("\\\"right\\\""))
                && matches!(&hold.holder, hir::memory::Holder::Site { id, context }
                    if id.function == "build" && id.value == 8 && *context == site.context_id)
        }) && !site.holders.is_empty(),
        "only a node of the same tree holds a node: {:?}",
        site.holders
    );
    let frontier = report
        .frontiers
        .iter()
        .find(|frontier| frontier.owner == owner)
        .expect("the interval's frontier");
    assert!(frontier.ends.is_ok(), "{frontier:?}");
    assert_eq!(
        frontier.interval,
        Ok(()),
        "everything the call returns is held for one arrival: {frontier:?}"
    );
}

/// Every tree-teardown site has a home and a proof, or a named failure: each
/// maps to an emitted variant, plays one named role, and publishes the same
/// answer three times. Normal preparation runs no solver and the observed
/// preparation is the same program.
#[test]
fn tree_teardown_sites_are_held_for_one_arrival_of_their_builder() {
    let (normal, baseline) = benchmark("tree-teardown");
    assert!(normal.memory.is_none());
    assert_eq!(
        format!("{:?}", normal.program),
        format!("{:?}", baseline.program),
        "the memory report changes no prepared operation"
    );
    let report = baseline.memory.as_ref().expect("requested report");
    assert!(report.failure.is_none(), "{:?}", report.failure);
    let mut seen = std::collections::BTreeSet::new();
    for site in &report.sites {
        assert!(
            !site.legacy.is_empty() && site.legacy_unknown.is_none(),
            "unmapped: {site:?}"
        );
        // Today's placement serves the builder's call with a call region;
        // this proof keeps the tree on the heap, by name, until a reset can
        // discharge the collector's roots and bound one tree's bytes.
        assert_eq!(site.legacy, ["call-region"], "{site:?}");
        assert!(
            matches!(
                site.legacy_agreement(),
                hir::memory::LegacyAgreement::Conservative(Reason::OutlivesFrame(_))
            ),
            "{site:?}"
        );
        assert_tree_proof(report, site);
        seen.insert((
            site.id.function.clone(),
            site.id.value,
            format!("{:?}", site.id.storage),
        ));
    }
    let table: std::collections::BTreeSet<_> = TREE_TEARDOWN_SITES
        .iter()
        .map(|(function, value, storage, _)| {
            ((*function).to_owned(), *value, (*storage).to_owned())
        })
        .collect();
    assert_eq!(seen, table, "every source site has exactly one role");
    let rendered = site_table(report, TREE_TEARDOWN_SITES, None);
    print!("{rendered}");
    assert_eq!(
        rendered,
        include_str!("memory_tree_teardown.tsv"),
        "tree-teardown's published answers moved"
    );
    let first = report.render();
    for _ in 0..2 {
        let repeated = benchmark("tree-teardown").1;
        assert_eq!(
            first,
            repeated.memory.expect("requested").render(),
            "three byte-identical reports"
        );
    }
}

/// The builder fixture's sites, in each of its contexts.
fn builder_sites(case: &str) -> (hir::Prepared, Vec<hir::memory::Site>) {
    let (normal, observed) = prepare_for_bench(&snapshot(case));
    assert_eq!(
        format!("{:?}", normal.program),
        format!("{:?}", observed.program),
        "{case}: the memory report changes no prepared operation"
    );
    let report = observed.memory.as_ref().expect("requested report");
    assert!(report.failure.is_none(), "{case}: {:?}", report.failure);
    let sites: Vec<_> = report
        .sites
        .iter()
        .filter(|site| site.id.function == "build")
        .cloned()
        .collect();
    assert_eq!(sites.len(), 4, "{case}: two sites in two arrivals");
    (observed, sites)
}

/// The fixture and its control differ in one statement: the control also
/// keeps each round's tree in an array that outlives the round. The fixture's
/// trees are held for one arrival of `build`; the control's are held by the
/// array, for the whole of `work`, and its trees overlap across rounds.
#[test]
fn a_tree_builder_site_is_proved_and_a_kept_tree_is_not() {
    let (prepared, proved) = builder_sites("a-tree-builder-site-is-proved");
    let report = prepared.memory.as_ref().expect("requested report");
    for site in &proved {
        assert_tree_proof(report, site);
    }
    let (prepared, kept) = builder_sites("a-tree-builder-site-is-proved-control");
    // The call's scope still ends after its last local read, but the trees
    // it returns are not held for it: the row names the kept array.
    let report = prepared.memory.as_ref().expect("requested report");
    let rows: Vec<_> = report
        .frontiers
        .iter()
        .filter(|frontier| {
            kept.iter()
                .any(|site| site.candidate_owner.as_deref() == Some(frontier.owner.as_str()))
        })
        .collect();
    assert_eq!(rows.len(), 2, "{:?}", report.frontiers);
    for row in rows {
        assert!(row.ends.is_ok(), "{row:?}");
        assert!(
            matches!(&row.interval, Err(why) if why.contains("is held for frame") && why.contains("stored in Elements of work")),
            "{row:?}"
        );
    }
    for site in &kept {
        let caller = site.context.rsplit_once('/').expect("build's caller").0;
        assert_eq!(
            site.retention_frontier,
            format!("frame {caller}"),
            "{site:?}"
        );
        let hir::memory::Multiplicity::Unbounded { witness } = &site.multiplicity else {
            panic!("{site:?}");
        };
        assert!(
            witness.contains("reached more than once in one activation of its caller"),
            "the rounds' trees overlap: {witness}"
        );
        assert!(
            site.holders.iter().any(|hold| hold.slot == "Elements"
                && matches!(&hold.holder, hir::memory::Holder::Site { id, .. }
                    if id.function.starts_with("work") && id.storage == hir::memory::Storage::Array)),
            "the kept array holds the trees: {:?}",
            site.holders
        );
    }
}

/// A workload written beside the test's output, prepared as `nts-bench` does.
fn inline(name: &str, source: &str) -> Report {
    inline_for(name, source, Memory::ReferenceCounting)
}

/// `inline` in one build mode: the report a placement in that mode reads.
fn inline_for(name: &str, source: &str, provider: Memory) -> Report {
    let report = inline_prepared(name, source, provider, hir::backend::Backend::C)
        .memory
        .expect("requested report");
    assert!(report.failure.is_none(), "{name}: {:?}", report.failure);
    report
}

fn assert_merged_planner_home(prepared: &hir::Prepared, frame: bool) -> &hir::memory::Site {
    prepared.check().expect("the planner verifies");
    let report = prepared.memory.as_ref().expect("requested report");
    assert!(report.failure.is_none(), "{:?}", report.failure);
    let sites: Vec<_> = report
        .sites
        .iter()
        .filter(|site| {
            site.id.function == "execute" && site.id.storage == hir::memory::Storage::Object
        })
        .collect();
    let dedicated = Limits::default().contexts_per_function;
    assert_eq!(sites.len(), dedicated + 1);
    let site = sites
        .into_iter()
        .find(|site| report.context(site.context_id).unwrap().merged)
        .expect("arrivals exceeded the context limit");
    let entry = report
        .context_views()
        .find(|context| context.root && context.function == "work")
        .expect("work has an entry context");
    let work = prepared
        .program
        .funcs
        .iter()
        .find(|f| f.name == "work")
        .unwrap();
    let calls: Vec<_> = work
        .blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .filter(|&op| {
            matches!(&work.value(op).kind, hir::OpKind::Call {
                callee: hir::Callee::Direct(target), ..
            } if target == "execute")
        })
        .collect();
    assert_eq!(
        calls.len(),
        dedicated + 2,
        "two calls exceed the context limit"
    );
    let merged_calls: Vec<_> = report
        .context_arrivals()
        .filter(|arrival| arrival.parent == entry.id && arrival.child == site.context_id)
        .map(|arrival| arrival.operation)
        .collect();
    assert_eq!(merged_calls.len(), 2);
    assert!(
        calls[dedicated..]
            .iter()
            .all(|op| merged_calls.contains(op))
    );
    if frame {
        assert_eq!(site.home, Home::Frame, "{site:?}");
    } else {
        assert!(matches!(site.home, Home::Heap(_)), "{site:?}");
    }

    let execute = prepared
        .program
        .funcs
        .iter()
        .find(|function| function.name == site.id.function)
        .expect("the planner body was emitted");
    assert!(
        matches!(
            execute.value(hir::ValueId(site.id.value)).kind,
            hir::OpKind::ObjectNew { frame: actual, .. } if actual == frame
        ),
        "{site:?}"
    );
    site
}

#[test]
fn a_merged_planner_context_frames_scratch_until_an_override_publishes_it() {
    for (fixture, frame) in [
        ("a-virtual-callback-in-a-planner-loop-keeps-its-frame", true),
        (
            "a-virtual-callback-in-a-planner-loop-keeps-its-frame-control",
            false,
        ),
    ] {
        let snapshot = snapshot(fixture);
        for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
            let prepared = prepare_memory_snapshot(&snapshot, Memory::ReferenceCounting, backend);
            let site = assert_merged_planner_home(&prepared, frame);
            let execute = prepared
                .program
                .funcs
                .iter()
                .find(|function| function.name == site.id.function)
                .unwrap();
            assert!(
                execute
                    .blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .any(|&op| {
                        matches!(
                            execute.value(op).kind,
                            hir::OpKind::Call {
                                callee: hir::Callee::Virtual { .. },
                                ..
                            }
                        )
                    }),
                "the planner must still make a virtual call"
            );
            if !frame {
                assert!(
                    site.obligations.iter().any(|reason| {
                        matches!(reason, Reason::Outside(place) if place.starts_with("module slot "))
                    }),
                    "{site:?}"
                );
            }
        }
    }
}

#[test]
fn the_second_merged_arrival_can_publish_scratch_through_its_holder() {
    for (last_holder, frame) in [("null", true), ("published", false)] {
        let source = format!(
            "{LOOP_BOX}
class Holder {{
  scratch: Box | null = null;
}}
const published = new Holder();

function read(scratch: Box, n: number): number {{
  let total = 0;
  for (let i = 0; i < n; i++) total += scratch.value + (i & 1);
  return total;
}}

function execute(n: number, holder: Holder | null): number {{
  const scratch = new Box(n);
  if (holder !== null) holder.scratch = scratch;
  return read(scratch, 2 + (n & 1));
}}

export function work(n: number): number {{
  const total = execute(n, null) + execute(n + 1, null) + execute(n + 2, null)
    + execute(n + 3, null) + execute(n + 4, null) + execute(n + 5, {last_holder});
  const seen = published.scratch;
  published.scratch = null;
  return total + (seen === null ? 0 : seen.value);
}}
"
        );
        let snapshot = inline_snapshot("merged-planner-holder", &source);
        for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
            let prepared = prepare_memory_snapshot(&snapshot, Memory::NoGc, backend);
            let site = assert_merged_planner_home(&prepared, frame);
            if !frame {
                assert!(site.obligations.iter().any(|reason| {
                    matches!(reason, Reason::Outside(place) if place.starts_with("module slot "))
                }), "{site:?}");
                let report = prepared.memory.as_ref().unwrap();
                for dedicated in report.sites.iter().filter(|candidate| {
                    candidate.id == site.id && candidate.context_id != site.context_id
                }) {
                    assert_eq!(dedicated.home, Home::Frame, "{dedicated:?}");
                }
            }
        }
    }
}

#[test]
fn a_merged_planner_context_keeps_a_site_with_an_older_live_instance_on_the_heap() {
    let source = format!(
        "{LOOP_BOX}
function execute(n: number): number {{
  let last: Box | null = null;
  let total = 0;
  for (let i = 0; i < n; i++) {{
    const made = new Box(i);
    if (last !== null) total += last.value;
    last = made;
  }}
  return total;
}}

export function work(n: number): number {{
  return execute(n) + execute(n + 1) + execute(n + 2)
    + execute(n + 3) + execute(n + 4) + execute(n + 5);
}}
"
    );
    let snapshot = inline_snapshot("merged-planner-overlap", &source);
    for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
        let prepared = prepare_memory_snapshot(&snapshot, Memory::NoGc, backend);
        let site = assert_merged_planner_home(&prepared, false);
        assert_eq!(site.retention_frontier, format!("frame {}", site.context));
        assert!(
            site.obligations.contains(&Reason::RepeatedInstances),
            "{site:?}"
        );
    }
}

const ACTIVATION_WALK: &str = r"
class Item {
    next: Item | null = null;
    value: number;
    constructor(value: number) { this.value = value; }
}
function walk(depth: number, incoming: Item | null): number {
    if (depth <= 0) return incoming === null ? 0 : incoming.value;
    const node = new Item(depth);
    // store
    return walk(depth - 1, node) + (incoming === null ? 0 : incoming.value);
}
export function work(depth: number): number { return walk(depth, null); }
";

#[test]
fn a_widened_recursive_site_needs_an_own_frame_and_no_incoming_slot_hold() {
    let source = ACTIVATION_WALK
        .replace(
            "function walk(",
            "let kept: Item | null = null;\nfunction walk(",
        )
        .replace(
            "// store",
            "const other = new Item(depth + 1);\n    // store",
        )
        .replace(
            "walk(depth - 1, node)",
            "walk(depth - 1, depth % 2 === 0 ? node : other)",
        );
    for (name, store) in [
        ("local", ""),
        ("incoming", "if (incoming !== null) incoming.next = node;"),
        ("published", "kept = other;"),
    ] {
        let source = source.replace("// store", store);
        let snapshot = inline_snapshot(name, &source);
        let program = hir::lower::lower(&snapshot).program;
        for provider in [Memory::ReferenceCounting, Memory::NoGc] {
            let report = Analysis::with_limits(
                &program,
                provider,
                Limits {
                    aliases_per_value: 1,
                    ..Limits::default()
                },
            )
            .into_report();
            assert_eq!(report.failure, None);
            for site in made_at(&report, &source, "const node = new Item") {
                assert!(
                    weak_class_has_instances(&report, site, &["recent", "older"]),
                    "{site:?}"
                );
                match name {
                    "local" => {
                        assert_eq!(site.home, Home::Frame, "{site:?}");
                        assert!(
                            matches!(&site.multiplicity,
                            hir::memory::Multiplicity::One { witness }
                            if witness.contains("no incoming object reaches")),
                            "{site:?}"
                        );
                    }
                    "incoming" => {
                        assert_eq!(site.retention_frontier, format!("frame {}", site.context));
                        assert_eq!(site.home, Home::Heap(Reason::RepeatedInstances), "{site:?}");
                    }
                    "published" => {
                        assert!(
                            matches!(site.home, Home::Heap(Reason::Outside(_))),
                            "{site:?}"
                        );
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
}

#[test]
fn a_widened_loop_site_needs_absence_from_live_holding_slots() {
    let source = r"
class Item {
    value: number;
    constructor(value: number) { this.value = value; }
}
class Holder { value: Item | null = null; }
export function work(n: number): number {
    const holder = new Holder();
    let total = 0;
    for (let i = 0; i < n; i++) {
        const made = new Item(i);
        const other = new Item(i + 1);
        const chosen = i % 2 === 0 ? made : other;
        if (holder.value !== null) total += holder.value.value;
        total += chosen.value;
        // store
    }
    return total;
}
";
    for (name, store) in [("local-loop", ""), ("held-loop", "holder.value = chosen;")] {
        let source = source.replace("// store", store);
        let snapshot = inline_snapshot(name, &source);
        let program = hir::lower::lower(&snapshot).program;
        for provider in [Memory::ReferenceCounting, Memory::NoGc] {
            let report = Analysis::with_limits(
                &program,
                provider,
                Limits {
                    aliases_per_value: 1,
                    ..Limits::default()
                },
            )
            .into_report();
            assert_eq!(report.failure, None);
            for site in made_at(&report, &source, "const made = new Item") {
                assert!(
                    weak_class_has_instances(&report, site, &["recent", "older"]),
                    "{site:?}"
                );
                assert_eq!(site.retention_frontier, format!("frame {}", site.context));
                if store.is_empty() {
                    assert_eq!(site.home, Home::Frame, "{site:?}");
                    assert!(
                        matches!(&site.multiplicity,
                        hir::memory::Multiplicity::One { witness }
                        if witness.contains("live-before values") || witness.contains("loop feedback")),
                        "{site:?}"
                    );
                } else {
                    assert_eq!(site.home, Home::Heap(Reason::RepeatedInstances), "{site:?}");
                }
            }
        }
    }
}

#[test]
fn exhausting_widened_loop_reachability_withholds_reported_frames() {
    use std::fmt::Write as _;

    // Keep each object live until all of this iteration's producers have
    // run. Each later producer has to rule itself out of a growing set of
    // earlier objects, but none of the objects live into another iteration.
    let count = 128;
    let mut source = format!(
        "{LOOP_BOX}\nexport function work(n: number): number {{
           let total = 0;
           for (let i = 0; i < n; i++) {{\n"
    );
    for member in 0..count {
        writeln!(source, "const box{member} = new Box(i + {member});").unwrap();
    }
    for member in 0..count {
        writeln!(source, "total += box{member}.value;").unwrap();
    }
    source.push_str("}\nreturn total;\n}\n");
    let snapshot = inline_snapshot("widened-loop-budget", &source);
    let program = hir::lower::lower(&snapshot).program;
    for provider in [Memory::ReferenceCounting, Memory::NoGc] {
        let limits = Limits {
            aliases_per_value: 1,
            ..Limits::default()
        };
        let complete = Analysis::with_limits(&program, provider, limits).into_report();
        assert_eq!(complete.failure, None);
        assert_eq!(complete.sites.len(), count);
        assert!(complete.sites.iter().all(|site| {
            site.home == Home::Frame && weak_class_has_instances(&complete, site, &["older"])
        }));

        let walk = complete
            .stages
            .iter()
            .position(|(name, _)| name == "loop-instance-proof")
            .expect("the loop proof ran");
        let end: usize = complete.stages[..=walk].iter().map(|(_, work)| work).sum();
        let budget_unit = complete.work_limit / limits.work_per_operation;
        let limited = Analysis::with_limits(
            &program,
            provider,
            Limits {
                work_per_operation: (end - 1) / budget_unit,
                ..limits
            },
        )
        .into_report();
        assert_eq!(limited.stages[..walk], complete.stages[..walk]);
        assert!(limited.stages[walk].1 < complete.stages[walk].1);
        assert_eq!(limited.failure, Some(Reason::WorkBudget));
        assert_eq!(limited.sites.len(), count);
        assert!(
            limited
                .sites
                .iter()
                .all(|site| site.home == Home::Heap(Reason::WorkBudget))
        );
    }
}

fn activation_sites<'a>(report: &'a Report, source: &str) -> Vec<&'a hir::memory::Site> {
    let sites: Vec<_> = report
        .sites
        .iter()
        .filter(|site| {
            let span = site.origin.location.span;
            site.id.storage == hir::memory::Storage::Object
                && source
                    .get(span.start as usize..span.end as usize)
                    .is_some_and(|text| text.starts_with("new Item("))
        })
        .collect();
    assert!(!sites.is_empty(), "{:?}", report.sites);
    sites
}

#[test]
fn recursive_activations_can_lend_a_node_but_cannot_store_it_in_their_incoming_node() {
    let retained =
        ACTIVATION_WALK.replace("// store", "if (incoming !== null) incoming.next = node;");
    for (name, source, local) in [
        ("down-only-recursion", ACTIVATION_WALK, true),
        ("recursion-stores-in-parameter", &retained, false),
    ] {
        let report = inline_for(name, source, Memory::NoGc);
        for site in activation_sites(&report, source) {
            // Both arms have the same frame bound. With the store, a caller
            // in that context can keep the next activation's node.
            assert_eq!(
                site.retention_frontier,
                format!("frame {}", site.context),
                "{site:?}"
            );
            if local {
                assert_eq!(site.home, Home::Frame, "{site:?}");
                let hir::memory::Multiplicity::One { witness } = &site.multiplicity else {
                    panic!("{site:?}");
                };
                assert!(
                    witness
                        .contains("no incoming object reaches an instance through a holding slot"),
                    "{witness}"
                );
            } else {
                assert_eq!(site.home, Home::Heap(Reason::RepeatedInstances), "{site:?}");
                assert!(matches!(
                    site.multiplicity,
                    hir::memory::Multiplicity::Unbounded { .. }
                ));
            }
        }
    }
}

#[test]
fn a_recursive_caller_can_retain_a_node_through_a_captured_object() {
    let source = r"
class Item {
    next: Item | null = null;
    value: number;
    constructor(value: number) { this.value = value; }
}
function forNode(node: Item | null): () => Item | null { return () => node; }
function walk(depth: number, incoming: () => Item | null): number {
    if (depth <= 0) return 0;
    const node = new Item(depth);
    const parent = incoming();
    if (parent !== null) parent.next = node;
    return walk(depth - 1, forNode(node)) + node.value;
}
export function work(depth: number): number { return walk(depth, forNode(null)); }
";
    let report = inline_for("recursion-stores-through-capture", source, Memory::NoGc);
    for site in activation_sites(&report, source) {
        assert_eq!(
            site.retention_frontier,
            format!("frame {}", site.context),
            "{site:?}"
        );
        assert_eq!(site.home, Home::Heap(Reason::RepeatedInstances), "{site:?}");
        assert!(matches!(
            site.multiplicity,
            hir::memory::Multiplicity::Unbounded { .. }
        ));
    }
}

#[test]
fn a_closure_reentering_a_caller_can_keep_the_new_node_in_its_incoming_object() {
    let source = r"
class Item {
    next: Item | null = null;
    value: number;
    constructor(value: number) { this.value = value; }
}
type Again = (n: number, item: Item, route: Route) => number;
class Route { callback!: Again; }
function put(route: Route, callback: Again): void { route.callback = callback; }
function read(route: Route): Again { return route.callback; }
function walk(depth: number, incoming: Item | null, route: Route): number {
    if (depth <= 0) return incoming === null ? 0 : incoming.value;
    const node = new Item(depth);
    if (incoming !== null) incoming.next = node;
    return read(route)(depth - 1, node, route);
}
export function work(depth: number): number {
    const route = new Route();
    put(route, (n, item, same) => walk(n, item, same));
    return walk(depth, null, route);
}
";
    for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
        let prepared = inline_prepared("reentry-through-closure", source, Memory::NoGc, backend);
        prepared.check().expect("the recursive closure verifies");
        let walk = prepared
            .program
            .funcs
            .iter()
            .find(|f| f.name == "walk")
            .unwrap();
        let dispatch = walk
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .copied()
            .find(|&id| {
                matches!(
                    walk.value(id).kind,
                    hir::OpKind::Call {
                        callee: hir::Callee::Closure { .. },
                        ..
                    }
                )
            })
            .expect("walk still dispatches through the stored closure");
        let report = prepared.memory.unwrap();
        assert!(
            report.failure.is_none(),
            "{backend:?}: {:?}",
            report.failure
        );
        for site in activation_sites(&report, source) {
            let callback = report
                .context_arrivals()
                .find(|arrival| arrival.parent == site.context_id && arrival.operation == dispatch)
                .expect("the analysis followed the closure dispatch");
            assert!(
                report
                    .context_arrivals()
                    .any(|arrival| arrival.parent == callback.child
                        && arrival.child == site.context_id),
                "{site:?}"
            );
            assert_eq!(
                site.retention_frontier,
                format!("frame {}", site.context),
                "{site:?}"
            );
            assert_eq!(site.home, Home::Heap(Reason::RepeatedInstances), "{site:?}");
            assert!(matches!(
                site.multiplicity,
                hir::memory::Multiplicity::Unbounded { .. }
            ));
        }
    }
}

/// A recursive activation's self-cycle keeps one frame instance per
/// activation under counting. Each activation's instance dies before it
/// returns, and frame objects are immortal to the collector (memory.md: "A
/// cycle of frame objects has no buffered member"). The control publishes
/// the node to a module slot, which keeps it on the heap.
#[test]
fn a_recursive_cyclic_site_keeps_one_frame_per_activation_under_counting() {
    let source = r"
let kept: Item | null = null;
class Item {
    next: Item | null = null;
    value: number;
    constructor(value: number) { this.value = value; }
}
function walk(depth: number): number {
    const node = new Item(depth);
    node.next = node;
    // publish
    const below = depth > 0 ? walk(depth - 1) : 0;
    return below + (node.next === null ? 0 : node.next.value);
}
export function work(depth: number): number { return walk(depth) + (kept === null ? 0 : 1); }
";
    let published = source.replace("// publish", "kept = node;");
    for (source, frame) in [(source, true), (published.as_str(), false)] {
        for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
            let prepared = inline_prepared(
                "recursive-buffered-cycle",
                source,
                Memory::ReferenceCounting,
                backend,
            );
            prepared.check().expect("the recursive cycle verifies");
            let report = prepared.memory.unwrap();
            assert!(
                report.failure.is_none(),
                "{backend:?}: {:?}",
                report.failure
            );
            let census = serde_json::to_value(report.census()).unwrap();
            for site in activation_sites(&report, source) {
                let row = census["sites"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|row| {
                        row["id"]["function"] == site.id.function
                            && row["id"]["value"] == site.id.value
                            && row["id"]["storage"] == "object"
                    })
                    .expect("the census includes the recursive producer");
                let context = row["contexts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|context| context["context"] == site.context)
                    .expect("the census includes the allocation context");
                if frame {
                    assert_eq!(context["home"], "frame", "{backend:?}: {context}");
                    assert_eq!(
                        context["multiplicity"]["kind"], "one",
                        "{backend:?}: {context}"
                    );
                    assert_eq!(
                        context["obligations"],
                        serde_json::json!([]),
                        "{backend:?}: {context}"
                    );
                } else {
                    assert_eq!(context["home"], "heap", "{backend:?}: {context}");
                    assert!(
                        context["obligations"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|reason| reason["kind"] == "runtime_root_contract"),
                        "{backend:?}: {context}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_node_thrown_out_of_a_recursive_activation_is_held_by_the_pending_exception() {
    let source = r"
class Item {
    value: number;
    constructor(value: number) { this.value = value; }
}
function walk(depth: number): number {
    if (depth > 0) return 1 + walk(depth - 1);
    throw new Item(depth);
}
export function work(depth: number): number {
    try { return walk(depth); } catch (error) { return (error as Item).value; }
}
";
    let report = inline_for("recursive-activation-throws-node", source, Memory::NoGc);
    for site in activation_sites(&report, source) {
        assert_ne!(
            site.retention_frontier,
            format!("frame {}", site.context),
            "{site:?}"
        );
        assert!(matches!(site.home, Home::Heap(_)), "{site:?}");
    }
}

#[test]
fn a_recursive_async_activation_does_not_get_an_activation_local_proof() {
    let source = r"
class Item {
    value: number;
    constructor(value: number) { this.value = value; }
}
async function walk(depth: number): Promise<number> {
    const node = new Item(depth);
    if (depth > 0) await walk(depth - 1);
    return node.value;
}
export function work(depth: number): Promise<number> { return walk(depth); }
";
    let report = inline_for("recursive-activation-suspends", source, Memory::NoGc);
    for site in activation_sites(&report, source) {
        assert!(matches!(site.home, Home::Heap(_)), "{site:?}");
        assert!(
            !matches!(&site.multiplicity, hir::memory::Multiplicity::One { witness } if witness.contains("no incoming object reaches")),
            "{site:?}"
        );
    }
}

fn inline_prepared(
    name: &str,
    source: &str,
    provider: Memory,
    backend: hir::backend::Backend,
) -> hir::Prepared {
    let snapshot = inline_snapshot(name, source);
    prepare_memory_snapshot(&snapshot, provider, backend)
}

fn prepare_memory_snapshot(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    provider: Memory,
    backend: hir::backend::Backend,
) -> hir::Prepared {
    let roots = ["work".to_owned(), hir::lower::MODULE_INIT.to_owned()];
    let options = hir::Options {
        provider,
        roots: hir::reachable::Roots::Entry(&roots),
        ..hir::Options::new(backend, hir::EntryUnwind::Terminal)
    };
    hir::RawProgram::lower(snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options))
}

fn inline_snapshot(name: &str, source: &str) -> nts_semantic_schema::SemanticSnapshot {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .expect("the repository");
    let out = crate::scratch::ScratchDir::path_in_target(&format!("nts-memory-{name}"));
    std::fs::create_dir_all(out.join("src")).expect("scratch");
    std::fs::write(out.join("src/main.ts"), source).expect("written source");
    let tsconfig = out.join("tsconfig.json");
    std::fs::write(
        &tsconfig,
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","include":["src"]}}"#),
    )
    .expect("written config");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("the source captures");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    snapshot
}

const TREE: &str = "class Tree {
  value: number;
  left: Tree | null;
  right: Tree | null;
  constructor(value: number, left: Tree | null, right: Tree | null) {
    this.value = value;
    this.left = left;
    this.right = right;
  }
}

function build(depth: number): Tree {
  if (depth === 0) return new Tree(1, null, null);
  return new Tree(depth, build(depth - 1), build(depth - 1));
}
";

const RECURSIVE_TREE_SUM: &str = "function sum(tree: Tree): number {
  let total = tree.value;
  if (tree.left !== null) total = total + sum(tree.left);
  if (tree.right !== null) total = total + sum(tree.right);
  return total;
}
";

/// A caller that can suspend holds its callee's result across the
/// suspension in a frame the program does not end: no interval is proved,
/// and the proof names why.
#[test]
fn a_suspending_caller_proves_no_interval() {
    let report = inline(
        "suspending-builder",
        &format!(
            "{TREE}{RECURSIVE_TREE_SUM}
export async function work(n: number): Promise<number> {{
  let total = 0;
  for (let round = 0; round < 4; round++) {{
    const root = build(3 + (n & 1));
    await Promise.resolve(round);
    total = total + sum(root);
  }}
  return total;
}}
"
        ),
    );
    let sites: Vec<_> = report
        .sites
        .iter()
        .filter(|site| site.id.function == "build")
        .collect();
    assert!(
        !sites.is_empty(),
        "{:?}",
        report
            .sites
            .iter()
            .map(|site| (&site.id, &site.context))
            .collect::<Vec<_>>()
    );
    for site in sites {
        assert!(
            !site.retention_frontier.starts_with("interval "),
            "{site:?}"
        );
    }
    let refused: Vec<_> = report
        .frontiers
        .iter()
        .filter(|frontier| frontier.interval == Err("its caller can suspend".to_owned()))
        .collect();
    assert!(
        !refused.is_empty(),
        "the refusal is named: {:?}",
        report.frontiers
    );
}

/// A tree a builder makes without recursing, so its calls cannot overflow
/// the stack.
const SPINE: &str = "class Tree {
  value: number;
  left: Tree | null;
  right: Tree | null;
  constructor(value: number, left: Tree | null, right: Tree | null) {
    this.value = value;
    this.left = left;
    this.right = right;
  }
}

function build(depth: number): Tree {
  let tree = new Tree(0, null, null);
  for (let at = 1; at <= depth; at++) tree = new Tree(at, tree, null);
  return tree;
}
";

// The path holds only directions. Rewalking it from the root keeps tree
// references in locals.
const ITERATIVE_TREE_SUM: &str = "function sum(tree: Tree): number {
  let total = 0;
  let path = \"\";
  while (true) {
    let node: Tree | null = tree;
    for (let i = 0; i < path.length && node !== null; i++) {
      node = path[i] === \"L\" ? node.left : node.right;
    }
    if (node !== null) {
      total = total + node.value;
      path = path + \"L\";
    } else {
      while (path.endsWith(\"R\")) path = path.slice(0, -1);
      if (path.length === 0) return total;
      path = path.slice(0, -1) + \"R\";
    }
  }
}
";

/// `risky`, which builds a tree and throws once it is deep, and the loop
/// that catches it: the handler is `handler`, the thrown value `thrown`.
fn thrown_builder(tree: &str, reader: &str, thrown: &str, handler: &str) -> String {
    format!(
        "{tree}{reader}
class Thrown {{
  tree: Tree;
  constructor(tree: Tree) {{
    this.tree = tree;
  }}
}}

function risky(depth: number): Tree {{
  const tree = build(depth);
  if (depth > 2) throw {thrown};
  return tree;
}}

export function work(n: number): number {{
  let total = 0;
  for (let round = 0; round < 4; round++) {{
    try {{
      total = total + sum(risky((round + n) & 3));
    }} catch (e) {{
      {handler}
    }}
  }}
  return total;
}}
"
    )
}

/// A callee that throws after building ends its arrival at the unwinding.
/// Where the thrown value carries the tree into the caller's handler, the
/// tree is not claimed to die within the call's interval: the handler reads
/// it after the call. Where it does not, the tree dies on the throw path and
/// is held for the call's interval. The builder does not recurse, so its
/// calls raise nothing of their own (a recursive one, below, can raise a
/// stack overflow).
#[test]
fn a_tree_thrown_into_the_callers_handler_is_not_held_for_the_call() {
    for (name, thrown, handler) in [
        (
            "thrown-builder-dropped",
            "new Error(\"deep\")",
            "total = total + 1;",
        ),
        (
            "thrown-builder-carried",
            "new Thrown(tree)",
            "if (e instanceof Thrown) total = total + sum(e.tree);",
        ),
    ] {
        let report = inline(
            name,
            &thrown_builder(SPINE, ITERATIVE_TREE_SUM, thrown, handler),
        );
        let sites: Vec<_> = report
            .sites
            .iter()
            .filter(|site| site.id.function == "build")
            .collect();
        assert!(!sites.is_empty(), "{name}");
        for site in sites {
            if name.ends_with("carried") {
                // The raise is an unsealed outcome that carries the tree: no
                // scope is proved at all.
                assert!(
                    site.retention_frontier
                        .starts_with("unknown frontier: MissingOutcome("),
                    "{name}: {site:?}"
                );
            } else {
                // The tree is dead on the throw path, so `risky`'s returning
                // path alone keeps it, for one arrival of its call.
                assert_risky_call_interval(site);
            }
        }
    }
}

fn assert_risky_call_interval(site: &hir::memory::Site) {
    let (caller, arrival) = site
        .context
        .rsplit_once("/risky@raises:%")
        .expect("risky's arrival");
    let call = arrival.split('/').next().expect("risky's call");
    assert_eq!(
        site.retention_frontier,
        format!("interval {caller}:%{call}"),
        "{site:?}"
    );
}

/// The first subtree dies if the second recursive call overflows. As on
/// `risky`'s own throw path, only a normal completion keeps the tree, for
/// one arrival of `risky`'s call.
#[test]
fn a_recursive_builders_tree_is_held_for_its_own_raise() {
    let source = thrown_builder(
        TREE,
        ITERATIVE_TREE_SUM,
        "new Error(\"deep\")",
        "total = total + 1;",
    );
    let report = inline("thrown-recursive-builder-dropped", &source);
    for site in recursive_builder_nodes(&report, &source) {
        assert_risky_call_interval(site);
    }
}

/// A stack overflow still raises, but its payload cannot hold the subtree
/// handed to the recursive call. The tree keeps the iterative reader's interval.
#[test]
fn a_recursive_reader_holds_the_builders_tree_for_the_call_interval() {
    let source = thrown_builder(
        TREE,
        RECURSIVE_TREE_SUM,
        "new Error(\"deep\")",
        "total = total + 1;",
    );
    let report = inline("thrown-recursive-builder-and-reader", &source);
    for site in recursive_builder_nodes(&report, &source) {
        assert_risky_call_interval(site);
    }
    assert!(
        report.outcomes.iter().any(|outcome| {
            outcome.function == "sum@raises"
                && outcome.reason == "unsealed body outcome: sum@raises"
                && outcome.raised_target.is_some()
                && outcome.live.is_empty()
        }),
        "the recursive call still has a raised outcome: {:?}",
        report.outcomes
    );
}

#[test]
fn a_recursive_reader_can_raise_a_fresh_error_without_holding_its_subtree() {
    check_recursive_reader_error("recursive-reader-fresh-error", "");
}

#[test]
fn a_recursive_reader_can_store_its_subtree_in_the_thrown_error() {
    check_recursive_reader_error("recursive-reader-error-holds-tree", "error.tree = tree;");
}

fn check_recursive_reader_error(name: &str, store: &str) {
    let reader = format!(
        "class ReadError {{ tree: Tree | null = null; }}\n{}",
        RECURSIVE_TREE_SUM.replace(
            "  let total = tree.value;",
            &format!(
                "  if (tree.value === 2) {{
    const error = new ReadError();
    {store}
    throw error;
  }}
  let total = tree.value;"
            )
        )
    );
    let source = thrown_builder(TREE, &reader, "new Error(\"deep\")", "total = total + 1;");
    let report = inline(name, &source);
    for site in recursive_builder_nodes(&report, &source) {
        if store.is_empty() {
            assert_risky_call_interval(site);
        } else {
            assert!(
                site.retention_frontier
                    .starts_with("unknown frontier: MissingOutcome("),
                "{site:?}"
            );
        }
    }
    assert!(
        report.outcomes.iter().any(|outcome| {
            outcome.function == "sum@raises"
                && outcome.reason == "unsealed body outcome: sum@raises"
                && outcome.raised_target.is_some()
                && outcome.live.is_empty() == store.is_empty()
        }),
        "{name}: {:?}",
        report.outcomes
    );
}

fn recursive_builder_nodes<'a>(report: &'a Report, source: &str) -> Vec<&'a hir::memory::Site> {
    // The nodes, not the overflow's own error, which is a site of the builder
    // too.
    let trees: Vec<_> = report
        .sites
        .iter()
        .filter(|site| site.id.function == "build@raises")
        .filter(|site| {
            let span = site.origin.location.span;
            source
                .get(span.start as usize..span.end as usize)
                .is_some_and(|text| text.starts_with("new Tree("))
        })
        .collect();
    assert!(!trees.is_empty(), "{:?}", report.sites);
    trees
}

#[test]
fn a_tree_read_by_a_raising_calls_handler_is_live_on_the_raise_edge() {
    let report = inline(
        "recursive-builder-handler-read",
        &format!(
            "{TREE}{RECURSIVE_TREE_SUM}
export function work(n: number): number {{
  const tree = new Tree(n, null, null);
  try {{
    return sum(build(n & 3));
  }} catch (e) {{
    return sum(tree);
  }}
}}
"
        ),
    );
    let site = report
        .sites
        .iter()
        .find(|site| site.id.function == "work")
        .expect("the tree allocated by work");
    let outcome = report
        .outcomes
        .iter()
        .find(|outcome| {
            outcome.context == site.context
                && outcome.reason == "unsealed body outcome: build@raises"
        })
        .expect("the recursive builder's outcome");
    assert!(outcome.raised_target.is_some(), "{outcome:?}");
    assert!(outcome.live.contains(&site.id.value), "{outcome:?}");
    assert!(
        site.retention_frontier
            .starts_with("unknown frontier: MissingOutcome("),
        "{site:?}"
    );
}

mod sealed_outcomes {
    use super::*;
    use hir::{
        Absent, Block, Callee, Func, HirType, Layout, ManagedType, Op, OpKind, Param, ParamShape,
        Program, Terminator, ValueId, facts,
    };
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::{Origin, TypeId};

    const CALL: ValueId = ValueId(4);
    const RECEIVER: TypeId = TypeId(hir::SYNTHETIC_CLOSURES);
    const CELL: TypeId = TypeId(hir::SYNTHETIC_CELLS);

    fn origin() -> Origin {
        Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    fn object(ty: TypeId) -> HirType {
        HirType::Managed(ManagedType::Object(ty))
    }

    fn body(name: &str, parameter: Option<HirType>, values: Vec<(HirType, OpKind)>) -> Func {
        Func {
            name: name.into(),
            params: parameter
                .into_iter()
                .map(|ty| Param {
                    name: "receiver".into(),
                    ty,
                    origin: origin(),
                    shape: ParamShape::Ordinary,
                    written: None,
                    known: facts::Facts::TOP,
                })
                .collect(),
            return_type: HirType::Void,
            written_return: None,
            written_return_elements: Vec::new(),
            validation: None,
            result_absent: Absent::Impossible,
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..u32::try_from(values.len()).unwrap())
                    .map(ValueId)
                    .collect(),
                terminator: Terminator::Return(None),
            }],
            values: values
                .into_iter()
                .map(|(ty, kind)| Op {
                    kind,
                    ty,
                    origin: origin(),
                })
                .collect(),
            origin: origin(),
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: hir::ExactArithmetic::default(),
        }
    }

    fn layout(ty: TypeId, methods: Vec<Option<String>>, field: Option<(&str, HirType)>) -> Layout {
        Layout {
            types: vec![ty],
            name: format!("fixture{}", ty.0),
            fields: field
                .into_iter()
                .map(|(name, ty)| hir::Field {
                    name: name.into(),
                    ty,
                    readonly: false,
                    written: None,
                    declared_by: None,
                })
                .collect(),
            methods: (0..)
                .zip(methods)
                .filter_map(|(slot, name)| name.map(|name| (slot, name)))
                .collect(),
            interfaces: Vec::new(),
            base: None,
        }
    }

    fn call(callee: Callee, arg: u32) -> OpKind {
        OpKind::Call {
            callee,
            args: vec![ValueId(arg)],
            frame: None,
        }
    }

    fn virtual_call(slot: u32, declared: &str) -> Callee {
        Callee::Virtual {
            slot,
            declared: declared.into(),
        }
    }

    fn raise_test_with_tree() -> Program {
        let tree = object(RECEIVER);
        let bits = HirType::Int {
            bits: 32,
            signed: true,
        };
        let invoke = |callee| OpKind::Call {
            callee,
            args: Vec::new(),
            frame: None,
        };
        let mut caller = body(
            "caller#init",
            None,
            vec![
                (
                    tree.clone(),
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                ),
                (
                    tree.clone(),
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                ),
                (
                    HirType::Void,
                    OpKind::FieldSet {
                        object: ValueId(0),
                        field: 0,
                        value: ValueId(1),
                    },
                ),
                (HirType::Void, invoke(Callee::Direct("raiser".into()))),
                (bits.clone(), OpKind::ConstInt(0)),
                (bits, invoke(Callee::External("nts_raising".into()))),
                (
                    HirType::Bool,
                    OpKind::Binary {
                        op: hir::BinOp::Ne,
                        lhs: ValueId(5),
                        rhs: ValueId(4),
                    },
                ),
                (
                    tree.clone(),
                    OpKind::FieldGet {
                        object: ValueId(0),
                        field: 0,
                    },
                ),
            ],
        );
        let read = caller.blocks[0].ops.pop().unwrap();
        caller.blocks[0].terminator = Terminator::Branch {
            cond: ValueId(6),
            then_target: hir::BlockId(1),
            then_args: Vec::new(),
            else_target: hir::BlockId(2),
            else_args: Vec::new(),
        };
        caller
            .blocks
            .extend([Vec::new(), vec![read]].map(|ops| Block {
                params: Vec::new(),
                ops,
                terminator: Terminator::Return(None),
            }));
        let raiser = body(
            "raiser",
            None,
            vec![
                (HirType::NUMBER, OpKind::ConstFloat(0.0)),
                (
                    HirType::Erased,
                    OpKind::Erase {
                        value: ValueId(0),
                        absent: Absent::Impossible,
                        slots: Absent::Impossible,
                    },
                ),
                (HirType::Void, call(Callee::External("nts_raise".into()), 1)),
            ],
        );
        Program {
            funcs: vec![caller, raiser],
            layouts: vec![layout(RECEIVER, Vec::new(), Some(("child", tree)))],
            ..Program::default()
        }
    }

    #[test]
    fn an_unrecognized_raise_test_keeps_the_live_before_tree() {
        let mut program = raise_test_with_tree();
        let report = Analysis::of(&program, Memory::ReferenceCounting).into_report();
        let caller_fence = |outcome: &&hir::memory::Outcome| outcome.function == "caller#init";
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let outcome = report
            .outcomes
            .iter()
            .find(caller_fence)
            .expect("the raising call");
        assert_eq!(outcome.raised_target, None);
        assert_eq!(outcome.live, [0]);
        let trees: Vec<_> = report
            .sites
            .iter()
            .filter(|site| site.id.function == "caller#init")
            .collect();
        let [root, child] = trees.as_slice() else {
            panic!("expected the two tree nodes: {trees:?}");
        };
        for site in [root, child] {
            assert!(
                site.retention_frontier
                    .starts_with("unknown frontier: MissingOutcome("),
                "{site:?}"
            );
            assert!(
                site.retention_frontier
                    .ends_with(": unsealed body outcome: raiser\")"),
                "{site:?}"
            );
        }
        assert!(
            report.render().lines().any(|line| {
                line.starts_with("outcome\t\"caller#init\"")
                    && line.contains("liveness=\"live-before (no recognized raise edge)\"")
            }),
            "{outcome:?}"
        );

        // Moving the zero after the poll gives the recognized sequence. The
        // tree is read on the normal edge and contributes no raised roots.
        program.funcs[0].blocks[0].ops.swap(4, 5);
        let control = Analysis::of(&program, Memory::ReferenceCounting).into_report();
        assert!(control.failure.is_none(), "{:?}", control.failure);
        let outcome = control
            .outcomes
            .iter()
            .find(caller_fence)
            .expect("the raising call");
        assert_eq!(outcome.raised_target, Some(1));
        assert!(outcome.live.is_empty(), "{outcome:?}");
    }

    #[test]
    fn a_recursive_components_outcome_keeps_arguments_when_any_member_is_unproved() {
        for (case, extra) in [
            ("closed", None),
            (
                "missing body",
                Some(call(Callee::Direct("unavailable".into()), 0)),
            ),
            ("open dispatch", Some(call(Callee::Closure { slot: 91 }, 0))),
            (
                "unknown producer",
                Some(call(Callee::External("unknown_raise".into()), 0)),
            ),
            (
                "pending exception read",
                Some(OpKind::Call {
                    callee: Callee::External("nts_raise_take".into()),
                    args: Vec::new(),
                    frame: None,
                }),
            ),
        ] {
            let tree = object(RECEIVER);
            let mut program = raise_test_with_tree();
            let caller = &mut program.funcs[0];
            caller.values[3].kind = call(Callee::Direct("raiser".into()), 0);
            caller.blocks[0].ops.swap(4, 5);

            let mut peer = body(
                "peer",
                Some(tree.clone()),
                vec![
                    (tree.clone(), OpKind::Param(0)),
                    (HirType::Void, call(Callee::Direct("raiser".into()), 0)),
                ],
            );
            let raiser = &mut program.funcs[1];
            raiser.params.clone_from(&peer.params);
            raiser.values.extend([
                Op {
                    kind: OpKind::Param(0),
                    ty: tree.clone(),
                    origin: origin(),
                },
                Op {
                    kind: call(Callee::Direct("peer".into()), 3),
                    ty: HirType::Void,
                    origin: origin(),
                },
            ]);
            raiser.blocks.insert(
                0,
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(3), ValueId(4)],
                    terminator: Terminator::Jump {
                        target: hir::BlockId(1),
                        args: Vec::new(),
                    },
                },
            );
            if let Some(kind) = extra {
                let ty = if case == "pending exception read" {
                    HirType::Erased
                } else {
                    HirType::Void
                };
                peer.values.push(Op {
                    kind,
                    ty,
                    origin: origin(),
                });
                peer.blocks[0].ops.push(ValueId(2));
            }
            if case == "missing body" {
                let mut unavailable = body("unavailable", Some(tree), Vec::new());
                unavailable.blocks.clear();
                unavailable.abstract_declaration = true;
                program.funcs.push(unavailable);
            }
            program.funcs.push(peer);
            let report = Analysis::of(&program, Memory::ReferenceCounting).into_report();
            assert!(report.failure.is_none(), "{case}: {:?}", report.failure);
            let outcome = report
                .outcomes
                .iter()
                .find(|outcome| {
                    outcome.function == "caller#init"
                        && outcome.reason == "unsealed body outcome: raiser"
                })
                .expect("the caller's raised outcome");
            assert_eq!(outcome.raised_target, Some(1), "{case}: {outcome:?}");
            let expected: &[u32] = if case == "closed" { &[] } else { &[0] };
            assert_eq!(outcome.live, expected, "{case}: {outcome:?}");
        }
    }

    #[test]
    fn presence_bits_keep_the_receiver_in_its_frame() {
        let presence = |name: &str, receiver, index_or_mask| OpKind::Call {
            callee: Callee::External(name.into()),
            args: vec![ValueId(receiver), ValueId(index_or_mask)],
            frame: None,
        };
        let bits = HirType::Int {
            bits: 32,
            signed: false,
        };
        let mut program = Program {
            funcs: vec![body(
                "optional_property",
                None,
                vec![
                    (
                        object(RECEIVER),
                        OpKind::ObjectNew {
                            frame: false,
                            region: None,
                        },
                    ),
                    (bits.clone(), OpKind::ConstInt(0)),
                    (bits, OpKind::ConstInt(1)),
                    (HirType::Void, presence("nts_presence_init", 0, 2)),
                    (HirType::Void, presence("nts_presence_set", 0, 1)),
                    (HirType::Bool, presence("nts_presence_has", 0, 1)),
                    (HirType::Void, presence("nts_presence_clear", 0, 1)),
                    (
                        HirType::Erased,
                        OpKind::Erase {
                            value: ValueId(0),
                            absent: Absent::Impossible,
                            slots: Absent::Impossible,
                        },
                    ),
                    (HirType::Bool, presence("nts_presence_has_value", 7, 1)),
                ],
            )],
            layouts: vec![layout(
                RECEIVER,
                Vec::new(),
                Some(("maybe", HirType::Erased)),
            )],
            ..Program::default()
        };
        let report = Analysis::of(&program, Memory::ReferenceCounting).into_report();
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let site = report
            .sites
            .iter()
            .find(|site| site.id.value == 0)
            .expect("the receiver's allocation");
        assert_eq!(site.home, Home::Frame, "{site:?}");
        assert_eq!(report.sites.len(), 1, "{:?}", report.sites);
        let [effects] = report.functions.as_slice() else {
            panic!("expected one function: {:?}", report.functions);
        };
        assert_eq!(effects.writes, ["presence bits"]);
        assert!(!effects.unknown_effects, "{effects:?}");

        // An unknown call on the scalar argument alone can reenter this
        // function, even though it never receives the object. A reentry is
        // another activation with its own frame instance, so instances
        // cannot overlap (memory.md, the stack frame row of the homes).
        program.funcs[0].values.last_mut().unwrap().kind = presence("unknown_presence", 1, 1);
        let control = Analysis::of(&program, Memory::ReferenceCounting).into_report();
        assert!(control.failure.is_none(), "{:?}", control.failure);
        assert_eq!(control.sites[0].home, Home::Frame, "{:?}", control.sites);
        assert!(
            control.sites[0]
                .obligations
                .iter()
                .all(|reason| !matches!(reason, Reason::MissingOutcome(_))),
            "{:?}",
            control.sites
        );

        program.funcs[0].values.last_mut().unwrap().kind = presence("unknown_presence", 0, 1);
        let control = Analysis::of(&program, Memory::ReferenceCounting).into_report();
        assert!(control.failure.is_none(), "{:?}", control.failure);
        let site = &control.sites[0];
        assert!(matches!(site.home, Home::Heap(_)), "{site:?}");
        let object = format!("{}:%{}:Object:", site.context, site.id.value);
        // The unsealed outcome can supersede the direct exposure in the
        // final witness. The proof still records the argument going outside.
        assert!(
            control.proofs.iter().any(|proof| {
                proof.object.starts_with(&object)
                    && proof
                        .bound
                        .starts_with("outside Outside(\"unknown_presence at ")
            }),
            "{:?}",
            control.proofs
        );
    }

    #[test]
    fn truthiness_keeps_the_object_in_its_frame() {
        let program = Program {
            funcs: vec![body(
                "object_truthiness",
                None,
                vec![
                    (
                        object(RECEIVER),
                        OpKind::ObjectNew {
                            frame: false,
                            region: None,
                        },
                    ),
                    (
                        HirType::Bool,
                        OpKind::Unary {
                            op: hir::UnOp::Truthy,
                            operand: ValueId(0),
                        },
                    ),
                ],
            )],
            layouts: vec![layout(RECEIVER, Vec::new(), None)],
            ..Program::default()
        };
        let report = Analysis::of(&program, Memory::ReferenceCounting).into_report();
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let [site] = report.sites.as_slice() else {
            panic!("expected one allocation: {:?}", report.sites);
        };
        assert_eq!(site.home, Home::Frame, "{site:?}");
    }

    #[test]
    fn leaf_summary_fences_the_summarized_receiver_erasure() {
        check_leaf_summary_receiver("summarized", "unknown", "read(box)()", true);
    }

    #[test]
    fn leaf_summary_fences_the_inline_receiver_erasure() {
        check_leaf_summary_receiver("inline", "unknown", "(box.value as Fn)()", true);
    }

    #[test]
    fn leaf_summary_keeps_the_typed_receiver_sealed() {
        check_leaf_summary_receiver("typed", "Fn", "read(box)()", false);
    }

    fn check_leaf_summary_receiver(case: &str, field: &str, expression: &str, expects_fence: bool) {
        use hir::backend::Backend;
        let source = format!(
            "type Fn = () => number;
class Box {{ value!: {field}; }}
function put(b: Box, f: Fn) {{ b.value = f; }}
function read(b: Box): Fn {{ return b.value as Fn; }}
export function work(n: number) {{
  const box = new Box();
  const fn: Fn = () => n;
  put(box, fn);
  return {expression};
}}"
        );
        for backend in [Backend::C, Backend::Llvm] {
            for provider in [Memory::NoGc, Memory::ReferenceCounting] {
                let name = format!("leaf-erasure-{case}-{backend:?}-{provider:?}");
                let prepared = inline_prepared(&name, &source, provider, backend);
                prepared.check().expect("the control verifies");
                let body = prepared
                    .program
                    .funcs
                    .iter()
                    .find(|f| f.name == "work")
                    .unwrap();
                let calls: Vec<_> = body
                    .blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .filter_map(|&id| match &body.value(id).kind {
                        OpKind::Call { callee, .. } => Some(callee),
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    calls
                        .iter()
                        .filter(|callee| matches!(callee, Callee::Closure { .. }))
                        .count(),
                    1,
                    "{name}"
                );
                assert!(
                    calls
                        .iter()
                        .any(|callee| matches!(callee, Callee::Direct(target) if target == "put")),
                    "{name}"
                );
                assert_eq!(
                    calls
                        .iter()
                        .any(|callee| matches!(callee, Callee::Direct(target) if target == "read")),
                    case != "inline",
                    "{name}"
                );

                let report = prepared.memory.unwrap();
                assert!(report.failure.is_none(), "{name}: {:?}", report.failure);
                assert!(
                    report
                        .context_views()
                        .all(|c| c.function != "put" && c.function != "read"),
                    "{name}: leaf calls should use summaries"
                );
                let fences: Vec<_> = report
                    .outcomes
                    .iter()
                    .filter(|outcome| {
                        outcome.function == "work"
                            && outcome.reason.starts_with("unsealed call outcome: Closure")
                    })
                    .collect();
                assert_eq!(
                    fences.len(),
                    usize::from(expects_fence),
                    "{name}: {fences:?}"
                );
            }
        }
    }

    fn fixture(callee: Callee) -> Program {
        let external = matches!(callee, Callee::External(_));
        let root = body(
            "root#init",
            None,
            vec![
                (
                    object(CELL),
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                ),
                (
                    object(RECEIVER),
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                ),
                (
                    HirType::Void,
                    OpKind::FieldSet {
                        object: ValueId(1),
                        field: 0,
                        value: ValueId(0),
                    },
                ),
                (HirType::NUMBER, OpKind::ConstInt(1)),
                (
                    if external {
                        HirType::Bool
                    } else {
                        HirType::Void
                    },
                    call(callee, if external { 3 } else { 1 }),
                ),
                (
                    HirType::NUMBER,
                    OpKind::FieldGet {
                        object: ValueId(0),
                        field: 0,
                    },
                ),
            ],
        );
        Program {
            funcs: vec![
                root,
                body(
                    "first",
                    Some(object(RECEIVER)),
                    vec![(object(RECEIVER), OpKind::Param(0))],
                ),
            ],
            layouts: vec![
                layout(
                    RECEIVER,
                    vec![Some("first".into())],
                    Some(("captured", object(CELL))),
                ),
                layout(CELL, Vec::new(), Some(("value", HirType::NUMBER))),
            ],
            ..Program::default()
        }
    }

    fn check(program: &Program, fence_prefix: Option<&str>) {
        check_under(program, Memory::ReferenceCounting, fence_prefix);
    }

    fn check_under(program: &Program, provider: Memory, fence_prefix: Option<&str>) {
        let report = Analysis::of(program, provider).into_report();
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let root = &program.funcs[0].name;
        let outcome = report
            .outcomes
            .iter()
            .find(|row| row.function == *root && row.value == CALL.0);
        let site = report
            .sites
            .iter()
            .find(|row| row.id.function == *root && row.id.value == 0)
            .unwrap();
        let capture = report
            .captures
            .iter()
            .find(|row| row.function == *root && row.capture == 2)
            .unwrap();
        let census = serde_json::to_value(report.census()).unwrap();
        let census_site = census["sites"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"]["function"] == *root && row["id"]["value"] == 0)
            .unwrap();
        let has_census_fence = census_site["contexts"][0]["obligations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason["kind"] == "missing_outcome");
        assert_eq!(has_census_fence, fence_prefix.is_some(), "{census_site}");
        if let Some(prefix) = fence_prefix {
            let outcome = outcome.expect("the open call fences the caller's live binding");
            assert!(outcome.reason.starts_with(prefix), "{outcome:?}");
            assert!(outcome.live.contains(&0), "{outcome:?}");
            assert!(
                site.obligations
                    .iter()
                    .any(|reason| matches!(reason, Reason::MissingOutcome(_))),
                "{site:?}"
            );
            assert!(
                matches!(
                    capture.later_write,
                    hir::memory::LaterWrite::Unknown(Reason::MissingOutcome(_))
                ),
                "{capture:?}"
            );
        } else {
            assert!(outcome.is_none(), "{outcome:?}");
            assert!(
                site.obligations
                    .iter()
                    .all(|reason| !matches!(reason, Reason::MissingOutcome(_))),
                "{site:?}"
            );
            assert!(
                matches!(
                    capture.later_write,
                    hir::memory::LaterWrite::ProvedNone { .. }
                ),
                "{capture:?}"
            );
        }
    }

    fn erase_receiver(root: &mut Func) {
        root.values.extend([
            Op {
                ty: HirType::Erased,
                kind: OpKind::Erase {
                    value: ValueId(1),
                    absent: Absent::Impossible,
                    slots: Absent::Impossible,
                },
                origin: origin(),
            },
            Op {
                ty: object(RECEIVER),
                kind: OpKind::Unerase {
                    value: ValueId(6),
                    failure: None,
                    licence: nts_core::hir::Licence::Proved,
                    slots: Absent::Impossible,
                },
                origin: origin(),
            },
        ]);
        root.blocks[0].ops.splice(4..4, [ValueId(6), ValueId(7)]);
        root.values[CALL.0 as usize].kind = call(Callee::Closure { slot: 0 }, 7);
    }

    #[test]
    fn closure_outcome_requires_a_closed_receiver_and_body_set() {
        let mut program = fixture(Callee::Closure { slot: 0 });
        check(&program, None);

        let mut missing = program.clone();
        missing
            .layouts
            .push(layout(TypeId(8), vec![Some("unavailable".into())], None));
        check(&missing, Some("unsealed call outcome: Closure"));

        erase_receiver(&mut program.funcs[0]);
        check(&program, Some("unsealed call outcome: Closure"));
    }

    #[test]
    fn a_closure_signature_is_not_an_executable_dispatch_row() {
        let mut program = fixture(Callee::Closure { slot: 0 });
        let face = TypeId(8);
        let mut signature = body("signature", Some(object(face)), vec![]);
        signature.abstract_declaration = true;
        signature.blocks.clear();
        program.funcs.push(signature);
        program
            .layouts
            .push(layout(face, vec![Some("signature".into())], None));
        check(&program, None);

        let mut erased = program.clone();
        erase_receiver(&mut erased.funcs[0]);
        check(&erased, Some("unsealed call outcome: Closure"));

        let mut signature_only = program.clone();
        signature_only.layouts[0].methods.clear();
        check(&signature_only, Some("unsealed call outcome: Closure"));

        program.funcs[1].blocks.clear();
        check(&program, Some("unsealed call outcome: Closure"));
    }

    /// The fixture's call, made from an exported entry on its receiver
    /// parameter: an object from outside the program, of static type `ty`.
    fn from_outside(program: &Program, ty: TypeId) -> Program {
        let mut outside = program.clone();
        let root = &mut outside.funcs[0];
        root.name = "host_entry".into();
        root.exported = true;
        root.params = body("parameter", Some(object(ty)), Vec::new()).params;
        let receiver = ValueId(u32::try_from(root.values.len()).expect("test value"));
        root.values.push(Op {
            ty: object(ty),
            kind: OpKind::Param(0),
            origin: origin(),
        });
        root.blocks[0].ops.insert(0, receiver);
        root.values[CALL.0 as usize].kind = call(virtual_call(0, "first"), receiver.0);
        outside
    }

    fn raise_in(program: &mut Program, function: usize) {
        let target = &mut program.funcs[function];
        let raise = ValueId(u32::try_from(target.values.len()).expect("test value"));
        target.values.push(Op {
            ty: HirType::Void,
            kind: call(Callee::External("nts_raise".into()), 0),
            origin: origin(),
        });
        target.blocks[0].ops.push(raise);
    }

    fn with_override() -> Program {
        let mut program = fixture(virtual_call(0, "first"));
        let derived = TypeId(8);
        let mut override_layout = layout(derived, vec![Some("override".into())], None);
        override_layout.base = Some(RECEIVER);
        program.layouts.push(override_layout);
        program.funcs.push(body(
            "override",
            Some(object(derived)),
            vec![(object(derived), OpKind::Param(0))],
        ));
        program
    }

    #[test]
    fn virtual_outcome_joins_every_override() {
        let program = with_override();
        check(&program, None);

        // A row naming a body outside the program is an unfinished set.
        let mut missing = program.clone();
        missing.funcs.pop();
        check(&missing, Some("unsealed call outcome: Virtual"));
        check(
            &from_outside(&missing, RECEIVER),
            Some("unsealed call outcome: Virtual"),
        );

        // A row whose body has no executable CFG reaches no proved outcome.
        let mut no_body = program.clone();
        no_body.funcs[2].blocks.clear();
        check(
            &from_outside(&no_body, RECEIVER),
            Some("unsealed dispatch body outcome: Virtual"),
        );

        // The outcome joins every row of the slot, for a closed receiver and
        // an open one alike.
        let mut raising = program;
        raise_in(&mut raising, 2);
        check(&raising, Some("unsealed dispatch body outcome: Virtual"));
        check(
            &from_outside(&raising, RECEIVER),
            Some("unsealed dispatch body outcome: Virtual"),
        );
    }

    /// A native product's object reaches compiled code only from compiled
    /// code, so an outside receiver dispatches through the program's rows.
    /// A host-collected product admits host implementations of a published
    /// class, and keeps the slot open (#1768).
    #[test]
    fn an_outside_receiver_is_sealed_only_by_a_program_supplied_slot() {
        let outside = from_outside(&with_override(), RECEIVER);
        check_under(&outside, Memory::ReferenceCounting, None);
        check_under(&outside, Memory::NoGc, None);
        check_under(
            &outside,
            Memory::HostGc,
            Some("unsealed call outcome: Virtual"),
        );
    }

    /// An interface receiver that a `declare class` satisfies structurally.
    /// Its row names a signature: no native product can make an instance
    /// (`new` of a `declare class` is NTS1001, a foreign function cannot
    /// return a class object, and C cannot name a static descriptor), so
    /// the executable rows are the slot's whole set.
    #[test]
    fn an_interface_receiver_beside_a_declared_class_dispatches_to_executable_rows() {
        let mut program = with_override();
        let face = TypeId(9);
        let host = TypeId(10);
        program
            .layouts
            .push(layout(face, vec![Some("face".into())], None));
        program
            .layouts
            .push(layout(host, vec![Some("host".into())], None));
        for (name, ty) in [("face", face), ("host", host)] {
            let mut signature = body(name, Some(object(ty)), Vec::new());
            signature.abstract_declaration = true;
            signature.blocks.clear();
            program.funcs.push(signature);
        }
        let outside = from_outside(&program, face);
        check(&outside, None);
        check_under(
            &outside,
            Memory::HostGc,
            Some("unsealed call outcome: Virtual"),
        );
    }

    #[test]
    fn external_outcome_requires_the_declared_runtime_contract() {
        let mut program = fixture(Callee::External("nts_is_finite".into()));
        check(&program, None);
        program.funcs[0].values[CALL.0 as usize].kind =
            call(Callee::External("unknown_is_finite".into()), 3);
        check(&program, Some("unsealed call outcome: External"));

        // A declared raise still fences the value. The helper is known
        // and its language-level outcome can reach a surviving caller.
        let root = &mut program.funcs[0];
        root.values[3] = Op {
            kind: OpKind::Erase {
                value: ValueId(1),
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            ty: HirType::Erased,
            origin: origin(),
        };
        root.values[CALL.0 as usize].kind = call(Callee::External("nts_raise".into()), 3);
        root.values[CALL.0 as usize].ty = HirType::Void;
        check(&program, Some("escaping call outcome: nts_raise"));
    }

    #[test]
    fn a_dispatch_selector_constant_has_no_outcome_of_its_own() {
        let mut program = fixture(Callee::External("nts_is_finite".into()));
        program.funcs[0].values[3].kind = OpKind::DispatchSlot(0);
        check(&program, None);
    }

    #[test]
    fn a_body_with_a_closed_dispatch_returns_its_value_for_the_call_interval() {
        let mut program = fixture(Callee::Closure { slot: 0 });
        let producer = &mut program.funcs[0];
        producer.name = "producer".into();
        producer.return_type = object(CELL);
        producer.blocks[0].terminator = Terminator::Return(Some(ValueId(0)));
        program.funcs.push(body(
            "caller#init",
            None,
            vec![
                (
                    object(CELL),
                    OpKind::Call {
                        callee: Callee::Direct("producer".into()),
                        args: vec![],
                        frame: None,
                    },
                ),
                (
                    HirType::NUMBER,
                    OpKind::FieldGet {
                        object: ValueId(0),
                        field: 0,
                    },
                ),
            ],
        ));
        for open in [false, true] {
            if open {
                erase_receiver(&mut program.funcs[0]);
            }
            let report = Analysis::of(&program, Memory::ReferenceCounting).into_report();
            assert!(report.failure.is_none(), "{:?}", report.failure);
            let site = report
                .sites
                .iter()
                .find(|row| row.id.function == "producer" && row.id.value == 0)
                .unwrap();
            if open {
                assert!(
                    site.retention_frontier
                        .starts_with("unknown frontier: MissingOutcome"),
                    "{site:?}"
                );
            } else {
                assert_eq!(
                    site.retention_frontier, "interval caller#init:entry:%0",
                    "{site:?}"
                );
            }
            assert_eq!(
                report
                    .outcomes
                    .iter()
                    .any(|row| row.function == "caller#init"
                        && row.value == 0
                        && row.reason == "unsealed body outcome: producer"),
                open
            );
        }
    }

    #[test]
    fn mutually_recursive_dispatches_propagate_an_escaping_body() {
        let mut program = fixture(Callee::Closure { slot: 0 });
        let receiver = object(RECEIVER);
        program.layouts[0].methods.insert(1, "second".into());
        program.funcs[1] = body(
            "first",
            Some(receiver.clone()),
            vec![
                (receiver.clone(), OpKind::Param(0)),
                (HirType::Void, call(virtual_call(1, "second"), 0)),
            ],
        );
        program.funcs.push(body(
            "second",
            Some(receiver.clone()),
            vec![
                (receiver, OpKind::Param(0)),
                (HirType::Void, call(Callee::Closure { slot: 0 }, 0)),
            ],
        ));
        check(&program, None);
        program.funcs[2].values.push(Op {
            ty: HirType::Void,
            kind: call(Callee::External("nts_raise".into()), 0),
            origin: origin(),
        });
        program.funcs[2].blocks[0].ops.push(ValueId(2));
        check(&program, Some("unsealed dispatch body outcome: Closure"));
    }
}

/// A result handed along an edge lives on in the block parameter that
/// receives it. Here the call before the loop hands its list to the loop
/// header, which reads it: its frontier ends after that read, not on the
/// header's entry, and only that call's list is held for one arrival. The
/// call in the loop hands its list to the next pass's header, where the call's
/// block does not dominate, so it proves no interval.
#[test]
fn a_result_carried_into_a_loop_header_is_held_past_the_headers_read() {
    let report = inline(
        "carried-into-a-header",
        "class Link {
  value: number;
  next: Link | null;
  constructor(value: number) {
    this.value = value;
    this.next = null;
  }
}

function chain(length: number): Link {
  const head = new Link(0);
  let tail = head;
  for (let i = 1; i < length; i++) {
    const made = new Link(i);
    tail.next = made;
    tail = made;
  }
  return head;
}

function total(head: Link | null): number {
  let sum = 0;
  let at = head;
  while (at !== null) {
    sum = sum + at.value;
    at = at.next;
  }
  return sum;
}

export function work(n: number): number {
  let prev = chain(4 + n);
  let i = 0;
  while (total(prev) > i) {
    prev = chain(3);
    i = i + 2;
  }
  return i;
}
",
    );
    for frontier in &report.frontiers {
        if let Ok(ends) = &frontier.ends {
            assert!(
                ends.iter().all(|end| !end.starts_with("entry of block")),
                "the header reads the carried list: {frontier:?}"
            );
        }
    }
    let heads: Vec<_> = report
        .sites
        .iter()
        .filter(|site| site.id.function == "chain" && site.id.value == 1)
        .collect();
    assert_eq!(heads.len(), 4, "two calls in work and in work#whole");
    let (held, carried): (Vec<&hir::memory::Site>, Vec<&hir::memory::Site>) = heads
        .iter()
        .copied()
        .partition(|site| site.retention_frontier.starts_with("interval "));
    assert_eq!(held.len(), 2, "{heads:?}");
    for site in carried {
        let caller = site.context.rsplit_once('/').expect("a caller").0;
        assert_eq!(
            site.retention_frontier,
            format!("frame {caller}"),
            "{site:?}"
        );
    }
}

/// A merged context's objects are read out of the call its stores reach:
/// the fifth `leaf` call merges, its object is stored into `build`'s result,
/// and `work` reads it in a later block than anything else it reads out of
/// that result. The lattice places the merged context under `build`'s call,
/// so the reads must be attributed through the same hierarchy; otherwise the
/// interval would end before that last read.
#[test]
fn a_merged_contexts_object_is_read_out_of_the_call_its_stores_reach() {
    let report = inline(
        "merged-into-a-result",
        "class Leaf {
  value: number;
  constructor(value: number) {
    this.value = value;
  }
}
class Node5 {
  a: Leaf;
  b: Leaf;
  c: Leaf;
  d: Leaf;
  e: Leaf;
  constructor(a: Leaf, b: Leaf, c: Leaf, d: Leaf, e: Leaf) {
    this.a = a;
    this.b = b;
    this.c = c;
    this.d = d;
    this.e = e;
  }
}
function leaf(v: number): Leaf {
  if (v > 1000) return leaf(v - 1000);
  return new Leaf(v);
}
function build(n: number): Node5 {
  return new Node5(leaf(n), leaf(n + 1), leaf(n + 2), leaf(n + 3), leaf(n + 4));
}
function read(l: Leaf): number {
  return l.value;
}
export function work(n: number): number {
  const root = build(n);
  const kept = root.e;
  let total = read(root.a);
  if (n > 3) {
    total = total + 1;
  }
  total = total + read(kept);
  return total;
}
",
    );
    let merged: Vec<_> = report
        .sites
        .iter()
        .filter(|site| site.id.function == "leaf" && site.context.ends_with(":merged"))
        .collect();
    assert!(!merged.is_empty(), "the fifth call merges");
    // `work` reads the merged object last, through `kept`, in block 2: the
    // interval of `build`'s call ends there, and the merged object is held
    // for it.
    let frontier = report
        .frontiers
        .iter()
        .find(|frontier| frontier.owner == "work:entry:%1")
        .expect("build's call in work");
    assert_eq!(
        frontier.ends,
        Ok(vec!["after last reference use in block 2".to_owned()]),
        "{frontier:?}"
    );
    assert_eq!(frontier.interval, Ok(()), "{frontier:?}");
    for site in &merged {
        assert_eq!(
            site.retention_frontier, "interval work:entry:%1",
            "{site:?}"
        );
    }
}

/// What a call returns includes what its result reaches through fields: a
/// `Pair`'s first leaf, kept past the round by `work`'s array, leaves the
/// call's row not held for one arrival, naming the array, though the pair
/// itself and its second leaf are, also when the kept leaf joins a weak
/// class of the caller's own leaves. The controls read the first leaf
/// instead of keeping it, and their rows stay held for one arrival.
#[test]
fn an_object_reached_through_the_result_and_kept_longer_unholds_the_row() {
    // The `wide-` pair seeds `kept` with eight of the caller's leaves, so
    // the kept first leaf joins them in one weak class that a caller's leaf
    // represents: the class still counts as the call's.
    let seeded = "new Leaf(1), new Leaf(2), new Leaf(3), new Leaf(4), new Leaf(5), new Leaf(6), new Leaf(7), new Leaf(8)";
    for (name, seed, use_a, held) in [
        ("pair-kept", "", "kept.push(pair.a);", false),
        ("pair-read", "", "total = total + pair.a.value;", true),
        ("wide-pair-kept", seeded, "kept.push(pair.a);", false),
        (
            "wide-both-kept",
            seeded,
            "kept.push(pair.a); kept.push(pair.b);",
            false,
        ),
        (
            "wide-pair-read",
            seeded,
            "total = total + pair.a.value;",
            true,
        ),
    ] {
        let report = inline(
            name,
            &format!(
                "class Leaf {{
  value: number;
  constructor(value: number) {{
    this.value = value;
  }}
}}
class Pair {{
  a: Leaf;
  b: Leaf;
  constructor(a: Leaf, b: Leaf) {{
    this.a = a;
    this.b = b;
  }}
}}
function make(n: number): Pair {{
  return new Pair(new Leaf(n), new Leaf(n + 1));
}}
export function work(n: number): number {{
  const kept: Leaf[] = [{seed}];
  let total = 0;
  for (let round = 0; round < 4; round++) {{
    const pair = make(n + round);
    total = total + pair.b.value;
    {use_a}
  }}
  total = total + kept.length;
  return total;
}}
"
            ),
        );
        if name == "wide-both-kept" {
            assert_both_returned_leaves_share_a_held_class(&report);
        }
        let rows: Vec<_> = report
            .frontiers
            .iter()
            .filter(|frontier| {
                report.sites.iter().any(|site| {
                    site.id.function == "make"
                        && site.candidate_owner.as_deref() == Some(frontier.owner.as_str())
                })
            })
            .collect();
        assert_eq!(rows.len(), 2, "{name}: {:?}", report.frontiers);
        for row in rows {
            assert!(row.ends.is_ok(), "{name}: {row:?}");
            if held {
                assert_eq!(row.interval, Ok(()), "{name}: {row:?}");
            } else {
                assert!(
                    matches!(&row.interval, Err(why) if why.contains("stored in Elements of work")),
                    "{name}: {row:?}"
                );
            }
        }
    }
}

fn assert_both_returned_leaves_share_a_held_class(report: &Report) {
    let leaves: Vec<_> = report
        .sites
        .iter()
        .filter(|site| {
            site.id.function == "make" && site.obligations.contains(&Reason::WeakUnionBudget)
        })
        .collect();
    assert_eq!(leaves.len(), 4, "{leaves:?}");
    assert!(
        leaves.iter().all(|leaf| {
            leaf.obligations
                .iter()
                .any(|reason| matches!(reason, Reason::OutlivesFrame(_)))
        }),
        "{leaves:?}"
    );
    let paired_classes = report
        .alias_classes
        .iter()
        .filter(|(_, members)| {
            leaves
                .iter()
                .filter(|leaf| {
                    let prefix = format!("{}:%{}:", leaf.context, leaf.id.value);
                    members.iter().any(|member| member.starts_with(&prefix))
                })
                .count()
                == 2
        })
        .count();
    assert_eq!(paired_classes, 2, "one held pair per call arrival");
}

/// Every context of the object site made at `marker`'s `new` in the source.
fn made_at<'r>(report: &'r Report, source: &str, marker: &str) -> Vec<&'r hir::memory::Site> {
    let at = source.find(marker).expect("the marker") + marker.find("new").expect("a new");
    let sites: Vec<_> = report
        .sites
        .iter()
        .filter(|site| site.origin.location.span.start as usize == at)
        .collect();
    assert!(
        !sites.is_empty(),
        "no site at {marker} ({at}): {:?}",
        report
            .sites
            .iter()
            .map(|site| (&site.id, site.origin.location.span))
            .collect::<Vec<_>>()
    );
    sites
}

const LOOP_BOX: &str = "
class Box {
  value: number;
  constructor(value: number) { this.value = value; }
}
";

fn check_loop_instances(name: &str, body: &str, overlaps: bool) -> Report {
    let source = format!("{LOOP_BOX}{body}");
    let report = inline_for(name, &source, Memory::NoGc);
    for site in made_at(&report, &source, "const made = new Box") {
        use hir::memory::Multiplicity;
        let producer = report
            .values
            .iter()
            .find(|value| value.context == site.context && value.value == site.id.value)
            .expect("the site has a producer");
        let recent = format!("{}:%{}:Object:recent", site.context, site.id.value);
        let older = format!("{}:%{}:Object:older", site.context, site.id.value);
        assert!(producer.aliases.contains(&recent), "{producer:?}");
        if overlaps {
            assert!(matches!(site.home, Home::Heap(_)), "{site:?}");
            assert!(
                site.obligations.contains(&Reason::RepeatedInstances),
                "{site:?}"
            );
            assert!(producer.aliases.contains(&older), "{producer:?}");
            let Multiplicity::Unbounded { witness } = &site.multiplicity else {
                panic!("{site:?}");
            };
            assert!(witness.contains("older instance retained"), "{witness}");
        } else {
            assert_eq!(site.home, Home::Frame, "{site:?}");
            assert!(
                !site.obligations.contains(&Reason::RepeatedInstances),
                "{site:?}"
            );
            assert_eq!(producer.aliases, [recent], "{producer:?}");
            let Multiplicity::One { witness } = &site.multiplicity else {
                panic!("{site:?}");
            };
            assert!(
                witness.starts_with(&format!("{}:%{}:", site.context, site.id.value)),
                "{witness}"
            );
            assert!(
                witness.contains("live-before values at the producer in bb"),
                "{witness}"
            );
            assert!(
                witness.contains("reach no older instance through points-to or slots"),
                "{witness}"
            );
        }
    }
    report
}

#[test]
fn loop_instances_die_before_the_next_allocation() {
    let report = check_loop_instances(
        "loop-local-instances",
        "
function read(box: Box, n: number): number {
  let total = 0;
  for (let j = 0; j < n; j++) total += box.value + (j & 1);
  return total;
}

export function work(n: number): number {
  let total = 0;
  for (let i = 0; i < n; i++) {
    const made = new Box(i);
    total += read(made, 2 + (n & 1));
  }
  return total;
}
",
        false,
    );
    let charged: usize = report.stages.iter().map(|(_, work)| *work).sum();
    assert_eq!(charged, report.work, "{:?}", report.stages);
}

#[test]
fn loop_instances_survive_in_a_carried_accumulator() {
    check_loop_instances(
        "loop-carried-instances",
        "
export function work(n: number): number {
  let last: Box | null = null;
  let total = 0;
  for (let i = 0; i < n; i++) {
    const made = new Box(i);
    if (last !== null) total += last.value;
    last = made;
  }
  return total;
}
",
        true,
    );
}

#[test]
fn loop_instances_survive_through_a_live_containers_slot() {
    check_loop_instances(
        "loop-slot-instances",
        "
export function work(n: number): number {
  const keeper: { last: Box | null } = { last: null };
  let total = 0;
  for (let i = 0; i < n; i++) {
    const made = new Box(i);
    const last = keeper.last;
    if (last !== null) total += last.value;
    keeper.last = made;
  }
  return total;
}
",
        true,
    );
}

#[test]
fn loop_instances_survive_on_the_raise_edge() {
    let body = "
function risky(i: number): void {
  if ((i & 1) !== 0) throw i;
}

export function work(n: number): number {
  let last: Box | null = null;
  let total = 0;
  for (let i = 0; i < n; i++) {
    try {
      const made = new Box(i);
      risky(i);
      last = made;
    } catch (e) {
      if (last !== null) total += last.value;
    }
  }
  return total;
}
";
    let report = check_loop_instances("loop-raised-instances", body, true);
    for site in made_at(
        &report,
        &format!("{LOOP_BOX}{body}"),
        "const made = new Box",
    ) {
        let outcome = report
            .outcomes
            .iter()
            .find(|outcome| {
                outcome.context == site.context
                    && outcome.reason == "unsealed body outcome: risky@raises"
            })
            .expect("the raising call's exceptional continuation");
        assert!(outcome.raised_target.is_some(), "{outcome:?}");
        assert!(!outcome.live.contains(&site.id.value), "{outcome:?}");
        let older = format!("{}:%{}:Object:older", site.context, site.id.value);
        assert!(
            report.values.iter().any(|value| {
                value.context == site.context
                    && outcome.live.contains(&value.value)
                    && value.aliases.contains(&older)
            }),
            "an older instance is live on the raise edge: {outcome:?}"
        );
    }

    // A local throw has the same exceptional read without an outcome fence
    // of its own. The cyclic proof must still see the carried instance.
    let local = body.replace("risky(i);", "if ((i & 1) !== 0) throw i;");
    let report = check_loop_instances("loop-local-throw", &local, true);
    for site in made_at(
        &report,
        &format!("{LOOP_BOX}{local}"),
        "const made = new Box",
    ) {
        assert_eq!(
            site.retention_frontier,
            format!("frame {}", site.context),
            "{site:?}"
        );
    }
}

fn held(site: &hir::memory::Site) -> bool {
    let obligated = site.obligations.contains(&Reason::RuntimeRootContract);
    assert_eq!(obligated, site.collector_root.is_some(), "{site:?}");
    obligated
}

/// A Map key and a Set member are held by the runtime's own container, which
/// the collector buffers (#1393): both stay on the heap. An array literal
/// differs in its descriptor: an array of an acyclic class is never buffered
/// on its own and keeps its element in the frame, while an array of a cyclic
/// class is buffered and holds it. (An `unknown[]` literal is narrowed to its
/// element's class before the backends emit it, so it is the acyclic case.)
/// The cyclic array is its own program: `Cycles` answers per program, and
/// `Link` extends `Box`'s structural prefix, so beside it a `Box` slot can
/// hold a `Link` and `Box[]` is cyclic too.
#[test]
fn a_map_key_and_a_set_member_are_held_by_their_buffered_container() {
    const SOURCE: &str = "class Box {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
}

export function work(seed: number): number {
  const key = /*key*/new Box(seed);
  const map = new Map<Box, number>();
  map.set(key, 1);
  const member = /*member*/new Box(seed + 1);
  const set = new Set<Box>();
  set.add(member);
  const listed = /*listed*/new Box(seed + 2);
  const boxes: Box[] = [listed];
  return map.size + set.size + boxes.length + key.n + member.n + listed.n;
}
";
    const LINKED: &str = "class Link {
  n: number;
  next: Link | null = null;
  constructor(n: number) {
    this.n = n;
  }
}

export function work(seed: number): number {
  const linked = /*linked*/new Link(seed);
  const links: Link[] = [linked];
  return links.length + linked.n;
}
";
    let report = inline("map-and-set-keys", SOURCE);
    for marker in ["/*key*/new", "/*member*/new"] {
        for site in made_at(&report, SOURCE, marker) {
            assert!(held(site), "{marker}: {site:?}");
            assert_ne!(site.home, Home::Frame, "{marker}: {site:?}");
        }
    }
    for site in made_at(&report, SOURCE, "/*listed*/new") {
        assert!(!held(site), "{site:?}");
        assert_eq!(site.home, Home::Frame, "{site:?}");
    }
    let linked = inline("cyclic-array-element", LINKED);
    for site in made_at(&linked, LINKED, "/*linked*/new") {
        assert!(held(site), "{site:?}");
        assert_ne!(site.home, Home::Frame, "{site:?}");
    }
    // No collector under NoGC: the same objects are proved frame there.
    let report = inline_for("map-and-set-keys-nogc", SOURCE, Memory::NoGc);
    for marker in ["/*key*/new", "/*member*/new", "/*listed*/new"] {
        for site in made_at(&report, SOURCE, marker) {
            assert!(!held(site), "{marker}: {site:?}");
            assert_eq!(site.home, Home::Frame, "{marker}: {site:?}");
        }
    }
    let linked = inline_for("cyclic-array-element-nogc", LINKED, Memory::NoGc);
    for site in made_at(&linked, LINKED, "/*linked*/new") {
        assert!(!held(site), "{site:?}");
        assert_eq!(site.home, Home::Frame, "{site:?}");
    }
}

const BUFFERED_HOLDER: &str = "class Row {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
}

class Node {
  rows: Row[] = [];
  next: Node | null = null;
}

export function work(seed: number): number {
  const row = /*row*/new Row(seed);
  let previous: Node | null = null;
  let total = 0;
  for (let i = 0; i < 3; i++) {
    const node = /*node*/new Node();
    node.rows = [row];
    node.next = node;
    total = total + node.rows[0].n;
    if (previous !== null) total = total + previous.rows[0].n;
    previous = node;
  }
  return total + row.n;
}
";

/// The wrong accept the collector walk exists for: a frame candidate stored
/// in an acyclic array, which a buffered heap object holds. The array is
/// never buffered on its own, but trial deletion walks through it from the
/// node, so the row is held through the node. Reading `previous` after the
/// allocation keeps an older node live and makes the node a heap site.
/// The control differs only in the node's descriptor: without its `next`
/// field it is acyclic, never a
/// candidate, and the row stays in the frame. Under `NoGc` neither is held.
#[test]
fn a_buffered_root_holds_what_it_reaches_through_an_acyclic_array() {
    let report = inline("buffered-holder", BUFFERED_HOLDER);
    let node = made_at(&report, BUFFERED_HOLDER, "/*node*/new");
    assert!(node.iter().all(|site| site.home != Home::Frame), "{node:?}");
    for site in made_at(&report, BUFFERED_HOLDER, "/*row*/new") {
        assert!(held(site), "{site:?}");
        assert_ne!(site.home, Home::Frame, "{site:?}");
        let root = site.collector_root.as_deref().unwrap_or_default();
        assert!(
            node.iter().any(|node| root.starts_with(&format!(
                "reached from {}:%{}:",
                node.id.function, node.id.value
            ))),
            "the node is the root: {root}"
        );
    }
    let acyclic = BUFFERED_HOLDER
        .replace("  next: Node | null = null;\n", "")
        .replace("    node.next = node;\n", "");
    let report = inline("buffered-holder-control", &acyclic);
    for site in made_at(&report, &acyclic, "/*row*/new") {
        assert!(!held(site), "{site:?}");
        assert_eq!(site.home, Home::Frame, "{site:?}");
    }
    let report = inline_for("buffered-holder-nogc", BUFFERED_HOLDER, Memory::NoGc);
    for site in made_at(&report, BUFFERED_HOLDER, "/*row*/new") {
        assert!(!held(site), "{site:?}");
        assert_eq!(site.home, Home::Frame, "{site:?}");
    }
}

const FRAME_HOLDER: &str = "class Row {
  n: number;
  constructor(n: number) {
    this.n = n;
  }
}

class Node {
  next: Node | null = null;
  back: Holder | null = null;
}

class Holder {
  row: Row;
  node: Node | null = null;
  constructor(row: Row) {
    this.row = row;
  }
}

export function work(seed: number): number {
  const row = /*row*/new Row(seed);
  const holder = /*holder*/new Holder(row);
  let total = 0;
  for (let i = 0; i < 3; i++) {
    const node = /*node*/new Node();
    node.next = node;
    holder.node = node;
    total = total + holder.row.n;
  }
  return total + row.n;
}
";

/// A frame container's elements depend on what reaches the container, not on
/// what it reaches: a frame holder of the row that also holds a buffered node
/// leaves the row in the frame, since the node's walk never comes back to the
/// holder. Once the node points back at the holder, its walk reaches the row.
#[test]
fn a_frame_container_is_held_only_when_a_buffered_root_reaches_it() {
    let report = inline("frame-holder", FRAME_HOLDER);
    for site in made_at(&report, FRAME_HOLDER, "/*row*/new") {
        assert!(!held(site), "{site:?}");
    }
    for site in made_at(&report, FRAME_HOLDER, "/*holder*/new") {
        assert!(!held(site), "{site:?}");
        assert_eq!(site.home, Home::Frame, "{site:?}");
    }
    let back = FRAME_HOLDER.replace(
        "    holder.node = node;\n",
        "    holder.node = node;\n    node.back = holder;\n",
    );
    let report = inline("frame-holder-back", &back);
    for site in made_at(&report, &back, "/*row*/new") {
        assert!(held(site), "{site:?}");
        assert_ne!(site.home, Home::Frame, "{site:?}");
    }
    for marker in ["/*holder*/new", "/*row*/new"] {
        for site in made_at(&report, &back, marker) {
            assert!(held(site), "{marker}: {site:?}");
        }
    }
}

/// The one call-result string in the fixture, in each analysed context.
fn string_sites<'r>(report: &'r Report, source: &str) -> Vec<&'r hir::memory::Site> {
    let at = source.find("/*string*/").expect("the string marker") + "/*string*/".len();
    let sites: Vec<_> = report
        .sites
        .iter()
        .filter(|site| {
            site.id.storage == hir::memory::Storage::CallResult
                && site.origin.location.span.start as usize == at
        })
        .collect();
    assert!(
        !sites.is_empty(),
        "no string allocation at {at}: {:?}",
        report.sites
    );
    sites
}

#[test]
fn string_call_storage_counts_utf16_units_and_requires_a_bound() {
    use hir::contents::{Unknown, ValueFact};

    let bounded = format!(r#""{}""#, "🦀".repeat(64));
    let over = format!(r#""{}x""#, "🦀".repeat(64));
    for (receiver, expected) in [
        (bounded.as_str(), Some(128)),
        (&over, None),
        ("input", None),
    ] {
        let source = format!(
            "export function work(first: number, last: number, input: string): number {{
                const value = /*string*/{receiver}.slice(first, last);
                return value.charCodeAt(0);
            }}"
        );
        let report = inline("string-call-storage", &source);
        for site in string_sites(&report, &source) {
            let result = report
                .values
                .iter()
                .find(|value| {
                    value.function == site.id.function
                        && value.context == site.context
                        && value.value == site.id.value
                })
                .expect("the direct slice has a report row");
            assert_eq!(result.payload, ValueFact::Unknown(Unknown::NotAnalysed));
            assert_eq!(site.string_frame_units, expected, "{site:?}");
            if expected.is_some() {
                assert_eq!(site.home, Home::Frame, "{site:?}");
                assert!(
                    !site.obligations.contains(&Reason::StorageBoundUnproved),
                    "{site:?}"
                );
            } else {
                assert!(matches!(site.home, Home::Heap(_)), "{site:?}");
                assert!(
                    site.obligations.contains(&Reason::StorageBoundUnproved),
                    "{site:?}"
                );
            }
        }
    }
}

#[test]
fn a_proved_string_stays_in_the_frame_unless_a_buffered_container_holds_it() {
    const ARRAY: &str =
        "container[0] = value; return container[0]!.charCodeAt(0) + container.length;";
    const SET: &str = "container.add(value); return value.charCodeAt(0) + container.size;";
    const MARKER: &str = "/*container*/";
    for (producer, use_container, provider, buffered) in [
        (
            r#""a,b".split(separator)"#,
            ARRAY,
            Memory::ReferenceCounting,
            false,
        ),
        (r#"["a", "b"]"#, ARRAY, Memory::ReferenceCounting, false),
        (r#""a,b".split(separator)"#, ARRAY, Memory::NoGc, false),
        ("new Set<string>()", SET, Memory::ReferenceCounting, true),
    ] {
        let source = format!(
            "export function work(seed: number, separator: string): number {{
                const container = {MARKER}{producer};
                const value = /*string*/String.fromCharCode(seed);
                {use_container}
            }}"
        );
        let prepared = inline_prepared(
            "string-collector-root",
            &source,
            provider,
            hir::backend::Backend::C,
        );
        let report = prepared.memory.as_ref().expect("requested report");
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let at = source.find(MARKER).expect("the container marker") + MARKER.len();
        let container = report
            .sites
            .iter()
            .find(|site| {
                site.id.storage != hir::memory::Storage::CallStorage
                    && site.origin.location.span.start as usize == at
            })
            .expect("the container allocation");
        let work = prepared
            .program
            .funcs
            .iter()
            .find(|function| function.name == "work")
            .expect("the work function");
        assert_eq!(
            prepared
                .program
                .cycles()
                .buffers_allocation(work, hir::ValueId(container.id.value)),
            buffered,
            "{container:?}"
        );
        for site in string_sites(report, &source) {
            assert_eq!(site.string_frame_units, Some(1), "{site:?}");
            if buffered {
                assert!(matches!(site.home, Home::Heap(_)), "{site:?}");
                assert!(
                    site.obligations.contains(&Reason::RuntimeRootContract),
                    "{site:?}"
                );
                assert!(held(site), "{site:?}");
            } else {
                assert_eq!(site.home, Home::Frame, "{site:?}");
                assert!(!held(site), "{site:?}");
            }
        }
    }
}

#[test]
fn an_original_split_element_has_a_string_payload_and_an_identity() {
    use hir::contents::{Tags, ValueFact};

    let source = r"
        export function work(input: string, separator: string, index: number): number {
            const parts = input.split(separator);
            return parts[index]?.length ?? 0;
        }
    ";
    for provider in [Memory::NoGc, Memory::ReferenceCounting] {
        let prepared = inline_prepared(
            "original-split-element",
            source,
            provider,
            hir::backend::Backend::C,
        );
        let report = prepared.memory.expect("requested report");
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let work = prepared
            .program
            .funcs
            .iter()
            .find(|func| func.name == "work")
            .expect("work");
        let index = work
            .values
            .iter()
            .position(|op| matches!(op.kind, hir::OpKind::ArrayGet { .. }))
            .expect("an original split element is read");
        let read = report
            .values
            .iter()
            .find(|value| value.function == work.name && value.value as usize == index)
            .expect("the element read has a report row");
        assert_eq!(read.aliases.len(), 1, "{read:?}");
        assert!(read.aliases[0].ends_with(":split strings"), "{read:?}");
        assert!(
            matches!(read.payload, ValueFact::Known { tags, .. }
            if tags == Tags::STRING.union(Tags::UNDEFINED)),
            "{read:?}"
        );
    }
}

#[test]
fn returning_split_elements_allows_the_copied_source_to_stay_in_its_frame() {
    let source = r#"
        export function work(first: number, last: number, separator: string): string[] {
            const input = /*string*/"abcdefghijklmnopqrstuvwx".slice(first, last);
            return input.split(separator);
        }
    "#;
    for provider in [Memory::NoGc, Memory::ReferenceCounting] {
        let report = inline_for("split-copied-source", source, provider);
        for site in string_sites(&report, source) {
            assert_eq!(site.home, Home::Frame, "{site:?}");
            assert!(site.holders.is_empty(), "{site:?}");
        }
    }
}

#[test]
fn an_array_read_from_a_promise_keeps_its_producers_descriptor() {
    let source = "
        export async function work(seed: number): Promise<number> {
            const values = await Promise.all([Promise.resolve(seed)]);
            return values[0] ?? 0;
        }
    ";
    let prepared = inline_prepared(
        "array-from-promise",
        source,
        Memory::ReferenceCounting,
        hir::backend::Backend::C,
    );
    let report = prepared.memory.expect("the array payload is analysed");
    assert!(report.failure.is_none(), "{:?}", report.failure);
    let cycles = prepared.program.cycles();
    let mut checked = 0;
    for func in &prepared.program.funcs {
        for (index, op) in func.values.iter().enumerate() {
            if matches!(&op.kind, hir::OpKind::Call { callee: hir::Callee::External(name), .. }
                if name == "nts_promise_reference")
                && matches!(op.ty, hir::HirType::Managed(hir::ManagedType::Array(_)))
            {
                assert!(
                    cycles.buffers_allocation(
                        func,
                        hir::ValueId(u32::try_from(index).expect("value"))
                    )
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "the preparation reads a promise payload");
}

/// Every declared array result, plus every helper marked as allocating.
fn runtime_descriptor_declarations() -> Vec<(String, bool)> {
    let headers = [
        include_str!("../../../runtime/c/nts_runtime.h"),
        include_str!("../../../runtime/c/nts_table_prototype.h"),
    ];
    let mut lines = headers
        .into_iter()
        .flat_map(str::lines)
        .map(str::trim_start);
    let mut declarations = Vec::new();
    while let Some(line) = lines.next() {
        let (first, marked) = match line.split_once(' ') {
            Some(("NTS_ALLOCATES" | "NTS_ALLOCATES_OR_NULL", rest)) => (rest, true),
            _ => (line, false),
        };
        let array = first
            .strip_prefix("NtsArray *")
            .is_some_and(|tail| tail.trim().is_empty() || tail.trim_start().starts_with("nts_"));
        if !marked && !array {
            continue;
        }
        let mut declaration = first.to_owned();
        while !declaration.contains('(') {
            declaration.push(' ');
            declaration.push_str(lines.next().expect("a helper's parameter list"));
        }
        let (before, _) = declaration.split_once('(').expect("a parameter list");
        let name = before
            .trim_end()
            .rsplit(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
            .next()
            .expect("a name");
        assert!(name.starts_with("nts_"), "{declaration}");
        declarations.push((name.to_owned(), array));
    }
    declarations
}

#[test]
fn every_allocating_runtime_declaration_has_a_descriptor_contract() {
    let declarations = runtime_descriptor_declarations();
    assert!(
        declarations.len() >= 60,
        "the allocation declarations were not read"
    );
    for (name, _) in declarations {
        assert!(
            hir::runtime::allocation_descriptor(&name).is_some(),
            "runtime allocator {name} has no descriptor contract"
        );
        assert!(
            hir::runtime::raising(&name).is_some(),
            "descriptor for {name} is outside the runtime registry"
        );
    }
}

#[cfg(target_os = "linux")]
fn check_runtime_array_descriptors() {
    use hir::runtime::{AllocationDescriptor, allocation_descriptor};
    use std::{collections::BTreeSet, process::Command};

    let runtime = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/c");
    let scratch = crate::scratch::ScratchDir::in_target("runtime-array-descriptors");
    let driver = scratch.join("driver.c");
    let binary = scratch.join("descriptors");
    std::fs::write(&driver, include_str!("runtime_array_descriptors.c")).expect("write the probe");
    let compile = Command::new("clang")
        .args([
            "-std=gnu11",
            "-DNTS_PROVIDER_RC",
            "-ffunction-sections",
            "-fdata-sections",
            "-Wl,--gc-sections",
            "-pthread",
            "-I",
        ])
        .arg(&runtime)
        .arg(&driver)
        .arg(runtime.join("nts_runtime.c"))
        .arg(runtime.join("nts_json.c"))
        .arg(runtime.join("nts_table_prototype.c"))
        .args(["-lm", "-o"])
        .arg(&binary)
        .output()
        .expect("clang is required for the native descriptor probe");
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&binary)
        .output()
        .expect("native descriptor probe");
    let stdout = String::from_utf8(run.stdout).expect("descriptor rows");
    assert!(
        run.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&run.stderr)
    );

    let mut checked = BTreeSet::new();
    for line in stdout.lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [name, contract, cyclic] = fields.as_slice() else {
            panic!("invalid native descriptor row: {line}");
        };
        let emitted = match (*contract, *cyclic) {
            ("fixed", "0") => AllocationDescriptor::Acyclic,
            ("fixed", "1") => AllocationDescriptor::Cyclic,
            ("first", "0" | "1") => AllocationDescriptor::FirstArgument,
            ("payload", "0" | "1") => AllocationDescriptor::FromPayload,
            ("explicit", "0" | "1") => AllocationDescriptor::PassedIn,
            _ => panic!("invalid native descriptor row: {line}"),
        };
        assert_eq!(allocation_descriptor(name), Some(emitted), "{line}");
        checked.insert(*name);
    }
    // WinRT helpers aren't linked into a Linux executable. Read this producer's
    // allocation from the implementation and compare it to the same descriptor
    // that the native split and argv probe above observes.
    let winrt = include_str!("../../../runtime/c/nts_winrt.c");
    let (body, _) = winrt
        .split_once("NtsArray *nts_winrt_received_strings(")
        .and_then(|(_, tail)| tail.split_once("\n}"))
        .expect("the WinRT string array producer");
    assert!(
        body.contains("nts_array_new(&nts_desc_ref_acyclic, count)"),
        "{body}"
    );
    assert_eq!(
        allocation_descriptor("nts_winrt_received_strings"),
        Some(AllocationDescriptor::Acyclic)
    );
    checked.insert("nts_winrt_received_strings");

    for (name, _) in runtime_descriptor_declarations()
        .into_iter()
        .filter(|(_, array)| *array)
    {
        assert!(
            checked.contains(name.as_str()),
            "the native probe needs a row for {name}"
        );
    }
}

/// One root predicate: the analysis's collector roots are exactly the heap
/// sites the emitted descriptors make the collector buffer. For every
/// `tests/memory` case, on C and LLVM, under each provider, a site is its own
/// root exactly when its placement is the heap, it is an object header (not
/// growth storage) and [`hir::Cycles::buffers_allocation`] over the program
/// the backend emits answers yes for its producer. Under `NoGc` there is no root at all.
#[test]
fn collector_roots_agree_with_the_emitted_descriptors() {
    use hir::runtime::{AllocationDescriptor, STRING_ARRAY_PRODUCERS, allocation_descriptor};

    #[cfg(target_os = "linux")]
    check_runtime_array_descriptors();
    let strings = hir::HirType::Managed(hir::ManagedType::String);
    let string_array_descriptor = if hir::Program::default().cycles().array(&strings) {
        AllocationDescriptor::Cyclic
    } else {
        AllocationDescriptor::Acyclic
    };
    for &producer in STRING_ARRAY_PRODUCERS {
        assert_eq!(
            allocation_descriptor(producer),
            Some(string_array_descriptor),
            "{producer} disagrees with Cycles::array(string)"
        );
    }

    let cases = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/memory");
    let mut names: Vec<String> = std::fs::read_dir(&cases)
        .expect("the corpus")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("utf-8")
        })
        .filter(|name| cases.join(name).join("tsconfig.json").exists())
        .collect();
    names.sort();
    assert!(names.len() > 50, "{names:?}");
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let checked = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for chunk in names.chunks(names.len().div_ceil(workers)) {
            let checked = &checked;
            scope.spawn(move || {
                for name in chunk {
                    let snapshot = snapshot(name);
                    for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
                        for provider in [Memory::ReferenceCounting, Memory::NoGc] {
                            let count = roots_agree(name, &snapshot, backend, provider);
                            checked.fetch_add(count, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });
    assert!(
        checked.into_inner() > 1_000,
        "the agreement read the corpus's sites"
    );
}

/// The sites checked for one case, backend and provider.
fn roots_agree(
    name: &str,
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    backend: hir::backend::Backend,
    provider: Memory,
) -> usize {
    let options = hir::Options {
        provider,
        ..hir::Options::new(backend, hir::EntryUnwind::Terminal)
    };
    let prepared = hir::RawProgram::lower(snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
    let report = prepared.memory.expect("requested report");
    let at = format!("{name} {backend:?} {provider:?}");
    assert_eq!(report.mode, provider, "{at}");
    if provider != Memory::ReferenceCounting {
        assert_eq!(report.root_work.roots, 0, "{at}");
        assert!(
            report
                .sites
                .iter()
                .all(|site| site.collector_root.is_none()),
            "{at}: a root without a collector"
        );
        return report.sites.len();
    }
    if report.failure.is_some() {
        assert!(
            report
                .sites
                .iter()
                .all(|site| site.collector_root.is_some()),
            "{at}"
        );
        return 0;
    }
    let cycles = prepared.program.cycles();
    let heap: std::collections::BTreeMap<_, _> = report
        .placement()
        .into_iter()
        .map(|decision| (decision.id, matches!(decision.home, Home::Heap(_))))
        .collect();
    let mut checked = 0;
    for site in &report.sites {
        let Some(function) = prepared
            .program
            .funcs
            .iter()
            .find(|function| function.name == site.id.function)
        else {
            continue;
        };
        let Some(op) = function.values.get(site.id.value as usize) else {
            continue;
        };
        let own = format!(
            "{}:%{}:{:?} in {}",
            site.id.function, site.id.value, site.id.storage, site.context
        );
        let root = site
            .collector_root
            .as_deref()
            .is_some_and(|held| held.starts_with("root"));
        let expected = heap[&site.id]
            && site.id.storage != hir::memory::Storage::CallStorage
            && cycles.buffers_allocation(function, hir::ValueId(site.id.value));
        assert_eq!(
            root, expected,
            "{at}: {own} ({:?}) root {:?}, home {:?}",
            op.ty, site.collector_root, site.home
        );
        checked += 1;
    }
    checked
}
