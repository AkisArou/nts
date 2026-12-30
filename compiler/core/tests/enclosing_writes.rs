//! Where an assignment to a name writes, when the builder lowering it holds no
//! binding for the name.
//!
//! A literal's accessor binds its captures and writes through the enclosing
//! function's cells. An unbound write in a local class still refuses at its
//! target. A first write to the body's own local still creates its binding,
//! including in an inline promise executor.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, lower::Lowered};
use nts_frontend_ts::Frontend;
use nts_semantic_schema::SemanticSnapshot;

fn snapshot(corpus: &str, fixture: &str) -> SemanticSnapshot {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests")
        .join(corpus)
        .join(fixture)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/{corpus}/{fixture} is checked in"));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    snapshot
}

fn lowered(corpus: &str, fixture: &str) -> Lowered {
    hir::lower::lower(&snapshot(corpus, fixture))
}

#[test]
fn a_class_member_writing_an_enclosing_local_refuses_at_the_target() {
    let fixture = "a-local-class-method-writing-an-enclosing-local";
    let lowered = lowered("refusals", fixture);
    let source = std::fs::read_to_string(
        Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/refusals")
            .join(fixture)
            .join("src/main.ts"),
    )
    .expect("the fixture's source");
    let target =
        u32::try_from(source.find("value = next").expect("the write")).expect("a small source");
    let refused: Vec<_> = lowered
        .diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.code == "NTS1001"
                && diagnostic
                    .message
                    .contains("`value`, a name from an enclosing scope")
        })
        .collect();
    assert_eq!(
        refused.len(),
        1,
        "{fixture}: the write refuses once, by name: {:?}",
        lowered.diagnostics
    );
    assert_eq!(
        refused[0].primary.span.start, target,
        "{fixture}: at the assignment's target"
    );
}

#[test]
fn literal_member_captures_compile_at_their_normal_entries() {
    let lowered = lowered("programs", "a-literal-setter-writing-an-enclosing-local");
    assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
    for name in [
        "afterSetter",
        "sharedWithReader",
        "afterReturning",
        "writeBeforeThrow",
        "forwardRead",
    ] {
        assert!(lowered.program.funcs.iter().any(|func| func.name == name));
    }
}

#[test]
fn indexed_reads_after_a_captured_shrink_need_an_absence_test() {
    let fixture = "a-literal-member-invalidating-an-indexed-read";
    let lowered = lowered("refusals", fixture);
    let diagnostics: Vec<_> = lowered
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.message.contains("#1296"))
        .collect();
    assert_eq!(diagnostics.len(), 1, "{:?}", lowered.diagnostics);
    assert_eq!(diagnostics[0].code, "NTS1001");

    let fixture = "a-captured-indexed-read-observes-absence-through-storage";
    let projections = self::lowered("refusals", fixture);
    let refused: Vec<_> = projections
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "NTS1001" && diagnostic.message.contains("#1296"))
        .collect();
    let source = std::fs::read_to_string(
        Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/refusals")
            .join(fixture)
            .join("src/main.ts"),
    )
    .expect("the fixture's source");
    for export in [
        "throughArgument",
        "throughField",
        "nullishWithTypeAssertion",
    ] {
        let export_start = source.find(&format!("export function {export}")).unwrap();
        let member_start = export_start + source[export_start..].find("get effect()").unwrap();
        assert!(
            refused.iter().any(|diagnostic| {
                usize::try_from(diagnostic.primary.span.start).unwrap() == member_start
            }),
            "{export}: the authored member must refuse: {:?}",
            projections.diagnostics,
        );
    }
    assert_eq!(refused.len(), 3, "{:?}", projections.diagnostics);
    // Both reads are tested after the call through an interface and a helper.
    for export in ["afterCallingStoredMethod", "afterCallingStoredFunction"] {
        let function = projections
            .program
            .funcs
            .iter()
            .find(|func| func.name == export)
            .expect("the tested read compiles");
        assert!(function.blocks.iter().any(|block| {
            let hir::Terminator::Branch { cond, .. } = block.terminator else {
                return false;
            };
            matches!(function.value(cond).kind, hir::OpKind::IndexPresent { .. })
        }));
    }
    assert!(projections.program.funcs.iter().any(|func| {
        func.name == "throughSharedBuffer"
            && func.values.iter().any(|value| {
                value.ty == hir::HirType::Erased
                    && matches!(value.kind, hir::OpKind::ArrayGet { .. })
            })
    }));

    let control = self::lowered("programs", "a-literal-accessor-reads-current-bounds");
    assert!(control.diagnostics.is_empty(), "{:?}", control.diagnostics);
    assert!(control.program.funcs.iter().any(|func| {
        func.name == "unrelatedIndexAfterGetter"
            && func
                .values
                .iter()
                .any(|value| matches!(value.kind, hir::OpKind::ArrayGet { checked: true, .. }))
    }));
}

#[test]
fn literal_member_captures_preserve_parameter_and_receiver_layouts() {
    let snapshot = snapshot(
        "programs",
        "a-literal-member-capture-keeps-its-receiver-layout",
    );
    let prepared = hir::prepare(
        &snapshot,
        hir::backend::Backend::C,
        hir::EntryUnwind::Terminal,
    )
    .expect("valid capture and receiver stores after the parameter entry is prepared");
    for name in [
        "defaultCell",
        "defaultControl",
        "concreteSupply",
        "genericSupply",
        "conditionalData",
        "loopData",
        "sharedDefaultData",
        "suppliedDefaultData",
    ] {
        assert!(
            prepared.program.funcs.iter().any(|func| func.name == name),
            "{name} lowered: {:?}",
            prepared.diagnostics
        );
    }
    assert!(
        prepared.diagnostics.is_empty(),
        "{:?}",
        prepared.diagnostics
    );
}

#[test]
fn refused_literal_members_leave_other_fields_available() {
    for (fixture, reason, entries) in [
        (
            "a-capturing-getter-on-a-conditional-literal",
            "`n`, a name from an enclosing scope",
            &["conditionalData"][..],
        ),
        (
            "a-literal-getter-capturing-a-per-iteration-binding",
            "`i`, a name from an enclosing scope",
            &["loopData"],
        ),
        (
            "a-shared-default-with-a-dormant-capturing-getter",
            "`n`, captured above its own declaration",
            &["sharedDefaultData", "suppliedDefaultData"],
        ),
        (
            "a-shared-literal-member-without-an-outer-environment",
            "`n`, a name from an enclosing scope",
            &["run", "control"],
        ),
    ] {
        let snapshot = snapshot("refusals", fixture);
        let prepared = hir::prepare(
            &snapshot,
            hir::backend::Backend::C,
            hir::EntryUnwind::Terminal,
        )
        .expect("valid allocation and data reads despite the member refusal");
        let [diagnostic] = prepared.diagnostics.as_slice() else {
            panic!(
                "{fixture}: expected one refusal, got {:?}",
                prepared.diagnostics
            );
        };
        assert_eq!(diagnostic.code, "NTS1001", "{fixture}: {diagnostic:?}");
        assert!(
            diagnostic.message.contains(reason),
            "{fixture}: {diagnostic:?}"
        );
        for name in entries {
            assert!(
                prepared.program.funcs.iter().any(|func| func.name == *name),
                "{fixture}: {name} lowered"
            );
        }
    }
}

#[test]
fn folded_branches_do_not_reserve_member_environments() {
    let subject = lowered("programs", "a-dead-literal-member-capture-in-a-default");
    assert!(subject.diagnostics.is_empty(), "{:?}", subject.diagnostics);
    for name in [
        "dead",
        "control",
        "constantDead",
        "nestedArrow",
        "live",
        "conditionThrows",
    ] {
        assert!(subject.program.funcs.iter().any(|func| func.name == name));
    }
    assert_eq!(
        subject
            .program
            .layouts
            .iter()
            .filter(|layout| layout.name.starts_with("MemberEnvironment"))
            .count(),
        1,
        "only the live control reserves a capture environment"
    );
}

#[test]
fn nested_literal_members_use_only_the_environments_their_builds_store() {
    for (corpus, fixture, environments) in [
        (
            "programs",
            "a-skipped-nullish-fallback-in-a-literal-default",
            0,
        ),
        (
            "refusals",
            "a-shared-literal-member-without-an-outer-environment",
            0,
        ),
        (
            "programs",
            "a-literal-member-building-a-capturing-literal",
            2,
        ),
    ] {
        let subject = lowered(corpus, fixture);
        assert!(
            subject.program.funcs.iter().any(|func| func.name == "run"),
            "{fixture}: {:?}",
            subject.diagnostics
        );
        assert_eq!(
            subject
                .program
                .layouts
                .iter()
                .filter(|layout| layout.name.starts_with("MemberEnvironment"))
                .count(),
            environments,
            "{fixture}"
        );
    }
}

#[test]
fn discarded_reads_and_caller_filled_defaults_keep_their_bindings() {
    for (fixture, environments) in [
        ("a-literal-method-with-a-discarded-capture", 0),
        ("a-literal-getter-with-a-discarded-capture", 1),
        ("a-getter-building-another-getter-through-a-default", 1),
    ] {
        let subject = lowered("programs", fixture);
        assert!(
            subject.diagnostics.is_empty(),
            "{fixture}: {:?}",
            subject.diagnostics
        );
        assert!(subject.program.funcs.iter().any(|func| func.name == "run"));
        assert_eq!(
            subject
                .program
                .layouts
                .iter()
                .filter(|layout| layout.name.starts_with("MemberEnvironment"))
                .count(),
            environments,
            "{fixture}"
        );
    }
}

#[test]
fn self_allocation_with_no_capture_needs_no_environment() {
    for fixture in [
        "a-self-allocating-default-with-a-dead-capture",
        "a-self-allocating-default-with-a-dead-constant",
    ] {
        let subject = lowered("programs", fixture);
        assert!(
            subject.diagnostics.is_empty(),
            "{fixture}: {:?}",
            subject.diagnostics
        );
        assert!(subject.program.funcs.iter().any(|func| func.name == "run"));
        assert!(
            subject
                .program
                .layouts
                .iter()
                .all(|layout| !layout.name.starts_with("MemberEnvironment")),
            "{fixture}"
        );
    }
}

#[test]
fn asking_for_an_active_capture_plan_refuses_the_cycle() {
    let subject = lowered("refusals", "a-cycle-between-literal-member-capture-plans");
    assert!(
        subject.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "NTS1001"
                && diagnostic
                    .message
                    .contains("a cycle between literal member capture plans")
        }),
        "{:?}",
        subject.diagnostics
    );
    assert!(
        subject
            .program
            .funcs
            .iter()
            .any(|func| func.name == "control")
    );
}

#[test]
fn a_shared_interface_stays_available_to_the_class_supplier() {
    let lowered = lowered("refusals", "a-capturing-literal-at-a-shared-interface");
    assert!(lowered.diagnostics.iter().any(|diagnostic| {
        diagnostic.code == "NTS1001"
            && diagnostic
                .message
                .contains("`n`, a name from an enclosing scope")
    }));
    assert!(
        lowered
            .program
            .funcs
            .iter()
            .any(|func| func.name == "throughPlain"),
        "the class still supplies Reader: {:?}",
        lowered.diagnostics
    );
}

#[test]
fn a_first_write_to_the_bodys_own_local_still_binds() {
    let lowered = lowered(
        "programs",
        "a-literal-method-writing-an-enclosing-local-is-a-closure",
    );
    assert!(
        lowered.diagnostics.is_empty(),
        "the control compiles whole: {:?}",
        lowered.diagnostics
    );
    for name in [
        "afterMethod",
        "afterArrow",
        "firstWrite",
        "hoistedWrite",
        "executorFirstWrite",
    ] {
        assert!(
            lowered.program.funcs.iter().any(|func| func.name == name),
            "{name} is compiled"
        );
    }
}
