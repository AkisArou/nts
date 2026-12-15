//! A settled string field is read once per object (`hir::cse`).
//!
//! `tests/programs/settled-string-reads` compares every case with node, which
//! moving a read does not change. What it cannot say is where the reads went.
//! Here, on the program each backend is handed: `Scanner#sum` reads its
//! string field outside its loop, and `Scanner#key` reads it once for its
//! whole chain. The controls keep a read inside the loop: `Shrinking#drain`
//! writes its field there, a mutable alias writes `Aliased`'s readonly one,
//! and the constructor cases read fields of their own receiver or an object
//! sharing its layout. `AliasChain` keeps both reads around an initializing
//! store. `CalledFromConstructor#sum` still hoists the read in a method that
//! its constructor calls after initializing the field. `Early`, whose
//! constructor runs a zero-trip loop over a field it has not stored yet, is
//! checked by its answer alone.
//!
//! `Scanner#sum` also passes each unit to a `number` parameter. With its
//! string read once, the last bounds pass proves the unit's index and retypes
//! it to `i32` after specialization converted the call; preparation verifies,
//! so this fails unless `reconcile` converts the argument again.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::HashSet;

use camino::Utf8PathBuf;
use nts_core::hir::{self, HirType, ManagedType, Memory, OpKind, Options, backend::Backend};
use nts_frontend_ts::Frontend;

use crate::repo_input;

fn prepared(backend: Backend, provider: Memory) -> hir::Program {
    let project = Utf8PathBuf::try_from(repo_input::project("tests/programs/settled-string-reads"))
        .expect("a UTF-8 fixture path");
    let tsconfig = project.join("tsconfig.json");
    let snapshot = Frontend::new(project)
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

/// Each string field read observed by the program in the functions named
/// `name` (including its copies), and whether its block can repeat. The
/// ownership pass also reads the old field to release it on overwrite.
fn string_reads(program: &hir::Program, name: &str) -> Vec<bool> {
    let funcs: Vec<_> = program
        .funcs
        .iter()
        .filter(|func| func.name == name || func.name.starts_with(&format!("{name}#")))
        .collect();
    assert!(!funcs.is_empty(), "`{name}` is still in the program");
    funcs
        .into_iter()
        .flat_map(|func| {
            let cyclic = hir::cfg::cyclic_blocks(func).expect("valid successors");
            let observed: HashSet<_> = func
                .blocks
                .iter()
                .flat_map(|block| {
                    block
                        .ops
                        .iter()
                        .map(|op| &func.values[op.0 as usize].kind)
                        .filter(|kind| !matches!(kind, OpKind::Retain(_) | OpKind::Release(_)))
                        .flat_map(hir::operands_of)
                        .chain(hir::operands_of_terminator(&block.terminator))
                })
                .collect();
            func.blocks
                .iter()
                .enumerate()
                .flat_map(|(index, block)| {
                    let repeats = cyclic
                        .is_cyclic(hir::BlockId(u32::try_from(index).unwrap()))
                        .unwrap();
                    let observed = &observed;
                    block.ops.iter().filter_map(move |op| {
                        let value = &func.values[op.0 as usize];
                        (matches!(value.kind, OpKind::FieldGet { .. })
                            && value.ty == HirType::Managed(ManagedType::String)
                            && observed.contains(op))
                        .then_some(repeats)
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn a_settled_string_field_is_read_once_per_object() {
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let provider = if backend == Backend::Jvm {
            Memory::HostGc
        } else {
            Memory::ReferenceCounting
        };
        let program = prepared(backend, provider);
        for name in ["Scanner#sum", "CalledFromConstructor#sum"] {
            let reads = string_reads(&program, name);
            assert!(
                !reads.is_empty() && reads.iter().all(|repeats| !repeats),
                "{backend:?}: `{name}` reads its field before its loop: {reads:?}"
            );
        }
        let chain = string_reads(&program, "Scanner#key");
        assert_eq!(
            chain.len(),
            1,
            "{backend:?}: one read answers `Scanner#key`'s chain"
        );
        let chain = string_reads(&program, "AliasChain#constructor");
        assert_eq!(
            chain,
            [false, false],
            "{backend:?}: a constructor's alias reads its field on both sides of the store"
        );
        for name in [
            "Shrinking#drain",
            "Aliased#sum",
            "Built#constructor",
            "AliasLoop#constructor",
            "DerivedSource#constructor",
        ] {
            let reads = string_reads(&program, name);
            assert!(
                reads.iter().any(|repeats| *repeats),
                "{backend:?}: `{name}` keeps a read in its loop: {reads:?}"
            );
        }
        let reads = string_reads(&program, "SameLayout#constructor");
        assert_eq!(
            reads.iter().filter(|repeats| **repeats).count(),
            3,
            "{backend:?}: the receiver alias and the other object keep their reads: {reads:?}"
        );
    }
}
