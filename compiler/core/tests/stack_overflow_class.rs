//! Lowering lays out the `RangeError` a native stack check throws only in a
//! program whose calls can close a cycle (`hir::stack_checks::can_overflow`).
//!
//! The answer has to be a superset of the prepared program's cycles: every
//! class decision is made in lowering, and a check preparation places in a
//! program lowering judged acyclic stops the compiler as a defect. So each
//! case below is a recursion that only one kind of edge closes, and each must
//! get the class in lowering and a check in preparation, with preparation for
//! the JVM, which places none, holding lowering's answer too. The control
//! calls through the same kinds of edges without coming back, and gets
//! neither. A module declaring its own `class Error` keeps the provided one
//! as the base of the `RangeError` it gets, and its prepared program verifies.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::scratch;
use scratch::ScratchDir;

use camino::Utf8Path;
use nts_core::hir::{self, Callee, OpKind, backend::Backend};
use nts_frontend_ts::Frontend;
use nts_semantic_schema::SemanticSnapshot;

/// Each recursion and the kind of edge that closes it.
const CYCLES: &[(&str, &str)] = &[
    (
        "a-callback-a-builtin-runs",
        "function walk(n: number): number { const a = [n, n - 1]; a.sort((x, y) => walk(x - 1) - walk(y - 1)); return n <= 0 ? 0 : a[0]; }\n\
         console.log(walk(2));",
    ),
    (
        "a-callback-a-map-runs",
        "function walk(n: number): number { let s = 0; new Map([[n, n]]).forEach((v) => { s = v <= 0 ? 0 : walk(v - 1) + 1; }); return s; }\n\
         console.log(walk(5));",
    ),
    (
        "a-getter",
        "class Deep { constructor(public n: number) {} get depth(): number { return this.n <= 0 ? 0 : new Deep(this.n - 1).depth + 1; } }\n\
         console.log(new Deep(5).depth);",
    ),
    (
        "a-setter",
        "class Cell { total = 0; set v(n: number) { if (n > 0) { const c = new Cell(); c.v = n - 1; this.total = c.total + 1; } } }\n\
         const c = new Cell(); c.v = 5; console.log(c.total);",
    ),
    (
        "a-constructor-through-super",
        "class Base { size: number; constructor(public d: number) { this.size = d > 0 ? new Leaf(d - 1).size + 1 : 0; } }\n\
         class Leaf extends Base { constructor(d: number) { super(d); } }\n\
         console.log(new Leaf(5).size);",
    ),
    (
        "a-field-initializer",
        "let left = 5;\n\
         class Grown { depth: number = grow(); }\n\
         function grow(): number { if (left <= 0) return 0; left--; return new Grown().depth + 1; }\n\
         console.log(new Grown().depth);",
    ),
    (
        "to-string-in-a-template",
        "class T { constructor(public n: number) {} toString(): string { return this.n <= 0 ? \"\" : `${new T(this.n - 1)}x`; } }\n\
         console.log(`${new T(5)}`);",
    ),
    (
        "to-string-in-a-concatenation",
        "class T { constructor(public n: number) {} toString(): string { return this.n <= 0 ? \"\" : \"x\" + new T(this.n - 1); } }\n\
         console.log(\"\" + new T(5));",
    ),
    (
        "to-string-through-the-runtime",
        "class T { constructor(public n: number) {} toString(): string { const inner: unknown = this.n <= 0 ? \".\" : new T(this.n - 1); return String(inner) + \"x\"; } }\n\
         const start: unknown = new T(5);\n\
         console.log(String(start));",
    ),
    (
        "a-generator-a-for-of-drives",
        "class Count { constructor(public n: number) {} *[Symbol.iterator](): Iterator<number> { if (this.n > 0) { for (const x of new Count(this.n - 1)) yield x; } yield this.n; } }\n\
         let s = 0; for (const x of new Count(5)) s += x; console.log(s);",
    ),
    (
        "an-iterator-a-for-of-drives",
        "class Walk implements Iterator<number> { constructor(public n: number, public done = false) {} next(): IteratorResult<number> { if (this.done) return { done: true, value: 0 }; this.done = true; let s = 0; if (this.n > 0) { for (const x of new Seq(this.n - 1)) s += x; } return { done: false, value: s + 1 }; } }\n\
         class Seq implements Iterable<number> { constructor(public n: number) {} [Symbol.iterator](): Iterator<number> { return new Walk(this.n); } }\n\
         let s = 0; for (const x of new Seq(4)) s += x; console.log(s);",
    ),
    (
        "an-overridden-method-through-its-raising-slot",
        "abstract class Shape { abstract depth(n: number): number; }\n\
         class A extends Shape { depth(n: number): number { if (n < 0) throw new Error(\"negative\"); if (n === 0) return 0; try { return pick(n).depth(n - 1) + 1; } catch (e) { return -1; } } }\n\
         class B extends Shape { depth(n: number): number { if (n < 0) throw new Error(\"negative\"); if (n === 0) return 0; try { return pick(n).depth(n - 1) + 2; } catch (e) { return -2; } } }\n\
         function pick(n: number): Shape { return n % 2 === 0 ? new A() : new B(); }\n\
         console.log(pick(5).depth(5));",
    ),
    (
        "a-callback-its-receiver-does-not-resolve",
        "function apply(f: (n: number) => number, n: number): number { return f(n); }\n\
         const down = (n: number): number => (n <= 0 ? 0 : apply(n % 2 ? down : up, n - 1) + 1);\n\
         const up = (n: number): number => (n <= 0 ? 0 : apply(down, n - 1) + 2);\n\
         console.log(down(10));",
    ),
    (
        "a-module-with-its-own-error-class",
        "export {};\n\
         class Error { constructor(public where: number) {} }\n\
         function down(n: number): number { return n <= 0 ? new Error(n).where : down(n - 1) + 1; }\n\
         console.log(down(5));",
    ),
    (
        "an-overridden-method",
        "abstract class Shape { abstract depth(n: number): number; }\n\
         class A extends Shape { depth(n: number): number { return n <= 0 ? 0 : pick(n).depth(n - 1) + 1; } }\n\
         class B extends Shape { depth(n: number): number { return n <= 0 ? 0 : pick(n).depth(n - 1) + 2; } }\n\
         function pick(n: number): Shape { return n % 2 === 0 ? new A() : new B(); }\n\
         console.log(pick(5).depth(5));",
    ),
];

/// The same kinds of edges, none of which comes back: a closure calling a
/// closure, and a promise reaction calling its handler, among them.
const ACYCLIC: &str = "\
class T { constructor(public n: number) {} toString(): string { return `t${this.n}`; } get twice(): number { return this.n * 2; } }\n\
function add(a: number, b: number): number { return a + b; }\n\
const values = [3, 1, 2];\n\
values.sort((x, y) => add(x, -y));\n\
const shown: unknown = new T(values.map((x) => add(x, 1))[0]);\n\
console.log(String(shown), `${new T(2)}`, new T(4).twice);\n\
const inc = (x: number): number => add(x, 1);\n\
const apply = (x: number): number => inc(inc(x));\n\
Promise.resolve(1).then((v) => console.log(apply(v)));";

fn snapshot(name: &str, source: &str) -> SemanticSnapshot {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .unwrap();
    let dir = ScratchDir::in_target(&format!("stack-overflow-class-{name}"));
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), source).unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{name}: {:?}", snapshot.diagnostics);
    snapshot
}

fn lays_out_range_error(snapshot: &SemanticSnapshot) -> bool {
    hir::lower::lower(snapshot)
        .program
        .layouts
        .iter()
        .any(|layout| layout.name == "RangeError")
}

fn checks(snapshot: &SemanticSnapshot, backend: Backend) -> usize {
    let prepared = hir::prepare(snapshot, backend, hir::EntryUnwind::Terminal)
        .expect("prepared HIR should verify");
    prepared
        .program
        .funcs
        .iter()
        .flat_map(|func| &func.values)
        .filter(|op| {
            matches!(
                &op.kind,
                OpKind::Call { callee: Callee::External(name), .. } if name.starts_with("nts_stack_")
            )
        })
        .count()
}

#[test]
fn a_recursion_through_each_kind_of_call_lays_out_the_error_lowering_ends_with() {
    for (name, source) in CYCLES {
        let snapshot = snapshot(name, source);
        assert!(
            lays_out_range_error(&snapshot),
            "{name}: lowering found no cycle"
        );
        assert!(
            checks(&snapshot, Backend::C) > 0,
            "{name}: preparation placed no check"
        );
        assert_eq!(checks(&snapshot, Backend::Jvm), 0, "{name}");
    }
}

#[test]
fn a_program_whose_calls_never_come_back_has_no_stack_overflow_error() {
    let snapshot = snapshot("acyclic", ACYCLIC);
    assert!(!lays_out_range_error(&snapshot));
    assert_eq!(checks(&snapshot, Backend::C), 0);
    assert_eq!(checks(&snapshot, Backend::Jvm), 0);
}
