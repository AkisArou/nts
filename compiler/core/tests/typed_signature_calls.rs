//! A call through a signature takes the typed entry exactly where every
//! closure that can arrive writes the ABI the site spells.
//!
//! 519195e49 sent every such call to the erased entry, which was the cure for
//! the misread where it is needed and a box per call where it is not:
//! `closure-merge` went 14x slower on the JVM. `merged` and `drive` are that
//! benchmark's shape and must call no erased entry; `callWide` (a closure
//! taking its parameter at another representation) and `callFewer` (one
//! declaring fewer parameters than the call passes) are 519195e49's cases and
//! must never take the signature's typed entry: they keep the erased one, or,
//! once `class_sets` knows the classes, call each closure's own body.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir::{self, Callee, OpKind};
use nts_frontend_ts::Frontend;

use crate::repo_input;

#[test]
fn a_signature_call_is_typed_only_where_every_arriving_closure_agrees() {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs/typed-signature-calls/tsconfig.json");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("snapshot");
    assert!(!snapshot.has_errors());
    let prepared = hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("prepared HIR");
    let program = &prepared.program;
    assert!(program.uncompiled.is_empty(), "{:?}", program.uncompiled);
    let erased = program.erased_call_slot.expect("the program has closures");
    let through_erased = |name: &str| {
        let body = program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .unwrap_or_else(|| panic!("{name} is compiled"));
        body.values.iter().any(|op| {
            matches!(op.kind, OpKind::Call { callee: Callee::Closure { slot }, .. } if slot == erased)
        })
    };
    for typed in ["merged", "drive"] {
        assert!(
            !through_erased(typed),
            "{typed}: every closure that can arrive agrees, so no erased entry"
        );
    }
    // Where a closure that can arrive disagrees, the call must never take the
    // signature's typed entry: that is the misread. It keeps the erased
    // entry, or -- its classes known (`class_sets`) -- calls each closure's own
    // body at that closure's own representation, which is exact too.
    let through_typed = |name: &str| {
        let body = program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .unwrap_or_else(|| panic!("{name} is compiled"));
        body.values.iter().any(|op| {
            matches!(op.kind, OpKind::Call { callee: Callee::Closure { slot }, .. } if slot != erased)
        })
    };
    for kept in ["callWide", "callFewer"] {
        assert!(
            !through_typed(kept),
            "{kept}: a closure that can arrive disagrees, so the typed entry is never taken"
        );
    }
    // Exactly the one signature `merged` and `drive` share is published: the
    // two that a closure disagrees with are not, and neither is a closure's
    // own signature that nothing calls through.
    assert_eq!(
        program.typed_signatures.len(),
        1,
        "{:?}",
        program.typed_signatures
    );
}

/// A typed signature every call through which passes a whole number, and every
/// closure under which answers one, is narrowed with its closures: the entry
/// takes and returns `i32` (closure-merge's shape). Typed but not narrowed, the
/// call kept a double loop counter that clang spilled across it every
/// iteration, and the row ran slower than the uniform entry it replaced.
#[test]
fn a_typed_signature_over_whole_numbers_is_narrowed_with_its_closures() {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs/typed-signature-narrowed/tsconfig.json");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("snapshot");
    assert!(!snapshot.has_errors());
    let prepared = hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("prepared HIR");
    let program = &prepared.program;
    let [signature] = program.typed_signatures.iter().collect::<Vec<_>>()[..] else {
        panic!("one typed signature: {:?}", program.typed_signatures);
    };
    let entry = format!("{signature}#call");
    let declared = program
        .funcs
        .iter()
        .find(|func| func.name == entry)
        .unwrap_or_else(|| panic!("{entry} is declared"));
    let int = hir::HirType::Int {
        bits: 32,
        signed: true,
    };
    assert_eq!(declared.params[1].ty, int, "{entry}'s parameter");
    assert_eq!(declared.return_type, int, "{entry}'s result");
}

/// Reference counting resolves a growing write's slot with a runtime helper
/// handed the array and the index, after lowering chose the typed signatures.
/// `demo`'s `kept[next] = () => ...` writes into an array of a typed
/// signature, and the verifier called that signature entered from elsewhere
/// (`TypedSignatureEntered`) when the helper's index and the array itself were
/// read as values that could become its elements. Both C and LLVM prepare
/// it, and the signature stays typed.
#[test]
fn a_counted_slot_resolution_enters_no_typed_signature() {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs/an-object-handed-through-a-function-value/tsconfig.json")
        .canonicalize_utf8()
        .expect("the fixture is checked in");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("snapshot");
    assert!(!snapshot.has_errors());
    for backend in [
        nts_core::hir::backend::Backend::C,
        nts_core::hir::backend::Backend::Llvm,
    ] {
        let options = hir::Options {
            provider: hir::Memory::ReferenceCounting,
            ..hir::Options::new(backend, nts_core::hir::EntryUnwind::Terminal)
        };
        let prepared = match hir::prepare_with(&snapshot, &options) {
            Ok(prepared) => prepared,
            Err(hir::Unprepared::Invalid(problems)) => panic!("{backend:?}: {problems:?}"),
            Err(hir::Unprepared::Rejected(errors)) => panic!("{backend:?}: {errors:?}"),
        };
        let program = &prepared.program;
        assert!(program.uncompiled.is_empty(), "{:?}", program.uncompiled);
        assert!(
            !program.typed_signatures.is_empty(),
            "{backend:?}: the closures' signature stays typed"
        );
    }
}

/// A closure body returning a closure it captured records that closure's
/// arrival at the signature as a closure, by its id, though the body's own
/// builder never laid it out. Counted opaque, it marked `Reader` as entered
/// without a record, and the calls through `Reader` took the erased entry.
/// `concise` and `block` return it from a concise and a block body.
#[test]
fn a_captured_closure_returned_by_a_closure_keeps_its_signature_typed() {
    let project = Utf8PathBuf::try_from(repo_input::project(
        "compiler/core/tests/programs/typed-signature-captured-closure",
    ))
    .expect("a UTF-8 fixture path");
    let config = project.join("tsconfig.json");
    let snapshot = Frontend::new(project)
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("snapshot");
    assert!(!snapshot.has_errors());
    let prepared = hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::Jvm,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("prepared HIR");
    let program = &prepared.program;
    assert!(program.uncompiled.is_empty(), "{:?}", program.uncompiled);
    // `Reader` is the one signature the program calls through.
    assert_eq!(
        program.typed_signatures.len(),
        1,
        "{:?}",
        program.typed_signatures
    );
}
