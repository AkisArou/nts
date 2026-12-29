//! Compile independent C callers against the generated interface, including controls
//! that must fail at compile time instead of reaching the linker with a wrong ABI.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime_objects::RuntimeObjects as _;
use crate::scratch;
use scratch::ScratchDir;

use camino::Utf8Path;
use nts_core::hir;
use nts_frontend_ts::Frontend;
use std::process::Command;

fn require_clang() {
    assert!(
        Command::new("clang").arg("--version").output().is_ok(),
        "clang is required for this compiler guard"
    );
}

fn emit(name: &str, source: &str) -> (ScratchDir, nts_codegen_c::Emitted) {
    emit_with_provider(name, source, hir::Memory::NoGc)
}

fn emit_with_provider(
    name: &str,
    source: &str,
    provider: hir::Memory,
) -> (ScratchDir, nts_codegen_c::Emitted) {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize_utf8()
        .unwrap();
    let dir = ScratchDir::in_target(name);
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
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::C,
                nts_core::hir::EntryUnwind::Terminal,
            )
        },
    )
    .unwrap();
    assert!(
        prepared.diagnostics.is_empty(),
        "{:?}",
        prepared.diagnostics
    );
    let emitted = nts_codegen_c::emit(&prepared.program, nts_core::hir::native::NativeAbi::LP64);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    std::fs::write(dir.join("program.c"), emitted.writer.text()).unwrap();
    for file in emitted.support_files() {
        file.write(dir.as_std_path()).unwrap();
    }
    (dir, emitted)
}

fn run(dir: &Utf8Path, caller: &str, runtime: bool) {
    run_with_runtime(dir, caller, runtime.then_some(hir::Memory::NoGc));
}

fn run_with_runtime(dir: &Utf8Path, caller: &str, runtime: Option<hir::Memory>) {
    std::fs::write(dir.join("caller.c"), caller).unwrap();
    let mut cc = Command::new("clang");
    cc.current_dir(dir).args([
        "-std=c11",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-O2",
        "-I.",
        "caller.c",
        "program.c",
    ]);
    if runtime.is_some() {
        cc.args(["nts_runtime.c", "-lm"]);
    }
    if runtime == Some(hir::Memory::ReferenceCounting) {
        cc.arg("-DNTS_PROVIDER_RC");
    }
    let compiled = cc
        .args(["-o", "caller"])
        .output_with_runtime_objects()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let result = Command::new(dir.join("caller")).output().unwrap();
    assert!(
        result.status.success(),
        "caller: {:?}\n{}",
        result.status,
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn a_c_caller_can_cycle_an_erased_field_on_a_published_subtype() {
    require_clang();
    let (dir, _) = emit_with_provider(
        "published-erased-subtype",
        r"
class Base { value: number; constructor(n: number) { this.value = n; } }
class Box extends Base { data: unknown = null; }
export function make(n: number): Base { return new Box(n); }
export function value(b: Base): number { return b.value; }
",
        hir::Memory::ReferenceCounting,
    );
    run_with_runtime(
        &dir,
        r#"#include "program.h"
static int collects(int link) {
    size_t before = nts_live_count();
    make_return_t *base = make(7);
    if (value(base) != 7) return 0;
    NtsObj_Box *box = (NtsObj_Box *)base;
    if (link) nts_retain(&box->header);
    box->data = link ? nts_value_of_reference(&box->header, NTS_TAG_OBJECT)
                     : nts_value_of_null();
    nts_release(&box->header);
    nts_collect_cycles();
    return nts_live_count() == before;
}
int main(void) {
    if (!collects(0)) return 1;
    if (!collects(1)) return 2;
    return 0;
}
"#,
        Some(hir::Memory::ReferenceCounting),
    );
}

/// `isBase` reads an erased `Box` as a `Base` unchecked, so the published
/// `Base` can be a `Box`, and a C caller can store any object in its erased
/// field: here a `Holder` whose `back` holds the same `Box`.
#[test]
fn a_c_caller_can_cycle_an_erased_field_reached_through_an_unerase() {
    require_clang();
    let (dir, _) = emit_with_provider(
        "published-unerased-erased-field",
        r"
class Base { value: number = 0; }
class Box {
  data: unknown = null;
  value: number;
  constructor(n: number) { this.value = n; }
}
class Holder { back: Base | null = null; }
function isBase(x: unknown): x is Base { return x !== null; }
export function make(n: number): Base {
  const x: unknown = new Box(n);
  if (isBase(x)) return x;
  return new Base();
}
export function makeHolder(): Holder { return new Holder(); }
",
        hir::Memory::ReferenceCounting,
    );
    run_with_runtime(
        &dir,
        r#"#include "program.h"
static int collects(int link) {
    size_t before = nts_live_count();
    NtsObj_Box *box = (NtsObj_Box *)make(7);
    if (box->value != 7) return 0;
    NtsObj_Holder *holder = (NtsObj_Holder *)makeHolder();
    nts_retain(&box->header);
    holder->back = (NtsObj_Base *)box;
    if (link) nts_retain(&holder->header);
    box->data = link ? nts_value_of_reference(&holder->header, NTS_TAG_OBJECT)
                     : nts_value_of_null();
    nts_release(&box->header);
    nts_collect_cycles();
    nts_release(&holder->header);
    nts_collect_cycles();
    return nts_live_count() == before;
}
int main(void) {
    if (!collects(0)) return 1;
    if (!collects(1)) return 2;
    return 0;
}
"#,
        Some(hir::Memory::ReferenceCounting),
    );
}

#[test]
fn scalar_header_links_without_runtime_and_rejects_wrong_prototypes() {
    require_clang();
    let (dir, _) = emit(
        "scalars",
        "export function add(a: number, b: number): number { return a + b; }\nexport function bool(v: boolean): boolean { return !v; }\nexport function answer(): number { return 42; }",
    );
    run(
        &dir,
        "#include \"program.h\"\n#include \"program.h\"\nint main(void) { return add(2, 3) != 5 || !bool_(false) || answer() != 42; }",
        false,
    );
    std::fs::write(
        dir.join("wrong.c"),
        "#include \"program.h\"\nint add(int, int);\n",
    )
    .unwrap();
    let control = Command::new("clang")
        .current_dir(&dir)
        .args(["-std=c11", "-Werror", "-fsyntax-only", "wrong.c"])
        .output()
        .unwrap();
    assert!(!control.status.success(), "wrong ABI must be rejected");
    assert!(String::from_utf8_lossy(&control.stderr).contains("conflicting types"));
}

#[test]
fn anonymous_alias_survives_type_renumbering_and_named_layout_merging() {
    require_clang();
    let body = "export function sumOf(o: { a: number; b: number }): number { return o.a + o.b; }";
    let prefixes = [
        "",
        "interface Pair { a: number; b: number }\n",
        "interface Pair { a: number; b: number }\nexport function sumOfNamed(o: Pair): number { return o.a + o.b; }\n",
    ];
    let mut aliases = Vec::new();
    for (at, prefix) in prefixes.iter().enumerate() {
        let (dir, emitted) = emit(&format!("anonymous-{at}"), &format!("{prefix}{body}"));
        aliases.push(
            emitted
                .header
                .lines()
                .find(|line| line.ends_with(" sumOf_o_t;"))
                .unwrap()
                .to_owned(),
        );
        // This accessor never retains, allocates, or reads the managed header.
        // A stack value is sufficient to test its field ABI without an allocator.
        run(
            &dir,
            "#include \"program.h\"\nint main(void) { sumOf_o_t o = {0}; o.a = 2.25; o.b = 3.5; return sumOf(&o) != 5.75; }",
            false,
        );
    }
    assert_ne!(
        aliases[0], aliases[1],
        "control must actually renumber the anonymous type"
    );
    assert_ne!(
        aliases[1], aliases[2],
        "used named type must change the internal layout name"
    );
    assert!(aliases[2].contains("NtsObj_Pair"));
}

#[test]
fn managed_returns_and_promises_are_callable_from_the_header() {
    require_clang();
    let (dir, _) = emit(
        "managed",
        "export class Point { constructor(public x: number, public y: number) {} }\nexport function makePoint(n: number): Point { return new Point(n, n * 2); }\nexport async function later(n: number): Promise<number> { const v = await Promise.resolve(n); return v + 1; }",
    );
    run(
        &dir,
        "#include \"program.h\"\nint main(void) { makePoint_return_t *p = makePoint(7); if (p->x != 7 || p->y != 14) return 1; NtsPromise *q = later(41); if (nts_promise_state(q) != 0) return 2; nts_checkpoint(); return nts_promise_state(q) != 1 || nts_value_number(nts_promise_value(q)) != 42; }",
        true,
    );
}

#[test]
fn c_constructed_numeric_arrays_cross_the_export_boundary() {
    require_clang();
    let (dir, _) = emit(
        "array-constructor",
        "export function sum(xs: number[]): number { let total = 0; for (let i = 0; i < xs.length; i++) total += xs[i]; return total; }",
    );
    run(
        &dir,
        r#"#include "program.h"
int main(void) {
    NtsArray *xs = nts_array_of_numbers(3);
    double *values = NTS_ITEMS(xs, double);
    values[0] = 1.25;
    values[1] = 2.5;
    values[2] = 3.75;
    if (sum(xs) != 7.5) return 1;
    values[2] = 4.75;
    if (sum(xs) != 8.5) return 2;
    nts_release((NtsHeader *)xs);
    return 0;
}
"#,
        true,
    );
}

#[test]
fn exported_generators_step_without_a_typescript_consumer_and_stay_done() {
    require_clang();
    let (dir, _) = emit(
        "generator-steps",
        r"let finished = 0;
export function completions(): number { return finished; }
export function* counted(n: number): Generator<number, void, unknown> {
    for (let i = 0; i < n; i++) yield i;
    finished++;
}
export function* empty(): Generator<number, void, unknown> { finished++; }
",
    );
    run(
        &dir,
        r#"#include "program.h"
int main(void) {
    counted_return_t *g = counted(3);
    if (completions() != 0) return 1;
    double value = -1;
    for (int i = 0; i < 3; i++) {
        if (!counted_next(g, &value) || value != i) return 2;
    }
    if (counted_next(g, &value) || completions() != 1) return 3;
    value = 99;
    if (counted_next(g, &value) || value != 99 || completions() != 1) return 4;
    nts_release((NtsHeader *)g);
    empty_return_t *e = empty();
    if (completions() != 1) return 5;
    if (empty_next(e, &value) || completions() != 2) return 6;
    if (empty_next(e, &value) || value != 99 || completions() != 2) return 7;
    nts_release((NtsHeader *)e);
    return 0;
}
"#,
        true,
    );
}

#[test]
fn generator_object_yields_can_be_retained_past_the_next_step() {
    require_clang();
    for (arm, extra) in ["", "type Witness = Generator<number>;"].iter().enumerate() {
        let (dir, _) = emit(
            &format!("generator-objects-{arm}"),
            &format!(
                "export function* objects(n: number) {{ yield {{ value: n }}; yield {{ value: n + 1 }}; }}\n{extra}"
            ),
        );
        run(
            &dir,
            r#"#include "program.h"
int main(void) {
    objects_return_t *g = objects(2.5);
    objects_yield_t *value = 0;
    if (!objects_next(g, &value) || value->value != 2.5) return 1;
    objects_yield_t *saved = value;
    nts_retain((NtsHeader *)saved);
    if (!objects_next(g, &value) || value->value != 3.5) return 2;
    if (objects_next(g, &value)) return 3;
    nts_release((NtsHeader *)g);
    if (saved->value != 2.5) return 4;
    nts_release((NtsHeader *)saved);
    return 0;
}
"#,
            true,
        );
    }
}

#[test]
fn library_constructor_signatures_survive_type_symbol_resolution() {
    require_clang();
    let (dir, _) = emit(
        "library-constructor-signature",
        r"export function read(index: number): number {
    try {
        const view = new DataView(new ArrayBuffer(4));
        view.setUint8(0, 42);
        return view.getUint8(index);
    } catch (error) {
        return error instanceof RangeError ? -1 : -2;
    }
}",
    );
    run(
        &dir,
        "#include \"program.h\"\nint main(void) { return read_(0) != 42 || read_(4) != -1; }",
        true,
    );
}

#[test]
fn a_local_function_published_under_an_alias_has_external_linkage() {
    require_clang();
    let (dir, emitted) = emit(
        "local-alias",
        "function local(o: { x: number }): number { return o.x; }\nexport { local as read };\nfunction privateHelper(): number { return 0; }",
    );
    assert!(!emitted.header.contains("privateHelper("));
    run(
        &dir,
        "#include \"program.h\"\nint main(void) { read_o_t o = {0}; o.x = 7; return local(&o) != 7; }",
        false,
    );
}

#[test]
fn nested_objects_returned_to_c_remain_mutable_between_calls() {
    require_clang();
    let (dir, _) = emit(
        "nested",
        "interface Inner { value: number }\ninterface Outer { inner: Inner }\nexport function make(): Outer { return { inner: { value: 1 } }; }\nexport function read(o: Outer): number { return o.inner.value; }",
    );
    run(
        &dir,
        "#include \"program.h\"\nint main(void) { make_return_t *o = make(); if (read_(o) != 1) return 1; o->inner->value = 7.25; return read_(o) != 7.25; }",
        true,
    );
}

#[test]
fn module_initialization_is_declared_and_callable() {
    require_clang();
    let (dir, emitted) = emit(
        "initializer",
        "let text = String(12);\nexport function length(): number { return text.length; }",
    );
    let init = nts_codegen_c::c_identifier(hir::lower::MODULE_INIT);
    assert!(emitted.header.contains(&format!("void {init}(void);")));
    run(
        &dir,
        &format!("#include \"program.h\"\nint main(void) {{ {init}(); return length() != 2; }}"),
        true,
    );
}

#[test]
fn object_aliases_do_not_collide_with_exported_functions() {
    require_clang();
    let (dir, _) = emit(
        "alias-collision",
        "export function sumOf(o: { a: number }): number { return o.a; }\nexport function sumOf_o_t(): number { return 42; }",
    );
    run(
        &dir,
        "#include \"program.h\"\nint main(void) { sumOf_o_t_2 o = {0}; o.a = 3.5; return sumOf(&o) != 3.5 || sumOf_o_t() != 42; }",
        false,
    );
}

#[test]
fn exposed_and_internal_fields_keep_distinct_facts_in_one_program() {
    require_clang();
    let (dir, _) = emit(
        "mixed-field-boundaries",
        r"
export function sumOf(o: { a: number; b: number }): number { return o.a + o.b; }
class Counter {
    count = 0;
    advance(): void { this.count = (this.count + 1) | 0; }
}
export function internalOnly(n: number): number {
    const counter = new Counter();
    for (let i = 0; i < (n & 15); i++) counter.advance();
    return counter.count;
}
",
    );
    // Both layouts must satisfy their different storage contracts in this one
    // translation unit. The private class name is used only to inspect that
    // optimization; callers use the stable public alias for the exported shape.
    run(
        &dir,
        r#"#include "program.h"
_Static_assert(_Generic(((sumOf_o_t *)0)->a, double: 1, default: 0), "external field must stay double");
_Static_assert(_Generic(((NtsObj_Counter *)0)->count, int32_t: 1, default: 0), "internal field must still narrow");
int main(void) {
    sumOf_o_t o = {0};
    o.a = 2.25; o.b = 3.5;
    return sumOf(&o) != 5.75 || internalOnly(11) != 11;
}
"#,
        true,
    );
}

/// Every name `Emitted::exported_symbols` gives is defined by the object file,
/// and every published name that is not is named as such.
///
/// # Checked against `nm`, not against a list written here
///
/// The defect this covers was a *second derivation* of one fact. `nts build`
/// spelled the linker version script `c_identifier(emitted_name)` over
/// `public_api`, while the header's "C symbol:" comment came from the emitter;
/// they disagreed in both directions and nothing compared them. A test asserting
/// `["stdin_", "stdin__"]` would be a third spelling of the same guess. Asking
/// the assembler what the translation unit actually defines is the only arm here
/// whose answer does not come from the code under test.
fn defined_symbols(dir: &Utf8Path) -> Vec<String> {
    let object = dir.join("symbols.o");
    let compiled = Command::new("clang")
        .current_dir(dir)
        .args([
            "-std=c11",
            "-O0",
            "-I.",
            "-c",
            "program.c",
            "-o",
            "symbols.o",
        ])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let listed = Command::new("nm")
        .args(["--defined-only", object.as_str()])
        .output()
        .unwrap();
    assert!(listed.status.success(), "nm failed");
    String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().nth(2).map(str::to_owned))
        .collect()
}

#[test]
fn a_global_whose_spelling_a_function_holds_keeps_its_own_symbol() {
    require_clang();
    // `stdin` is a <stdio.h> macro, so the function takes `stdin_`; the global
    // then takes `stdin__` because `c_global` yields file scope to the function.
    // Two exports, two distinct symbols -- and one name if both are spelled with
    // `c_identifier`, which is what the version script used to do. The artifact
    // came out with `stdin_` named twice, `stdin__` named never, and `local: *`
    // hiding an exported constant the header still declared.
    let (dir, emitted) = emit(
        "colliding-global",
        "export function stdin(): number { return 7; }\nexport const stdin_: number = 11;\n",
    );
    let defined = defined_symbols(&dir);
    assert_eq!(
        emitted.exported_symbols.len(),
        2,
        "{:?}",
        emitted.exported_symbols
    );
    for symbol in &emitted.exported_symbols {
        assert!(
            defined.contains(symbol),
            "`{symbol}` is published but the object defines none of {defined:?}"
        );
    }
    assert!(
        emitted.published_without_a_symbol.is_empty(),
        "both exports cross: {:?}",
        emitted.published_without_a_symbol
    );
}

#[test]
fn a_published_class_is_reported_as_crossing_no_symbol() {
    require_clang();
    let (dir, emitted) = emit(
        "published-class",
        "export class Counter {\n  private n: number = 0;\n  bump(): number { this.n = this.n + 1; return this.n; }\n}\nexport function published(x: number): number { return x + 1; }\n",
    );
    // The class is in `public_api` and the header carries its layout, its field
    // offsets and its `_Static_assert`s -- and declares nothing to call, because
    // `bump` takes `NtsObj_Counter *` and the boundary hands out no way to
    // obtain one. So there is no symbol to publish, and saying so is the whole
    // of what this backend can honestly report.
    assert_eq!(
        emitted.published_without_a_symbol,
        vec!["Counter".to_owned()]
    );
    assert_eq!(emitted.exported_symbols, vec!["published".to_owned()]);
    // The control: `Counter` is not merely absent from the list, it is absent
    // from the object under that name. Were the class to grow a C entry point,
    // this is the assertion that has to be revisited rather than the list above.
    let defined = defined_symbols(&dir);
    assert!(!defined.contains(&"Counter".to_owned()), "{defined:?}");
    assert!(defined.contains(&"published".to_owned()), "{defined:?}");
}

/// An export **borrows** its parameters, even one it keeps: it takes a
/// reference of its own for what it stores, and the caller keeps and releases
/// its own. A foreign caller cannot see whether a consuming store ran before a
/// throw unwound past its wrapper, so the entry surface uses the
/// borrowed-input, owned-result convention dispatch already did (94b4133ab).
/// The header used to name the parameters an export took over; there are none
/// now, and a header that still said so would have a C caller hand over a
/// reference the export then also releases.
#[test]
fn an_export_borrows_even_the_parameters_it_keeps() {
    require_clang();
    let (dir, _) = emit(
        "takes-over",
        "interface Box { s: string }\nexport function keep(n: number, s: string): Box { return { s }; }\nexport function size(s: string): number { return s.length; }",
    );
    let header = std::fs::read_to_string(dir.join("program.h")).unwrap();
    let line = |name: &str| {
        header
            .lines()
            .find(|line| line.contains(&format!("Export: {name}.")))
            .unwrap_or_default()
            .to_owned()
    };
    assert!(
        !line("keep").is_empty() && !line("size").is_empty(),
        "both exports are published:\n{header}"
    );
    assert!(!line("keep").contains("Takes over"), "{}", line("keep"));
    assert!(!line("size").contains("Takes over"), "{}", line("size"));
}

#[test]
fn generator_parameter_entry_keeps_its_exported_step() {
    require_clang();
    let (dir, _) = emit(
        "generator-parameter-entry",
        r"let count = 0;
function tick(): number { count++; return 7; }
export function defaults(): number { return count; }
export function* bound([value = tick()]: number[]): Generator<number> { yield value; }
export function create(): Generator<number> { return bound([]); }
",
    );
    run(
        &dir,
        r#"#include "program.h"
int main(void) {
    bound_return_t *g = (bound_return_t *)create();
    if (defaults() != 1) return 1;
    double value = -1;
    if (!bound_next(g, &value) || value != 7) return 2;
    if (bound_next(g, &value) || defaults() != 1) return 3;
    nts_release((NtsHeader *)g);
    return 0;
}
"#,
        true,
    );
}

#[test]
fn emitted_programs_ship_only_the_notices_for_their_linked_components() {
    require_clang();
    for (name, source, needs) in [
        (
            "notices-number",
            "export function value(): number { return 1; }",
            nts_codegen_c::UnicodeNeeds::NONE,
        ),
        (
            "notices-unicode",
            "export function value(s: string): string { return s.toLowerCase(); }",
            nts_codegen_c::UnicodeNeeds {
                lower: true,
                upper: false,
                ..nts_codegen_c::UnicodeNeeds::NONE
            },
        ),
        (
            // A string literal that reads like a helper's name is data, not
            // a call: it must not select any tables.
            "notices-literal",
            "export function value(): string { return \"nts_str_to_lower_case\"; }",
            nts_codegen_c::UnicodeNeeds::NONE,
        ),
        (
            "notices-unicode-upper",
            "export function value(s: string): string { return s.toUpperCase(); }",
            nts_codegen_c::UnicodeNeeds {
                lower: false,
                upper: true,
                ..nts_codegen_c::UnicodeNeeds::NONE
            },
        ),
    ] {
        ships_only_its_notices(name, source, needs);
    }
}

/// The `RegExp` sets a property escape prints are UCD data: the program
/// carries the Unicode notice, and no runtime file.
#[test]
fn a_property_escape_ships_the_unicode_notice() {
    require_clang();
    for (name, source, needs) in [
        (
            // A property escape prints UCD-derived sets into the program's
            // own matcher: the notice, and no runtime file.
            "notices-regexp-property",
            r"export function value(s: string): boolean { return /\p{L}/u.test(s); }",
            nts_codegen_c::UnicodeNeeds {
                regexp_sets: true,
                ..nts_codegen_c::UnicodeNeeds::NONE
            },
        ),
        (
            // Its control: a hand-written set is no Unicode data.
            "notices-regexp-class",
            r"export function value(s: string): boolean { return /[a-z]/u.test(s); }",
            nts_codegen_c::UnicodeNeeds::NONE,
        ),
        (
            // A property the graph drops with its repeat prints no set.
            "notices-regexp-dropped",
            r"export function value(s: string): boolean { return /\p{L}{0}/u.test(s); }",
            nts_codegen_c::UnicodeNeeds::NONE,
        ),
    ] {
        ships_only_its_notices(name, source, needs);
    }
}

fn ships_only_its_notices(name: &str, source: &str, needs: nts_codegen_c::UnicodeNeeds) {
    let unicode = needs.any();
    let (dir, emitted) = emit(name, source);
    assert_eq!(emitted.unicode_needs(), needs);
    let mut expected = vec!["notices/zmij/LICENSE"];
    if unicode {
        expected.push("notices/unicode-data/LICENSE");
    }
    expected.sort_unstable();
    let mut actual: Vec<_> = emitted
        .support_files()
        .into_iter()
        .filter(|file| file.name.starts_with("notices/"))
        .map(|file| file.name)
        .collect();
    actual.sort_unstable();
    assert_eq!(
        actual, expected,
        "only linked third-party components owe notice files"
    );
    for notice in actual {
        assert!(dir.join(notice).is_file(), "missing {notice}");
    }
    assert_eq!(
        dir.join("notices").join("unicode-data/LICENSE").is_file(),
        unicode,
        "unicode-data/LICENSE"
    );
    // No quickjs code is linked any more, so its license never ships.
    assert!(
        !dir.join("notices").join("quickjs/LICENSE").exists(),
        "quickjs/LICENSE"
    );
    assert!(
        emitted
            .support_files()
            .iter()
            .filter(|file| file.name.starts_with("notices/"))
            .all(|file| !file.compiled)
    );
    assert_eq!(
        dir.join("nts_unicode.h").is_file(),
        needs.helpers(),
        "nts_unicode.h"
    );
    if unicode {
        let text = std::fs::read_to_string(dir.join("notices/unicode-data/LICENSE")).unwrap();
        assert!(text.starts_with("UNICODE LICENSE V3\n"));
        assert!(text.contains("Copyright © 1991-2026 Unicode, Inc."));
        assert!(text.ends_with("authorization of the copyright holder.\n"));
    }
    if needs.case() {
        // Only the called direction's tables ship; the other direction
        // is compiled out of the runtime with them.
        let tables = std::fs::read_to_string(dir.join("nts_unicode_tables.h")).unwrap();
        assert_eq!(tables.contains("__nts_case_lower_tables"), needs.lower);
        assert_eq!(tables.contains("__nts_case_upper_tables"), needs.upper);
    } else {
        assert!(!dir.join("nts_unicode_tables.h").exists());
    }
}

/// A program carries the normalization data its forms read and no more, and
/// builds under the warnings that reject an unused table: NFC and NFD (and
/// the default) only the canonical tables, NFKC, NFKD and a form named at run
/// time the compatibility tables too, and none of them case conversion's.
// The link check uses `--no-undefined`, an ELF linker flag.
#[cfg(target_os = "linux")]
#[test]
fn normalization_programs_ship_and_build_only_their_tables() {
    require_clang();
    let canonical = nts_codegen_c::UnicodeNeeds {
        normalization: nts_codegen_c::Normalization::Canonical,
        ..nts_codegen_c::UnicodeNeeds::NONE
    };
    let both = nts_codegen_c::UnicodeNeeds {
        normalization: nts_codegen_c::Normalization::Compatibility,
        ..nts_codegen_c::UnicodeNeeds::NONE
    };
    for (name, call, needs) in [
        ("normalize-nfc", "s.normalize(\"NFC\")", canonical),
        ("normalize-nfd", "s.normalize(\"NFD\")", canonical),
        ("normalize-default", "s.normalize()", canonical),
        ("normalize-nfkc", "s.normalize(\"NFKC\")", both),
        ("normalize-nfkd", "s.normalize(\"NFKD\")", both),
        ("normalize-dynamic", "s.normalize(form)", both),
    ] {
        let source =
            format!("export function value(s: string, form: string): string {{ return {call}; }}");
        let (dir, emitted) = emit(name, &source);
        assert_eq!(emitted.unicode_needs(), needs, "{name}");
        assert!(!dir.join("nts_unicode_tables.h").exists(), "{name}");
        assert!(!dir.join("nts_unicode.c").exists(), "{name}");
        let tables = std::fs::read_to_string(dir.join("nts_normalize_tables.h")).unwrap();
        assert!(tables.contains("__nts_norm_canonical_pool"), "{name}");
        assert_eq!(
            tables.contains("__nts_norm_compat_pool"),
            needs.normalization == nts_codegen_c::Normalization::Compatibility,
            "{name}"
        );
        let mut cc = Command::new("clang");
        cc.current_dir(&dir).args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-O2",
            "-fPIC",
            "-shared",
            "-Wl,--no-undefined",
            "-I.",
            "program.c",
        ]);
        for file in emitted.support_files() {
            if file.compiled {
                cc.arg(file.name);
            }
        }
        let built = cc
            .args(["-lm", "-o", "program.so"])
            .output_with_runtime_objects()
            .unwrap();
        assert!(
            built.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
    }
}

#[test]
fn a_public_field_keeps_its_c_abi_among_private_symbol_and_escaped_keys() {
    require_clang();
    let source = concat!(
        include_str!("../../../../tests/programs/three-kinds-of-member-key/src/main.ts"),
        "\nexport function inspect(value: MixedKeys): number { return value.read(); }\n"
    );
    let (dir, emitted) = emit("three-member-namespaces", source);
    assert!(emitted.header.contains(" x;"), "{}", emitted.header);
    assert!(
        emitted.header.contains(" p_u003a__u0023_x;"),
        "{}",
        emitted.header
    );
    run(
        &dir,
        "#include \"program.h\"\nint main(void) { NtsObj_MixedKeys value = {0}; value.x = 7; value.p_u003a__u0023_x = 9; return value.x != 7 || value.p_u003a__u0023_x != 9; }",
        true,
    );
}
