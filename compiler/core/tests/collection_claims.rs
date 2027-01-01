//! A collection cursor read at its view's element type is a claim, and the
//! contents proof alone licenses it (`hir::claims`).
#![allow(clippy::expect_used)]

use camino::Utf8PathBuf;
use nts_core::hir::{self, Callee, Func, HirType, Licence, Memory, OpKind, backend::Backend};
use nts_frontend_ts::Frontend;

use crate::repo_input;

/// `String(value)` alone: `throughOriginalViewLoop`.
fn to_string() -> nts_semantic_schema::SemanticSnapshot {
    capture(repo_input::project(
        "tests/outcomes/a-widened-map-read-through-its-original-view-loop",
    ))
}

/// `value + 1`, after a wide alias stored a string (`aStringStoredThenAdded`)
/// or, the control, a number (`aNumberStoredThenAdded`).
fn added() -> nts_semantic_schema::SemanticSnapshot {
    capture(repo_input::project(
        "tests/outcomes/a-string-in-a-widened-number-map-stops-at-arithmetic",
    ))
}

/// `typeof` of a cursor read: a string stored through a wide alias
/// (`aStringKeyCompared`) or, the control, only numbers
/// (`aNumberKeyCompared`).
fn asked() -> nts_semantic_schema::SemanticSnapshot {
    capture(repo_input::project(
        "tests/programs/a-widened-map-read-answers-typeof-by-its-payload",
    ))
}

/// `String(value)` where a wide alias stored an object whose `toString`
/// throws (`aNumberMapPrinted`).
fn printed() -> nts_semantic_schema::SemanticSnapshot {
    capture(repo_input::project(
        "tests/programs/a-widened-map-read-printer-throws-under-string",
    ))
}

/// `${value}` where a wide alias stored a symbol (`aSymbolInterpolated`), the
/// same read under `String` (`aSymbolSpelled`), and a proved number
/// (`aNumberInterpolated`).
fn interpolated() -> nts_semantic_schema::SemanticSnapshot {
    capture(repo_input::project(
        "tests/programs/a-widened-map-read-symbol-throws-in-a-template",
    ))
}

/// A tested `Set` element's field, read from the element itself (`idle`) or,
/// the control, from one of two elements (`idleOf`).
fn field_read() -> nts_semantic_schema::SemanticSnapshot {
    capture(repo_input::project(
        "compiler/core/tests/programs/a-checked-set-element-read-for-a-field",
    ))
}

fn capture(project: std::path::PathBuf) -> nts_semantic_schema::SemanticSnapshot {
    let project = Utf8PathBuf::try_from(project).expect("a UTF-8 fixture path");
    let snapshot = Frontend::new(&project)
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&project.join("tsconfig.json"))
        .expect("capture the fixture");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    snapshot
}

const ROUTES: [(Backend, Memory); 4] = [
    (Backend::C, Memory::NoGc),
    (Backend::C, Memory::ReferenceCounting),
    (Backend::Llvm, Memory::NoGc),
    (Backend::Jvm, Memory::HostGc),
];

/// The export `name` as the route prepares it: the function, and the
/// variants and cold outlines preparation split from it (`name#...`,
/// `@cold:name...`), where a stop may have moved.
fn prepared(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    route: (Backend, Memory),
    name: &str,
) -> Vec<Func> {
    let options = hir::Options {
        provider: route.1,
        ..hir::Options::new(route.0, hir::EntryUnwind::Terminal)
    };
    let prepared = hir::prepare_with(snapshot, &options)
        .unwrap_or_else(|error| panic!("{route:?} prepares: {error:?}"));
    assert_eq!(
        hir::claims::unresolved(&prepared.program),
        Vec::new(),
        "{route:?} leaves no claim"
    );
    let split = |func: &&Func| {
        let base = func.name.strip_prefix("@cold:").unwrap_or(&func.name);
        base == name
            || base
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with('#'))
    };
    let family: Vec<Func> = prepared
        .program
        .funcs
        .iter()
        .filter(split)
        .cloned()
        .collect();
    assert!(
        family.iter().any(|func| func.name == name),
        "{route:?}: the export survives"
    );
    family
}

fn live(family: &[Func]) -> impl Iterator<Item = &OpKind> {
    family.iter().flat_map(|func| {
        func.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .map(|&id| &func.value(id).kind)
    })
}

fn calls<'f>(family: &'f [Func], helper: &'f str) -> impl Iterator<Item = &'f [hir::ValueId]> {
    live(family).filter_map(move |kind| match kind {
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } if name == helper => Some(args.as_slice()),
        _ => None,
    })
}

/// Whether any function unerases what `nts_map_value_at` answered.
fn unerases_a_value_read(family: &[Func]) -> bool {
    family.iter().any(|func| {
        func.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .any(|&id| match func.value(id).kind {
                OpKind::Unerase { value, .. } => matches!(
                    &func.value(value).kind,
                    OpKind::Call { callee: Callee::External(name), .. } if name == "nts_map_value_at"
                ),
                _ => false,
            })
    })
}

fn tests_a_tag(family: &[Func]) -> bool {
    live(family).any(|kind| matches!(kind, OpKind::TagOf { .. }))
}

#[test]
fn lowering_claims_a_cursor_read_at_its_view_type() {
    let snapshot = to_string();
    let lowered = hir::lower::lower(&snapshot);
    let probe = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == "throughOriginalViewLoop")
        .expect("the export is lowered");
    let claims: Vec<_> = probe
        .values
        .iter()
        .filter(|op| {
            matches!(
                op.kind,
                OpKind::Unerase {
                    licence: Licence::RepresentationClaim { .. },
                    ..
                }
            )
        })
        .collect();
    assert_eq!(claims.len(), 1, "the value read is the one claim");
    assert_eq!(claims[0].ty, HirType::NUMBER);
}

#[test]
fn an_unproved_claim_converts_its_payload_to_a_string_as_it_is() {
    let snapshot = to_string();
    for route in ROUTES {
        let probe = prepared(&snapshot, route, "throughOriginalViewLoop");
        // One tagged read in each variant preparation made of the loop.
        let reads = calls(&probe, "nts_map_value_at").count();
        assert!(reads >= 1, "{route:?}: a tagged read");
        assert_eq!(
            calls(&probe, "nts_map_value_at_f64").count(),
            0,
            "{route:?}"
        );
        assert!(
            calls(&probe, "nts_value_to_string").count() >= reads,
            "{route:?}"
        );
        assert!(
            !unerases_a_value_read(&probe),
            "{route:?}: nothing reads the payload as a number"
        );
    }
}

#[test]
fn an_unproved_claim_adds_using_its_actual_type() {
    let snapshot = added();
    for route in ROUTES {
        let probe = prepared(&snapshot, route, "aStringStoredThenAdded");
        assert!(!unerases_a_value_read(&probe), "{route:?}");
        assert_eq!(
            calls(&probe, "nts_assertion_failed").count(),
            0,
            "{route:?}: addition uses the held string"
        );
    }
}

#[test]
fn a_proved_claim_reads_its_payload_unchecked() {
    // The control: the same writers, the wide one storing a number.
    let snapshot = added();
    for route in ROUTES {
        let probe = prepared(&snapshot, route, "aNumberStoredThenAdded");
        assert_eq!(
            calls(&probe, "nts_to_primitive").count(),
            0,
            "{route:?}: the proof licenses the read"
        );
        assert_eq!(
            calls(&probe, "nts_assertion_failed").count(),
            0,
            "{route:?}"
        );
        assert!(live(&probe).all(|kind| !matches!(
            kind,
            OpKind::Unerase {
                licence: Licence::RepresentationClaim { .. },
                ..
            }
        )));
    }
}

/// The test of an element with one way to its use must not hide the element
/// from the proof of where its field is stored; one of two elements reaches
/// its read by two ways, and has no proof.
#[test]
fn a_tested_element_keeps_its_field_read_contract_only_with_one_way_in() {
    let snapshot = field_read();
    for route in ROUTES {
        let options = hir::Options {
            provider: route.1,
            ..hir::Options::new(route.0, hir::EntryUnwind::Terminal)
        };
        let program = hir::prepare_with(&snapshot, &options)
            .unwrap_or_else(|error| panic!("{route:?} prepares: {error:?}"))
            .program;
        let contracts = hir::interface_access::read_contracts(&program);
        for (name, wanted) in [("Pool#get idle", 1), ("Pool#idleOf", 0)] {
            let at = program
                .funcs
                .iter()
                .position(|func| func.name == name)
                .unwrap_or_else(|| panic!("{route:?} keeps {name}"));
            assert!(
                tests_a_tag(std::slice::from_ref(&program.funcs[at])),
                "{route:?}: {name} tests its element"
            );
            assert_eq!(
                contracts
                    .iter()
                    .filter(|contract| contract.function == at)
                    .count(),
                wanted,
                "{route:?}: {name}"
            );
        }
    }
}

#[test]
fn typeof_of_an_unproved_claim_reads_the_payloads_tag() {
    let snapshot = asked();
    for route in ROUTES {
        let probe = prepared(&snapshot, route, "aStringKeyCompared");
        assert!(
            tests_a_tag(&probe),
            "{route:?}: the view's `number` does not answer `typeof`"
        );
    }
}

#[test]
fn typeof_of_a_proved_read_is_a_constant() {
    let snapshot = asked();
    for route in ROUTES {
        let keys = prepared(&snapshot, route, "aNumberKeyCompared");
        assert!(!tests_a_tag(&keys), "{route:?}: the proof answers the tag");
        // Proved a string, though the view says `number`: the payload's tag is
        // the answer, and the proof makes it a constant.
        let values = prepared(&snapshot, route, "aStringValueAsked");
        assert!(!tests_a_tag(&values), "{route:?}");
        assert_eq!(calls(&values, "nts_tag_name").count(), 0, "{route:?}");
        assert!(
            live(&values).any(|kind| *kind == OpKind::ConstString("string".into())),
            "{route:?}: `typeof` spells the proved tag"
        );
    }
}

#[test]
fn an_unproved_claim_stored_elsewhere_carries_its_payloads_tag() {
    let snapshot = asked();
    let spells = |family: &[Func], tag: &str| {
        live(family).any(|kind| *kind == OpKind::ConstString(tag.into()))
    };
    for route in ROUTES {
        // The first map's read is a string claimed a number: its erasure into
        // the second map is the string, so the second map's key is one too.
        let forwarded = prepared(&snapshot, route, "aStringValueForwarded");
        assert!(
            spells(&forwarded, "string"),
            "{route:?}: the key is the payload"
        );
        assert!(
            !spells(&forwarded, "number"),
            "{route:?}: not the view's type"
        );
        let control = prepared(&snapshot, route, "aNumberValueForwarded");
        assert!(
            spells(&control, "number"),
            "{route:?}: a proved number stays one"
        );
    }
}

#[test]
fn an_unproved_claims_printer_can_raise_into_its_handler() {
    let snapshot = printed();
    for route in ROUTES {
        let probe = prepared(&snapshot, route, "aNumberMapPrinted");
        assert_eq!(
            calls(&probe, "nts_to_primitive").count(),
            0,
            "{route:?}: the formatter converts an object behind the claim"
        );
        assert!(
            calls(&probe, "nts_value_to_string").count() >= 1,
            "{route:?}: the payload converts as an erased value"
        );
        assert!(
            calls(&probe, "nts_raising").count() >= 1,
            "{route:?}: a printer that throws is tested for, as lowering tests it"
        );
    }
}

#[test]
fn an_implicit_conversion_of_a_claim_throws_for_a_symbol() {
    let snapshot = interpolated();
    for route in ROUTES {
        // The formatter handles the Symbol tag and the pending exception
        // branch reaches the catch, which never reads the TypeError itself.
        let interpolated = prepared(&snapshot, route, "aSymbolInterpolated");
        assert!(
            calls(&interpolated, "nts_value_to_implicit_string").count() >= 1,
            "{route:?}: `ToString` lets the formatter test for a symbol"
        );
        assert!(
            calls(&interpolated, "nts_raising").count() >= 1,
            "{route:?}: the formatter's Symbol error reaches the handler"
        );
        let spelled = prepared(&snapshot, route, "aSymbolSpelled");
        assert!(
            calls(&spelled, "nts_value_to_string").count() >= 1,
            "{route:?}: `String` can format the original symbol"
        );
        assert!(!unerases_a_value_read(&spelled), "{route:?}");
        // Proved a number: the number's own text, no symbol test.
        let proved = prepared(&snapshot, route, "aNumberInterpolated");
        assert!(!tests_a_tag(&proved), "{route:?}");
        for helper in [
            "nts_value_to_string",
            "nts_value_to_implicit_string",
            "nts_raising",
        ] {
            assert_eq!(calls(&proved, helper).count(), 0, "{route:?}: {helper}");
        }
    }
}
