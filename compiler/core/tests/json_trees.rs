//! A value read as an object with fields or an array is tested for being a
//! container a parse built only where the program can reach a `JSON.parse` that
//! builds one (`hir::json_trees`).
//!
//! The first two programs differ in one word, the `export` that keeps the
//! parse. The answer needs a pruned program, so it is prepared for its exports.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, Callee, OpKind, Options};
use nts_frontend_ts::Frontend;

/// The calls of the two container tests in the prepared `program`.
fn container_tests(program: &str) -> usize {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs")
        .join(program)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{program} is checked in"));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    let options = Options::new(
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    );
    let prepared = hir::prepare_with(&snapshot, &options)
        .expect("prepared HIR verifies")
        .program;
    prepared
        .funcs
        .iter()
        .flat_map(|func| {
            let placed = func.blocks.iter().flat_map(|block| &block.ops);
            placed.map(|op| &func.values[op.0 as usize].kind)
        })
        .filter(|kind| {
            matches!(kind, OpKind::Call { callee: Callee::External(name), .. }
                if name == "nts_is_table" || name == "nts_is_tagged_array")
        })
        .count()
}

#[test]
fn a_parse_nothing_reaches_adds_no_test_for_a_dictionary() {
    assert_eq!(
        container_tests("a-dictionary-stop-with-no-reachable-parse"),
        0
    );
    assert_eq!(
        container_tests("a-dictionary-stop-with-a-reachable-parse"),
        2
    );
}

/// A dictionary parse builds a dictionary. An exported parsed object may keep
/// undeclared values in open JSON containers. Reading its typed array alone
/// keeps neither kind of open container.
#[test]
fn a_typed_parse_counts_by_what_it_builds() {
    assert_eq!(
        container_tests("a-dictionary-stop-with-a-typed-dictionary-parse"),
        2
    );
    assert_eq!(
        container_tests("a-dictionary-stop-with-a-typed-object-parse"),
        2
    );
    assert_eq!(
        container_tests("a-dictionary-stop-with-an-unobserved-typed-object-parse"),
        0
    );
}
