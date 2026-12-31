//! A slot whose reference a load took names what it does not count, until the
//! store that ends the take. No release may run in between that could start a
//! collection, read off each function as reference counting left it. The same
//! programs run under a forced collection in `tests/memory`
//! (`a-taken-field-*`); these are the facts behind them, in the core gate.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nts_core::hir::{self, Callee, Func, OpKind, Terminator, ValueId};
use nts_frontend_ts::Frontend;

use crate::scratch::ScratchDir;

fn prepared(name: &str, source: &str) -> hir::Prepared {
    let root = ScratchDir::in_target(&format!("taken-slots-{name}"));
    std::fs::write(root.join("main.ts"), source).unwrap();
    std::fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"es2022","module":"esnext"},"files":["main.ts"]}"#,
    )
    .unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&root.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider: hir::Memory::ReferenceCounting,
            roots: hir::reachable::Roots::Entry(&["work".into(), "module#init".into()]),
            ..hir::Options::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal)
        },
    )
    .unwrap();
    assert!(prepared.rejected.is_empty(), "{:?}", prepared.rejected);
    prepared
}

fn function<'a>(prepared: &'a hir::Prepared, name: &str) -> &'a Func {
    prepared
        .program
        .funcs
        .iter()
        .find(|func| func.name == name)
        .unwrap_or_else(|| panic!("no function {name}"))
}

/// The one store of `null` into a field of `func`, by block and position.
fn cleared(func: &Func) -> (usize, usize) {
    let found: Vec<_> = func
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(at, block)| {
            block
                .ops
                .iter()
                .enumerate()
                .map(move |(op, id)| (at, op, *id))
        })
        .filter(|&(_, _, id)| {
            matches!(func.value(id).kind, OpKind::FieldSet { value, .. }
                if matches!(func.value(value).kind, OpKind::ConstNull))
        })
        .collect();
    let [(block, op, _)] = found[..] else {
        panic!("one store of null: {found:?}")
    };
    (block, op)
}

fn released(func: &Func, id: ValueId) -> bool {
    matches!(func.value(id).kind, OpKind::Release(_))
}

/// The releases in the block of [`cleared`]'s store, before it and after it.
/// The store must have given back nothing it loaded itself: that is the take.
fn around_the_store(func: &Func) -> (usize, usize) {
    let (block, at) = cleared(func);
    let ops = &func.blocks[block].ops;
    let count = |ops: &[ValueId]| ops.iter().filter(|&&id| released(func, id)).count();
    let OpKind::FieldSet { object, field, .. } = func.value(ops[at]).kind else {
        unreachable!("a store")
    };
    let reads = func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter(|&&id| {
            matches!(func.value(id).kind, OpKind::FieldGet { object: from, field: read }
                if from == object && read == field)
        })
        .count();
    assert_eq!(reads, 1, "the store settles a take, so it loads nothing");
    (count(&ops[..at]), count(&ops[at + 1..]))
}

const LINK: &str = "class Link {
  next: Link | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}
class Cell { held: Link | null = null; other: Link | null = null; }
let total = 0;
function chain(n: number): Cell {
  const cell = new Cell();
  cell.held = new Link(n);
  cell.held.next = new Link(n + 1);
  cell.other = cell.held;
  return cell;
}
";

fn detach(body: &str, call: &str) -> String {
    format!(
        "{LINK}function detach(cell: Cell, slots: (Link | null)[]): number {{
{body}
}}
export function work(n: number): number {{
  const cell = chain(n);
  const slots: (Link | null)[] = [cell.other];
  const got = {call} + detach(cell, slots);
  return got + (cell.other === null ? 0 : cell.other.value) + slots.length + total;
}}
"
    )
}

/// Nothing between the last read and the store may collect, so the releases
/// that would have stood there follow the store.
#[test]
fn releases_in_a_quiet_stretch_follow_the_store() {
    let prepared = prepared(
        "quiet",
        &detach(
            "  const held = cell.held;
  if (held === null) return 0;
  const value = held.value;
  slots[0] = null;
  cell.held = null;
  return value;",
            "0",
        ),
    );
    let func = function(&prepared, "detach");
    let (before, after) = around_the_store(func);
    assert_eq!(before, 0, "{func:?}");
    assert_eq!(after, 2, "the taken value and the old element: {func:?}");
}

/// A call in the stretch may collect, so the taken value keeps its count
/// across it and is given back after the store.
#[test]
fn a_value_keeps_its_count_across_a_call_that_may_collect() {
    let prepared = prepared(
        "held",
        include_str!("../../../tests/memory/a-taken-field-across-a-call/src/main.ts"),
    );
    let func = function(&prepared, "cut");
    let (before, after) = around_the_store(func);
    assert_eq!((before, after), (0, 1), "{func:?}");
}

/// A way out that ends the program does not reach the store. A held value's
/// slot names it to the end, so no release of it runs on that way.
#[test]
fn a_value_held_for_its_store_is_not_given_back_where_the_program_ends() {
    let prepared = prepared(
        "ending",
        &detach(
            "  const held = cell.held;
  if (held === null) return 0;
  const value = held.value;
  if (value < 0) throw new Error(\"below\" + value);
  slots[0] = null;
  cell.held = null;
  return value;",
            "0",
        ),
    );
    let func = function(&prepared, "detach");
    // The old element is given back where it is replaced: the held value
    // counts what its slot names.
    assert_eq!(around_the_store(func), (1, 1), "{func:?}");
    let taken = func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .copied()
        .find(|&id| matches!(func.value(id).kind, OpKind::FieldGet { .. }))
        .expect("the load");
    let store = cleared(func).0;
    for (at, block) in func.blocks.iter().enumerate() {
        let gives_back = block
            .ops
            .iter()
            .any(|&id| matches!(func.value(id).kind, OpKind::Release(value) if value == taken));
        assert_eq!(gives_back, at == store, "block {at}: {func:?}");
    }
    assert!(
        func.blocks
            .iter()
            .any(|block| matches!(block.terminator, Terminator::Unreachable)),
        "the throw ends the program: {func:?}"
    );
}

/// `this.text += piece` crosses a block, the length check, and only strings
/// die on the way: the append still takes the string over.
#[test]
fn an_append_to_a_field_still_takes_the_string() {
    let prepared = prepared(
        "append",
        "class Writer {
  text = \"\";
  write(piece: string): void { this.text += piece; }
}
export function work(n: number): number {
  const writer = new Writer();
  for (let i = 0; i < n; i++) writer.write(\"piece \" + i);
  return writer.text.length;
}
",
    );
    let appends = prepared
        .program
        .funcs
        .iter()
        .flat_map(|func| func.blocks.iter().map(move |block| (func, block)))
        .flat_map(|(func, block)| block.ops.iter().map(|&id| &func.value(id).kind))
        .filter(|kind| {
            matches!(kind, OpKind::Call { callee: Callee::External(name), .. }
                if name == "nts_str_append")
        })
        .count();
    assert_eq!(appends, 1);
}
