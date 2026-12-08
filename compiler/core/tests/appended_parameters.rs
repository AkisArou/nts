//! A string parameter appended onto is taken over (`own::appended_parameters`).
//!
//! `tests/programs/a-string-parameter-appended-onto-is-taken-over` compares
//! every function with node, which ownership does not change. What it cannot
//! say is which parameters are taken over. Here, on the program prepared
//! without counting and native exact copies: `add`, `addBoth`, `relay`,
//! `either` and `joined` take their first
//! parameter over; `measured`, `twiceOnAPath`, `looped`, the exported
//! `addExported` and `addKept`, whose caller keeps its argument, do not.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, Callee, Memory, OpKind, Options, ValueId, backend::Backend};
use nts_frontend_ts::Frontend;

const PROGRAM: &str = "a-string-parameter-appended-onto-is-taken-over";

fn prepared(backend: Backend, provider: Memory) -> hir::Program {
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
        provider,
        ..Options::new(backend, nts_core::hir::EntryUnwind::Terminal)
    };
    hir::prepare_with(&snapshot, &options)
        .expect("prepared HIR verifies")
        .program
}

#[test]
fn a_string_parameter_appended_onto_is_taken_over() {
    let program = prepared(Backend::Jvm, Memory::NoGc);
    let summaries = hir::own::summarize(&program, &program.layouts);
    let takes_first = |name: &str| {
        assert!(
            program.funcs.iter().any(|func| func.name == name),
            "`{name}` is still in the program"
        );
        summaries
            .consumes(name)
            .is_some_and(|slots| slots.contains(&0))
    };
    for name in ["add", "addBoth", "relay", "either", "joined"] {
        assert!(
            takes_first(name),
            "`{name}` gives its string away and takes it over"
        );
    }
    for name in [
        "measured",
        "twiceOnAPath",
        "looped",
        "addExported",
        "addKept",
    ] {
        assert!(!takes_first(name), "`{name}` keeps borrowing its string");
    }
}

#[test]
fn a_native_chain_keeps_its_taken_parameter_as_the_destination() {
    let program = prepared(Backend::C, Memory::ReferenceCounting);
    let chain = program
        .funcs
        .iter()
        .find(|func| func.name == "addBoth")
        .expect("addBoth is still compiled");
    let mut appends = Vec::new();
    for &value in chain.blocks.iter().flat_map(|block| &block.ops) {
        let op = &chain.value(value).kind;
        assert!(!matches!(op, OpKind::ConcatParts(_)));
        if let OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } = op
            && name == "nts_str_append"
        {
            appends.push((value, args.as_slice()));
        }
    }
    let [(first, left), (_, right)] = appends.as_slice() else {
        panic!("two consuming appends: {appends:?}");
    };
    assert_eq!(*left, [ValueId(0), ValueId(1)]);
    assert_eq!(*right, [*first, ValueId(2)]);
}
