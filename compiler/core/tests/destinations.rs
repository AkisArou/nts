//! A string built only to be appended is built where it is appended
//! (`hir::destinations`).
//!
//! `tests/programs/a-string-built-where-it-is-appended` compares every shape
//! with node, which the variants do not change. What it cannot say is that
//! they exist and are called. Prepared for reference counting: `quote`,
//! `member`, `pick` and `tree` each have a variant; no call to `member` is
//! left, every one sent to `member#into`, and `member` itself is gone (C
//! refuses an uncalled static function under `-Werror`); and `tree#into`
//! appends its two
//! subtrees through `tree#into` itself, a recursion the pass reaches without
//! a depth bound.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, Callee, Memory, OpKind, Options};
use nts_frontend_ts::Frontend;

const PROGRAM: &str = "a-string-built-where-it-is-appended";

fn prepared() -> hir::Program {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(PROGRAM)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{PROGRAM} is checked in"));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    let options = Options {
        provider: Memory::ReferenceCounting,
        ..Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        )
    };
    hir::prepare_with(&snapshot, &options)
        .expect("prepared HIR verifies")
        .program
}

/// How many direct calls `func` makes to `callee`.
fn calls(func: &hir::Func, callee: &str) -> usize {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter(|op| {
            matches!(
                &func.values[op.0 as usize].kind,
                OpKind::Call { callee: Callee::Direct(name), .. } if name == callee
            )
        })
        .count()
}

#[test]
fn a_string_built_only_to_be_appended_is_built_where_it_is_appended() {
    let program = prepared();
    let named = |name: &str| {
        program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .unwrap_or_else(|| panic!("`{name}` is in the prepared program"))
    };
    for variant in ["quote#into", "member#into", "pick#into", "tree#into"] {
        named(variant);
    }
    let everywhere = |callee: &str| {
        program
            .funcs
            .iter()
            .map(|func| calls(func, callee))
            .sum::<usize>()
    };
    assert_eq!(everywhere("member"), 0, "a call of `member` is left");
    assert!(
        program.funcs.iter().all(|func| func.name != "member"),
        "`member`, which nothing calls now, is still in the program"
    );
    assert!(everywhere("member#into") > 0, "nothing calls `member#into`");
    let tree = named("tree#into");
    assert_eq!(
        calls(tree, "tree#into"),
        2,
        "`tree#into` appends both subtrees itself"
    );
    assert_eq!(calls(tree, "tree"), 0, "`tree#into` calls the original");
}

/// Whether `func` measures some string from where its parameter `slot` ended
/// on entry: a `sub` of that parameter's length from another length.
fn measures_from_parameter(func: &hir::Func, slot: u32) -> bool {
    let kind = |value: hir::ValueId| &func.values[value.0 as usize].kind;
    func.blocks.iter().flat_map(|block| &block.ops).any(|op| {
        matches!(
            kind(*op),
            OpKind::Binary { op: hir::BinOp::Sub, lhs, rhs }
                if matches!(kind(*lhs), OpKind::Length(_))
                    && matches!(kind(*rhs), OpKind::Length(of) if matches!(kind(*of), OpKind::Param(at) if *at == slot))
        )
    })
}

/// A variant appends onto its caller's string, so the string-limit checks
/// inside it measure what the original's own string would have: the length
/// past where the caller's string ended on entry (`quote#into`, whose last
/// parameter is the caller's string). The caller checks the whole string
/// after the call returns: `serialize` measures `member#into`'s answer. The
/// control: no function that is not a variant measures from a parameter.
#[test]
fn a_variant_checks_its_own_string_and_its_caller_the_whole() {
    let program = prepared();
    let named = |name: &str| {
        program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .unwrap_or_else(|| panic!("`{name}` is in the prepared program"))
    };
    for variant in ["quote#into", "member#into", "tree#into"] {
        let func = named(variant);
        let into = u32::try_from(func.params.len() - 1).unwrap();
        assert!(
            measures_from_parameter(func, into),
            "`{variant}` measures its own string from where its caller's ended"
        );
    }
    let serialize = named("serialize");
    let kind = |value: hir::ValueId| &serialize.values[value.0 as usize].kind;
    assert!(
        serialize
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .any(|op| matches!(kind(*op), OpKind::Length(of)
                if matches!(kind(*of), OpKind::Call { callee: Callee::Direct(name), .. } if name == "member#into"))),
        "`serialize` checks the whole string `member#into` answers"
    );
    for func in program
        .funcs
        .iter()
        .filter(|func| !func.name.contains("#into"))
    {
        for slot in 0..u32::try_from(func.params.len()).unwrap() {
            assert!(
                !measures_from_parameter(func, slot),
                "`{}` is no variant and measures from parameter {slot}",
                func.name
            );
        }
    }
}
