//! Context may type an allocation through a choice, but cannot reinterpret an
//! existing erased array or turn a hole into a stored null.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::repo_input;
use camino::Utf8PathBuf;
use nts_core::hir;
use nts_frontend_ts::Frontend;

fn prepared(fixture: &std::path::Path) -> hir::Prepared {
    let config = Utf8PathBuf::try_from(fixture.join("tsconfig.json")).expect("UTF-8 fixture path");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("snapshot");
    assert!(!snapshot.has_errors(), "{:#?}", snapshot.diagnostics);
    hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("prepared HIR verifies")
}

/// A refusal names an element as the program does, never by the compiler's own
/// debug text (`Managed(String)`, `Float { bits: 64 }`).
fn names_no_internal_type(diagnostics: &[nts_diagnostics::Diagnostic]) {
    for diagnostic in diagnostics {
        for internal in ["Managed(", "Float {", "Int {", "Erased"] {
            assert!(
                !diagnostic.message.contains(internal),
                "`{internal}` in: {}",
                diagnostic.message
            );
        }
    }
}

#[test]
fn allocating_through_a_choice_compiles_every_subject_and_control() {
    let prepared = prepared(&repo_input::project(
        "tests/programs/an-array-allocation-keeps-its-type-past-a-choice",
    ));
    assert!(
        prepared.diagnostics.is_empty(),
        "{:#?}",
        prepared.diagnostics
    );
    for name in [
        "conditional",
        "ifElseControl",
        "strings",
        "stringsControl",
        "parenthesized",
        "nested",
        "nullish",
        "disjunction",
        "conjunction",
    ] {
        assert!(
            prepared.program.funcs.iter().any(|func| func.name == name),
            "{name} must reach preparation"
        );
    }
}

#[test]
fn a_choice_keeps_the_erased_width_and_nullable_holes_refusals() {
    for (fixture, message, control) in [
        (
            repo_input::project("tests/refusals/a-choice-does-not-reinterpret-an-erased-array"),
            "the two hold different widths",
            "typedControl",
        ),
        (
            repo_input::project("tests/refusals/a-choice-keeps-the-holes-check-through-a-generic"),
            "whose holes read as `undefined` where a null slot of it reads as `null`",
            "filledControl",
        ),
    ] {
        let prepared = prepared(&fixture);
        assert!(
            prepared
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.message.contains(message)),
            "{fixture:?} must retain its specific refusal: {:#?}",
            prepared.diagnostics
        );
        names_no_internal_type(&prepared.diagnostics);
        assert!(
            prepared
                .program
                .funcs
                .iter()
                .any(|func| func.name == control),
            "{fixture:?}'s {control} must compile"
        );
    }
}

#[test]
fn an_unrepresentable_annotation_cannot_alias_a_string_array() {
    let refused = prepared(&repo_input::project(
        "tests/refusals/a-string-array-widened-to-hold-a-cycle",
    ));
    assert!(
        refused.diagnostics.iter().any(|diagnostic| {
            diagnostic
                .message
                .contains("an array of `string` where an array of `Object` is wanted")
        }),
        "{:#?}",
        refused.diagnostics
    );
    names_no_internal_type(&refused.diagnostics);
    assert!(!refused.program.funcs.iter().any(|func| func.name == "work"));

    let control = prepared(&repo_input::project(
        "tests/refusals/a-string-array-widened-to-hold-a-cycle-control",
    ));
    assert!(control.diagnostics.is_empty(), "{:#?}", control.diagnostics);
    assert!(control.program.funcs.iter().any(|func| func.name == "work"));
}

#[test]
fn array_destination_refusals_cover_each_conversion_and_preserve_controls() {
    for (fixture, rejected) in [
        (
            repo_input::project(
                "tests/refusals/a-destructuring-annotation-widens-existing-array-storage",
            ),
            &["work"][..],
        ),
        (
            repo_input::project(
                "tests/refusals/an-array-assertion-widens-to-unrepresentable-storage",
            ),
            &["work"][..],
        ),
        (
            repo_input::project("tests/refusals/an-assignment-widens-existing-array-storage"),
            &["assigned", "defaulted", "instantiated"][..],
        ),
        (
            repo_input::project(
                "tests/refusals/an-array-annotation-needs-an-element-representation",
            ),
            &[
                "functions",
                "boxedStrings",
                "emptyElements",
                "readonlyAlias",
            ][..],
        ),
    ] {
        let subject = prepared(&fixture);
        assert_eq!(
            subject
                .diagnostics
                .iter()
                .filter(|diagnostic| {
                    diagnostic.code == "NTS1001"
                        && diagnostic
                            .message
                            .contains("is wanted, whose representation is unknown")
                })
                .count(),
            rejected.len(),
            "{fixture:?}: {:#?}",
            subject.diagnostics,
        );
        names_no_internal_type(&subject.diagnostics);
        for name in rejected {
            assert!(
                !subject.program.funcs.iter().any(|func| func.name == *name),
                "{fixture:?}'s {name} must refuse"
            );
        }
        assert!(
            subject
                .program
                .funcs
                .iter()
                .any(|func| func.name == "control"),
            "{fixture:?}'s control must compile"
        );
    }
}

#[test]
fn arrays_of_two_widths_are_named_as_the_program_spells_them() {
    let subject = prepared(&repo_input::project(
        "tests/refusals/a-bun-covariant-array-receives-a-string",
    ));
    assert!(
        subject.diagnostics.iter().any(|diagnostic| diagnostic
            .message
            .contains("an array of `number[]` where an array of erased values is wanted")),
        "{:#?}",
        subject.diagnostics
    );
    names_no_internal_type(&subject.diagnostics);
}
