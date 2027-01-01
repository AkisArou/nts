//! TypeScript in, a running JVM program out, answers checked.
//!
//! # What this adds, and what it deliberately is not
//!
//! The plan asks for "the C lane's `execute.rs` equivalent". That file is 1,754
//! lines and calls itself "the only place that answers the question the project
//! actually asks". **On this lane that claim is not available**, and saying so
//! is the point of this comment:
//!
//! - the `jvm` gate step compiles **every** example and compares it to node;
//! - its sweep drives 10,005 generated cases through this backend;
//! - `intrinsics.rs` already compiles TypeScript, emits, and runs it, so
//!   `cargo test` is not green over a backend that emits nothing.
//!
//! So corpus-level coverage exists and this is not a second copy of it. What
//! **is** missing is construct coverage inside `cargo test`: the only program
//! compiled there drives the networking intrinsics, so an operator spelled
//! wrongly or a loop whose blocks are ordered wrongly is caught by the gate --
//! which needs node, a lock, and a quiet machine -- and by nothing a person can
//! run in a second while editing `ops.rs`.
//!
//! That is the whole of what these tests are for, and why there are a handful
//! of them rather than a corpus. Anything that wants corpus scale belongs in
//! the gate, where it already is.
//!
//! indistinguishable from a pass.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8PathBuf;
use nts_core::hir::{
    EntryUnwind, Options, UncompiledKind,
    backend::Backend,
    reachable::Roots,
    runtime::{ForeignCall, ForeignKind},
};
use nts_frontend_ts::Frontend;
use std::path::{Path, PathBuf};

fn repository() -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    from.canonicalize().unwrap_or(from)
}

fn tool(name: &str) -> Option<PathBuf> {
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let path = PathBuf::from(home).join("bin").join(name);
        if path.exists() {
            return Some(path);
        }
    }
    let found = nts_codegen_jvm::toolchain::command("sh")
        .arg("-c")
        .arg(format!("command -v {name}"))
        .output()
        .ok()?;
    found
        .status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&found.stdout).trim().to_owned()))
}

/// Compile `tests/programs/<example>` through this backend, run `body` against it,
/// and return what it printed.
///
/// `body` is the inside of a `main`, so a test reads as the Java it drives with
/// rather than as a string-building exercise.
fn run(example: &str, body: &str) -> Option<String> {
    run_project(
        &repository().join("tests/programs").join(example),
        example,
        body,
    )
    .map(|(out, _)| out)
}

/// [`run`] for the project at `project`, named `example` in messages and
/// scratch, answering what it printed and the bytes of the classes it ran.
fn run_project(project: &Path, example: &str, body: &str) -> Option<(String, Vec<Vec<u8>>)> {
    run_project_with_entry(project, example, body, None, &[])
}

fn run_project_with_entry(
    project: &Path,
    example: &str,
    body: &str,
    entry: Option<&str>,
    java_sources: &[&Path],
) -> Option<(String, Vec<Vec<u8>>)> {
    let (Some(javac), Some(java)) = (tool("javac"), tool("java")) else {
        eprintln!("SKIP execute/{example}: no JDK");
        return None;
    };

    let emitted = emit_project(project, example, entry);
    assert!(
        emitted.diagnostics.is_empty(),
        "the backend declined {} function(s) in {example}: {}",
        emitted.diagnostics.len(),
        emitted
            .diagnostics
            .iter()
            .map(|it| it.message.clone())
            .collect::<Vec<_>>()
            .join("; ")
    );

    let dir = crate::scratch::StdScratchDir::path_in_std_target(&format!("nts-execute-{example}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temp dir");
    for class in &emitted.classes {
        let path = dir.join(class.path());
        std::fs::create_dir_all(path.parent().expect("a class has a package")).expect("mkdir");
        std::fs::write(&path, &class.bytes).expect("write a class");
    }
    // The runtime the program ships, as `nts emit-jvm` writes it, so every
    // case here runs against the selection as well.
    let jar = dir.join(nts_codegen_jvm::RUNTIME_JAR_NAME);
    std::fs::write(&jar, nts_codegen_jvm::program_runtime(&emitted).jar).expect("write the jar");

    let driver = dir.join("Drive.java");
    std::fs::write(
        &driver,
        format!("public class Drive {{ public static void main(String[] a) {{\n{body}\n}} }}\n"),
    )
    .expect("write the driver");
    let compiled = nts_codegen_jvm::toolchain::command(&javac)
        .args(["--release", "8", "-Xlint:all,-options", "-Werror", "-cp"])
        .arg(format!("{}:{}", dir.display(), jar.display()))
        .arg("-d")
        .arg(&dir)
        .arg(&driver)
        .args(java_sources)
        .output()
        .expect("javac runs");
    assert!(
        compiled.status.success(),
        "the driver should compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    // `-Xverify:all`, because the verifier is a free second opinion on the
    // StackMapTable and these classes are the ones in the path that `javac`
    // never saw.
    let ran = nts_codegen_jvm::toolchain::command(&java)
        .arg("-Xverify:all")
        .arg("-cp")
        .arg(format!("{}:{}", dir.display(), jar.display()))
        .arg("Drive")
        .output()
        .expect("java runs");
    assert!(
        ran.status.success(),
        "the driver should exit cleanly: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    Some((
        String::from_utf8_lossy(&ran.stdout).into_owned(),
        emitted
            .classes
            .iter()
            .map(|class| class.bytes.clone())
            .collect(),
    ))
}

fn emit_project(project: &Path, example: &str, entry: Option<&str>) -> nts_codegen_jvm::Emitted {
    let tsconfig = Utf8PathBuf::from_path_buf(
        project
            .join("tsconfig.json")
            .canonicalize()
            .expect("the example is checked in"),
    )
    .expect("a UTF-8 path");

    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot");
    assert!(!snapshot.has_errors(), "{example} should typecheck");

    let foreign = snapshot
        .nodes
        .iter()
        .filter_map(|node| {
            let attributes = node.native.as_ref()?.jvm.as_ref()?;
            let binding = nts_jvm_emitter::bind::read_binding(attributes).expect("Java binding");
            let kind = ForeignKind::parse(binding.call.spelling()).expect("invocation kind");
            let at = node.origin.location;
            Some((
                (at.file.0, at.span.end),
                ForeignCall {
                    key: binding.key,
                    kind,
                },
            ))
        })
        .collect();
    let entries = entry.map(|name| [name.to_owned()]);
    let mut options = Options {
        provider: nts_codegen_common::provider::host_gc("jvm", false).unwrap(),
        foreign: &foreign,
        ..Options::new(Backend::Jvm, EntryUnwind::Terminal)
    };
    if let Some(entries) = &entries {
        options.roots = Roots::Entry(entries);
    }
    let prepared =
        nts_core::hir::prepare_with(&snapshot, &options).expect("prepared HIR should verify");
    if !foreign.is_empty() {
        assert!(
            prepared
                .program
                .uncompiled
                .iter()
                .all(|item| item.kind == UncompiledKind::ExplanationOnly),
            "argument fixture should reach JVM emission: {:?}",
            prepared.program.uncompiled
        );
    }

    nts_codegen_jvm::emit(&prepared.program)
}

/// The five arithmetic operators, and the two that answer a boolean.
///
/// Every expected value is read off `tests/programs/arith/src/main.ts`, which is one
/// line per function -- `return a % b;` and so on -- so none of them is a
/// number somebody remembered.
#[test]
fn arithmetic_and_comparison_answer_what_the_source_says() {
    let Some(out) = run(
        "arith",
        r"    System.out.println(nts.gen.Program.add(2.0, 3.0));
    System.out.println(nts.gen.Program.sub(2.0, 3.0));
    System.out.println(nts.gen.Program.mul(2.0, 3.0));
    System.out.println(nts.gen.Program.div(3.0, 2.0));
    System.out.println(nts.gen.Program.rem(7.0, 3.0));
    System.out.println(nts.gen.Program.lt(2.0, 3.0));
    System.out.println(nts.gen.Program.gt(2.0, 3.0));",
    ) else {
        return;
    };
    assert_eq!(out, "5.0\n-1.0\n6.0\n1.5\n1.0\ntrue\nfalse\n");
}

/// A `while` with a two-clause condition, which is the family the C lane's own
/// header singles out: "a block order ... individually well-formed and
/// collectively wrong".
///
/// `sumTo` is `while (i < n && i < 65536) { total = total + i; ... }`, so
/// `sumTo(10)` is 0 through 9 and not 1 through 10. Reading the bound off the
/// source is the difference between this test and one that asserts 55.
#[test]
fn a_loop_runs_the_number_of_times_its_condition_says() {
    let Some(out) = run(
        "loops",
        r"    System.out.println(nts.gen.Program.sumTo(10.0));
    System.out.println(nts.gen.Program.sumTo(0.0));
    System.out.println(nts.gen.Program.sumTo(1.0));",
    ) else {
        return;
    };
    assert_eq!(out, "45.0\n0.0\n0.0\n");
}

/// Set iteration and Map values use the same int32 cursor ABI end to end.
#[test]
fn map_and_set_walks_use_the_runtime_cursor_contract() {
    let Some(out) = run(
        "a-set-walked-by-its-cursor",
        r#"    for (int n = -14; n <= 14; ++n) {
        if (nts.gen.Program.walked(n) != (n & 63) / 2) {
            throw new AssertionError("Set cursor at " + n);
        }
        if (nts.gen.Program.listed(n) != 2 * (n & 15)) {
            throw new AssertionError("Map key/value cursors at " + n);
        }
    }
    System.out.println("PASS");"#,
    ) else {
        return;
    };
    assert_eq!(out, "PASS\n");
}

/// Whether any of `classes` names `member` in its constant pool: which of
/// `NtsJson`'s two tape forms a program calls.
fn names(classes: &[Vec<u8>], member: &str) -> bool {
    classes.iter().any(|bytes| {
        bytes
            .windows(member.len())
            .any(|window| window == member.as_bytes())
    })
}

/// A typed `JSON.parse`'s errors on this lane, where node cannot be the
/// oracle: its `as` checks nothing. The same program and the same words as
/// the C lane's `execute.rs`: the `TypeError` names the JSON path and what was
/// expected there, invalid text is V8's `SyntaxError` before any mismatch, and
/// a parse in a helper throws through the call to its caller's handler. It
/// grows no array, so its tape is a bare `double[]` (`NtsJson.tape`).
#[test]
fn a_typed_json_parse_names_the_path_it_mismatches() {
    let Some((out, classes)) = run_project(
        &repository()
            .join("compiler/core/tests/programs/a-json-parse-names-the-path-it-mismatches"),
        "a-json-parse-names-the-path-it-mismatches",
        "    for (int n = 0; n < 9; n++) nts.gen.Program.report(n);",
    ) else {
        return;
    };
    assert_eq!(
        out,
        "parsed 1 true 1 true\n\
        TypeError: JSON.parse as Row: $.id: expected a number, found a string\n\
        TypeError: JSON.parse as Row: $.name: expected a string or null, found a number\n\
        TypeError: JSON.parse as Row: $.tags[1]: expected a string, found a number\n\
        TypeError: JSON.parse as Row: $.inner.tag[\"odd key\"]: expected a number, found a string\n\
        TypeError: JSON.parse as Row: $.inner: missing the property \"ok\"\n\
        TypeError: JSON.parse as Row: $: missing the property \"inner\"\n\
        TypeError: JSON.parse as Row: $: expected an object, found an array\n\
        SyntaxError: Expected ',' or '}' after property value in JSON at position 52 (line 1 column 53)\n"
    );
    assert!(
        !names(&classes, "tapeArray"),
        "a program that grows no array reads a bare tape"
    );
}

/// What a type wider than a plain object is mismatched by, and what a type
/// whose keys the program lists is: the words the C lane's `execute.rs`
/// expects.
#[test]
fn a_typed_json_parse_names_what_a_wider_type_mismatches() {
    let body = format!(
        "    nts.gen.Program.{}();\n    for (int n = 0; n < 36; n++) nts.gen.Program.report(n);",
        nts_codegen_jvm::module_init_method()
    );
    let Some((out, _)) = run_project(
        &repository()
            .join("compiler/core/tests/programs/a-json-parse-names-what-a-wider-type-mismatches"),
        "a-json-parse-names-what-a-wider-type-mismatches",
        &body,
    ) else {
        return;
    };
    assert_eq!(
        out,
        "parsed off\n\
        TypeError: JSON.parse as Setting: $.mode: expected \"off\" or \"on\", found a string\n\
        TypeError: JSON.parse as Setting: $.level: expected 1 or 2, found a number\n\
        TypeError: JSON.parse as Setting: $.value[0]: expected a number, found a string\n\
        TypeError: JSON.parse as Setting: $.value: expected a string, an array or null, found a boolean\n\
        TypeError: JSON.parse as Setting: $.table[\"b c\"]: expected a number, found a string\n\
        TypeError: JSON.parse as Setting: $.inner: expected an object or an array, found a number\n\
        TypeError: JSON.parse as number: $: expected a number, found a string\n\
        TypeError: JSON.parse as Point | null: $: missing the property \"y\"\n\
        TypeError: JSON.parse as Point[]: $[1].y: expected a number, found null\n\
        parsed a,b,c\n\
        parsed a,c,d\n\
        parsed a,c,b\n\
        parsed a\n\
        parsed a,c,__proto__\n\
        parsed corners1\n\
        parsed corners,more1\n\
        parsed {\"w\":1,\"z\":2}\n\
        parsed stored\n\
        parsed 1\n\
        parsed t,z\n\
        TypeError: JSON.parse as EnumSetting: $.level: expected 1 or 2, found a number\n\
        TypeError: JSON.parse as TupleSetting: $.pair: expected a tuple of length 2, found an array\n\
        TypeError: JSON.parse as TupleSetting: $.pair[1]: expected a string, found a boolean\n\
        TypeError: JSON.parse as TaggedSetting: $.figure.kind: expected \"circle\" or \"rectangle\", found a string\n\
        TypeError: JSON.parse as TaggedSetting: $.figure: missing the property \"kind\"\n\
        TypeError: JSON.parse as TaggedSetting: $.figure.width: expected a number, found a boolean\n\
        parsed circle\n\
        TypeError: JSON.parse as Tree: $.children[0].value: expected a number, found a boolean\n\
        TypeError: JSON.parse as string | Uint8Array: $: no JSON value has the representation required by this read\n\
        TypeError: JSON.parse as string | bigint: $: no JSON value has the representation required by this read\n\
        parsed text\n\
        parsed text\n\
        TypeError: JSON.parse as string | number: $: expected a number or a string, found an array\n\
        parsed 2\n\
        parsed text\n"
    );
}

/// A generic lists the keys of any type, so a nested type's are checked too.
#[test]
fn a_typed_json_parse_whose_keys_a_generic_lists_checks_every_type() {
    let Some((out, _)) = run_project(
        &repository().join("compiler/core/tests/programs/a-json-parse-whose-keys-a-generic-lists"),
        "a-json-parse-whose-keys-a-generic-lists",
        "    for (int n = 0; n < 3; n++) nts.gen.Program.report(n);",
    ) else {
        return;
    };
    assert_eq!(
        out,
        "parsed corners x,y\n\
        parsed corners,z\n\
        parsed corners y,x\n"
    );
}

/// Growth reaches the list of inputs. The parse tape remains a bare array
/// while the parser reads an escaped key and reports a path into a string array.
#[test]
fn a_typed_json_parse_keeps_its_tape_bare_beside_a_growing_array() {
    let Some((out, classes)) = run_project(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/json-parse-grows"),
        "json-parse-grows",
        "    for (int n = 0; n < 5; n++) nts.gen.Program.report(n);",
    ) else {
        return;
    };
    assert_eq!(
        out,
        "parsed 1 a,b true\n\
        TypeError: JSON.parse as Row: $.tags[1]: expected a string, found a number\n\
        TypeError: JSON.parse as Row: $.inner: missing the property \"ok\"\n\
        SyntaxError: Expected ',' or '}' after property value in JSON at position 18 (line 1 column 19)\n\
        parsed 2 \u{e9} false\n"
    );
    assert!(
        names(&classes, "nts/rt/NtsArrayL") && !names(&classes, "tapeArray"),
        "the input list grows and the parse tape stays bare"
    );
}

#[test]
fn growth_follows_container_elements_and_concrete_receivers() {
    let project = crate::scratch::StdScratchDir::in_std_target("array-growth-concrete-receivers");
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true},"files":["case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("case.ts"),
        r#"
        export function popAlias(): number {
            const inner = [1], outer = [inner];
            outer.pop()!.push(2);
            return inner.length;
        }
        export function tableAlias(): number {
            const inner = [1];
            const table = new Map<string, number[]>();
            table.set("a", inner);
            Array.from(table.values())[0]!.push(2);
            return inner.length;
        }
        interface All { items(values: string[]): number }
        class A implements All { items(values: string[]): number { return values.length; } }
        class B implements All {
            items(values: string[]): number { values.push("b"); return values.length; }
        }
        function through(receiver: All, values: string[]): number { return receiver.items(values); }
        export function dispatch(flag: boolean): number {
            const a = new A(), b = new B();
            return a.items(["fixed"]) + through(flag ? a : b, ["a"]);
        }
        class FixedFields { values: string[] = ["a"]; tag = "fixed"; }
        class GrowingFields { values: string[] = ["b"]; other = 1; }
        export function makeFixed(): FixedFields { return new FixedFields(); }
        export function makeGrowing(): GrowingFields { return new GrowingFields(); }
        function at(x: FixedFields, i: number): string { return x.values[i]!; }
        function add(x: GrowingFields): number { return x.values.push("more"); }
        export function fields(): string { return at(makeFixed(), add(makeGrowing()) - 2); }
        "#,
    )
    .unwrap();
    let Some((out, classes)) = run_project(
        &project,
        "array-growth-concrete-receivers",
        r"
        System.out.println((int) nts.gen.Program.popAlias());
        System.out.println((int) nts.gen.Program.tableAlias());
        System.out.println((int) nts.gen.Program.dispatch(true));
        System.out.println((int) nts.gen.Program.dispatch(false));
        System.out.println(nts.gen.Program.fields());
        ",
    ) else {
        return;
    };
    assert_eq!(out, "2\n2\n2\n3\na\n");
    let classes: Vec<_> = classes
        .iter()
        .map(|bytes| nts_jvm_emitter::read::class_file(bytes).unwrap())
        .collect();
    for (name, descriptor) in [
        ("nts/gen/FixedFields", "[Ljava/lang/String;"),
        ("nts/gen/GrowingFields", "Lnts/rt/NtsArrayL;"),
    ] {
        let class = classes
            .iter()
            .find(|class| class.binary_name == name)
            .unwrap();
        assert!(
            class
                .fields
                .iter()
                .any(|field| field.descriptor == descriptor)
        );
    }
}

#[test]
fn json_writer_materializes_only_after_its_last_append() {
    let Some((answer, classes)) = run_project(
        &repository().join("tests/programs/overlong-string-results-raise"),
        "json-observed",
        "System.out.println(nts.gen.Program.stringified(false));",
    ) else {
        return;
    };
    assert_eq!(answer, "13\n");
    assert!(uses_text_destination(&classes));

    assert_json_observation_control(
        "json-observed-before-append",
        r#"return (ends ? 100 : 0) + (text + "!").length;"#,
    );
    assert_json_observation_control(
        "json-observed-twice",
        r#"return (ends ? 100 : 0) + (text.startsWith("[") ? 1 : 0);"#,
    );
}

fn uses_text_destination(classes: &[Vec<u8>]) -> bool {
    classes.iter().any(|bytes| {
        nts_jvm_emitter::read::class_references(bytes)
            .unwrap()
            .iter()
            .any(|class| class == "nts/rt/NtsText$Builder")
    })
}

fn assert_json_observation_control(name: &str, body: &str) {
    let project = crate::scratch::StdScratchDir::in_std_target(name);
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true},"files":["case.ts"]}"#,
    )
    .unwrap();
    let source = project.join("case.ts");
    std::fs::write(
        &source,
        format!(
            r#"export function probe(value: string): number {{
                 const text = JSON.stringify([value, value]);
                 const ends = text.endsWith("]");
                 {body}
             }}"#
        ),
    )
    .unwrap();
    let (answer, classes) = run_project(
        &project,
        name,
        r#"System.out.println((int) nts.gen.Program.probe("x"));"#,
    )
    .expect("the same JDK ran the positive case");
    assert!(!uses_text_destination(&classes), "{name}");
    let node = std::process::Command::new("node")
        .args([
            "--input-type=module",
            "-e",
            "const {probe} = await import(process.argv[1]); console.log(probe('x'));",
        ])
        .arg(&source)
        .output()
        .unwrap();
    assert!(
        node.status.success(),
        "{}",
        String::from_utf8_lossy(&node.stderr)
    );
    assert_eq!(answer.as_bytes(), node.stdout, "{name}");
}

#[test]
fn mixed_array_helpers_keep_operand_types_and_element_identity() {
    let project = crate::scratch::StdScratchDir::in_std_target("mixed-array-helpers");
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true},"files":["case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("case.ts"),
        r"
        function position(a: number[]): number { return a.indexOf(2) | 0; }
        export function index(flag: boolean): number {
            const fixed = [1, 2], growing = [1];
            growing.push(2);
            return position(flag ? fixed : growing);
        }
        export function extend(): number {
            const inner = [1], source = [inner];
            const outer = [[0], ...source];
            outer[1]!.push(2);
            return inner.length;
        }
        export function setValues(): number {
            const inner = [1], set = new Set<number[]>();
            set.add(inner);
            Array.from(set.values())[0]!.push(2);
            return inner.length;
        }
        export function nullableAt(present: boolean): number {
            const inner = [1];
            const outer: (number[] | null)[] = [present ? inner : null];
            const first = outer.at(0);
            if (first) first.push(2);
            return inner.length;
        }
        function length(...items: string[]): number { return items.length; }
        export function spread(value: string): number {
            const items = [value];
            items.push(value);
            return length(...items);
        }
        ",
    )
    .unwrap();
    let Some((out, _)) = run_project(
        &project,
        "mixed-array-helpers",
        r#"
        System.out.println((int) nts.gen.Program.index(true));
        System.out.println((int) nts.gen.Program.index(false));
        System.out.println((int) nts.gen.Program.extend());
        System.out.println((int) nts.gen.Program.setValues());
        System.out.println((int) nts.gen.Program.nullableAt(true));
        System.out.println((int) nts.gen.Program.nullableAt(false));
        System.out.println((int) nts.gen.Program.spread("a"));
        "#,
    ) else {
        return;
    };
    assert_eq!(out, "1\n1\n2\n2\n2\n1\n2\n");
}

#[test]
fn a_fresh_fill_preserves_the_array_storage_for_later_growth() {
    for (name, growth, expected) in [
        (
            "fresh-growing-fill",
            "objects.push(new Item(5)); values.push(6);",
            "9\n",
        ),
        ("fresh-fixed-fill", "", "7\n"),
    ] {
        let project = crate::scratch::StdScratchDir::in_std_target(name);
        let source = project.join("case.ts");
        std::fs::write(
            project.join("tsconfig.json"),
            r#"{"compilerOptions":{"strict":true},"files":["case.ts"]}"#,
        )
        .unwrap();
        std::fs::write(
            &source,
            format!(
                r#"
                class Item {{
                    v: number;
                    constructor(v: number) {{ this.v = v; }}
                }}
                export function work(n: number): number {{
                    const objects = new Array<Item>(2).fill(new Item(n));
                    const values = new Array<string | number>(2).fill("ab");
                    {growth}
                    const text = values[1];
                    return objects[1].v + objects.length + values.length
                        + (typeof text === "string" ? text.length : 0);
                }}
                "#,
            ),
        )
        .unwrap();
        let (answer, _) = run_project(
            &project,
            name,
            "System.out.println((int) nts.gen.Program.work(1));",
        )
        .expect("the JVM verifies the freshly filled array");
        let node = std::process::Command::new("node")
            .args([
                "--input-type=module",
                "-e",
                "const {work} = await import(process.argv[1]); console.log(work(1));",
            ])
            .arg(&source)
            .output()
            .unwrap();
        assert!(
            node.status.success(),
            "{}",
            String::from_utf8_lossy(&node.stderr)
        );
        assert_eq!(node.stdout, expected.as_bytes(), "{name}");
        assert_eq!(answer, expected, "{name}");
    }
}

#[test]
fn virtual_array_returns_use_the_layout_at_the_call_site() {
    let project = crate::scratch::StdScratchDir::in_std_target("virtual-array-returns");
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true},"files":["case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("case.ts"),
        r"
        interface Identity { pass(a: string[]): string[]; }
        class A implements Identity { pass(a: string[]): string[] { return a; } }
        class B implements Identity { pass(a: string[]): string[] { return a; } }
        export function work(flag: boolean) {
            const x: Identity = flag ? new A() : new B();
            const growing = ['a'];
            growing.push('b');
            return x.pass(['a']).length + 10 * x.pass(growing).length;
        }
        ",
    )
    .unwrap();
    let Some((out, _)) = run_project_with_entry(
        &project,
        "virtual-array-returns",
        r"
        System.out.println((int) nts.gen.Program.work(true));
        System.out.println((int) nts.gen.Program.work(false));
        ",
        Some("work"),
        &[],
    ) else {
        return;
    };
    assert_eq!(out, "21\n21\n");
}

fn write_foreign_array_probe(project: &Path) -> PathBuf {
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2024"},"files":["arrays.d.ts","case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("arrays.d.ts"),
        r#"
        declare module "java:probe" {
            export class ArrayProbe {
                /** @ntsJvm static probe/ArrayProbe.ints:([I)I
                 * @ntsJvmKeeps none */
                static ints(values: number[]): number;
                /** @ntsJvm static probe/ArrayProbe.longs:([J)I
                 * @ntsJvmKeeps none */
                static longs(values: number[]): number;
                /** @ntsJvm static probe/ArrayProbe.doubles:([D)I
                 * @ntsJvmKeeps none */
                static doubles(values: number[]): number;
                /** @ntsJvm static probe/ArrayProbe.objects:([Ljava/lang/Object;)I
                 * @ntsJvmKeeps none */
                static objects(values: string[]): number;
                /** @ntsJvm static probe/ArrayProbe.strings:([Ljava/lang/String;)I
                 * @ntsJvmKeeps none */
                static strings(values: string[]): number;
                /** @ntsJvm static probe/ArrayProbe.ints:([I)I
                 * @ntsJvmKeeps none */
                static intRest(...values: number[]): number;
                /** @ntsJvm static probe/ArrayProbe.doubles:([D)I
                 * @ntsJvmKeeps none */
                static doubleRest(...values: number[]): number;
                /** @ntsJvm static probe/ArrayProbe.objects:([Ljava/lang/Object;)I
                 * @ntsJvmKeeps none */
                static objectRest(...values: string[]): number;
                /** @ntsJvm static probe/ArrayProbe.bigints:([J)I
                 * @ntsJvmKeeps none */
                static bigints(...values: bigint[]): number;
                /** @ntsJvm static probe/ArrayProbe.ints:([I)I
                 * @ntsJvmKeeps none */
                static view(values: Int32Array): number;
                /** @ntsJvm static probe/ArrayProbe.retain:([D)V */
                static retain(values: number[]): void;
                /** @ntsJvm static probe/ArrayProbe.later:()V */
                static later(): void;
                /** @ntsJvm static probe/ArrayProbe.opaque:(Ljava/lang/Object;)I */
                static opaque(values: number[]): number;
                /** @ntsJvm static probe/ArrayProbe.growElement:([Ljava/lang/Object;)I */
                static growElement(values: number[][]): number;
                /** @ntsJvm static probe/ArrayProbe.nestedStrings:([[Ljava/lang/String;)I */
                static nestedStrings(values: string[][]): number;
                /** @ntsJvm static probe/ArrayProbe.nestedInts:([[I)I */
                static nestedInts(values: Int32Array[]): number;
            }
        }
        "#,
    )
    .unwrap();
    let java = project.join("ArrayProbe.java");
    std::fs::write(
        &java,
        r#"
        package probe;
        public final class ArrayProbe {
            public static int ints(int[] values) {
                return values.length == 2 && values[0] == Integer.MIN_VALUE && values[1] == 3 ? 1 : 0;
            }
            public static int longs(long[] values) {
                return values.length == 2 && values[0] == 4294967297L && values[1] == -3 ? 1 : 0;
            }
            public static int doubles(double[] values) {
                if (values.length != 2 || values[0] != 3.5 || values[1] != 5) return 0;
                values[0] = 17;
                return 1;
            }
            public static int objects(Object[] values) {
                if (values.length != 2 || !"a".equals(values[0]) || !"b".equals(values[1])) return 0;
                values[0] = "written";
                return 1;
            }
            public static int strings(String[] values) { return objects(values); }
            private static double[] retained;
            public static void retain(double[] values) { retained = values; }
            public static void later() { retained[0] = 17; }
            public static int opaque(Object values) {
                return (int) nts.rt.NtsArrayD.push((nts.rt.NtsArrayD) values, 31);
            }
            public static int growElement(Object[] values) { return opaque(values[0]); }
            public static int nestedStrings(String[][] values) { return values[0].length; }
            public static int nestedInts(int[][] values) { return values[0][0]; }
        }
        "#,
    )
    .unwrap();
    java
}

#[test]
fn foreign_array_arguments_follow_their_selected_layout() {
    let project = crate::scratch::StdScratchDir::in_std_target("foreign-array-arguments");
    let java = write_foreign_array_probe(&project);
    let source = project.join("case.ts");
    std::fs::write(
        &source,
        r#"
        import { ArrayProbe as J } from "java:probe";

        export function fixed(): string {
            const doubles = [3.5, 5], objects = ["a", "b"], strings = ["a", "b"];
            return `${J.ints([2147483648, 3])},${J.longs([4294967297, -3])},`
                + `${J.doubles(doubles)},${doubles[0]!},${J.objects(objects)},${objects[0]!},`
                + `${J.strings(strings)},${strings[0]!}`;
        }
        export function growable(): string {
            const ints = [2147483648, 3], longs = [4294967297, -3];
            const doubles = [3.5, 5], objects = ["a", "b"];
            ints.push(9); ints.pop();
            longs.push(9); longs.pop();
            doubles.push(9); doubles.pop();
            objects.push("extra"); objects.pop();
            return `${J.ints(ints)},${J.longs(longs)},${J.doubles(doubles)},${doubles[0]!},`
                + `${J.objects(objects)},${objects[0]!},${J.strings(objects)}`;
        }
        export function mixed(useGrowable: boolean): string {
            const growingInts = [2147483648, 3], growingLongs = [4294967297, -3];
            const growingDoubles = [3.5, 5];
            growingInts.push(9); growingInts.pop();
            growingLongs.push(9); growingLongs.pop();
            growingDoubles.push(9); growingDoubles.pop();
            const ints = useGrowable ? growingInts : [2147483648, 3];
            const longs = useGrowable ? growingLongs : [4294967297, -3];
            const doubles = useGrowable ? growingDoubles : [3.5, 5];
            return `${J.ints(ints)},${J.longs(longs)},${J.doubles(doubles)},${doubles[0]!}`;
        }
        export function retained(): number {
            const values = [3.5, 5];
            J.retain(values);
            J.later();
            return values.length * 100 + values[0]!;
        }
        export function opaque(): number {
            const values = [3.5, 5];
            const length = J.opaque(values);
            return length * 100 + values[2]!;
        }
        export function opaqueElement(): number {
            const values = [3.5, 5];
            const length = J.growElement([values]);
            return length * 100 + values[2]!;
        }
        export function variadic(): number {
            const ints = [2147483648, 3], objects = ["a", "b"];
            ints.push(9); ints.pop();
            objects.push("extra"); objects.pop();
            return J.intRest(2147483648, 3) + J.intRest(...ints)
                + J.doubleRest(3.5, 5) + J.objectRest(...objects)
                + J.view(new Int32Array([-2147483648, 3]));
        }
        "#,
    )
    .unwrap();
    let Some((out, _)) = run_project_with_entry(
        &project,
        "foreign-array-arguments",
        r"
        System.out.println(nts.gen.Program.fixed());
        System.out.println(nts.gen.Program.growable());
        System.out.println(nts.gen.Program.mixed(false));
        System.out.println(nts.gen.Program.mixed(true));
        System.out.println((int) nts.gen.Program.variadic());
        System.out.println((int) nts.gen.Program.retained());
        System.out.println((int) nts.gen.Program.opaque());
        System.out.println((int) nts.gen.Program.opaqueElement());
        ",
        None,
        &[&java],
    ) else {
        return;
    };
    // Java writes reach fixed arrays with matching component types, including
    // a write after the call returns. Growable arrays and a String[] crossing
    // to Object[] pass copies. Java can resize the wrapper received as Object
    // or read from the contents of an Object[] parameter.
    assert_eq!(
        out,
        "1,1,1,17,1,a,1,written\n1,1,1,3.5,1,a,1\n1,1,1,17\n1,1,1,3.5\n5\n217\n331\n331\n"
    );
}

#[test]
fn foreign_array_arguments_refuse_unsupported_components() {
    let project = crate::scratch::StdScratchDir::in_std_target("foreign-array-components");
    write_foreign_array_probe(&project);
    std::fs::write(
        project.join("case.ts"),
        r#"
        import { ArrayProbe as J } from "java:probe";
        export function bigints(): number { return J.bigints(9007199254740993n); }
        export function strings(): number { return J.nestedStrings([["okay"]]); }
        export function ints(): number { return J.nestedInts([new Int32Array([11])]); }
        "#,
    )
    .unwrap();
    let emitted = emit_project(&project, "unsupported-foreign-array-argument", None);
    assert_eq!(emitted.diagnostics.len(), 3, "{:?}", emitted.diagnostics);
    for (target, source) in [
        ("[J", "an array of a bigint"),
        ("[[Ljava/lang/String;", "an array"),
        ("[[I", "an array"),
    ] {
        assert!(
            emitted.diagnostics.iter().any(|diagnostic| {
                diagnostic.message.contains(&format!("wanting `{target}`"))
                    && diagnostic.message.contains(source)
            }),
            "{:?}",
            emitted.diagnostics,
        );
    }
}

#[test]
fn foreign_array_arguments_allow_writes_of_the_declared_java_component() {
    let project = crate::scratch::StdScratchDir::in_std_target("foreign-array-component-write");
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2024"},"files":["arrays.d.ts","case.ts"]}"#,
    )
    .unwrap();
    // Generated by `nts bind --members` for the JDK's Object[] overload.
    std::fs::write(
        project.join("arrays.d.ts"),
        r#"
        declare module "java:java.util" {
            export class Arrays {
                /** @ntsJvm static java/util/Arrays.fill:([Ljava/lang/Object;Ljava/lang/Object;)V
                 * @ntsJvmKeeps 0 1
                 */
                static fill(a0: unknown[], a1: unknown): void;
            }
        }
        "#,
    )
    .unwrap();
    std::fs::write(
        project.join("case.ts"),
        r#"
        import { Arrays } from "java:java.util";
        export function fill(): string {
            const values: unknown[] = ["original"];
            Arrays.fill(values, "written");
            const result = values[0];
            return typeof result === "string" ? result : "unexpected";
        }
        "#,
    )
    .unwrap();
    let Some((out, _)) = run_project(
        &project,
        "foreign-array-component-write",
        r#"
        System.out.println(nts.gen.Program.fill());

        // The mixed-layout entry can receive an already bare array.
        Object[] template = new Object[0];
        nts.rt.NtsValue[] narrow = {nts.rt.NtsValue.ofString("original")};
        Object[] copy = nts.rt.NtsForeign.foreignObjects(narrow, template);
        java.util.Arrays.fill(copy, "written");
        System.out.println(copy[0] + ":" + narrow[0].ref);

        Object[] exact = {"original"};
        java.util.Arrays.fill(nts.rt.NtsForeign.foreignObjects(exact, template), "written");
        System.out.println(exact[0]);
        "#,
    ) else {
        return;
    };
    assert_eq!(out, "original\nwritten:original\nwritten\n");
}

#[test]
fn foreign_reference_arrays_check_covariant_storage_and_keep_unrelated_results_opaque() {
    let project = crate::scratch::StdScratchDir::in_std_target("foreign-array-reference-alias");
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2024"},"files":["arrays.d.ts","case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("arrays.d.ts"),
        r#"
        declare module "java:probe" {
            export class Base {
                /** @ntsJvm special probe/Base.<init>:()V */
                constructor();
            }
            export class Child extends Base {
                /** @ntsJvm special probe/Child.<init>:()V */
                constructor();
            }
            export class Probe {
                /** @ntsJvm static probe/Probe.writeBase:([Lprobe/Base;)V */
                static writeBase(values: Base[]): void;
                /** @ntsJvm static probe/Probe.isChild:(Lprobe/Base;)Z */
                static isChild(value: Base): boolean;
                /** @ntsJvm static probe/Probe.writeReturn:([Ljava/lang/String;)[Z */
                static writeReturn(values: string[]): boolean[] | null;
                /** @ntsJvm static probe/Probe.writeVoid:([Ljava/lang/String;)V */
                static writeVoid(values: string[]): void;
            }
        }
        "#,
    )
    .unwrap();
    let base = project.join("Base.java");
    let child = project.join("Child.java");
    let probe = project.join("Probe.java");
    std::fs::write(&base, "package probe; public class Base {}").unwrap();
    std::fs::write(&child, "package probe; public class Child extends Base {}").unwrap();
    std::fs::write(
        &probe,
        r#"
        package probe;
        public final class Probe {
            public static void writeBase(Base[] values) { values[0] = new Base(); }
            public static boolean isChild(Base value) { return value instanceof Child; }
            public static boolean[] writeReturn(String[] values) {
                writeVoid(values);
                return new boolean[]{true};
            }
            public static void writeVoid(String[] values) { values[0] = "written"; }
        }
        "#,
    )
    .unwrap();
    std::fs::write(
        project.join("case.ts"),
        r#"
        import { Probe, Base, Child } from "java:probe";
        function writeThrough(values: Base[]): string {
            Probe.writeBase(values);
            return Probe.isChild(values[0]!) ? "child" : "base";
        }
        export function exact(): string {
            const values: Base[] = [new Child()];
            return writeThrough(values);
        }
        export function covariant(): string {
            const values = [new Child()];
            return writeThrough(values);
        }
        export function writeReturn(): string {
            const values = ["original"];
            Probe.writeReturn(values);
            return values[0]!;
        }
        export function writeVoid(): string {
            const values = ["original"];
            Probe.writeVoid(values);
            return values[0]!;
        }
        "#,
    )
    .unwrap();
    let Some((out, _)) = run_project_with_entry(
        &project,
        "foreign-array-reference-alias",
        r"
        System.out.println(nts.gen.Program.exact());
        System.out.println(nts.gen.Program.covariant());
        System.out.println(nts.gen.Program.writeReturn());
        System.out.println(nts.gen.Program.writeVoid());
        ",
        None,
        &[&base, &child, &probe],
    ) else {
        return;
    };
    assert_eq!(out, "base\nchild\nwritten\nwritten\n");
}

#[test]
fn foreign_array_results_preserve_fixed_input_writes() {
    let project = crate::scratch::StdScratchDir::in_std_target("foreign-array-result-reach");
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2024"},"files":["arrays.d.ts","case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("arrays.d.ts"),
        r#"
        declare module "java:probe" {
            export class Probe {
                /** @ntsJvm static probe/Probe.writeReturningStrings:([Z)[Ljava/lang/String; */
                static writeReturningStrings(xs: boolean[]): string[] | null;
                /** @ntsJvm static probe/Probe.writeBooleans:([Z)V */
                static writeBooleans(xs: boolean[]): void;
                /** @ntsJvm static probe/Probe.writeReturningInts:([Ljava/lang/String;)[[I */
                static writeReturningInts(xs: string[]): Int32Array[] | null;
                /** @ntsJvm static probe/Probe.writeStrings:([Ljava/lang/String;)V */
                static writeStrings(xs: string[]): void;
                /** @ntsJvm static probe/Probe.writeReturningInput:([Z)[Z */
                static writeReturningInput(xs: boolean[]): boolean[] | null;
                /** @ntsJvm static probe/Probe.writeReturningObjects:([Z)[[Ljava/lang/Object; */
                static writeReturningObjects(xs: boolean[]): unknown[][] | null;
            }
        }
        "#,
    )
    .unwrap();
    let probe = project.join("Probe.java");
    std::fs::write(
        &probe,
        r#"
        package probe;
        public class Probe {
            public static String[] writeReturningStrings(boolean[] xs) {
                writeBooleans(xs);
                return new String[]{"result"};
            }
            public static int[][] writeReturningInts(String[] xs) {
                writeStrings(xs);
                return new int[][]{{7}};
            }
            public static boolean[] writeReturningInput(boolean[] xs) {
                writeBooleans(xs);
                return xs;
            }
            public static Object[][] writeReturningObjects(boolean[] xs) {
                writeBooleans(xs);
                return new Object[][]{{xs}};
            }
            public static void writeBooleans(boolean[] xs) { xs[0] = true; }
            public static void writeStrings(String[] xs) { xs[0] = "written"; }
        }
        "#,
    )
    .unwrap();
    std::fs::write(
        project.join("case.ts"),
        r#"
        import { Probe } from "java:probe";
        export function returnStrings(): boolean {
            const xs = [false];
            Probe.writeReturningStrings(xs);
            return xs[0]!;
        }
        export function returnInts(): string {
            const xs = ["original"];
            Probe.writeReturningInts(xs);
            return xs[0]!;
        }
        export function voidResults(): string {
            const booleans = [false];
            const strings = ["original"];
            Probe.writeBooleans(booleans);
            Probe.writeStrings(strings);
            return `${booleans[0]!}:${strings[0]!}`;
        }
        // A TypeScript array passed to Java shares its elements, so Java's
        // writes are visible even when the result can reach the input: the
        // runtime detaches an adopted result at its first shape change, so no
        // compile-time proof that the result is disjoint is needed. Before
        // that rule the input was copied here and this read false:false.
        export function reachableResults(): string {
            const direct = [false];
            const nested = [false];
            Probe.writeReturningInput(direct);
            Probe.writeReturningObjects(nested);
            return `${direct[0]!}:${nested[0]!}`;
        }
        "#,
    )
    .unwrap();
    let Some((out, _)) = run_project_with_entry(
        &project,
        "foreign-array-result-reach",
        r"
        System.out.println(nts.gen.Program.returnStrings());
        System.out.println(nts.gen.Program.returnInts());
        System.out.println(nts.gen.Program.voidResults());
        System.out.println(nts.gen.Program.reachableResults());
        ",
        None,
        &[&probe],
    ) else {
        return;
    };
    assert_eq!(out, "true\nwritten\ntrue:written\ntrue:true\n");
}

#[test]
fn foreign_string_array_writes_are_visible_for_covariant_results() {
    let project = crate::scratch::StdScratchDir::in_std_target("foreign-array-result-components");
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2024"},"files":["arrays.d.ts","case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("arrays.d.ts"),
        r#"
        declare module "java:probe" {
            export class Probe {
                /** @ntsJvm static probe/Probe.unrelated:([Ljava/lang/String;)[Lprobe/Probe$Result; */
                static unrelated(xs: string[]): Probe.Result[] | null;
                /** @ntsJvm static probe/Probe.write:([Ljava/lang/String;)V */
                static write(xs: string[]): void;
                /** @ntsJvm static probe/Probe.covariant:([Ljava/lang/String;)[Ljava/lang/CharSequence; */
                static covariant(xs: string[]): string[] | null;
            }
            export namespace Probe {
                export class Result {
                    /** @ntsJvm special probe/Probe$Result.<init>:()V */
                    constructor();
                }
            }
        }
        "#,
    )
    .unwrap();
    let probe = project.join("Probe.java");
    std::fs::write(
        &probe,
        r#"
        package probe;
        public class Probe {
            public static final class Result {}
            public static Result[] unrelated(String[] xs) {
                write(xs);
                return new Result[]{new Result()};
            }
            public static void write(String[] xs) { xs[0] = "written"; }
            public static CharSequence[] covariant(String[] xs) {
                write(xs);
                return xs;
            }
        }
        "#,
    )
    .unwrap();
    std::fs::write(
        project.join("case.ts"),
        r#"
        import { Probe } from "java:probe";
        export function unrelated(): string {
            const xs = ["original"];
            const result = Probe.unrelated(xs)!;
            return xs[0]! + ":" + result.length;
        }
        export function control(): string {
            const xs = ["original"];
            Probe.write(xs);
            return xs[0]! + ":1";
        }
        export function covariant(): string {
            const xs = ["original"];
            const result = Probe.covariant(xs)!;
            return xs[0]! + ":" + result.length;
        }
        "#,
    )
    .unwrap();
    let Some((out, _)) = run_project_with_entry(
        &project,
        "foreign-array-result-components",
        r"
        System.out.println(nts.gen.Program.unrelated());
        System.out.println(nts.gen.Program.control());
        System.out.println(nts.gen.Program.covariant());
        ",
        None,
        &[&probe],
    ) else {
        return;
    };
    // The covariant result can share the input. The input shares its elements
    // with Java, so it also shows Java's write; it read `original:1` while a
    // compile-time disjointness proof copied any input a result could reach.
    assert_eq!(out, "written:1\nwritten:1\nwritten:1\n");
}

/// The Java side of the adopted-array probes: an alias that can return the
/// input, and arrays Java keeps a reference to after handing them over.
fn adopted_array_probe(name: &str, case: &str, entry: &str) -> Option<String> {
    let project = crate::scratch::StdScratchDir::in_std_target(name);
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2024"},"files":["arrays.d.ts","case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("arrays.d.ts"),
        r#"
        declare module "java:probe" {
            export class Probe {
                /** @ntsJvm static probe/Probe.alias:([Ljava/lang/String;Z)[Lprobe/Probe$Result; */
                static alias(xs: string[], clone: boolean): Probe.Result[] | null;
                /** @ntsJvm static probe/Probe.open:()[Ljava/lang/String; */
                static open(): string[] | null;
                /** @ntsJvm static probe/Probe.numbers:()[D */
                static numbers(): number[] | null;
                /** @ntsJvm static probe/Probe.numbersText:()Ljava/lang/String; */
                static numbersText(): string;
                /** @ntsJvm static probe/Probe.write:()V */
                static write(): void;
                /** @ntsJvm static probe/Probe.read:()Ljava/lang/String; */
                static read(): string;
            }
            export namespace Probe {
                export class Result {
                    /** @ntsJvm virtual probe/Probe$Result.get:()[Ljava/lang/String; */
                    get(): string[] | null;
                }
            }
        }
        "#,
    )
    .unwrap();
    let probe = project.join("Probe.java");
    std::fs::write(
        &probe,
        r#"
        package probe;
        public class Probe {
            public static final class Result {
                private final String[] xs;
                Result(String[] xs) { this.xs = xs; }
                public String[] get() { return xs; }
            }
            public static Result[] alias(String[] xs, boolean clone) {
                xs[0] = "written";
                return new Result[]{new Result(clone ? xs.clone() : xs)};
            }
            private static String[] held;
            public static String[] open() { return held = new String[]{"before", "tail"}; }
            private static double[] numbers;
            public static double[] numbers() { return numbers = new double[]{1, 2, 3, 4}; }
            public static String numbersText() {
                StringBuilder out = new StringBuilder();
                for (double n : numbers) out.append(out.length() == 0 ? "" : ",").append((int) n);
                return out.toString();
            }
            public static void write() { held[0] = "java"; }
            public static String read() { return held[0] + ":" + held.length; }
        }
        "#,
    )
    .unwrap();
    std::fs::write(project.join("case.ts"), case).unwrap();
    run_project_with_entry(&project, name, entry, None, &[&probe]).map(|(out, _)| out)
}

#[test]
fn foreign_array_results_share_elements_until_a_shape_change() {
    let Some(out) = adopted_array_probe(
        "foreign-array-shape-change",
        r#"
        import { Probe } from "java:probe";
        // Both arms read 7: Java writes "written" and pop detaches before clearing.
        export function throughResult(clone: boolean): number {
            const xs = ["original"];
            Probe.alias(xs, clone)![0]!.get()!.pop();
            return xs[0]!.length;
        }
        // before:1:java:2: the old backing keeps its length and Java writes there only.
        export function javaWritesAfterPop(): string {
            const xs = Probe.open()!;
            xs.pop();
            Probe.write();
            return `${xs[0]!}:${xs.length}:${Probe.read()}`;
        }
        // local:1:before:2: Java still sees its original element after TypeScript shrinks.
        export function typeScriptWritesAfterTruncation(): string {
            const xs = Probe.open()!;
            xs.length = 1;
            xs[0] = "local";
            return `${xs[0]!}:${xs.length}:${Probe.read()}`;
        }
        "#,
        r"
        System.out.println(nts.gen.Program.throughResult(false));
        System.out.println(nts.gen.Program.throughResult(true));
        System.out.println(nts.gen.Program.javaWritesAfterPop());
        System.out.println(nts.gen.Program.typeScriptWritesAfterTruncation());
        ",
    ) else {
        return;
    };
    assert_eq!(out, "7.0\n7.0\nbefore:1:java:2\nlocal:1:before:2\n");
}

/// A `split` whose result can shrink answers a wrapper that owns its fresh
/// parts (`strSplitArray`), not one adopting them as a foreign array, which
/// would copy every line at the first `pop`. The runtime's own tests check
/// that the storage is kept across the pop; a fixed split stays bare.
#[test]
fn a_shrinking_split_owns_its_parts() {
    let project = crate::scratch::StdScratchDir::in_std_target("split-owns-its-parts");
    std::fs::write(
        project.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ES2024"},"files":["case.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("case.ts"),
        r#"
        export function lines(text: string): string {
            const parts = text.split("\n");
            parts.pop();
            parts[0] = parts[0]! + "!";
            return `${parts.length}:${parts.join(",")}`;
        }
        export function fields(text: string): string {
            const parts = text.split(",");
            return `${parts.length}:${parts[1]!}`;
        }
        "#,
    )
    .unwrap();
    let Some((out, classes)) = run_project(
        &project,
        "split-owns-its-parts",
        r#"
        System.out.println(nts.gen.Program.lines("a\nb\nc\n"));
        System.out.println(nts.gen.Program.fields("x,y"));
        "#,
    ) else {
        return;
    };
    assert_eq!(out, "3:a!,b,c\n2:y\n");
    assert!(
        names(&classes, "strSplitArray"),
        "the shrinking split answers an owned wrapper"
    );
}

/// A shape change on a shared backing replaces `items`, which only growth
/// did before: element reads and writes later in the same loop must reach
/// the wrapper's new storage.
#[test]
fn adopted_array_loops_see_their_writes_across_a_detaching_shape_change() {
    let Some(out) = adopted_array_probe(
        "foreign-array-shape-change-loop",
        r#"
        import { Probe } from "java:probe";
        // 80:1:5:10,2,3,4: the first write is shared, the shift detaches, and
        // every later read in the loop sees TypeScript's own later writes.
        export function loopAcrossShift(): string {
            const xs = Probe.numbers()!;
            let seen = 0;
            for (let i = 0; i < 3; i++) {
                xs[0] = xs[0]! * 10;
                seen += xs[0]!;
                xs.shift();
                xs[0] = xs[0]! + 1;
            }
            return `${seen}:${xs.length}:${xs[0]!}:${Probe.numbersText()}`;
        }
        // tailw+:before+:2: as above with pop, on a reference array.
        export function loopAcrossPop(): string {
            const xs = Probe.open()!;
            let seen = "";
            while (xs.length > 0) {
                xs[0] = xs[0]! + "+";
                seen += xs[xs.length - 1]!;
                xs.pop();
                if (xs.length > 0) xs[xs.length - 1] = "w";
            }
            return `${seen}:${Probe.read()}`;
        }
        "#,
        r"
        System.out.println(nts.gen.Program.loopAcrossShift());
        System.out.println(nts.gen.Program.loopAcrossPop());
        ",
    ) else {
        return;
    };
    assert_eq!(out, "80:1:5:10,2,3,4\ntailw+:before+:2\n");
}

/// A program ships the normalization classes its own classes name, and the
/// Unicode notice with them: none for one that never normalizes, the canonical
/// group for one that normalizes only to NFC and NFD, and both groups for one
/// that also chooses a form at run time.
#[test]
fn a_program_ships_the_normalization_it_names() {
    use nts_codegen_jvm::program_runtime::{Normalization, UNICODE_NOTICE, normalization};

    for (example, level) in [
        ("hello", Normalization::None),
        ("normalize-canonical", Normalization::Canonical),
        ("normalize-forms", Normalization::Compatibility),
    ] {
        let emitted = emit_project(
            &repository().join("tests/programs").join(example),
            example,
            None,
        );
        assert_eq!(normalization(&emitted), level, "{example}");
        let runtime = nts_codegen_jvm::program_runtime(&emitted);
        let notices: Vec<_> = runtime.notices.iter().map(|(path, _)| *path).collect();
        if level == Normalization::None {
            assert!(notices.is_empty(), "{example}: {notices:?}");
            assert!(
                runtime.jar.len() < nts_codegen_jvm::RUNTIME_JAR.len(),
                "{example} ships the whole runtime"
            );
        } else {
            assert_eq!(notices, [UNICODE_NOTICE], "{example}");
        }
    }
}
