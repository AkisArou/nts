//! A declaration is emitted only where emitted code reads it.
//!
//! The emitted C is compiled with every unused-declaration warning as an
//! error, in both memory lanes, so a global, function, descriptor or local
//! nothing reads is a build failure (#1422's strict policy). Each subject is
//! a shape that kept such a declaration until #1511, beside a control that
//! differs in one thing and keeps it:
//!
//! - a module global whose only read a fold answered (`sink === undefined`
//!   for a `number`): asked of the value arena, where the folded read stays,
//!   the global was declared and every store kept (`-Wunused-but-set-global`).
//!   The store goes and its value is still computed, so `count` runs. The
//!   control reads `sink`;
//! - the same for a counted value, an array: under `--rc` the store held the
//!   reference counting handed it, so the store is dropped before ownership
//!   is assigned and the array is given back where it dies, not leaked: the
//!   program is linked and run, and nothing is live after `module#init`;
//! - and its limit: a global holding a counted foreign handle (`HostClass`)
//!   is a root its host observes, read or not, so its store stays and the
//!   host still sees its object held after `module#init`;
//! - a global read only to compute the value stored in such a global
//!   (`const second = first`): once that store goes, `first` is unread too;
//! - a method of a class nothing makes, reached only through an interface
//!   call: reachability kept every row the hierarchy declared, and C, which
//!   emits no descriptor for a class with no instance, wrote an uncalled
//!   static (`-Wunused-function`). The control makes the class;
//! - a generator frame nothing makes: `Names#rows` is read only for its
//!   `.name`, which folds, so no frame of it is made; another generator keeps
//!   the resume slot called. A frame's row waited for an allocation of it as
//!   a class's does, until the last prune kept every row it took for a
//!   contract, and the frame's `resume` became an uncalled static;
//! - a plain record a fold took apart: `{ own: 1 }` shares `Holder`'s layout
//!   and is only tested with `in` for an inherited name, which answers a
//!   constant, so it is never allocated. The shape's own descriptor was kept
//!   because lowering had recorded the record (`-Wunused-const-variable`, in
//!   the lane where nothing else compares descriptors).
//!
//! And one partial program: a body the backend refuses allocates a class
//! only it makes. Its descriptor is not emitted, and the typed release of a
//! global of that class must not compare against it, or the surviving
//! functions do not build at all.
//!
//! The refusal corpus also covers declarations reached only by refused
//! bodies. Its surviving exports are linked and run against Node, including
//! the effects of module initialization.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime_objects::RuntimeObjects as _;
use crate::scratch;
use scratch::ScratchDir;

use nts_core::hir;
use nts_frontend_ts::Frontend;
use std::process::Command;

const GLOBAL: &str = r"
let calls = 0;

function count(n: number): number {
  calls++;
  return n * 2;
}

let sink = 0;

export function onlyWritten(n: number): number {
  sink = count(n);
  return sink === undefined ? -1 : calls;
}
";

const GLOBAL_CONTROL: &str = r"
export function readsTheGlobal(n: number): number {
  return sink + n;
}
";

const COUNTED: &str = r"
const sink = [1, 2, 3];

export function probe(n: number): number {
  return sink === undefined ? -1 : n;
}
";

const COUNTED_CONTROL: &str = r"
export function readsTheArray(n: number): number {
  return sink[0] + n;
}
";

// The seven strict-warning sites, reduced to their stores and an observable
// entry. Each read control is added to the same module.
const INERT_STORES: [(&str, &str, &str, &str); 7] = [
    (
        "tagged-undefined",
        "held",
        "const held = undefined;\nexport function probe(n: number): number { return held === undefined ? n + 1 : n; }",
        "export function read(): unknown { return held; }",
    ),
    (
        "asserted-object",
        "held",
        "const numeric = { valueOf(): number { return 3; } };\nconst held = numeric as unknown as number | undefined;",
        "export function read(): unknown { return held; }",
    ),
    (
        "asserted-primitive",
        "held",
        "const numberSource = 3;\nconst held = numberSource as unknown as number | undefined;",
        "export function read(): unknown { return held; }",
    ),
    (
        "null-field",
        "held",
        "const held = { attr: null };",
        "export function read(): { attr: null } { return held; }",
    ),
    (
        "owned-aggregate-errors",
        "held",
        "let hits = 0;\nconst held: unknown[] = [];\nclass Own { constructor() { hits += 1; } }\nconst C = Own as unknown as AggregateErrorConstructor;\nexport function make(): number { hits = 0; new C(held); return hits; }",
        "export function read(): unknown[] { return held; }",
    ),
    (
        "builtin-aggregate-errors",
        "held",
        "const held: unknown[] = [];\nconst C = AggregateError as unknown as AggregateErrorConstructor;\nexport function make(): number { new C(held); return 1; }",
        "export function read(): unknown[] { return held; }",
    ),
    (
        "static-erased-literal",
        "Wide___marker",
        "class Wide { static marker: number | string = 'wide'; }",
        "export function read(): number | string { return Wide.marker; }",
    ),
];

/// A host's object, rooted and unrooted with the binding's pair, as
/// `HostClass` declares one.
const HOST_BINDING: &str = r#"
/** @ntsHeader "counted.h" */
declare module "c:counted" {
  import type { HostClass } from "c:types";
  import type { c_int } from "@nts/scalars";
  export type Thing = HostClass<"Thing", null, "thing_ref", "thing_unref">;
  export function thing_new(): Thing;
  export function thing_live(): c_int;
}
"#;

const HOST_HEADER: &str = "struct Thing;\nvoid *thing_ref(void *object);\n\
    void thing_unref(void *object);\nstruct Thing *thing_new(void);\nint thing_live(void);\n";

/// The host: one object, and whether anything roots it.
const HOST_HARNESS: &str = "#include \"counted.h\"\n#include <stdio.h>\n\
    struct Thing { int roots; };\nstatic struct Thing object;\n\
    void *thing_ref(void *thing) { ++((struct Thing *)thing)->roots; return thing; }\n\
    void thing_unref(void *thing) { --((struct Thing *)thing)->roots; }\n\
    struct Thing *thing_new(void) { return &object; }\n\
    int thing_live(void) { return object.roots > 0; }\n\
    void module__init(void);\ndouble probe(double n);\n\
    int main(void) { module__init(); printf(\"%.0f\\n\", probe(7)); return 0; }\n";

/// `held === undefined` folds, so nothing reads `held`; the host still asks
/// whether its object is held.
const HOST: &str = r#"
import { thing_new, thing_live, type Thing } from "c:counted";
const held: Thing = thing_new();
export function probe(n: number): number {
  return held === undefined ? n : thing_live();
}
"#;

/// The handle inside a record the global holds: giving the record back
/// gives the handle back.
const HOST_BOXED: &str = r#"
import { thing_new, thing_live, type Thing } from "c:counted";
interface Box { thing: Thing }
const held: Box = { thing: thing_new() };
export function probe(n: number): number {
  return held === undefined ? n : thing_live();
}
"#;

const HOST_CONTROL: &str = r"
export function read(): Thing {
  return held;
}
";

/// A store gives back the occupant it displaces: `held` holds a `Box` whose
/// `Thing` the host sees rooted, and `probe` overwrites it with a `Pure` that
/// reaches no handle. The host is asked before and after: `10 * 1 + 0`.
const HOST_OVERWRITE: &str = r#"
import { thing_new, thing_live, type Thing } from "c:counted";
interface Face { n: number }
interface Box extends Face { thing: Thing }
interface Pure extends Face { a: number; b: number }
function makeBox(n: number): Box { return { n, thing: thing_new() }; }
function makePure(n: number): Pure { return { n, a: n, b: n }; }
let held: Face = makeBox(9);
export function probe(n: number): number {
  const before = held === undefined ? n : thing_live();
  held = makePure(n);
  return before * 10 + thing_live();
}
"#;

/// The same overwrite through class inheritance.
const HOST_OVERWRITE_CLASS: &str = r#"
import { thing_new, thing_live, type Thing } from "c:counted";
class Face { constructor(public n: number) {} }
class Box extends Face {
  thing: Thing;
  constructor(n: number) { super(n); this.thing = thing_new(); }
}
class Pure extends Face {
  constructor(n: number, public a: number, public b: number) { super(n); }
}
let held: Face = new Box(9);
export function probe(n: number): number {
  const before = held === undefined ? n : thing_live();
  held = new Pure(n, n, n);
  return before * 10 + thing_live();
}
"#;

const HOST_OVERWRITE_CONTROL: &str = r"
export function read(): number {
  return held.n;
}
";

const ERASED_HOST_OVERWRITE: &str = r#"
import { thing_new, thing_live, type Thing } from "c:counted";
interface Box { thing: Thing }
let held: unknown = undefined;

export function probe(n: number): number {
  const box: Box = { thing: thing_new() };
  held = box;
  const before = thing_live();
  held = undefined;
  return before * 10 + thing_live();
}
"#;

fn array_host_overwrite(push: &str) -> String {
    format!(
        r#"
import {{ thing_new, thing_live, type Thing }} from "c:counted";
interface Box {{ thing: Thing }}
let held: unknown[] = [];

export function probe(n: number): number {{
  const items: unknown[] = [];
  held = items;
  {push}
  const before = thing_live();
  held = [];
  return before * 10 + thing_live();
}}
"#
    )
}

const REPEATED_HOST_OVERWRITE_HARNESS: &str = r#"
#include "counted.h"
#include "nts_runtime.h"
#include <assert.h>
#include <stdio.h>

struct Thing { int roots, retains, releases; };
static struct Thing object;
void *thing_ref(void *value) {
    struct Thing *thing = value;
    ++thing->roots;
    ++thing->retains;
    return thing;
}
void thing_unref(void *value) {
    struct Thing *thing = value;
    --thing->roots;
    ++thing->releases;
}
struct Thing *thing_new(void) { return &object; }
int thing_live(void) { return object.roots; }
static void thing_keep(void *value) { (void)thing_ref(value); }
void module__init(void);
double probe(double n);
int main(void) {
    nts_handle_family_register(NTS_TAG_HANDLE_HOST, thing_keep, thing_unref, "Thing");
    module__init();
    double first = probe(7);
    double second = probe(7);
    assert(first == 10 && second == 10);
    assert(object.roots == 0 && object.retains == 2 && object.releases == 2);
    printf("%.0f\n", first * 100 + second);
    return 0;
}
"#;

/// The same host, also handing the program a handle inside a promise it
/// fulfilled itself, and registering the family a promise's settled value
/// is given back through.
const PROMISE_BINDING: &str = r#"
/** @ntsHeader "counted.h" */
declare module "c:counted" {
  import type { HostClass } from "c:types";
  import type { c_int } from "@nts/scalars";
  export type Thing = HostClass<"Thing", null, "thing_ref", "thing_unref">;
  export function thing_new(): Thing;
  export function thing_settled(): Promise<Thing>;
  export function thing_settled_union(): Promise<Thing | number>;
  export function thing_live(): c_int;
}
"#;

const PROMISE_HEADER: &str = "struct Thing;\nvoid *thing_ref(void *object);\n\
    void thing_unref(void *object);\nstruct Thing *thing_new(void);\nint thing_live(void);\n\
    struct NtsPromise;\nstruct NtsPromise *thing_settled(void);\n\
    struct NtsPromise *thing_settled_union(void);\n";

const PROMISE_HARNESS: &str = "#include \"counted.h\"\n#include <stdio.h>\n\
    #include \"nts_runtime.h\"\n\
    struct Thing { int roots; };\nstatic struct Thing object;\n\
    void *thing_ref(void *thing) { ++((struct Thing *)thing)->roots; return thing; }\n\
    void thing_unref(void *thing) { --((struct Thing *)thing)->roots; }\n\
    struct Thing *thing_new(void) { return &object; }\n\
    int thing_live(void) { return object.roots > 0; }\n\
    static void keep(void *thing) { (void)thing_ref(thing); }\n\
    NtsPromise *thing_settled(void) { NtsPromise *promise = nts_promise_new();\n\
    nts_promise_fulfill_value(promise, nts_value_of_handle(thing_new(), NTS_TAG_HANDLE_HOST));\n\
    return promise; }\n\
    NtsPromise *thing_settled_union(void) { return thing_settled(); }\n\
    void module__init(void);\ndouble probe(double n);\n\
    int main(void) { nts_handle_family_register(NTS_TAG_HANDLE_HOST, keep, thing_unref, \"Thing\");\n\
    module__init(); printf(\"%.0f\\n\", probe(7)); return 0; }\n";

/// A promise the program fulfilled with a handle holds it as its settled
/// value, with no field or value of the global typed as the handle.
const HOST_PROMISE: &str = r#"
import { thing_new, thing_live, type Thing } from "c:counted";
const held = Promise.resolve(thing_new());
export function probe(n: number): number {
  return held === undefined ? n : thing_live();
}
"#;

/// A promise a native function settled before the program saw it: no value
/// of the program's is the handle itself.
const HOST_NATIVE_PROMISE: &str = r#"
import { thing_settled, thing_live, type Thing } from "c:counted";
const held = thing_settled();
export function probe(n: number): number {
  return held === undefined ? n : thing_live();
}
"#;

const HOST_PROMISE_CONTROL: &str = r"
export function read(): Promise<Thing> {
  return held;
}
";

/// A native promise whose declared payload is a union with the handle:
/// lowering erases the payload, and only the declaration still names
/// `Thing`.
const HOST_UNION_PROMISE: &str = r#"
import { thing_settled_union, thing_live, type Thing } from "c:counted";
const held = thing_settled_union();
export function probe(n: number): number {
  return held === undefined ? n : thing_live();
}
"#;

const HOST_UNION_PROMISE_CONTROL: &str = r"
export function read(): Promise<Thing | number> {
  return held;
}
";

/// An Objective-C class declared by `@ntsClass` alone, with no brand field:
/// the program counts it with `objc_retain` and `objc_release`, which this
/// host defines to root and unroot its one object.
const OBJC_CLASS_BINDING: &str = r#"
declare module "objc:Review" {
  /** @ntsClass Thing */
  export class Thing { private brand: never; }
}
/** @ntsHeader "counted.h" */
declare module "c:counted" {
  import type { c_int } from "@nts/scalars";
  import type { Thing } from "objc:Review";
  export type { Thing };
  export function thing_new(): Thing;
  export function thing_pending(): Promise<Thing | number>;
  export function thing_live(): c_int;
}
"#;

/// The same object as an `@ntsProtocol` interface.
const OBJC_PROTOCOL_BINDING: &str = r#"
declare module "objc:Review" {
  /** @ntsProtocol Thing */
  export interface Thing { readonly tag: "Thing"; }
}
/** @ntsHeader "counted.h" */
declare module "c:counted" {
  import type { c_int } from "@nts/scalars";
  import type { Thing } from "objc:Review";
  export type { Thing };
  export function thing_new(): Thing;
  export function thing_live(): c_int;
}
"#;

const OBJC_HEADER: &str = "struct Thing;\nstruct Thing *thing_new(void);\nint thing_live(void);\n\
    struct NtsPromise;\nstruct NtsPromise *thing_pending(void);\n";

/// The host: Objective-C's counting pair over one object, and a promise it
/// settles to that object as an Objective-C handle.
const OBJC_HARNESS: &str = "#include \"counted.h\"\n#include <stdio.h>\n\
    #include \"nts_runtime.h\"\n\
    struct Thing { int roots; };\nstatic struct Thing object;\n\
    void *objc_retain(void *p) { if (p) ++((struct Thing *)p)->roots; return p; }\n\
    void objc_release(void *p) { if (p) --((struct Thing *)p)->roots; }\n\
    struct Thing *thing_new(void) { return &object; }\n\
    int thing_live(void) { return object.roots > 0; }\n\
    static void keep(void *thing) { (void)objc_retain(thing); }\n\
    NtsPromise *thing_pending(void) { NtsPromise *promise = nts_promise_new();\n\
    nts_promise_fulfill_value(promise, nts_value_of_handle(thing_new(), NTS_TAG_HANDLE_OBJC));\n\
    return promise; }\n\
    void module__init(void);\ndouble probe(double n);\n\
    int main(void) { nts_handle_family_register(NTS_TAG_HANDLE_OBJC, keep, objc_release, \"Thing\");\n\
    module__init(); printf(\"%.0f\\n\", probe(7)); return 0; }\n";

const OBJC_HELD: &str = r#"
import { thing_new, thing_live, type Thing } from "c:counted";
const held: Thing = thing_new();
export function probe(n: number): number {
  return held === undefined ? n : thing_live();
}
"#;

const OBJC_PENDING: &str = r#"
import { thing_pending, thing_live, type Thing } from "c:counted";
const held = thing_pending();
export function probe(n: number): number {
  return held === undefined ? n : thing_live();
}
"#;

const OBJC_PENDING_CONTROL: &str = r"
export function read(): Promise<Thing | number> {
  return held;
}
";

/// A `GLib` boxed record: releasing it calls `g_boxed_free`, which runs the
/// free function its `GType` registered -- here, one the host counts.
const BOXED_BINDING: &str = r#"
/** @ntsHeader "counted.h" */
declare module "c:counted" {
  import type { Boxed, Owned } from "c:types";
  import type { c_size_t, c_int } from "@nts/scalars";
  export type Thing = Boxed<"Thing", "thing_get_type">;
  export function thing_get_type(): c_size_t;
  export function thing_new(): Owned<Thing>;
  export function thing_live(): c_int;
}
"#;

const BOXED_HEADER: &str = "#include <stddef.h>\nstruct Thing; size_t thing_get_type(void);\n\
    struct Thing *thing_new(void); int thing_live(void);\n";

const BOXED_HARNESS: &str = "#include \"counted.h\"\n#include <stdio.h>\n#include <glib-object.h>\n\
    struct Thing { int data; };\nstatic int live;\n\
    static gpointer copy_thing(gpointer ptr) { ++live; return g_memdup2(ptr, sizeof(struct Thing)); }\n\
    static void free_thing(gpointer ptr) { --live; g_free(ptr); }\n\
    size_t thing_get_type(void) { static GType type;\n\
    if (!type) type = g_boxed_type_register_static(\"ReviewThing\", copy_thing, free_thing);\n\
    return type; }\n\
    struct Thing *thing_new(void) { ++live; return g_new0(struct Thing, 1); }\n\
    int thing_live(void) { return live; }\n\
    void module__init(void);\ndouble probe(double n);\n\
    int main(void) { module__init(); printf(\"%.0f\\n\", probe(7)); return 0; }\n";

/// A record whose field is erased: what it holds at run time is not known,
/// so giving it back is not proved to run nothing.
const ERASED_FIELD: &str = r"
interface Holder { value: unknown; }
const held: Holder = { value: Promise.resolve(1) };
export function probe(n: number): number {
  return held === undefined ? -1 : n;
}
";

/// The same record with only number fields, whose release frees memory.
const NUMBER_FIELDS: &str = r"
interface Holder { value: number; }
const held: Holder = { value: 1 };
export function probe(n: number): number {
  return held === undefined ? -1 : n;
}
";

/// A promise of a number in a program that declares no handle. A promise is
/// never proved release-inert -- its reason has no type and its reactions
/// hold closures -- so only a never-free program drops its unread global.
const PROMISE_WITHOUT_HANDLES: &str = r"
const held = Promise.resolve(7);
export function probe(n: number): number {
  return held === undefined ? -1 : n;
}
";

const CHAINED: &str = r#"
const first = "n" as const;
const second = (first);

export function readsAKey(o: { n: number }): number {
  return o[second];
}
"#;

const CHAINED_CONTROL: &str = r#"
let names = "";

export function readsTheFirst(): string {
  names += first;
  return names;
}
"#;

const METHOD: &str = r"
interface Painter {
  paint(n: number): number;
}

class ConcretePainter implements Painter {
  paint(n: number): number {
    return n + 2;
  }
}

function render(p: Painter | null, n: number): number {
  return p === null ? n + 1 : p.paint(n);
}

export function probe(n: number): number {
  return render(null, n);
}
";

const METHOD_CONTROL: &str = r"
export function makesThePainter(n: number): number {
  return render(new ConcretePainter(), n);
}
";

/// `fail` is refused by the backend (a `never` parameter), and only it makes
/// a `ReviewBox`; `read` survives and releases `held` under `--rc`.
const PARTIAL: &str = r"
class ReviewBox {
  value: number;
  constructor(value: number) {
    this.value = value;
  }
}

let held: ReviewBox | null = null;

export function fail(n: number, x: never): number {
  held = new ReviewBox(n);
  return n;
}

export function read(): number {
  return held === null ? 0 : held.value;
}
";

const PARTIAL_CONTROL: &str = r"
export function make(n: number): number {
  held = new ReviewBox(n);
  return n;
}
";

const GENERATOR: &str = r#"
class Names {
  *rows(): Generator<number, void, unknown> {
    yield 1;
  }
}

class Rows {
  *plain(): Generator<number, void, unknown> {
    yield 4;
  }
}

export function aGeneratorMethodsName(n: number): string {
  const g = new Names().rows;
  return g.name + (n < 1 ? "" : "!");
}

export function offTheInstance(n: number): number {
  const g = new Rows().plain;
  let total = 0;
  for (const value of g()) total = total + value;
  return total + n * 0;
}
"#;

const GENERATOR_CONTROL: &str = r"
export function iteratesTheRows(n: number): number {
  let total = 0;
  for (const value of new Names().rows()) total = total + value;
  return total + n * 0;
}
";

const RECORD: &str = r#"
class Holder {
  own = 1;
}

const held = new Holder();
let calls = 0;

function makeReceiver(): { own: number } {
  calls = calls + 1;
  return { own: 1 };
}

const inherited: boolean = "toString" in makeReceiver();

export function read(): number {
  return (inherited ? 1 : 0) + calls + held.own;
}
"#;

const RECORD_CONTROL: &str = r"
const kept: { own: number } = makeReceiver();

export function readsTheRecord(n: number): number {
  return n > 0 ? kept.own : held.own;
}
";

/// The warnings #1422 makes errors, beside the benchmark build's own.
const STRICT: &[&str] = &[
    "-std=c11",
    "-O2",
    "-Wall",
    "-Wextra",
    "-Werror",
    "-Wunused-but-set-global",
    "-Wunused-variable",
    "-Wunused-function",
    "-Wunneeded-internal-declaration",
    "-Wunused-const-variable",
    "-Wunused-but-set-variable",
];

fn require_clang() {
    assert!(
        Command::new("clang").arg("--version").output().is_ok(),
        "clang is required for this compiler guard"
    );
}

/// The program's C in `provider`'s lane, written to its own directory with
/// the runtime it includes, and whether the backend emitted every body.
fn emit(source: &str, provider: hir::Memory, label: &str) -> (ScratchDir, String, bool) {
    emit_with(source, &[], provider, label)
}

/// [`emit`], beside `extra` files (name, text) the program's configuration
/// also compiles, such as a binding's declarations.
fn emit_with(
    source: &str,
    extra: &[(&str, &str)],
    provider: hir::Memory,
    label: &str,
) -> (ScratchDir, String, bool) {
    let (dir, emitted) = emit_with_diagnostics(source, extra, provider, label);
    let text = emitted.writer.text().to_owned();
    let complete = emitted.is_complete();
    (dir, text, complete)
}

fn emit_with_diagnostics(
    source: &str,
    extra: &[(&str, &str)],
    provider: hir::Memory,
    label: &str,
) -> (ScratchDir, nts_codegen_c::Emitted) {
    let dir = ScratchDir::in_target(label);
    let fixture_config = crate::repo_input::file("tsconfig.fixtures.json");
    let mut files = vec!["\"main.ts\"".to_owned()];
    for (name, text) in extra {
        std::fs::write(dir.join(name), text).unwrap();
        if std::path::Path::new(name)
            .extension()
            .is_some_and(|extension| extension == "ts")
        {
            files.push(format!("\"{name}\""));
        }
    }
    if !extra.is_empty() {
        let libc = crate::repo_input::file("runtime/native/libc.d.ts");
        files.push(format!("\"{}\"", libc.display()));
    }
    // A bare "tsconfig.json" literal here would name this crate's own.
    let config = dir.join("unread.tsconfig.json");
    std::fs::write(
        &config,
        format!(
            "{{\"extends\":\"{}\",\"files\":[{}]}}",
            fixture_config.display(),
            files.join(",")
        ),
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), source).unwrap();
    let emitted = emit_project(&config, &dir, provider, hir::EntryUnwind::Terminal);
    (dir, emitted)
}

fn emit_project(
    config: &camino::Utf8Path,
    dir: &ScratchDir,
    provider: hir::Memory,
    unwind: hir::EntryUnwind,
) -> nts_codegen_c::Emitted {
    let snapshot = Frontend::new(config.parent().unwrap())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(config)
        .unwrap();
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    let options = hir::Options {
        provider,
        ..hir::Options::new(hir::backend::Backend::C, unwind)
    };
    let prepared = hir::prepare_with(&snapshot, &options).unwrap();
    let emitted = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
    std::fs::write(dir.join("program.c"), emitted.writer.text()).unwrap();
    for file in emitted.support_files() {
        file.write(dir.as_std_path()).unwrap();
    }
    emitted
}

/// Clang's verdict on the program in `dir`, compiled with `flags`.
fn compile(dir: &ScratchDir, provider: hir::Memory, flags: &[&str]) -> std::process::Output {
    compile_with(dir, provider, flags, &[])
}

/// What a host's headers and libraries need beyond the runtime's.
#[derive(Default)]
struct HostFlags {
    compile: Vec<String>,
    link: Vec<String>,
}

/// [`compile`], with the flags a host's headers need (`pkg-config --cflags`).
fn compile_with(
    dir: &ScratchDir,
    provider: hir::Memory,
    flags: &[&str],
    host: &[String],
) -> std::process::Output {
    let mut command = Command::new("clang");
    command.current_dir(dir).args(flags).args(host).args([
        "-I.",
        "-c",
        "program.c",
        "-o",
        "program.o",
    ]);
    if provider == hir::Memory::ReferenceCounting {
        command.arg("-DNTS_PROVIDER_RC");
    }
    command.output_with_runtime_objects().unwrap()
}

/// The program's C in `provider`'s lane, every body emitted and compiled
/// under [`STRICT`].
fn strict_c(source: &str, provider: hir::Memory, label: &str) -> String {
    let (dir, text, complete) = emit(source, provider, label);
    assert!(complete, "{provider:?}: every body is emitted:\n{text}");
    let compiled = compile(&dir, provider, STRICT);
    assert!(
        compiled.status.success(),
        "{provider:?}: the emitted C compiles with every unused declaration an error:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    text
}

const LANES: [hir::Memory; 2] = [hir::Memory::NoGc, hir::Memory::ReferenceCounting];

#[test]
fn a_global_whose_read_folded_is_not_emitted_and_its_value_is_computed() {
    require_clang();
    for provider in LANES {
        let text = strict_c(GLOBAL, provider, "unread-global");
        assert!(
            !text.contains("__nts_global_sink"),
            "{provider:?}: a global nothing reads has no storage:\n{text}"
        );
        assert!(
            text.contains("__nts_fn_count_"),
            "{provider:?}: the value the store would have kept is still computed:\n{text}"
        );
    }
}

#[test]
fn a_global_read_keeps_its_storage() {
    require_clang();
    for provider in LANES {
        let text = strict_c(
            &format!("{GLOBAL}{GLOBAL_CONTROL}"),
            provider,
            "unread-global-control",
        );
        assert!(
            text.contains("__nts_global_sink"),
            "{provider:?}: a global something reads keeps its storage:\n{text}"
        );
    }
}

#[test]
fn inert_global_stores_and_their_declarations_disappear_under_rc() {
    require_clang();
    let provider = hir::Memory::ReferenceCounting;
    for (label, name, source, read) in INERT_STORES {
        let source =
            format!("{source}\nexport function entry(n: number): number {{ return n + 1; }}");
        let symbol = format!("__nts_global_{name}_");
        let text = strict_c(&source, provider, label);
        assert!(
            !text.contains(&symbol),
            "{label}: {symbol} survived:\n{text}"
        );
        let text = strict_c(&format!("{source}\n{read}"), provider, label);
        assert!(text.contains(&symbol), "{label}: {symbol} is read:\n{text}");
    }
}

#[test]
fn an_unread_erased_global_can_discard_a_computed_string() {
    require_clang();
    let source = r"
class Wide { static marker: number | string = 'wide'; }
export function write(n: number): number {
  Wide.marker = 'value ' + n;
  return n;
}
";
    let text = strict_c(
        source,
        hir::Memory::ReferenceCounting,
        "erased-computed-string",
    );
    assert!(
        !text.contains("__nts_global_Wide___marker_"),
        "both string stores and the slot disappear:\n{text}"
    );
}

#[test]
fn external_linkage_keeps_an_unread_global_and_its_inert_store() {
    require_clang();
    let source = r"
export let held: unknown = undefined;
export function probe(n: number): number { return n; }
";
    let text = strict_c(
        source,
        hir::Memory::ReferenceCounting,
        "exported-inert-global",
    );
    assert!(
        text.contains("NtsValue held"),
        "the slot stays public:\n{text}"
    );
    assert!(
        text.lines()
            .any(|line| line.trim_start().starts_with("held =")),
        "module initialization still writes the slot:\n{text}"
    );
}

/// `o[second]` answers `second` as `"n"`, so its store goes, and with it the
/// read of `first` that only computed the stored value: `first` is then
/// unread in turn. Under `--rc` its store, a counted string, was kept once
/// counting ran.
#[test]
fn a_global_read_only_to_initialize_an_unread_one_is_not_emitted() {
    require_clang();
    for provider in LANES {
        let text = strict_c(CHAINED, provider, "unread-chained");
        assert!(
            !text.contains("__nts_global_first") && !text.contains("__nts_global_second"),
            "{provider:?}: neither global is read:\n{text}"
        );
    }
}

#[test]
fn a_global_read_elsewhere_keeps_its_storage() {
    require_clang();
    for provider in LANES {
        let text = strict_c(
            &format!("{CHAINED}{CHAINED_CONTROL}"),
            provider,
            "unread-chained-control",
        );
        assert!(
            text.contains("__nts_global_first"),
            "{provider:?}: a global something reads keeps its storage:\n{text}"
        );
    }
}

/// How many objects are live once `module#init` has run, under `--rc`: the
/// emitted program linked with its runtime and a harness of its own.
fn live_after_init(dir: &ScratchDir) -> usize {
    run_after_init(
        dir,
        "#include \"nts_runtime.h\"\n#include <stdio.h>\nvoid module__init(void);\n\
         int main(void) {\n    module__init();\n    printf(\"%zu\\n\", nts_live_count());\n    return 0;\n}\n",
    )
}

/// What `harness`, linked with the emitted program and its runtime under
/// `--rc`, prints: a number.
fn run_after_init(dir: &ScratchDir, harness: &str) -> usize {
    run_after_init_with(dir, harness, &HostFlags::default())
}

/// [`run_after_init`], linking with what the host needs (`pkg-config
/// --cflags --libs`).
fn run_after_init_with(dir: &ScratchDir, harness: &str, host: &HostFlags) -> usize {
    std::fs::write(dir.join("harness.c"), harness).unwrap();
    let mut sources: Vec<String> = std::fs::read_dir(dir.as_std_path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| {
            std::path::Path::new(name)
                .extension()
                .is_some_and(|extension| extension == "c")
        })
        .collect();
    sources.sort();
    let built = Command::new("clang")
        .current_dir(dir)
        .args(["-std=c11", "-O1", "-DNTS_PROVIDER_RC", "-I.", "-o", "live"])
        .args(&host.compile)
        .args(&sources)
        .args(&host.link)
        .arg("-lm")
        .output_with_runtime_objects()
        .unwrap();
    assert!(
        built.status.success(),
        "the program links with its runtime:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new(dir.join("live").as_std_path())
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    String::from_utf8_lossy(&ran.stdout).trim().parse().unwrap()
}

/// The store held the reference counting handed it. Dropped in the backend
/// after counting, the array was made and never given back: one object live
/// with nothing to reach it.
#[test]
fn a_counted_global_whose_read_folded_gives_its_value_back() {
    require_clang();
    for provider in LANES {
        let text = strict_c(COUNTED, provider, "unread-counted");
        assert!(
            !text.contains("__nts_global_sink"),
            "{provider:?}: a global nothing reads has no storage:\n{text}"
        );
    }
    let (dir, text, _) = emit(
        COUNTED,
        hir::Memory::ReferenceCounting,
        "unread-counted-run",
    );
    assert_eq!(live_after_init(&dir), 0, "nothing holds the array:\n{text}");
}

/// The global holds the array, so one object is live: what the subject's
/// zero is measured against.
#[test]
fn a_counted_global_read_keeps_its_storage_and_its_value() {
    require_clang();
    for provider in LANES {
        let text = strict_c(
            &format!("{COUNTED}{COUNTED_CONTROL}"),
            provider,
            "unread-counted-control",
        );
        assert!(
            text.contains("__nts_global_sink"),
            "{provider:?}: a global something reads keeps its storage:\n{text}"
        );
    }
    let (dir, text, _) = emit(
        &format!("{COUNTED}{COUNTED_CONTROL}"),
        hir::Memory::ReferenceCounting,
        "unread-counted-control-run",
    );
    assert_eq!(
        live_after_init(&dir),
        1,
        "the global holds the array:\n{text}"
    );
}

/// What `probe(7)` answers once `module#init` has run, from what the host
/// says roots its object.
fn host_sees_held(source: &str, label: &str) -> usize {
    host_answers(
        source,
        (HOST_BINDING, HOST_HEADER, HOST_HARNESS),
        &HostFlags::default(),
        label,
    )
}

#[test]
fn an_unread_erased_global_keeps_every_store_when_one_payload_is_unproved() {
    require_clang();
    check_repeated_host_overwrite(ERASED_HOST_OVERWRITE, "erased-host-overwrite");
}

#[test]
fn an_unread_array_global_keeps_stores_when_its_empty_array_gains_a_host_reference() {
    require_clang();
    // Both arms publish the same fresh, empty unknown[] before the local
    // alias mutates it. A Box exercises the typed release of a foreign field
    // through an erased managed element. The bare handle uses the tagged
    // family's hooks, which the host harness registers.
    for (label, push) in [
        (
            "boxed-host-array-overwrite",
            "const box: Box = { thing: thing_new() }; items.push(box);",
        ),
        ("direct-host-array-overwrite", "items.push(thing_new());"),
    ] {
        check_repeated_host_overwrite(&array_host_overwrite(push), label);
    }
}

fn check_repeated_host_overwrite(source: &str, label: &str) {
    let host = HostFlags::default();
    let (dir, text) = strict_host_c(source, (HOST_BINDING, HOST_HEADER), &host, label);
    let stores = text
        .lines()
        .filter(|line| line.trim_start().starts_with("__nts_global_held_"))
        .count();
    assert_eq!(
        stores, 3,
        "{label}: initialization and both writes stay:\n{text}"
    );
    assert_eq!(
        run_after_init_with(&dir, REPEATED_HOST_OVERWRITE_HARNESS, &host),
        1010
    );
}

/// [`host_sees_held`], with a host that also settles promises.
fn host_sees_promised(source: &str, label: &str) -> usize {
    host_answers(
        source,
        (PROMISE_BINDING, PROMISE_HEADER, PROMISE_HARNESS),
        &HostFlags::default(),
        label,
    )
}

/// What `probe(7)` answers under this host's binding, header and harness.
fn host_answers(
    source: &str,
    (binding, header, harness): (&str, &str, &str),
    host: &HostFlags,
    label: &str,
) -> usize {
    let (dir, _) = strict_host_c(source, (binding, header), host, label);
    run_after_init_with(&dir, harness, host)
}

fn strict_host_c(
    source: &str,
    (binding, header): (&str, &str),
    host: &HostFlags,
    label: &str,
) -> (ScratchDir, String) {
    let (dir, text, complete) = emit_with(
        source,
        &[("binding.d.ts", binding), ("counted.h", header)],
        hir::Memory::ReferenceCounting,
        label,
    );
    assert!(complete, "every body is emitted:\n{text}");
    let compiled = compile_with(&dir, hir::Memory::ReferenceCounting, STRICT, &host.compile);
    assert!(
        compiled.status.success(),
        "the emitted C compiles with every unused declaration an error:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    (dir, text)
}

/// A global holding a counted foreign handle is a root its host observes,
/// with or without a read the program keeps: before ownership, its store
/// stays, and counting retains what it holds for the program's life.
#[test]
fn a_host_handle_a_global_holds_stays_rooted_when_no_read_remains() {
    require_clang();
    assert_eq!(host_sees_held(HOST, "unread-host"), 1);
    assert_eq!(host_sees_held(HOST_BOXED, "unread-host-boxed"), 1);
}

/// The same global with a read the program keeps: what the subject's answer
/// is measured against.
#[test]
fn a_host_handle_a_global_holds_and_a_body_reads_stays_rooted() {
    require_clang();
    assert_eq!(
        host_sees_held(&format!("{HOST}{HOST_CONTROL}"), "unread-host-control"),
        1
    );
}

/// A store into a global that can hold a host's handle both roots what it
/// installs and gives back what it displaces, with no read left: the
/// overwritten `Box`'s `Thing` is unrooted, so the host answers 1 then 0.
#[test]
fn an_overwrite_of_a_global_no_read_remains_gives_back_the_host_handle_it_displaces() {
    require_clang();
    assert_eq!(host_sees_held(HOST_OVERWRITE, "unread-host-overwrite"), 10);
    assert_eq!(
        host_sees_held(HOST_OVERWRITE_CLASS, "unread-host-overwrite-class"),
        10
    );
}

/// The same overwrites with a read the program keeps: what the subject's
/// answer is measured against.
#[test]
fn an_overwrite_of_a_global_a_body_reads_gives_back_the_host_handle_it_displaces() {
    require_clang();
    assert_eq!(
        host_sees_held(
            &format!("{HOST_OVERWRITE}{HOST_OVERWRITE_CONTROL}"),
            "unread-host-overwrite-control"
        ),
        10
    );
    assert_eq!(
        host_sees_held(
            &format!("{HOST_OVERWRITE_CLASS}{HOST_OVERWRITE_CONTROL}"),
            "unread-host-overwrite-class-control"
        ),
        10
    );
}

/// A promise holds its settled value until it is freed: one a global holds
/// keeps a handle rooted with no read left, whether the program fulfilled it
/// or a native function handed it over settled.
#[test]
fn a_host_handle_a_promise_a_global_holds_settled_to_stays_rooted_when_no_read_remains() {
    require_clang();
    assert_eq!(host_sees_promised(HOST_PROMISE, "unread-host-promise"), 1);
    assert_eq!(
        host_sees_promised(HOST_NATIVE_PROMISE, "unread-host-native-promise"),
        1
    );
}

/// The same promises with a read the program keeps: what the subject's
/// answer is measured against.
#[test]
fn a_host_handle_a_promise_a_global_holds_settled_to_and_a_body_reads_stays_rooted() {
    require_clang();
    assert_eq!(
        host_sees_promised(
            &format!("{HOST_PROMISE}{HOST_PROMISE_CONTROL}"),
            "unread-host-promise-control"
        ),
        1
    );
    assert_eq!(
        host_sees_promised(
            &format!("{HOST_NATIVE_PROMISE}{HOST_PROMISE_CONTROL}"),
            "unread-host-native-promise-control"
        ),
        1
    );
}

/// A native promise declared `Promise<Thing | number>` is a promise of an
/// erased value in HIR; the declaration still says the program can hold a
/// `Thing`, so the global stays a root with no read left.
#[test]
fn a_host_handle_in_a_native_promise_of_a_union_stays_rooted_when_no_read_remains() {
    require_clang();
    assert_eq!(
        host_sees_promised(HOST_UNION_PROMISE, "unread-host-union-promise"),
        1
    );
}

/// The same union promise with a read the program keeps.
#[test]
fn a_host_handle_in_a_native_promise_of_a_union_a_body_reads_stays_rooted() {
    require_clang();
    assert_eq!(
        host_sees_promised(
            &format!("{HOST_UNION_PROMISE}{HOST_UNION_PROMISE_CONTROL}"),
            "unread-host-union-promise-control"
        ),
        1
    );
}

/// A promise global nothing reads keeps its store under counting, where
/// releasing the promise is not proved to run nothing, and has no storage in
/// a never-free program; both compile clean under every unused-declaration
/// warning.
#[test]
fn a_promise_global_nothing_reads_keeps_its_store_only_under_counting() {
    require_clang();
    let counted = strict_c(
        PROMISE_WITHOUT_HANDLES,
        hir::Memory::ReferenceCounting,
        "unread-promise-counted",
    );
    assert!(
        counted.contains("__nts_global_held"),
        "a promise's release is not proved inert:\n{counted}"
    );
    let never_free = strict_c(
        PROMISE_WITHOUT_HANDLES,
        hir::Memory::NoGc,
        "unread-promise-never-free",
    );
    assert!(
        !never_free.contains("__nts_global_held"),
        "a never-free program gives nothing back, so the store goes:\n{never_free}"
    );
}

/// The compile flags, then the link flags, `pkg-config` gives for
/// `gobject-2.0`, or `None` where the machine has no `GLib`.
fn gobject_flags() -> Option<HostFlags> {
    let ask = |what: &str| {
        let found = Command::new("pkg-config")
            .args([what, "gobject-2.0"])
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        Some(
            String::from_utf8_lossy(&found.stdout)
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
        )
    };
    Some(HostFlags {
        compile: ask("--cflags")?,
        link: ask("--libs")?,
    })
}

/// An Objective-C object a global holds, declared by `@ntsClass` or
/// `@ntsProtocol` with no brand field, stays rooted with no read left: a
/// native handle is never proved release-inert.
#[test]
fn a_markerless_objc_handle_a_global_holds_stays_rooted_when_no_read_remains() {
    require_clang();
    let class = (OBJC_CLASS_BINDING, OBJC_HEADER, OBJC_HARNESS);
    let protocol = (OBJC_PROTOCOL_BINDING, OBJC_HEADER, OBJC_HARNESS);
    assert_eq!(
        host_answers(OBJC_HELD, class, &HostFlags::default(), "unread-objc-class"),
        1
    );
    assert_eq!(
        host_answers(
            OBJC_HELD,
            protocol,
            &HostFlags::default(),
            "unread-objc-protocol"
        ),
        1
    );
    assert_eq!(
        host_answers(
            OBJC_PENDING,
            class,
            &HostFlags::default(),
            "unread-objc-union-promise"
        ),
        1
    );
}

/// The same globals with a read the program keeps.
#[test]
fn a_markerless_objc_handle_a_global_holds_and_a_body_reads_stays_rooted() {
    require_clang();
    let class = (OBJC_CLASS_BINDING, OBJC_HEADER, OBJC_HARNESS);
    let protocol = (OBJC_PROTOCOL_BINDING, OBJC_HEADER, OBJC_HARNESS);
    let held = format!("{OBJC_HELD}{HOST_CONTROL}");
    assert_eq!(
        host_answers(
            &held,
            class,
            &HostFlags::default(),
            "unread-objc-class-control"
        ),
        1
    );
    assert_eq!(
        host_answers(
            &held,
            protocol,
            &HostFlags::default(),
            "unread-objc-protocol-control"
        ),
        1
    );
    assert_eq!(
        host_answers(
            &format!("{OBJC_PENDING}{OBJC_PENDING_CONTROL}"),
            class,
            &HostFlags::default(),
            "unread-objc-union-promise-control"
        ),
        1
    );
}

/// A `GLib` boxed record a global holds is freed only at the program's end:
/// its `GType`'s free function has not run when the host is asked.
#[test]
fn a_boxed_record_a_global_holds_is_not_freed_when_no_read_remains() {
    require_clang();
    let Some(gobject) = gobject_flags() else {
        eprintln!("skipped: no gobject-2.0 on this machine");
        return;
    };
    let boxed = (BOXED_BINDING, BOXED_HEADER, BOXED_HARNESS);
    assert_eq!(host_answers(OBJC_HELD, boxed, &gobject, "unread-boxed"), 1);
}

/// The same record with a read the program keeps.
#[test]
fn a_boxed_record_a_global_holds_and_a_body_reads_is_not_freed() {
    require_clang();
    let Some(gobject) = gobject_flags() else {
        eprintln!("skipped: no gobject-2.0 on this machine");
        return;
    };
    let boxed = (BOXED_BINDING, BOXED_HEADER, BOXED_HARNESS);
    assert_eq!(
        host_answers(
            &format!("{OBJC_HELD}{HOST_CONTROL}"),
            boxed,
            &gobject,
            "unread-boxed-control"
        ),
        1
    );
}

/// A record whose erased field holds a promise has no inert release proof,
/// so counting keeps the store into its unread global. A record of numbers
/// has that proof and its global goes.
#[test]
fn an_unread_record_global_keeps_its_store_only_when_its_release_is_not_proved_inert() {
    require_clang();
    let (_, kept, _) = emit(
        ERASED_FIELD,
        hir::Memory::ReferenceCounting,
        "unread-erased-field",
    );
    assert!(
        kept.contains("__nts_global_held"),
        "the erased promise's release is not proved inert:\n{kept}"
    );
    for provider in LANES {
        let text = strict_c(NUMBER_FIELDS, provider, "unread-number-fields");
        assert!(
            !text.contains("__nts_global_held"),
            "{provider:?}: a record of numbers is released inertly:\n{text}"
        );
    }
}

#[test]
fn a_method_of_a_class_nothing_makes_is_not_emitted() {
    require_clang();
    for provider in LANES {
        let text = strict_c(METHOD, provider, "unread-method");
        assert!(
            !text.contains("ConcretePainter__paint"),
            "{provider:?}: a method of a class nothing makes has no body:\n{text}"
        );
    }
}

#[test]
fn a_method_of_a_class_made_keeps_its_body() {
    require_clang();
    for provider in LANES {
        let text = strict_c(
            &format!("{METHOD}{METHOD_CONTROL}"),
            provider,
            "unread-method-control",
        );
        assert!(
            text.contains("ConcretePainter__paint"),
            "{provider:?}: a method of a class something makes keeps its body:\n{text}"
        );
    }
}

/// The typed release must only compare descriptors the surviving bodies demand.
#[test]
fn a_typed_release_names_only_descriptors_a_partial_program_defines() {
    require_clang();
    for provider in LANES {
        let (dir, text, complete) = emit(PARTIAL, provider, "unread-partial");
        assert!(!complete, "{provider:?}: `fail` is refused:\n{text}");
        assert!(
            !text.contains("__nts_desc_NtsObj_ReviewBox"),
            "{provider:?}: only a refused body made a ReviewBox:\n{text}"
        );
        let compiled = compile(&dir, provider, &["-std=c11", "-O2"]);
        assert!(
            compiled.status.success(),
            "{provider:?}: the surviving functions build:\n{}",
            String::from_utf8_lossy(&compiled.stderr)
        );
    }
}

/// The same warning policy as the emitted-C corpus.
fn corpus_flags() -> Vec<&'static str> {
    ["-O2", "-std=c11"]
        .into_iter()
        .chain(nts_codegen_common::compile_flags::warnings())
        .collect()
}

const REFUSED_INTERFACE: &str = r#"
interface I { m(): number; }
class A implements I {
  m(): number { return /(a)\1/.test("aa") ? 1 : 0; }
}
function helper(n: number): number { return n + 1; }
"#;

const CALLBACK_BINDING: &str = r#"
declare module "c:library" {
  import type { c_int } from "@nts/scalars";
  export function apply_twice(f: (n: c_int) => c_int, x: c_int): c_int;
}
"#;

const CALLBACK_BODY: &str = r#"
import { apply_twice } from "c:library";
import type { c_int } from "@nts/scalars";
function increment(n: c_int): c_int { return ((n + 1) | 0) as c_int; }
export function f(i: I): number {
  return helper(apply_twice(increment, 3 as c_int) + i.m());
}
"#;

const BLOCK_BINDING: &str = r#"
/** @ntsFramework Foundation */
declare module "objc:Foundation" {
  import type { Ptr } from "c:types";
  import type { Int8, c_ulong } from "@nts/scalars";
  import type { Block, ObjcClass } from "objc:types";
  type NSObject = ObjcClass<"NSObject">;
  export interface ArrayMethods {
    /** @ntsSelector enumerateObjectsUsingBlock: */
    enumerateObjectsUsingBlock(
      this: NSMutableArray,
      block: Block<(object: NSObject, index: c_ulong, stop: Ptr<Int8>) => void>,
    ): void;
  }
  export type NSMutableArray = ObjcClass<"NSMutableArray", NSObject> & ArrayMethods;
  /**
   * @ntsSelector new
   * @ntsClass NSMutableArray
   */
  export function newArray(): NSMutableArray;
}
"#;

const BLOCK_BODY: &str = r#"
import { newArray } from "objc:Foundation";
export function f(i: I): number {
  newArray().enumerateObjectsUsingBlock((_object, _index, _stop): void => {});
  return helper(1 + i.m());
}
"#;

#[test]
fn refused_calls_keep_no_foreign_declarations() {
    require_clang();
    let objc = std::fs::read_to_string(crate::repo_input::file("runtime/objc/objc.d.ts")).unwrap();
    let callback = [("library.d.ts", CALLBACK_BINDING)];
    let block = [("foundation.d.ts", BLOCK_BINDING), ("objc.d.ts", &*objc)];
    let flags = corpus_flags();
    for (provider, label, body, bindings, names) in [
        (
            hir::Memory::NoGc,
            "refused-native-callback",
            CALLBACK_BODY,
            callback.as_slice(),
            &["int apply_twice(", "__nts_cfn_int_int"][..],
        ),
        (
            hir::Memory::ReferenceCounting,
            "refused-objc-block",
            BLOCK_BODY,
            block.as_slice(),
            &[
                "__nts_objc_class_NSMutableArray",
                "__nts_objc_sel_new(",
                "__nts_objc_sel_enumerateObjectsUsingBlock_c",
                "__nts_block_invoke_",
                "__nts_block_descriptor_",
            ][..],
        ),
    ] {
        for refused in [true, false] {
            let body = if refused {
                body.to_owned()
            } else {
                body.replace(" + i.m()", "")
            };
            let (dir, emitted) = emit_with_diagnostics(
                &format!("{REFUSED_INTERFACE}{body}"),
                bindings,
                provider,
                label,
            );
            if refused {
                assert!(
                    emitted
                        .diagnostics
                        .iter()
                        .any(|d| { d.code == "NTS2006" && d.message.contains("I#m") }),
                    "{label}: expected the original interface refusal: {:?}",
                    emitted.diagnostics,
                );
            } else {
                assert!(emitted.is_complete(), "{label}: {:?}", emitted.diagnostics);
            }
            let compiled = compile(&dir, provider, &flags);
            assert!(
                compiled.status.success(),
                "{label} refused={refused}: {}",
                String::from_utf8_lossy(&compiled.stderr),
            );
            let text = emitted.writer.text();
            for name in names {
                assert_eq!(
                    text.contains(name),
                    !refused,
                    "{label} refused={refused}: {name}\n{text}",
                );
            }
        }
    }
}

const GLOBAL_STORE_WITH_STRING_VIEW: &str = r#"
interface I { m(): number; }
class A implements I {
  m(): number { return /(a)\1/.test("aa") ? 1 : 0; }
}
let sink = 0;
export function f(i: I): number { return sink + i.m(); }
export function surviving(b: boolean, n: number): number {
  const s = b ? "cat" : "rust";
  let acc = 0;
  for (let k = 0; k < n; k++) { sink = s.charCodeAt(k); acc += k; }
  return acc;
}
"#;

#[test]
fn removing_an_unread_store_replans_string_views_in_surviving_bodies() {
    require_clang();
    let provider = hir::Memory::NoGc;
    let control = GLOBAL_STORE_WITH_STRING_VIEW.replace(" + i.m()", "");
    for (source, refused) in [
        (GLOBAL_STORE_WITH_STRING_VIEW, true),
        (control.as_str(), false),
    ] {
        let (dir, emitted) =
            emit_with_diagnostics(source, &[], provider, "pruned-store-string-view");
        if refused {
            assert!(
                emitted
                    .diagnostics
                    .iter()
                    .any(|d| d.code == "NTS2006" && d.message.contains("I#m")),
                "expected the interface refusal: {:?}",
                emitted.diagnostics,
            );
        } else {
            assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
        }
        let compiled = compile(&dir, provider, &corpus_flags());
        assert!(
            compiled.status.success(),
            "refused={refused}: {}",
            String::from_utf8_lossy(&compiled.stderr),
        );
        let text = emitted.writer.text();
        assert_eq!(text.contains("__nts_global_sink"), !refused);
        assert_eq!(text.contains("__nts_units0 = nts_inline_units("), !refused);
    }
}

// Disposal in this control ignores its receiver and reads the promise
// stored at module initialization. The counter alone also passes if
// makeResolved runs and its result is discarded.
const STORE_CONTROL_C: &str = r#"
    extern NtsPromise *BroadcastWriter______symbol0(NtsObj_BroadcastWriter *);
    NtsObj_BroadcastWriter writer = {0};
    NtsPromise *promise = BroadcastWriter______symbol0(&writer);
    if (promise == NULL || nts_promise_state(promise) != NTS_PROMISE_FULFILLED ||
        nts_value_tag(nts_promise_value(promise)) != NTS_TAG_UNDEFINED) {
        fputs("disposal must return a promise fulfilled with undefined\n", stderr);
        return 1;
    }
"#;

const STORE_CONTROL_NODE: &str = r"
    const writer = new subject.BroadcastWriter(new AbortController().signal, () => {});
    const promise = writer[Symbol.asyncDispose]();
    if (!(promise instanceof Promise) || await promise !== undefined) {
        throw new Error('disposal must return a promise fulfilled with undefined');
    }
";

type ExpectedRefusals = &'static [(&'static str, &'static str)];

enum PartialCheck<'a> {
    Exports(ExpectedRefusals, &'a str, &'a str),
    FieldOwner {
        unused: &'static str,
        keeps_accessor: bool,
    },
}

#[test]
fn backend_refusals_leave_no_unused_declarations() {
    require_clang();
    let number_c = r#"for (int n = -4; n <= 6; n += 5) printf("%.0f\n", surviving(n));"#;
    let number_node = "for (const n of [-4, 1, 6]) console.log(subject.surviving(n));";
    let store_control_c = format!("{STORE_CONTROL_C}{number_c}");
    let store_control_node = format!("{STORE_CONTROL_NODE}{number_node}");
    let fixtures: [(_, ExpectedRefusals, &str, &str); 6] = [
        (
            crate::repo_input::project("tests/refusals/c-refusal-prunes-callee"),
            &[("NTS2006", "I#m")],
            number_c,
            number_node,
        ),
        (
            crate::repo_input::project("tests/refusals/c-refusal-prunes-adapter-and-cold-path"),
            &[("NTS2009", "Maker#make")],
            r#"printf("%.0f\n", counted());"#,
            "console.log(subject.counted());",
        ),
        (
            crate::repo_input::project("tests/refusals/c-refusal-prunes-regexp"),
            &[("NTS2006", "Store#save")],
            r##"printf("%d\n", surviving(nts_string_from_utf8("#b", 2)));
               printf("%d\n", surviving(nts_string_from_utf8("#a", 2)));"##,
            "for (const s of ['#b', '#a']) console.log(Number(subject.surviving(s)));",
        ),
        (
            crate::repo_input::project("tests/refusals/c-refusal-prunes-global-declaration"),
            &[("NTS2006", "Host#fail")],
            r#"printf("%d\n", surviving(false)); printf("%d\n", surviving(true));"#,
            "for (const b of [false, true]) console.log(Number(subject.surviving(b)));",
        ),
        (
            crate::repo_input::project("tests/refusals/c-refusal-prunes-global-store"),
            &[
                ("NTS2006", "AbortSignalLike#removeEventListener"),
                ("NTS2009", "BroadcastWriter#@symbol"),
            ],
            number_c,
            number_node,
        ),
        (
            crate::repo_input::project("tests/refusals/c-refusal-prunes-global-store-control"),
            &[("NTS2006", "AbortSignalLike#removeEventListener")],
            &store_control_c,
            &store_control_node,
        ),
    ];
    let flags = corpus_flags();
    let exports = fixtures
        .into_iter()
        .map(|(project, refusals, c, node)| (project, PartialCheck::Exports(refusals, c, node)));
    for (project, check) in exports.chain(field_owner_fixtures()) {
        let (providers, unwind): (&[hir::Memory], _) = match check {
            PartialCheck::Exports(..) => (&[hir::Memory::NoGc], hir::EntryUnwind::Resuming),
            PartialCheck::FieldOwner { .. } => (&LANES, hir::EntryUnwind::Terminal),
        };
        let config = camino::Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        for &provider in providers {
            let dir = ScratchDir::in_target("c-refusal-pruning");
            let emitted = emit_project(&config, &dir, provider, unwind);
            let compiled = compile(&dir, provider, &flags);
            assert!(
                compiled.status.success(),
                "{provider:?} {}: {}",
                project.display(),
                String::from_utf8_lossy(&compiled.stderr),
            );
            check_partial_fixture(&project, &dir, &emitted, &check);
        }
    }
}

/// A field family at an owner nothing makes keeps its accessor entries (#1795).
/// Only the refused `g` makes an `A`. Its other method and refused stub go.
fn field_owner_fixtures() -> [(std::path::PathBuf, PartialCheck<'static>); 6] {
    [
        (
            crate::repo_input::project("tests/refusals/c-unmade-field-owner-refused-method"),
            "nts$refused$A$",
            false,
        ),
        (
            crate::repo_input::project(
                "tests/refusals/c-unmade-field-owner-refused-method-control",
            ),
            "nts$refused$A$",
            false,
        ),
        (
            crate::repo_input::project("tests/refusals/c-unmade-field-owner-method"),
            "A__m_",
            false,
        ),
        (
            crate::repo_input::project("tests/refusals/c-unmade-field-owner-method-control"),
            "A__m_",
            false,
        ),
        (
            crate::repo_input::project("tests/refusals/c-unmade-field-owner-accessor-row"),
            "A__m_",
            true,
        ),
        (
            crate::repo_input::project("tests/refusals/c-unmade-field-owner-accessor-row-control"),
            "A__m_",
            false,
        ),
    ]
    .map(|(project, unused, keeps_accessor)| {
        (
            project,
            PartialCheck::FieldOwner {
                unused,
                keeps_accessor,
            },
        )
    })
}

fn check_partial_fixture(
    project: &std::path::Path,
    dir: &ScratchDir,
    emitted: &nts_codegen_c::Emitted,
    check: &PartialCheck<'_>,
) {
    match *check {
        PartialCheck::Exports(refusals, c_calls, node_calls) => {
            for &(code, message) in refusals {
                assert!(
                    emitted
                        .diagnostics
                        .iter()
                        .any(|d| d.code == code && d.message.contains(message)),
                    "{} no longer reaches its expected refusal {code} {message:?}: {:?}",
                    project.display(),
                    emitted.diagnostics,
                );
            }
            check_surviving_exports(project, dir, emitted, c_calls, node_calls);
        }
        PartialCheck::FieldOwner {
            unused,
            keeps_accessor,
        } => {
            let text = emitted.writer.text();
            assert!(
                !text.contains(unused),
                "{}: an unmade owner keeps no `{unused}`:\n{text}",
                project.display(),
            );
            if keeps_accessor {
                assert!(
                    text.contains("&__nts_desc_NtsObj_A") && text.contains("I__get_u0020_p"),
                    "{}: the interface read keeps its descriptor and accessor:\n{text}",
                    project.display(),
                );
            }
        }
    }
}

fn check_surviving_exports(
    project: &std::path::Path,
    dir: &ScratchDir,
    emitted: &nts_codegen_c::Emitted,
    c_calls: &str,
    node_calls: &str,
) {
    let actual = run_partial_program(dir, emitted, c_calls);
    let mut node = crate::bounded_run::command("node", 30);
    node.args(["--input-type=module", "-e"])
        .arg(format!(
            "import {{ pathToFileURL }} from 'node:url';\n\
             const subject = await import(pathToFileURL(process.argv[1]));\n{node_calls}"
        ))
        .arg(project.join("src/main.ts"));
    let expected = node.run();
    assert!(
        expected.success(),
        "{}: {}",
        project.display(),
        expected.report()
    );
    assert_eq!(
        String::from_utf8_lossy(&actual),
        String::from_utf8_lossy(&expected.output.stdout),
        "{}: surviving exports after module initialization",
        project.display()
    );
}

/// Links the strict-compiled object with the emitted runtime and exercises
/// the surviving exports after running the initializer, if one is published.
fn run_partial_program(dir: &ScratchDir, emitted: &nts_codegen_c::Emitted, calls: &str) -> Vec<u8> {
    std::fs::write(dir.join("program.h"), &emitted.header).unwrap();
    let init = if emitted.header.contains("void module__init(void);") {
        "module__init();"
    } else {
        ""
    };
    std::fs::write(
        dir.join("harness.c"),
        format!(
            "#include \"nts_runtime.h\"\n#include \"program.h\"\n#include <stdio.h>\n\
             int main(void) {{ {init} {calls} return 0; }}\n"
        ),
    )
    .unwrap();
    let linked = Command::new("clang")
        .current_dir(dir)
        .args(["-std=c11", "-O0", "-I.", "program.o", "harness.c"])
        .args(
            emitted
                .support_files()
                .into_iter()
                .filter(|file| file.compiled)
                .map(|file| file.name),
        )
        .args(["-lm", "-o", "partial"])
        .output_with_runtime_objects()
        .unwrap();
    assert!(
        linked.status.success(),
        "the partial program links with its runtime:\n{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    let ran = crate::bounded_run::command(dir.join("partial").as_std_path(), 30).run();
    assert!(ran.success(), "{}", ran.report());
    ran.output.stdout
}

#[test]
fn only_a_named_static_closure_instance_is_emitted() {
    require_clang();
    for (project, named) in [
        (
            crate::repo_input::project("tests/programs/c-static-closure-not-named"),
            false,
        ),
        (
            crate::repo_input::project("tests/programs/c-static-closure-not-named-control"),
            true,
        ),
    ] {
        let dir = ScratchDir::in_target("c-static-closure");
        let config = camino::Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        let emitted = emit_project(&config, &dir, hir::Memory::NoGc, hir::EntryUnwind::Resuming);
        assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
        let text = emitted.writer.text();
        assert!(text.contains("__nts_desc_NtsObj_Closure0"), "{text}");
        assert_eq!(
            text.contains("__nts_fnval_NtsObj_Closure0"),
            named,
            "{text}"
        );
        let compiled = compile(&dir, hir::Memory::NoGc, &corpus_flags());
        assert!(
            compiled.status.success(),
            "{}: {}",
            project.display(),
            String::from_utf8_lossy(&compiled.stderr),
        );
    }
}

#[test]
fn a_class_a_kept_body_makes_keeps_the_descriptor_its_release_compares() {
    require_clang();
    let (dir, text, complete) = emit(
        &format!("{PARTIAL}{PARTIAL_CONTROL}"),
        hir::Memory::ReferenceCounting,
        "unread-partial-control",
    );
    assert!(!complete, "`fail` is still refused:\n{text}");
    assert!(
        text.contains("descriptor != &__nts_desc_NtsObj_ReviewBox"),
        "the typed release compares the descriptor `make` allocates with:\n{text}"
    );
    let compiled = compile(&dir, hir::Memory::ReferenceCounting, &["-std=c11", "-O2"]);
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
}

#[test]
fn a_generator_frame_nothing_makes_has_no_resume() {
    require_clang();
    for provider in LANES {
        let text = strict_c(GENERATOR, provider, "unread-generator");
        assert!(
            !text.contains("Names__rows__resume"),
            "{provider:?}: a frame nothing makes has no resume body:\n{text}"
        );
        assert!(
            text.contains("Rows__plain__resume"),
            "{provider:?}: the frame something makes keeps its resume:\n{text}"
        );
    }
}

#[test]
fn a_generator_frame_made_keeps_its_resume() {
    require_clang();
    for provider in LANES {
        let text = strict_c(
            &format!("{GENERATOR}{GENERATOR_CONTROL}"),
            provider,
            "unread-generator-control",
        );
        assert!(
            text.contains("Names__rows__resume"),
            "{provider:?}: a frame something makes keeps its resume:\n{text}"
        );
    }
}

#[test]
fn a_record_a_fold_took_apart_keeps_no_shape_descriptor() {
    require_clang();
    for provider in LANES {
        let text = strict_c(RECORD, provider, "unread-record");
        assert!(
            !text.contains("__nts_desc_NtsObj_Holder ="),
            "{provider:?}: a shape nothing allocates or tests has no descriptor:\n{text}"
        );
    }
}

#[test]
fn a_record_allocated_keeps_its_shape_descriptor() {
    require_clang();
    for provider in LANES {
        let text = strict_c(
            &format!("{RECORD}{RECORD_CONTROL}"),
            provider,
            "unread-record-control",
        );
        assert!(
            text.contains("__nts_desc_NtsObj_Holder ="),
            "{provider:?}: an allocated record keeps its shape's descriptor:\n{text}"
        );
    }
}
