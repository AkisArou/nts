//! A record entry the program proved is read without a test, and so is a field
//! it wrote (`hir::present_entries`).
//!
//! `tests/programs/a-record-entry-known-to-be-there` compares every shape with
//! node, which a tested read answers as well, so which reads keep their test is
//! asserted here. In `a-record-key-holding-nothing` one key exists and holds
//! nothing, so the shapes that prove a key alone keep theirs.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, BinOp, Func, OpKind, Options};
use nts_frontend_ts::Frontend;

fn prepared(program: &str) -> hir::Program {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(program)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{program} is checked in"));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let options = Options::new(
        hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    );
    hir::prepare_with(&snapshot, &options)
        .expect("prepared HIR verifies")
        .program
}

/// The null tests `func` still makes.
fn tests(func: &Func) -> usize {
    let absent = |value: hir::ValueId| {
        matches!(
            func.value(value).kind,
            OpKind::ConstNull | OpKind::ConstUndefined
        )
    };
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter(|&&op| {
            matches!(func.value(op).kind,
                OpKind::Binary { op: BinOp::Eq | BinOp::Ne, lhs, rhs } if absent(lhs) || absent(rhs))
        })
        .count()
}

fn kept(program: &hir::Program, name: &str) -> usize {
    tests(
        program
            .funcs
            .iter()
            .find(|func| func.name.split('@').next() == Some(name))
            .unwrap_or_else(|| panic!("`{name}` is prepared")),
    )
}

#[test]
fn a_proved_entry_is_read_without_a_test() {
    let program = prepared("a-record-entry-known-to-be-there");
    for name in [
        "written",
        "lazy",
        "inside",
        "filled",
        "overKeys",
        "forIn",
        "Store#put",
    ] {
        assert_eq!(kept(&program, name), 0, "{name}");
    }
    for name in [
        "Store#replaced",
        "removed",
        "removedByAnotherName",
        "removedInTheWalk",
        "anotherKey",
        "eitherKey",
        "theOtherArm",
        "aKeyOfItsOwn",
    ] {
        assert_eq!(kept(&program, name), 1, "{name}");
    }
}

#[test]
fn a_key_that_may_hold_nothing_proves_no_entry() {
    let program = prepared("a-record-key-holding-nothing");
    for name in ["written", "lazy"] {
        assert_eq!(kept(&program, name), 0, "{name}");
    }
    for name in ["inside", "filled", "overKeys", "forIn"] {
        assert_eq!(kept(&program, name), 1, "{name}");
    }
}

/// `tests/programs/a-field-written-before-it-is-shown` compares every answer
/// with node.
#[test]
fn a_written_field_is_read_without_a_test() {
    let program = prepared("a-field-written-before-it-is-shown");
    for (name, tests) in [
        ("throughAWrite", 0),
        // The program's own.
        ("throughATest", 1),
        // Every store of a `value` in the program is of an object it made.
        ("throughACall", 0),
        ("throughNothing", 1),
    ] {
        assert_eq!(kept(&program, name), tests, "{name}");
    }
}
