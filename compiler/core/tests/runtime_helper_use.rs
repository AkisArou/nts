//! Whether a program calls the runtime (`hir::runtime::uses_runtime_helper`),
//! which decides whether a library has a start and enters its exports through
//! it (`nts_codegen_common::product::Product::enters`). Every hash is taken
//! inside a runtime helper, so the answer has to see every helper call the
//! backends emit, in every function: a nested one's included, which lowering
//! lifts to a function of its own.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use crate::scratch;

use camino::Utf8PathBuf;
use nts_core::hir::{self, Callee, Memory, OpKind, Options};
use nts_frontend_ts::Frontend;

/// `source` as `backend` sees it under reference counting.
fn prepared(source: &str, backend: hir::backend::Backend) -> hir::Program {
    let parent = Utf8PathBuf::from_path_buf(std::env::temp_dir()).unwrap();
    let root = scratch::ScratchDir::new(&parent, "runtime-helper-use");
    std::fs::write(root.join("tsconfig.json"), r#"{"compilerOptions":{"strict":true,"target":"es2022","noEmit":true,"types":[]},"files":["main.ts"]}"#).unwrap();
    std::fs::write(root.join("main.ts"), source).unwrap();
    let snapshot = Frontend::new(root.to_owned())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&root.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let options = Options {
        provider: Memory::ReferenceCounting,
        ..Options::new(backend, hir::EntryUnwind::Terminal)
    };
    hir::prepare_with(&snapshot, &options)
        .expect("prepared HIR verifies")
        .program
}

/// The native backends, each of which reads the answer from its own prepared
/// program.
const NATIVE: [hir::backend::Backend; 2] = [hir::backend::Backend::C, hir::backend::Backend::Llvm];

/// Which functions call a runtime helper of the catalog.
fn callers(program: &hir::Program) -> Vec<&str> {
    program
        .funcs
        .iter()
        .filter(|func| {
            func.blocks.iter().flat_map(|block| &block.ops).any(|&op| {
                matches!(
                    &func.value(op).kind,
                    OpKind::Call {
                        callee: Callee::External(name),
                        ..
                    } if hir::runtime::helper_names().any(|helper| helper == name)
                )
            })
        })
        .map(|func| func.name.as_str())
        .collect()
}

/// Scalar arithmetic is operations, not helpers: the runtime-free library of
/// `docs/targets/native.md` calls none, which is what lets it link without the
/// runtime.
#[test]
fn a_scalar_program_calls_no_runtime_helper() {
    for backend in NATIVE {
        let program = prepared(
            "export function answer(): number {
              return 42;
            }
            export function mix(x: number, y: number): number {
              return ((x | 0) << 2) + Math.min(x, y) + Math.round(y) + (x % 7);
            }",
            backend,
        );
        assert!(
            !hir::runtime::uses_runtime_helper(&program),
            "{backend:?}: {:?}",
            callers(&program)
        );
    }
}

/// A table is the runtime's: an export that keys one calls its helpers.
#[test]
fn an_export_that_keys_a_table_calls_a_runtime_helper() {
    for backend in NATIVE {
        let program = prepared(
            "export function make(k: number): number {
              const table = new Map<number, number>();
              table.set(k, 1);
              return table.size;
            }",
            backend,
        );
        assert!(hir::runtime::uses_runtime_helper(&program), "{backend:?}");
    }
}

/// The helper call can live only in a nested function, which lowering lifts
/// to a function of its own: the export itself calls none, and the answer
/// still sees it.
#[test]
fn a_helper_reached_only_through_a_nested_function_counts() {
    for backend in NATIVE {
        let program = prepared(
            "export function outer(k: number): number {
              function keyed(n: number): number {
                const table = new Map<number, number>();
                table.set(n, 1);
                return table.size;
              }
              return keyed(k) + 1;
            }",
            backend,
        );
        let callers = callers(&program);
        assert!(!callers.is_empty(), "{backend:?}");
        assert!(
            callers.iter().all(|name| *name != "outer"),
            "{backend:?}: the export calls the helper itself: {callers:?}"
        );
        assert!(hir::runtime::uses_runtime_helper(&program), "{backend:?}");
    }
}
