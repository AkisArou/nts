//! An object of another layout may be kept in a table unless some read of the
//! entry takes a field by its position (`hir::lower::table_reads`).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::scratch;

use camino::Utf8Path;
use nts_frontend_ts::Frontend;
use scratch::ScratchDir;

/// `Entry` keeps `weight` third, and every type below keeps it first.
const TYPES: &str = "interface Entry { key: string; busy: boolean; weight: number }\n\
    interface Narrow { weight: number }\n\
    type W = { weight: number };\n\
    type V = { readonly weight: number };\n\
    type Other = { weight: number; label: string };\n\
    const e: Entry = { key: \"k\", busy: false, weight: 3 };\n";
const SET: &str = "const all = new Set<W>(); all.add(e);\n";
const MAP: &str = "const all = new Map<string, W>(); all.set(\"a\", e);\n";
const KEYS: &str = "const all = new Map<W, string>(); all.set(e, \"a\");\n";
const RECORD: &str = "const all: Record<string, W> = {}; all[\"a\"] = e;\n";
const LITERAL: &str = "const all: Record<string, W> = { a: e };\n";
const PAIRS: &str = "const all = new Map<string, W>([[\"a\", e]]);\n";
const NARROW_SET: &str = "const own = new Set<Entry>(); const all: Set<W> = own; all.add(e);\n";
const NARROW_MAP: &str =
    "const own = new Map<string, Entry>(); const all: Map<string, W> = own; all.set(\"a\", e);\n";

fn lowered(name: &str, source: &str) -> nts_core::hir::lower::Lowered {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .unwrap();
    let dir = ScratchDir::in_target(&format!("table-reads-{name}"));
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ts"),
        format!("{TYPES}{source}\nexport {{}};\n"),
    )
    .unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{name}: {:?}", snapshot.diagnostics);
    nts_core::hir::lower::lower(&snapshot)
}

/// Whether the store itself was refused: other refusals say other things.
fn refuses(name: &str, store: &str, use_: &str, message: &str) -> bool {
    lowered(name, &format!("{store}{use_}"))
        .diagnostics
        .iter()
        .any(|refused| refused.message.contains(message))
}

fn check(cases: &[(&str, &str, &str)], refused: bool) {
    for (name, store, use_) in cases {
        assert_eq!(
            refuses(name, store, use_, "`Entry` where"),
            refused,
            "{name}: {store}{use_}"
        );
    }
}

#[test]
fn an_entry_nothing_reads_is_kept() {
    check(
        &[
            ("set", SET, "console.log(`${all.size} ${all.has(e)}`);"),
            ("map", MAP, "console.log(`${all.get(\"a\") === e}`);"),
            ("map-key", KEYS, "console.log(`${all.get(e)}`);"),
            ("record", RECORD, "console.log(`${all[\"a\"] === e}`);"),
            ("literal", LITERAL, "console.log(Object.keys(all).join());"),
            ("pairs", PAIRS, "console.log(`${all.size}`);"),
            (
                "keys",
                SET,
                "for (const w of all) console.log(Object.keys(w).join());",
            ),
            (
                "same-entry",
                SET,
                "all.forEach((w) => { if (w === e) console.log(\"it\"); });",
            ),
            (
                "own-set",
                NARROW_SET,
                "for (const o of own) console.log(`${o.weight} ${o.key}`);",
            ),
            (
                "own-map",
                NARROW_MAP,
                "console.log(`${own.get(\"a\")!.weight}`);",
            ),
            (
                "asked-of-the-object",
                SET,
                "for (const w of all) { const u: unknown = w; console.log(`${(u as V).weight}`); }",
            ),
            (
                "another-object",
                SET,
                "const o: Other = { weight: 5, label: \"o\" }; console.log(`${o.weight}`);",
            ),
        ],
        false,
    );
}

#[test]
fn an_entry_read_at_the_table_s_type_is_refused() {
    check(
        &[
            (
                "set-read",
                SET,
                "for (const w of all) console.log(`${w.weight}`);",
            ),
            ("map-read", MAP, "console.log(`${all.get(\"a\")!.weight}`);"),
            (
                "map-optional",
                MAP,
                "console.log(`${all.get(\"a\")?.weight}`);",
            ),
            (
                "map-key-read",
                KEYS,
                "for (const w of all.keys()) console.log(`${w.weight}`);",
            ),
            (
                "record-read",
                RECORD,
                "console.log(`${all[\"a\"]!.weight}`);",
            ),
            (
                "literal-read",
                LITERAL,
                "console.log(`${all[\"a\"]!.weight}`);",
            ),
            (
                "pairs-read",
                PAIRS,
                "console.log(`${all.get(\"a\")!.weight}`);",
            ),
            ("write", SET, "for (const w of all) w.weight = 9;"),
            (
                "pattern",
                SET,
                "for (const { weight } of all) console.log(`${weight}`);",
            ),
            (
                "assigned-pattern",
                SET,
                "let weight = 0; for (const w of all) ({ weight } = w); console.log(`${weight}`);",
            ),
            (
                "spread",
                SET,
                "for (const w of all) console.log(Object.keys({ ...w }).join());",
            ),
            (
                "rest",
                SET,
                "for (const w of all) { const { ...r } = w; console.log(Object.keys(r).join()); }",
            ),
            (
                "values",
                SET,
                "for (const w of all) console.log(Object.values(w).join());",
            ),
            (
                "callback",
                SET,
                "all.forEach((w) => console.log(`${w.weight}`));",
            ),
            (
                "mapped",
                SET,
                "console.log([...all].map((w) => w.weight).join());",
            ),
        ],
        true,
    );
}

#[test]
fn an_entry_read_at_a_type_it_goes_on_to_is_refused() {
    let show = "function show(v: V): number { return v.weight; }\n";
    check(
        &[
            (
                "parameter",
                SET,
                &format!("{show}for (const w of all) console.log(`${{show(w)}}`);"),
            ),
            (
                "named-callback",
                SET,
                &format!("{show}console.log([...all].map(show).join());"),
            ),
            (
                "variable",
                SET,
                "for (const w of all) { const v: V = w; console.log(`${v.weight}`); }",
            ),
            (
                "generic",
                SET,
                "function show<T extends { weight: number }>(v: T): number { return v.weight; }\n\
                 for (const w of all) console.log(`${show(w)}`);",
            ),
            (
                "another-view",
                SET,
                "const view: ReadonlySet<V> = all; for (const v of view) console.log(`${v.weight}`);",
            ),
            (
                "another-table",
                "const others = new Set<Other>(); const all: Set<W> = others; all.add(e);\n",
                "for (const o of others) console.log(`${o.weight}`);",
            ),
            (
                "unknown",
                SET,
                "for (const w of all) { const u: unknown = w; console.log(`${(u as Narrow).weight}`); }",
            ),
            (
                "any",
                SET,
                "for (const w of all) { const a: any = w; const v: V = a; console.log(`${v.weight}`); }",
            ),
            (
                "unknown-table",
                SET,
                "const view: Set<unknown> = all; for (const u of view) console.log(`${(u as Narrow).weight}`);",
            ),
            (
                "interface",
                "const all = new Set<Narrow>(); all.add(e);\n",
                &format!("{show}for (const n of all) console.log(`${{show(n)}}`);"),
            ),
            (
                "returned",
                SET,
                "export function first(): W { for (const w of all) return w; throw new Error(); }",
            ),
        ],
        true,
    );
}

#[test]
fn a_getter_or_a_method_of_a_class_is_a_read() {
    let kept = "class N { key = \"k\"; a = 3; get twice(): number { return this.a; } \
         hi(): number { return this.a; } }\n\
         class C { a = 1; get twice(): number { return this.a; } hi(): number { return this.a; } }\n\
         const all = new Set<C>(); all.add(new N());\n";
    let stores = |name: &str, use_: &str| refuses(name, kept, use_, "`N` where");
    assert!(stores(
        "getter",
        "for (const c of all) console.log(`${c.twice}`);"
    ));
    assert!(stores(
        "method",
        "for (const c of all) console.log(`${c.hi()}`);"
    ));
    assert!(!stores("neither", "console.log(`${all.size}`);"));
}

/// A layout the check compares is not one the program has: the JVM writes a
/// class for each, and declines a store of an object that does not extend it.
#[test]
fn asking_leaves_no_layout_behind() {
    let lays_out_the_entry_type = |given: &str| {
        lowered(
            "no-layout",
            &format!(
                "export function kept(): number {{ const own = new Set<Entry>(); \
                 const all: Set<{{ weight: number }}> = own; all.add({given}); return own.size; }}"
            ),
        )
        .program
        .layouts
        .iter()
        .any(|layout| layout.fields.len() == 1 && layout.fields[0].name == "weight".into())
    };
    assert!(!lays_out_the_entry_type("e"));
    assert!(lays_out_the_entry_type("{ weight: 1 }"));
}
