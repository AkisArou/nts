//! A loop indexes an array through one load of its element storage made
//! before the loop only where nothing in it may move that storage
//! (`hir::array_storage`).
//!
//! `tests/programs/array-views` and `tests/programs/array-views-resizing-loops`
//! compare every case with node and state the viewed loops as `// expect-ir:`
//! facts for the program each native backend is handed by default. This
//! checks the same split under reference counting too, where releases and
//! retains join the loops: each control is viewed, and each loop that may
//! grow, shrink or replace its array, call code nothing can see, or suspend
//! is not.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8PathBuf;
use nts_core::hir::{self, Func, Memory, Options, backend::Backend};
use nts_frontend_ts::Frontend;

use crate::repo_input;

fn prepared(project: &std::path::Path, backend: Backend, provider: Memory) -> hir::Program {
    let project = Utf8PathBuf::try_from(project.to_path_buf()).expect("a UTF-8 path");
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

fn programs(project: &std::path::Path) -> impl Iterator<Item = (String, hir::Program)> + '_ {
    [Backend::C, Backend::Llvm]
        .into_iter()
        .flat_map(move |backend| {
            [Memory::default(), Memory::ReferenceCounting]
                .into_iter()
                .map(move |provider| {
                    let label = format!("{backend:?} {provider:?}");
                    (label, prepared(project, backend, provider))
                })
        })
}

/// The functions named `name`, its copies included.
fn named<'p>(program: &'p hir::Program, name: &str) -> Vec<&'p Func> {
    let funcs: Vec<_> = program
        .funcs
        .iter()
        .filter(|func| func.name == name || func.name.starts_with(&format!("{name}#")))
        .collect();
    assert!(!funcs.is_empty(), "`{name}` is still in the program");
    funcs
}

/// How many element storage views the functions named `name` make.
fn views(program: &hir::Program, name: &str) -> usize {
    named(program, name)
        .into_iter()
        .filter_map(|func| program.array_views.of(func))
        .map(|views| views.views.len())
        .sum()
}

#[test]
fn a_loop_that_cannot_move_its_storage_is_viewed() {
    let project = repo_input::project("tests/programs/array-views");
    for (label, program) in programs(&project) {
        for name in ["Cloud#step", "weighInto", "scaleLiteral", "listed"] {
            assert!(views(&program, name) > 0, "{label}: `{name}` is viewed");
        }
        // Its loop stores nothing, so the backend keeps the storage itself.
        assert_eq!(
            views(&program, "Cloud#energy"),
            0,
            "{label}: `Cloud#energy`"
        );
    }
}

#[test]
fn a_loop_that_may_move_its_storage_is_not_viewed() {
    let project = repo_input::project("tests/programs/array-views-resizing-loops");
    for (label, program) in programs(&project) {
        for name in [
            "grow",
            "appendByIndex",
            "growThroughCall",
            "shrink",
            "replace",
            "throughClosure",
            "suspended__resume",
            "growLiteral",
        ] {
            assert_eq!(views(&program, name), 0, "{label}: `{name}`");
        }
    }
}
