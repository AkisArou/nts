//! Which reads of an array out of an erased value are checked, and which
//! `any[]`s are built as their reader's kind (`hir::erased_arrays`,
//! `hir::widened_arrays::claimed`).
//!
//! `tests/programs/an-any-array-read-as-one-kind` and the fixtures it names
//! compare what the programs answer with node. Here, what each costs: an
//! array typed throughout is neither checked nor tagged, and the choice is the
//! same for every backend.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use nts_core::hir::{self, Callee, HirType, Licence, ManagedType, Op, OpKind, backend::Backend};
use nts_frontend_ts::Frontend;

use crate::scratch::ScratchDir;

/// What a program does about its arrays: how many reads of one out of an erased
/// value are checked, and how many arrays it builds of tagged values and of no
/// kind yet.
#[derive(Debug, PartialEq, Eq)]
struct Cost {
    checked: usize,
    tagged: usize,
    unset: usize,
}

const FREE: Cost = Cost {
    checked: 0,
    tagged: 0,
    unset: 0,
};

/// Readers of each kind, small enough to stay one function each.
const READERS: &str = r"
interface Point { x: number }
function letters(v: any): string { let t = ''; for (const s of v as string[]) t += s; return t; }
function orDash(v: any): string { let t = ''; for (const s of v as (string | undefined)[]) t += s ?? '-'; return t; }
function orNone(v: any): number { let n = 0; for (const p of v as (Point | null)[]) n += p === null ? 1 : p.x; return n; }
function total(v: any): number { let n = 0; for (const x of v as number[]) n += x; return n; }
function first(v: unknown): number { return (v as number[])[0]! + 1; }
";

/// The cost of `run`, which every backend must agree on.
fn cost(run: &str) -> Cost {
    cost_of(&format!(
        "{READERS}\nexport function run(n: number): string {{ {run} }}\n"
    ))
}

/// What a backend is handed of a whole module.
fn prepared(source: &str, backend: Backend) -> hir::Program {
    let options = hir::Options::new(backend, hir::EntryUnwind::Terminal);
    hir::prepare_with(&snapshot(source), &options)
        .expect("prepared HIR should verify")
        .program
}

fn snapshot(source: &str) -> nts_semantic_schema::SemanticSnapshot {
    let root = ScratchDir::in_target("erased-arrays");
    std::fs::write(root.join("main.ts"), source).unwrap();
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"Bundler","noEmit":true,"strict":true,"lib":["ESNext"],"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("snapshot should succeed");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    snapshot
}

/// The cost of a whole module.
fn cost_of(run: &str) -> Cost {
    let snapshot = snapshot(run);
    let [c, llvm, jvm] = [Backend::C, Backend::Llvm, Backend::Jvm].map(|backend| {
        let options = hir::Options::new(backend, hir::EntryUnwind::Terminal);
        let program = hir::prepare_with(&snapshot, &options)
            .expect("prepared HIR should verify")
            .program;
        let count = |wanted: fn(&Op) -> bool| {
            let live = program.funcs.iter().flat_map(|func| {
                let ids = func.blocks.iter().flat_map(|block| &block.ops);
                ids.map(|&id| func.value(id))
            });
            live.filter(|op| wanted(op)).count()
        };
        Cost {
            checked: count(|op| {
                matches!(
                    op.kind,
                    OpKind::Unerase {
                        licence: Licence::Slots
                            | Licence::FamilySlots
                            | Licence::Fills
                            | Licence::Copies,
                        ..
                    }
                )
            }),
            tagged: count(|op| {
                matches!(op.kind, OpKind::ArrayNew { .. })
                    && op.ty == HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)))
            }),
            unset: count(|op| {
                matches!(&op.kind, OpKind::Call { callee: Callee::External(name), .. }
                    if name == "nts_array_unset")
            }),
        }
    });
    assert_eq!(c, llvm, "C and LLVM decide alike: {run}");
    assert_eq!(c, jvm, "C and the JVM decide alike: {run}");
    c
}

#[test]
fn an_array_typed_throughout_pays_nothing() {
    assert_eq!(
        cost("const a: number[] = [n]; const b: string[] = ['x']; return total(a) + letters(b);"),
        FREE
    );
}

#[test]
fn an_any_array_is_built_as_its_one_reader_wants() {
    assert_eq!(
        cost("const a: any[] = [n, 2]; return String(total(a));"),
        FREE
    );
    assert_eq!(
        cost("const a: any[] = []; a.push('x'); a[1] = 'y'; return letters(a) + typeof a[0];"),
        FREE
    );
}

#[test]
fn a_null_slot_is_the_absence_every_reader_says() {
    assert_eq!(
        cost("const a: any[] = ['x', undefined]; return orDash(a);"),
        FREE
    );
    assert_eq!(
        cost("const a: any[] = [{ x: n }, null]; return String(orNone(a));"),
        FREE
    );
    let kept = Cost {
        checked: 1,
        tagged: 1,
        ..FREE
    };
    assert_eq!(
        cost("const a: any[] = ['x', undefined]; return letters(a);"),
        kept
    );
    assert_eq!(
        cost("const a: any[] = ['x', null]; return orDash(a);"),
        kept
    );
}

#[test]
fn numbers_beside_something_else_are_read_slot_by_slot() {
    let alone = "const a: any[] = [n, 'x']; return String(first(a));";
    assert_eq!(
        cost(alone),
        Cost {
            checked: 0,
            tagged: 1,
            ..FREE
        }
    );
    // A typed array at the same reader keeps its flat slots, so the read is
    // checked instead.
    let beside =
        "const a: any[] = [n, 'x']; const b: number[] = [n]; return String(first(a) + first(b));";
    assert_eq!(
        cost(beside),
        Cost {
            checked: 1,
            tagged: 1,
            ..FREE
        }
    );
}

#[test]
fn one_reader_takes_its_any_arrays_alike() {
    // The second must stay tagged for its search, so the first does too.
    let both = "const a: any[] = [n, 2]; const b: any[] = [n]; return String(total(a) + total(b) + b.indexOf(2));";
    assert_eq!(
        cost(both),
        Cost {
            checked: 0,
            tagged: 2,
            ..FREE
        }
    );
}

#[test]
fn references_are_checked_where_another_family_can_arrive() {
    let one = "const a: string[] = ['x']; const b: (string | undefined)[] = [undefined]; return letters(a) + orDash(b);";
    assert_eq!(cost(one), FREE);
    let two =
        "const a: string[] = ['x']; const b: Point[] = [{ x: n }]; return letters(a) + letters(b);";
    assert_eq!(
        cost(two),
        Cost {
            checked: 1,
            tagged: 0,
            ..FREE
        }
    );
}

#[test]
fn a_length_is_asked_of_the_erased_value() {
    let length = "const a: any[] = [n, 'x']; const b: string[] = ['x']; const size = (v: any): number => (v as string[]).length; return String(size(a) + size(b));";
    assert_eq!(cost(length).checked, 0);
}

#[test]
fn an_empty_array_its_readers_name_two_kinds_of_is_made_with_none() {
    let filled = |make: &str| {
        cost_of(&format!(
            "class Bag {{ {make} }}
             function add(bag: Bag, text: string): void {{ (bag.items as string[]).push(text); }}
             export function run(n: number): string {{ const bag = new Bag(); add(bag, 'x'); (bag.points as {{ x: number }}[]).push({{ x: n }}); return (bag.items as string[])[0]!; }}"
        ))
    };
    let made = filled("items: any = []; points: any = [];");
    assert_eq!((made.tagged, made.unset), (0, 2));
    assert!(made.checked > 0, "the first write gives it a kind");
    let typed = filled("items: any = [] as string[]; points: any = [] as { x: number }[];");
    assert_eq!((typed.tagged, typed.unset), (0, 0));
}

#[test]
fn an_any_name_of_an_array_made_with_no_kind_asks_for_its_own() {
    let source = |push: &str| {
        cost_of(&format!(
            "{READERS}
             class Bag {{ items: any[] = []; }}
             export function run(n: number): string {{ const bag = new Bag(); {push} return letters(bag.items) + n; }}"
        ))
    };
    // The reader asks, and so does the `any[]` name that fills it.
    let filled = source("bag.items.push('x');");
    assert_eq!((filled.checked, filled.unset), (2, 1));
    let asked = source("if (bag.items.length > n) n = 0;");
    assert_eq!((asked.checked, asked.unset), (1, 1));
}

/// The checks in `run`'s body, beside an array with no kind yet that
/// something may fill as another kind.
fn checks_of_a_name(run: &str) -> usize {
    let beside = |run: &str| {
        cost_of(&format!(
            "class Bag {{ items: any = []; }}
             function fill(bag: Bag): void {{ (bag.items as boolean[]).push(true); }}
             export function run(n: number): string {{
               const bag = new Bag(); const own: string[] = ['x']; let out = '';
               {run}
               return out + own.length;
             }}"
        ))
        .checked
    };
    beside(run) - beside("")
}

#[test]
fn a_name_of_an_array_with_no_kind_is_asked_again_only_where_it_was_filled() {
    let name = "const texts = bag.items as string[];";
    let read = "out += texts[0];";
    // `fill` only writes through its own name, and asks before it does.
    let fill = "fill(bag);";
    let asked = checks_of_a_name(&format!("{name} {fill} {read}"));
    assert_eq!(asked, 2 + 1);
    // Once after it was filled, whatever it was asked before and is after.
    let around = format!("{name} {read} {fill} {read} {read}");
    assert_eq!(checks_of_a_name(&around), asked);
    // Every time it may have been.
    let twice = format!("{name} {fill} {read} {fill} {read}");
    assert_eq!(checks_of_a_name(&twice), asked + 1);
    // A push to an array made here fills no other.
    let own = format!("{name} {fill} {read} own.push('y'); {read}");
    assert_eq!(checks_of_a_name(&own), asked);
    // What is written says its kind, once for all this name writes.
    let writes = "texts.push('a'); texts.push('b');";
    assert_eq!(checks_of_a_name(&format!("{name} {writes} {read}")), 1 + 1);
    // Another name may since have emptied it and filled it as another.
    let since = format!("{name} {writes} {fill} {read}");
    assert_eq!(checks_of_a_name(&since), 1 + asked);
    // One made to empty it asks nothing of what it held.
    let clears = format!("{name} texts.length = 0; {writes} {read}");
    assert_eq!(checks_of_a_name(&clears), 1);
    // Nor does one that says another kind, or an `unknown[]` made shorter.
    for clears in [
        "(bag.items as number[]).length = 0;",
        "(bag.items as unknown[]).length = 0;",
        "(bag.items as unknown[]).length = n;",
        "const all = bag.items as unknown[]; if (all) all.length = 0;",
    ] {
        assert_eq!(checks_of_a_name(clears), 0, "{clears}");
    }
    let shorter = "(bag.items as string[]).length = n;";
    assert_eq!(checks_of_a_name(shorter), 1, "it may be made longer");
    // A length asks nothing of a slot.
    let length = format!("{name} {fill} out += texts.length;");
    assert_eq!(checks_of_a_name(&length), 1);
}

#[test]
fn an_array_read_as_unknown_is_asked_only_by_what_takes_its_slots() {
    let reads = |read: &str| {
        let filled = cost_of(&format!(
            "class Bag {{ items: any = []; other: any = []; }}
             function bag(n: number): Bag {{
               const made = new Bag();
               (made.items as string[]).push('x');
               (made.other as {{ x: number }}[]).push({{ x: n }});
               return made;
             }}
             export function run(n: number): string {{
               const values = bag(n).items as unknown[];
               return {read};
             }}"
        ));
        filled.checked
    };
    let filled = reads("String(values.length)");
    // An element is read as what the array says it holds.
    let all = "String(values[0]) + String(values[1]) + (n > 1 ? String(values[2]) : '')";
    assert_eq!(reads(all), filled);
    assert_eq!(reads("String(values.indexOf('x'))"), filled + 1);
    let twice = "String(values.indexOf('x')) + String(values.indexOf('y'))";
    assert_eq!(reads(twice), filled + 1, "once for both");
}

/// A constant that is no array is not asked what it holds: a name of either is.
#[test]
fn no_array_is_not_asked() {
    let checks = |none: &str| {
        cost_of(&format!(
            "class Bag {{ items: any = []; }}
             function items(bag: Bag | null): string[] | null {none}
             export function run(n: number): string {{
               const bag = new Bag();
               (bag.items as string[]).push('x');
               return (items(n > 1 ? bag : null) ?? ['y']).join();
             }}"
        ))
        .checked
    };
    let early = checks("{ if (!bag) return null; return bag.items as string[]; }");
    assert_eq!(
        checks("{ return bag ? (bag.items as string[]) : null; }"),
        early
    );
}

/// Readers that fill one array with numbers keep them one way: one that joins
/// takes plain numbers, so each that shares an array with it does.
#[test]
fn readers_of_numbers_which_share_an_array_of_no_kind_keep_them_alike() {
    let pushes = |reader: &str| {
        prepared(
            &format!(
                "class Bag {{ items: any = []; }}
                 function put(bag: Bag, n: number): void {{ (bag.items as number[]).push(n); }}
                 function name(bag: Bag, text: string): void {{ (bag.items as string[]).push(text); }}
                 export function run(n: number): string {{
                   const sizes = new Bag(); const names = new Bag(); let out = '';
                   put(sizes, n); name(names, 'a');
                   {reader}
                   return out + (names.items as string[]).join();
                 }}"
            ),
            Backend::C,
        )
    };
    let plain = |reader: &str| {
        pushes(reader).funcs.iter().any(|func| {
            func.name == "put"
                && func.values.iter().any(|op| {
                    matches!(&op.kind, OpKind::Call { callee: Callee::External(name), .. }
                        if name == "nts_array_push")
                })
        })
    };
    assert!(plain("out += (sizes.items as number[]).join();"));
    let sums = "let sum = 0; for (const x of sizes.items as number[]) sum += x; out += sum;";
    assert!(!plain(sums), "what only reads takes what the array holds");
}

#[test]
fn an_any_array_a_store_may_leave_a_gap_in_stays_tagged() {
    for (fills, body) in [
        (true, "for (let i = 0; i < n; i++) a[i] = 'x';"),
        (true, "for (let i = 0; i < n; i++) if (i % 3) a[k++] = 'x';"),
        (
            true,
            "for (let i = 0; i < n; i++) for (let j = 0; j < i; j++) a[k++] = 'x';",
        ),
        (true, "a[0] = 'x'; a[1] = 'y'; a[2] = 'z';"),
        (
            true,
            "while (k < n) { if (k % 2) { a[k] = 'x'; k++; } else a[k++] = 'y'; }",
        ),
        (true, "a.push('x'); a.push('y'); a[2] = 'z';"),
        (true, "for (let i = 0; i < n; i++) a[a.length] = 'x';"),
        (false, "a.push('x'); a[2] = 'z';"),
        (false, "a.push('x'); a.push('y'); a.pop(); a[2] = 'z';"),
        (false, "for (let i = n; i >= 0; i--) a[i] = 'x';"),
        (false, "for (let i = 1; i < n; i++) a[i] = 'x';"),
        (false, "for (let i = 0; i < n; i += 2) a[i] = 'x';"),
        (
            false,
            "for (let i = 0; i < n; i++) { if (i % 3) a[k] = 'x'; k++; }",
        ),
        (
            false,
            "for (let i = 0; i < n; i++) { a[k++] = 'x'; if (i === 1) a.length = 0; }",
        ),
        (
            false,
            "for (let i = 0; i < n; i++) { if (i === 2) a = []; a[k++] = 'x'; }",
        ),
        (false, "a[0] = 'x'; a[2] = 'z';"),
        (false, "if (n > 1) a[0] = 'x'; a[1] = 'z';"),
        (false, "a[n] = 'x';"),
    ] {
        let source = format!("let a: any[] = []; let k = 0; {body} return letters(a) + k;");
        assert_eq!(cost(&source).tagged == 0, fills, "{body}");
    }
}

#[test]
fn a_row_is_checked_where_its_slots_are_read() {
    let each = |body: &str| {
        cost_of(&format!(
            "function long(row: unknown[]): number {{ return row.length; }}
             function put(row: unknown[]): number {{ return row.push('x'); }}
             function each(v: unknown): string {{ let t = ''; for (const row of v as unknown[][]) t += {body}; return t; }}
             export function run(n: number): string {{ const rows: string[][] = [['a'], ['b', 'c']]; return each(rows); }}"
        ))
    };
    for free in ["row.length", "row.join()", "long(row)"] {
        assert_eq!(each(free), FREE, "{free}");
    }
    for checked in ["row.push('x')", "put(row)"] {
        assert_eq!(each(checked).checked, 1, "{checked}");
    }
}

/// Two kinds of array in slots that say which they hold, and one read of each.
const SLOTS: &str = r"
type Numbers = number[] | string | null;
type Strings = string[] | number | null;
type Either = Numbers | string[];
class Slot { value: Numbers = null; }
class Names { value: Strings = null; }
function second(v: Numbers): string { return Array.isArray(v) ? String(v[1]) : '-'; }
export function names(n: number): string {
  const kept = new Names(); kept.value = n > 1 ? ['a', 'b'] : n; const v = kept.value;
  return Array.isArray(v) ? v[1]! : '-';
}
export function slot(n: number): string {
  const kept = new Slot(); kept.value = n > 1 ? [n, 2] : 'x'; return second(kept.value);
}
";

/// How many reads are checked in [`SLOTS`] beside `more`.
fn checked_beside(more: &str) -> usize {
    cost_of(&format!("{SLOTS}\n{more}\n")).checked
}

#[test]
fn a_slot_typed_throughout_is_believed() {
    for typed in [
        "",
        // An honest store, a dictionary, a row, a tuple and a generic.
        "export function f(n: number): string { const d: Record<string, Numbers> = {}; d['a'] = [n]; return second(d['a']!); }",
        "export function f(n: number): string { const d: Record<string, Numbers> = Object.create(null); d['a'] = [n]; return second(d['a']!); }",
        "export function f(n: number): string { const t: [Numbers, Strings] = [[n], ['x']]; return second(t[0]); }",
        "class Box<T> { constructor(public value: T) {} }
         export function f(n: number): string { const a = new Box<Numbers>([n]); const b = new Box<Strings>(['x']); return second(a.value) + String(b.value === null); }",
        // A guard of a value that says as much already.
        "function isNumbers(v: Numbers): v is number[] { return Array.isArray(v); }
         export function f(n: number): string { const s = new Slot(); s.value = [n]; const v = s.value; return isNumbers(v) ? second(v) : '-'; }",
        // A member one name hides and the next says again, as it was.
        "interface Bare { n: number }
         interface Full { n: number; value?: Numbers }
         export function f(n: number): string { const full = { n, value: [n] as Numbers }; const bare: Bare = full; const again: Full = bare; return second(again.value ?? null); }",
        // A pattern, a walk and a generator of what they say.
        "function* all(n: number): Generator<Numbers> { yield [n]; }
         export function f(n: number): string { const s = new Slot(); const rows: Numbers[] = [[n]]; [s.value] = rows; for (s.value of rows) { } let text = second(s.value); for (const one of all(n)) text += second(one); return text; }",
        // Members of an object literal, by name and in short, one a function.
        "interface Held { value: Numbers; other: Strings; size: (v: Numbers) => number }
         function keep<T>(value: T): { value: T } { return { value }; }
         export function f(n: number): string { const value: Numbers = [n]; const held: Held = { value, other: ['x'], size: (v) => (v === null ? 0 : v.length) }; const again = { value: held.value, nested: { value } }; return second(again.nested.value) + second(keep(again.value).value) + String(held.size(value)); }",
        // A JSON text, which is parsed as the type of the slot it is written into.
        "export function f(text: string): string { const s = new Slot(); s.value = JSON.parse(text); return second(s.value); }",
        // An `any` that is given no slot.
        "export function f(v: any): string { const n: number = v; return String(n) + second([n]); }",
    ] {
        assert_eq!(checked_beside(typed), 0, "{typed}");
    }
}

#[test]
fn a_slot_an_unchecked_conversion_reaches_is_checked() {
    for (route, source) in [
        (
            "an any stored in it",
            "export function f(v: any): string { const s = new Slot(); s.value = v; return second(s.value); }",
        ),
        (
            "an any[] taken for its rows",
            "export function f(v: any): string { const rows: any[] = []; rows.push(v, v); const typed: Numbers[] = rows; return second(typed[0]!); }",
        ),
        (
            "a covariant write",
            "function put(b: Either[]): void { b[0] = ['x', 'y']; }
             export function f(n: number): string { const a: Numbers[] = [[n]]; put(a); return second(a[0]!); }",
        ),
        (
            "a write through an unknown[]",
            "function put(b: unknown[]): void { b[0] = ['x', 'y']; }
             export function f(n: number): string { const a: Numbers[] = [[n]]; put(a); return second(a[0]!); }",
        ),
        (
            "a method that takes less than the one it overrides",
            "class Base { take(v: Either): string { return v === null ? 'none' : 'base'; } }
             class Sub extends Base { take(v: Numbers): string { return second(v); } }
             export function f(n: number): string { const both: Base[] = [new Base(), new Sub()]; return both[n % 2]!.take(['a', 'b']) + both[0]!.take([n]); }",
        ),
        (
            "a generic taken for another of it",
            "class Box<T> { constructor(public value: T) {} }
             export function f(n: number): string { const b = new Box<Strings>(['x', 'y']); const lie = b as unknown as Box<Numbers>; return second(lie.value); }",
        ),
        (
            "a dictionary of any",
            "export function f(v: any): string { const d: Record<string, any> = {}; d['a'] = v; const t = d as Record<string, Numbers>; return second(t['a']!); }",
        ),
        (
            "a field of any",
            "interface Loose { value: any }
             interface Tight { value: Numbers }
             export function f(v: any): string { const l: Loose = { value: v }; const t: Tight = l; return second(t.value); }",
        ),
        (
            "a guard of an unknown",
            "function isNumbers(v: unknown): v is Numbers { return true; }
             export function f(n: number): string { const m = new Map<string, unknown>(); m.set('a', ['x', 'y']); m.set('b', n); const v = m.get('a'); return isNumbers(v) ? second(v) : '-'; }",
        ),
        (
            "an assignment to a list's pattern",
            "export function f(v: any): string { const s = new Slot(); const all: any[] = [v]; [s.value] = all; return second(s.value); }",
        ),
        (
            "an assignment to an object's pattern",
            "export function f(v: any): string { const s = new Slot(); const all: { a: any[] } = { a: [v] }; ({ a: [, s.value] } = all); return second(s.value); }",
        ),
        (
            "a loop over any[] into a field",
            "export function f(v: any): string { const s = new Slot(); const all: any[] = [v]; for (s.value of all) { } return second(s.value); }",
        ),
        (
            "what a generator yields",
            "function* all(v: any): Generator<Numbers> { yield v; }
             export function f(v: any): string { let text = ''; for (const one of all(v)) text += second(one); return text; }",
        ),
        (
            "what a generator hands on",
            "function* loose(v: any): Generator<any> { yield v; }
             function* all(v: any): Generator<Numbers> { yield* loose(v); }
             export function f(v: any): string { let text = ''; for (const one of all(v)) text += second(one); return text; }",
        ),
        (
            "what a getter answers",
            "class Got { constructor(private kept: any) {} get value(): Numbers { return this.kept; } }
             export function f(v: any): string { return second(new Got(v).value); }",
        ),
        (
            "an entry a Map is made of",
            "export function f(v: any): string { const m = new Map<string, Numbers>([['a', v]]); return second(m.get('a')!); }",
        ),
        (
            "an element spread into a list",
            "export function f(v: any): string { const all = new Set<any>([v]); const rows: Numbers[] = [null, ...all]; return second(rows[1]!); }",
        ),
        (
            "a function called by another name",
            "export function f(v: any): string { return ((one: Numbers): string => second(one)).call(null, v); }",
        ),
        (
            "a member one name hides and the next says again",
            "interface Bare { n: number }
             interface Full { n: number; value?: Numbers }
             export function f(v: any): string { const loose = { n: 1, value: v }; const bare: Bare = loose; const full: Full = bare; return second(full.value ?? null); }",
        ),
        (
            "what a JSON text holds, kept as an any first",
            "export function f(text: string): string { const s = new Slot(); const v: any = JSON.parse(text); s.value = v; return second(s.value); }",
        ),
    ] {
        assert!(checked_beside(source) > 0, "{route} is believed");
    }
}
