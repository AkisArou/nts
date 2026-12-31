//! A store takes over a value's count only where nothing reads the value
//! again, or its slot keeps it until then. Read off each function as reference
//! counting left it. The same programs run in `tests/memory` (`a-stored-value-*`
//! and their neighbours); these are the facts behind them, in the core gate.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nts_core::hir::{self, OpKind, ValueId};
use nts_frontend_ts::Frontend;

use crate::scratch::ScratchDir;

const ITEM: &str = "class Item {
  next: Item | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}
class Box { item: Item | null = null; other: Item | null = null; }
let total = 0;
";

/// Whether the store of the one item `put` makes counts for itself, rather
/// than taking over the item's own count: a retain stands right before it.
fn store_counts(name: &str, body: &str) -> bool {
    let root = ScratchDir::in_target(&format!("moved-slots-{name}"));
    let source = format!(
        "{ITEM}{body}\nexport function work(n: number): number {{ return put(new Box(), [], n, 1); }}\n"
    );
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
    let func = prepared
        .program
        .funcs
        .iter()
        .find(|func| func.name == "put")
        .expect("put stays a function");
    let made = |value: ValueId| matches!(func.value(value).kind, OpKind::ObjectNew { .. });
    let ops: Vec<ValueId> = func
        .blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .collect();
    let (at, item) = ops
        .iter()
        .enumerate()
        .find_map(|(at, op)| match func.value(*op).kind {
            OpKind::FieldSet { value, .. }
            | OpKind::ArraySet { value, .. }
            | OpKind::GlobalSet { value, .. }
                if made(value) =>
            {
                Some((at, value))
            }
            _ => None,
        })
        .expect("put stores the item it makes");
    ops[..at]
        .iter()
        .any(|op| matches!(func.value(*op).kind, OpKind::Retain(kept) if kept == item))
}

/// `put` with this body, called again by itself so that it stays a call.
fn put(body: &str) -> String {
    format!(
        "function put(box: Box, items: Item[], n: number, again: number): number {{
  if (again > 0) return put(box, items, n, again - 1);
  const item = new Item(n);
{body}
  return item.value + total;
}}"
    )
}

const SET: &str = "function set(box: Box, again: number): void {
  if (again > 0) return set(box, again - 1);
  box.item = null;
}
function look(box: Box, again: number): number {
  if (again > 0) return look(box, again - 1);
  box.other = null;
  return again;
}
";

#[test]
fn a_store_counts_where_a_callee_may_write_its_field() {
    let written = put("  box.item = item;\n  set(box, 1);");
    assert!(store_counts("callee-writes", &format!("{SET}{written}")));
    let other = put("  box.item = item;\n  total += look(box, 1);");
    assert!(!store_counts(
        "callee-writes-another",
        &format!("{SET}{other}")
    ));
}

#[test]
fn a_store_counts_where_the_next_statement_replaces_it() {
    let replaced = put("  box.item = item;\n  box.item = null;");
    assert!(store_counts("replaced", &replaced));
    let beside = put("  box.item = item;\n  box.other = null;");
    assert!(!store_counts("beside", &beside));
}

#[test]
fn a_store_no_read_follows_moves_whatever_comes_next() {
    let body = put(
        "  const value = item.value;\n  box.item = item;\n  box.item = null;\n  total += value;",
    )
    .replace("item.value + total", "total");
    assert!(!store_counts("last-read", &body));
}

#[test]
fn an_array_helper_ends_an_element_and_no_field() {
    let element = put("  items[0] = item;\n  items.length = 0;");
    assert!(store_counts("element", &element));
    let field = put("  box.item = item;\n  items.length = 0;");
    assert!(!store_counts("field", &field));
}

#[test]
fn a_store_counts_where_its_container_is_replaced() {
    let holder = |field: &str| {
        format!(
            "class Holder {{ box: Box = new Box(); spare: Box = new Box(); }}
const holders: Holder[] = [new Holder()];
function swap(holder: Holder, box: Box, again: number): void {{
  if (again > 0) return swap(holder, box, again - 1);
  holder.{field} = box;
}}
"
        )
    };
    let swapped =
        put("  const holder = holders[again];\n  holder.box.item = item;\n  swap(holder, box, 1);");
    assert!(store_counts(
        "container-gone",
        &format!("{}{swapped}", holder("box"))
    ));
    assert!(!store_counts(
        "container-stays",
        &format!("{}{swapped}", holder("spare"))
    ));
}
