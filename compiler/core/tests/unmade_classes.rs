//! A class test keeps only the classes something makes, and an arm no value
//! can reach goes with its test (`hir::unmade_classes`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use camino::Utf8Path;
use nts_core::hir::{self, OpKind, backend::Backend};
use nts_frontend_ts::Frontend;

/// The classes `kind` still asks for, by their declared names.
fn asked(backend: Backend) -> BTreeSet<String> {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs/class-tests-nothing-passes/tsconfig.json");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    let program = hir::prepare(&snapshot, backend, hir::EntryUnwind::Terminal)
        .unwrap()
        .program;
    let kind = program
        .funcs
        .iter()
        .find(|func| func.name == "kind")
        .expect("`kind` is exported");
    kind.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter_map(|&op| match &kind.value(op).kind {
            OpKind::InstanceOf { classes, .. } => Some(classes),
            _ => None,
        })
        .flatten()
        .map(|class| {
            let named = |identity: &&hir::ClassIdentity| identity.types.contains(class);
            program.classes.iter().find(named).unwrap().name.clone()
        })
        .collect()
}

#[test]
fn a_test_asks_only_for_classes_something_makes() {
    let made: BTreeSet<String> = ["Kept", "Hosted"].map(str::to_owned).into();
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        assert_eq!(asked(backend), made, "{backend:?}");
    }
}
