//! Which layouts may test for a closed pair at a release, and what loses them
//! the test: a suspended frame, a writer the plan does not know. Each case is
//! one source with one line changed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nts_core::hir::{self, closed_pairs::Test};
use nts_frontend_ts::Frontend;

use crate::scratch::ScratchDir;

const LINK: &str = "class Link {
  parent: Link | null = null;
  child: Link | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}
function pair(n: number): Link {
  const parent = new Link(n);
  const child = new Link(n + 1);
  parent.child = child;
  child.parent = parent;
  return parent;
}
";

/// The tests of the layout holding a field named `named`.
fn tests(name: &str, source: &str, named: &str) -> Vec<Test> {
    let root = ScratchDir::in_target(&format!("closed-pairs-{name}"));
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
    let program = &prepared.program;
    let (at, _) = program
        .layouts
        .iter()
        .enumerate()
        .find(|(_, layout)| {
            layout
                .fields
                .iter()
                .any(|field| field.name.public_name() == Some(named))
        })
        .unwrap_or_else(|| panic!("no layout has a field {named}"));
    program.closed_pairs.for_layout(at).to_vec()
}

fn work(body: &str) -> String {
    format!("{LINK}export function work(n: number): number {{\n{body}\n}}\n")
}

const REPLACE: &str = "  const slots = [pair(n)];
  const value = slots[0].child!.value;
  slots[0] = pair(n + 1);
  return value + slots[0].value;";

#[test]
fn an_ordinary_pair_is_tested_from_either_member() {
    let found = tests("ordinary", &work(REPLACE), "child");
    let reciprocal: Vec<_> = found
        .iter()
        .filter_map(|test| match *test {
            Test::Pair { field, back, .. } if field != back => Some((field, back)),
            _ => None,
        })
        .collect();
    assert_eq!(reciprocal.len(), 2, "{found:?}");
    let (field, back) = reciprocal[0];
    assert!(reciprocal.contains(&(back, field)), "{found:?}");
    assert!(found.len() <= 4, "{found:?}");
}

#[test]
fn a_field_whose_reference_is_taken_keeps_its_layout_the_test() {
    let detach = |store: &str| {
        format!(
            "{LINK}function detach(held: Link, slots: Link[], next: Link): number {{
  const parent = held.parent;
  if (parent === null) return 0;
  const child = parent.child;
  if (child === null) return 0;
  const value = child.value;
  slots[0] = next;{store}
  return value + parent.value;
}}
export function work(n: number): number {{
  const slots = [pair(n)];
  const held = slots[0].child!;
  const got = detach(held, slots, pair(n + 50));
  return got + held.value + slots[0].value;
}}
"
        )
    };
    let (kept, taken) = (detach(""), detach("\n  parent.child = null;"));
    // Wherever a test runs, the value that took the slot's reference holds it.
    assert_ne!(tests("kept", &kept, "child"), []);
    assert_eq!(
        tests("taken", &taken, "child"),
        tests("kept", &kept, "child")
    );
}

#[test]
fn a_field_nothing_stores_has_no_test() {
    let source = "class Owner {
  item: Item | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}
class Item {
  owner: Owner | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}
function pair(n: number): Owner {
  const owner = new Owner(n);
  const item = new Item(n + 1);
  owner.item = item;
  item.owner = owner;
  return owner;
}
export function work(n: number): number {
  const slots = [pair(n)];
  const value = slots[0].item!.value;
  slots[0] = pair(n + 1);
  return value + slots[0].value;
}
";
    assert_eq!(tests("both-ways", source, "item").len(), 1);
    let one_way = source.replace("  item.owner = owner;\n", "");
    assert_eq!(tests("one-way", &one_way, "item"), []);
}

#[test]
fn a_suspended_frame_is_never_a_member() {
    let source = "class Owner {
  steps: Generator<number, void, unknown> | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
  *walk(): Generator<number, void, unknown> { yield this.value; yield this.value + 1; }
}
export function work(n: number): number {
  const slots = [new Owner(n)];
  slots[0].steps = slots[0].walk();
  let total = 0;
  for (const value of slots[0].steps!) total += value;
  slots[0] = new Owner(total);
  return slots[0].value;
}
";
    assert_eq!(tests("frame", source, "steps"), []);
}

#[test]
fn a_throw_between_the_stores_keeps_the_test() {
    let source = work(REPLACE).replace(
        "  child.parent = parent;\n",
        "  if (n > 1000) throw new Error(\"between\");\n  child.parent = parent;\n",
    );
    assert_ne!(tests("throw", &source, "child"), []);
}

#[test]
fn an_abandoned_pair_earns_a_probe_and_an_unlinked_pair_does_not() {
    let abandoned = include_str!("../../../tests/memory/a-pair-abandoned-in-a-loop/src/main.ts");
    let unlinked =
        include_str!("../../../tests/memory/a-pair-abandoned-in-a-loop-control/src/main.ts");
    assert_eq!(tests("abandoned-in-a-loop", abandoned, "child").len(), 2);
    assert_eq!(tests("unlinked-in-a-loop", unlinked, "child"), []);
    let through_field = unlinked.replace("child.parent = null;", "parent.child!.parent = null;");
    assert_eq!(tests("unlinked-through-field", &through_field, "child"), []);
    let through_call = unlinked
        .replace("    child.parent = null;", "    unlink(child);")
        .replace(
            "export function work",
            "function unlink(child: Link): void { child.parent = null; }\nexport function work",
        );
    assert_eq!(tests("unlinked-through-call", &through_call, "child"), []);
}
