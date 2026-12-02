//! A checked read proves its slot for later accesses on every path
//! (`bounds::read_slots`): in `tests/programs/a-store-at-a-slot-a-read-proved`
//! the stores after a read of the same slot lose their checks, and each
//! control, which differs from `bump` in one thing that may shorten the array
//! or leaves the slot unproven, keeps its store checked: a field write that
//! may store the array's field through another type, a loop whose index moves
//! on before the store, a join where one arm did not read.
#![allow(clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, OpKind, backend::Backend};
use nts_frontend_ts::Frontend;

fn prepared(backend: Backend) -> hir::Program {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs/a-store-at-a-slot-a-read-proved/tsconfig.json")
        .canonicalize_utf8()
        .expect("checked-in fixture");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("snapshot");
    assert!(!snapshot.has_errors());
    hir::prepare(&snapshot, backend, hir::EntryUnwind::Terminal)
        .expect("prepared HIR")
        .program
}

/// Checked and unchecked array stores in the function named `name`.
fn stores(program: &hir::Program, name: &str) -> (usize, usize) {
    let func = program
        .funcs
        .iter()
        .find(|func| func.name == name)
        .unwrap_or_else(|| panic!("{name} is compiled"));
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .fold((0, 0), |(checked, unchecked), value| {
            match func.value(*value).kind {
                OpKind::ArraySet { checked: true, .. } => (checked + 1, unchecked),
                OpKind::ArraySet { checked: false, .. } => (checked, unchecked + 1),
                _ => (checked, unchecked),
            }
        })
}

#[test]
fn a_store_after_a_read_of_its_slot_keeps_no_check() {
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let program = prepared(backend);
        for name in [
            "bump",
            "Towers#push",
            "Towers#pop",
            "Box#bump",
            "Box#bumpAcrossAnotherField",
            "bumpEach",
            "bumpAfterBothArmsRead",
        ] {
            assert_eq!(stores(&program, name), (0, 1), "{name} on {backend:?}");
        }
    }
}

#[test]
fn a_store_the_read_does_not_prove_keeps_its_check() {
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let program = prepared(backend);
        for name in [
            "bumpAcrossAPop",
            "bumpAcrossALengthSet",
            "bumpAcrossAnAlias",
            "bumpAcrossACall",
            "bumpTheNextSlot",
            "bumpInACatch",
            "bumpAnOptionalSlot",
            "bumpAcrossAnAwait__resume",
            "bumpAcrossAYield__resume",
            "Box#bumpAcrossASubclassWrite",
            "bumpEachNext",
            "bumpAfterOneArmRead",
        ] {
            let (checked, _) = stores(&program, name);
            assert!(checked > 0, "{name} on {backend:?} keeps its store checked");
        }
    }
}
