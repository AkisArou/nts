//! Finite native chains size their one allocation before copying. A grown
//! buffer that dies at an append can still be reused by its destination.
//! The program fixtures compare the resulting strings with node.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, BinOp, Callee, Memory, OpKind, Options};
use nts_frontend_ts::Frontend;

fn prepared(project: &str) -> hir::Program {
    prepared_for(project, Memory::ReferenceCounting)
}

fn prepared_for(project: &str, provider: Memory) -> hir::Program {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(project)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{project} is checked in"));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    let options = Options {
        provider,
        ..Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        )
    };
    hir::prepare_with(&snapshot, &options)
        .expect("prepared HIR verifies")
        .program
}

/// Each function and its clones must have the same concatenation shape.
fn check_shape(program: &hir::Program, name: &str, check: impl Fn(&[&OpKind])) {
    let funcs = program.funcs.iter().filter(|func| {
        func.name == name
            || func
                .name
                .strip_prefix(name)
                .is_some_and(|tail| tail.starts_with('#'))
    });
    let mut found = false;
    for func in funcs {
        found = true;
        let kinds: Vec<_> = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .map(|&id| &func.value(id).kind)
            .collect();
        check(&kinds);
    }
    assert!(found, "expected a prepared body for {name}");
}

fn calls(kinds: &[&OpKind], helper: &str) -> usize {
    kinds.iter().filter(|kind| {
        matches!(kind, OpKind::Call { callee: Callee::External(called), .. } if called == helper)
    }).count()
}

fn direct_calls(kinds: &[&OpKind], target: &str) -> usize {
    kinds.iter().filter(|kind| {
        matches!(kind, OpKind::Call { callee: Callee::Direct(called), .. } if called == target)
    }).count()
}

fn copies(kinds: &[&OpKind], arity: usize) -> usize {
    kinds
        .iter()
        .filter(|kind| matches!(kind, OpKind::ConcatParts(parts) if parts.len() == arity))
        .count()
}

fn binary_concats(kinds: &[&OpKind]) -> usize {
    kinds
        .iter()
        .filter(|kind| {
            matches!(
                kind,
                OpKind::Binary {
                    op: BinOp::Concat,
                    ..
                }
            )
        })
        .count()
}

#[test]
fn a_finite_chain_has_one_exact_copy() {
    let program = prepared("a-string-chain-made-with-room");
    for (name, arity) in [("templates", 5), ("joined", 3), ("moved", 3)] {
        check_shape(&program, name, |kinds| {
            assert_eq!(copies(kinds, arity), 1, "{name}");
            assert_eq!(binary_concats(kinds), 0, "{name}");
            assert_eq!(calls(kinds, "nts_str_concat_grown"), 0, "{name}");
            assert_eq!(calls(kinds, "nts_str_append"), 0, "{name}");
        });
    }
    check_shape(&program, "kept", |kinds| {
        assert_eq!(binary_concats(kinds), 1);
        assert_eq!(calls(kinds, "nts_str_concat_grown"), 0);
    });
}

#[test]
fn a_substring_keeps_the_concat_span_in_its_frame() {
    for (provider, pair_frame) in [(Memory::NoGc, Some(2)), (Memory::ReferenceCounting, None)] {
        let program = prepared_for("a-substring-keeps-its-concat-bound", provider);
        for (name, frame) in [
            ("pair", pair_frame),
            ("triple", Some(3)),
            ("integerPart", Some(13)),
            ("numberPart", Some(42)),
            ("booleanPart", Some(7)),
            ("bigintPart", Some(42)),
        ] {
            check_shape(&program, name, |kinds| {
                let frames: Vec<_> = kinds
                    .iter()
                    .filter_map(|kind| match kind {
                        OpKind::Call {
                            callee: Callee::External(helper),
                            frame,
                            ..
                        } if helper == "nts_str_substring" => Some(*frame),
                        _ => None,
                    })
                    .collect();
                assert_eq!(frames, [frame], "{name} ({provider:?})");
                assert_eq!(copies(kinds, 3), usize::from(name != "pair"), "{name}");
            });
        }
    }
}

#[test]
fn a_materialized_prefix_is_consumed_at_its_last_read() {
    let program = prepared("a-concat-keeps-a-grown-destination");
    check_shape(&program, "lastRead", |kinds| {
        assert_eq!(copies(kinds, 3), 1);
        assert_eq!(calls(kinds, "nts_str_append"), 2);
    });
    check_shape(&program, "readAgain", |kinds| {
        assert_eq!(calls(kinds, "nts_str_append"), 1);
    });
    check_shape(&program, "branchLocalLastRead", |kinds| {
        assert_eq!(calls(kinds, "nts_str_append_number"), 1);
        assert_eq!(copies(kinds, 2), 0);
    });
}

#[test]
fn a_loop_accumulator_keeps_its_seed() {
    let program = prepared("a-concat-keeps-its-accumulator-seed");
    check_shape(&program, "plainSeed", |kinds| {
        assert_eq!(calls(kinds, "nts_str_append_number"), 1);
        assert_eq!(copies(kinds, 3), 0);
    });
    check_shape(&program, "serializerSeed", |kinds| {
        assert_eq!(direct_calls(kinds, "numberText#into"), 1);
        assert_eq!(
            copies(kinds, 3),
            1,
            "the right-hand side of the loop append"
        );
    });
    check_shape(&program, "finite", |kinds| {
        assert_eq!(calls(kinds, "nts_str_append_number"), 0);
        assert_eq!(copies(kinds, 3), 1);
    });
    check_shape(&program, "mergedSeed", |kinds| {
        assert_eq!(calls(kinds, "nts_str_append_number"), 2);
        assert_eq!(copies(kinds, 3), 0);
    });
}

#[test]
fn a_captured_accumulator_keeps_its_destination_until_the_next_read() {
    let program = prepared("a-concat-keeps-a-captured-accumulator");
    check_shape(&program, "captured", |kinds| {
        assert_eq!(copies(kinds, 3), 1, "one exact copy of the right-hand side");
        assert_eq!(
            copies(kinds, 4),
            0,
            "the cell's previous value is the destination"
        );
        assert_eq!(
            binary_concats(kinds),
            0,
            "the cell's string is taken out of the cell, not borrowed"
        );
        assert_eq!(
            calls(kinds, "nts_str_append"),
            1,
            "the store that replaces the cell's string gives it to the append"
        );
    });
    for name in ["observed", "recreated"] {
        check_shape(&program, name, |kinds| {
            assert_eq!(
                copies(kinds, 4),
                1,
                "{name} has a fresh copy including the cell's value"
            );
            assert_eq!(calls(kinds, "nts_str_append"), 0, "{name}");
        });
    }
}

#[test]
fn a_callee_can_build_into_the_callers_accumulator() {
    let program = prepared("a-concat-keeps-its-accumulator-seed");
    check_shape(&program, "builderCallee", |kinds| {
        assert_eq!(direct_calls(kinds, "buildInLoop#into"), 1);
        assert_eq!(copies(kinds, 3), 0);
    });
    check_shape(&program, "finiteCallee", |kinds| {
        assert_eq!(direct_calls(kinds, "buildOnce#into"), 0);
        assert_eq!(copies(kinds, 3), 1);
    });
    check_shape(&program, "recursiveCallee", |kinds| {
        assert_eq!(direct_calls(kinds, "even"), 1);
        assert_eq!(direct_calls(kinds, "even#into"), 0);
        assert_eq!(copies(kinds, 3), 1);
    });
}
