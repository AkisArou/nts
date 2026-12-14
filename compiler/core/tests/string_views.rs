//! A string's units are read through one view of its header per loop only
//! where the string is proved there (`hir::string_units`,
//! `hir::reference_presence`).
//!
//! `tests/programs/string-views` compares every case with node and states the
//! viewed loops as `// expect-ir:` facts. What a fact cannot state is the
//! other side: each `absent*` function reaches its string through a source
//! the presence fact must not trust, so no view of it may be made at a
//! loop's entry, where the program would read a header node never reads.
//! Each is checked here against the program each native backend is handed,
//! with and without reference counting.
//!
//! The liveness check runs on every view of both string fixtures: no release
//! or consuming append of the viewed string lies on a path from the view to a
//! read it serves, so a view's data pointer is never read after its string
//! can be gone.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8PathBuf;
use nts_core::hir::{
    self, BlockId, Callee, Func, Memory, OpKind, Options, ValueId, backend::Backend,
    string_units::View,
};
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

/// How many views of the functions named `name` are made at a loop's entry.
fn entry_views(program: &hir::Program, name: &str) -> usize {
    named(program, name)
        .into_iter()
        .filter_map(|func| program.string_views.of(func))
        .map(|views| views.views.len())
        .sum()
}

#[test]
fn only_a_present_string_is_viewed_at_a_loops_entry() {
    let project = repo_input::project("tests/programs/string-views");
    for (label, program) in programs(&project) {
        // Controls: a parameter only direct calls with strings enter, through
        // self- and mutual recursion; a value a null test proves; an append's
        // result, viewed again after the append consumed the first. `guarded`
        // has two loops over its string, outlining a throw between them.
        for (name, views) in [
            ("sum", 1),
            ("checkedReadOnly", 1),
            ("guarded", 2),
            ("recurse", 1),
            ("presentMapValue", 1),
            ("tick", 1),
            ("tock", 1),
            ("appended", 2),
        ] {
            assert_eq!(entry_views(&program, name), views, "{label}: `{name}`");
        }
        // Each differs from a control in one source of its string.
        for name in [
            "absentRoot",
            "absentElement",
            "absentSetElement",
            "absentCaught",
            "absentAwaited",
            "absentHelper",
            "Early#absentUnfilled",
            "absentFromHole",
            "ping",
            "pong",
        ] {
            assert_eq!(entry_views(&program, name), 0, "{label}: `{name}`");
        }
        // A loop that stores nothing and reads only in range is left to the
        // backend, whose compiler keeps the header in registers itself: it
        // differs from `recurse`'s loop in that. `checkedReadOnly`, above, reads past the
        // end, which no compiler hoists without the view.
        assert_eq!(entry_views(&program, "readOnly"), 0, "{label}: `readOnly`");
        // The callback's body is a closure: whatever its name, no closure
        // body's string is viewed at a loop's entry.
        let closures = program
            .funcs
            .iter()
            .filter(|func| func.name.starts_with("Closure"))
            .filter_map(|func| program.string_views.of(func))
            .map(|views| views.views.len())
            .sum::<usize>();
        assert_eq!(closures, 0, "{label}: a closure body");
    }
}

#[test]
fn no_view_outlives_its_string() {
    for fixture in [
        repo_input::project("tests/programs/string-views"),
        repo_input::project("tests/programs/settled-string-reads"),
    ] {
        for (label, program) in programs(&fixture) {
            let mut checked = 0;
            for func in &program.funcs {
                let Some(views) = program.string_views.of(func) else {
                    continue;
                };
                let cfg = hir::cfg::cyclic_blocks(func).expect("valid successors");
                let reads: Vec<ValueId> = func
                    .blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .copied()
                    .filter(|&op| views.read(op).is_some())
                    .collect();
                for read in reads {
                    let (_, view) = views.read(read).expect("a served read");
                    let ends = ends_of(func, view.string);
                    for end in ends {
                        assert!(
                            !(reaches(func, &cfg, view, end)
                                && reaches_op(func, &cfg, view.string, end, read)),
                            "{label} {}: %{} is ended at %{} between its view and its read %{}",
                            func.name,
                            view.string.0,
                            end.0,
                            read.0
                        );
                    }
                    checked += 1;
                }
            }
            assert!(
                checked > 0,
                "{label} {}: some read is viewed",
                fixture.display()
            );
        }
    }
}

/// The ops that can free `string` or change its header: its release, and a
/// call that consumes it.
fn ends_of(func: &Func, string: ValueId) -> Vec<ValueId> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .copied()
        .filter(|&op| match &func.values[op.0 as usize].kind {
            OpKind::Release(of) => *of == string,
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } => {
                (name.starts_with("nts_str_append")
                    || name == "nts_raise"
                    || name == "nts_uncaught")
                    && args.contains(&string)
            }
            _ => false,
        })
        .collect()
}

fn position(func: &Func, op: ValueId) -> (BlockId, usize) {
    func.blocks
        .iter()
        .enumerate()
        .find_map(|(index, block)| {
            block
                .ops
                .iter()
                .position(|&placed| placed == op)
                .map(|at| (BlockId(u32::try_from(index).unwrap()), at))
        })
        .expect("a placed op")
}

/// Where `value` is defined: by its op, at a position, or as a parameter of
/// a block, which entering the block defines.
#[derive(Clone, Copy)]
enum Definition {
    Op(BlockId, usize),
    Param(BlockId),
}

fn definition(func: &Func, value: ValueId) -> Definition {
    func.blocks
        .iter()
        .enumerate()
        .find_map(|(index, block)| {
            let id = BlockId(u32::try_from(index).unwrap());
            if block.params.contains(&value) {
                return Some(Definition::Param(id));
            }
            block
                .ops
                .iter()
                .position(|&placed| placed == value)
                .map(|at| Definition::Op(id, at))
        })
        .expect("a defined value")
}

/// Whether control just before position `from` can reach just before `to`
/// without defining the value again (`barrier`): past that, a read is of a
/// new instance.
fn flows(
    cfg: &hir::cfg::CyclicBlocks<'_>,
    from: (BlockId, usize),
    to: (BlockId, usize),
    barrier: Definition,
) -> bool {
    // Running the ops `start..end` of `block`, entered at its top or not.
    let crosses = |block: BlockId, entered: bool, start: usize, end: usize| match barrier {
        Definition::Op(at, op) => at == block && start <= op && op < end,
        Definition::Param(at) => entered && at == block,
    };
    if from.0 == to.0 && from.1 <= to.1 {
        return !crosses(from.0, false, from.1, to.1);
    }
    if crosses(from.0, false, from.1, usize::MAX) {
        return false;
    }
    let mut seen = std::collections::HashSet::new();
    let mut pending: Vec<BlockId> = cfg.successors(from.0).unwrap().to_vec();
    while let Some(block) = pending.pop() {
        if block == to.0 && !crosses(block, true, 0, to.1) {
            return true;
        }
        if !crosses(block, true, 0, usize::MAX) && seen.insert(block) {
            pending.extend_from_slice(cfg.successors(block).unwrap());
        }
    }
    false
}

/// Whether the view's loads at `at` can be followed by the op `end`.
fn reaches(func: &Func, cfg: &hir::cfg::CyclicBlocks<'_>, view: &View, end: ValueId) -> bool {
    let from = (view.at, func.blocks[view.at.0 as usize].ops.len());
    flows(
        cfg,
        from,
        position(func, end),
        definition(func, view.string),
    )
}

/// Whether the op `end`, done, can be followed by the op `read` of the same
/// instance of `string`.
fn reaches_op(
    func: &Func,
    cfg: &hir::cfg::CyclicBlocks<'_>,
    string: ValueId,
    end: ValueId,
    read: ValueId,
) -> bool {
    let (block, at) = position(func, end);
    flows(
        cfg,
        (block, at + 1),
        position(func, read),
        definition(func, string),
    )
}
