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
use nts_frontend_ts::Frontend;
use std::path::{Path, PathBuf};

use crate::common;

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
    run_project_with_entry(project, example, body, None)
}

fn run_project_with_entry(
    project: &Path,
    example: &str,
    body: &str,
    entry: Option<&str>,
) -> Option<(String, Vec<Vec<u8>>)> {
    let (Some(javac), Some(java)) = (tool("javac"), tool("java")) else {
        eprintln!("SKIP execute/{example}: no JDK");
        return None;
    };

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

    // Prepared as this lane ships (`common::prepare`): the host's collector
    // owns these objects, so preparation counts nothing, and a `Retain` the
    // middle end emits regardless -- `hir::suspend`'s -- is dropped with its
    // `Release`.
    let prepared = if let Some(entry) = entry {
        use nts_core::hir::{EntryUnwind, Options, backend::Backend, reachable::Roots};
        nts_core::hir::prepare_with(
            &snapshot,
            &Options {
                provider: nts_codegen_common::provider::host_gc("jvm", false).unwrap(),
                roots: Roots::Entry(&[entry.to_owned()]),
                ..Options::new(Backend::Jvm, EntryUnwind::Terminal)
            },
        )
    } else {
        common::prepare(&snapshot)
    }
    .expect("prepared HIR should verify");

    let emitted = nts_codegen_jvm::emit(&prepared.program);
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
    let jar = dir.join(nts_codegen_jvm::RUNTIME_JAR_NAME);
    std::fs::write(&jar, nts_codegen_jvm::runtime_jar().as_ref()).expect("write the jar");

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
    ) else {
        return;
    };
    assert_eq!(out, "21\n21\n");
}
