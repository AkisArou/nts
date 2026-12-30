//! A `RegExp` field and its methods use JVM storage through construction and calls.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::scratch;
use nts_frontend_ts::Frontend;
use std::path::Path;

const SUBJECT: &str = "export class Holder {\n\
       readonly pattern: RegExp;\n\
       constructor(pattern: RegExp) { this.pattern = pattern; }\n\
       matches(value: string): boolean { return this.pattern.test(value); }\n\
     }\n\
     export function make(pattern: RegExp): Holder { return new Holder(pattern); }\n\
     export function ask(holder: Holder, value: string): boolean { return holder.matches(value); }\n";

const CONTROL: &str = "export class Holder {\n\
       readonly pattern: string;\n\
       constructor(pattern: string) { this.pattern = pattern; }\n\
       matches(value: string): boolean { return this.pattern === value; }\n\
     }\n\
     export function make(pattern: string): Holder { return new Holder(pattern); }\n\
     export function ask(holder: Holder, value: string): boolean { return holder.matches(value); }\n";

/// What `emit-jvm` writes for `source`, and the diagnostics it reports.
fn emitted(name: &str, source: &str) -> (nts_core::hir::Program, nts_codegen_jvm::Emitted) {
    let dir = scratch::ScratchDir::in_target(name);
    let config = dir.join("subject.tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"esnext","strict":true,"noEmit":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), source).unwrap();
    let snapshot = Frontend::new(&*dir)
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let prepared = common::prepare(&snapshot).unwrap();
    assert!(
        prepared.diagnostics.is_empty(),
        "{:?}",
        prepared.diagnostics
    );
    let emitted = nts_codegen_jvm::emit(&prepared.program);
    (prepared.program, emitted)
}

/// The program class as `javap -c -p` lists it, or `None` with no JDK.
fn program_listing(name: &str, emitted: &nts_codegen_jvm::Emitted) -> Option<String> {
    let Some(disassembler) = common::tool("javap") else {
        eprintln!("SKIP {name}: no JDK, so javap has not been asked");
        return None;
    };
    let dir = scratch::StdScratchDir::in_std_target(name);
    write_classes(&dir, emitted);
    let listed = nts_codegen_jvm::toolchain::command(&disassembler)
        .args(["-c", "-p", "-cp"])
        .arg(&*dir)
        .arg("nts.gen.Program")
        .output()
        .unwrap();
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    // Quoting is javap's presentation; the names compared are the emitter's.
    Some(String::from_utf8_lossy(&listed.stdout).replace('"', ""))
}

fn write_classes(dir: &Path, emitted: &nts_codegen_jvm::Emitted) {
    for class in &emitted.classes {
        let path = dir.join(class.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, &class.bytes).unwrap();
    }
}

/// Every generated class some written class names is written; the program
/// class declares `Holder#matches`'s implementation with a `Holder` receiver,
/// a string and a boolean answer; `ask` calls exactly that method; and its
/// body calls the generated matcher runtime only for the `RegExp` field.
fn assert_linked(
    name: &str,
    program: &nts_core::hir::Program,
    emitted: &nts_codegen_jvm::Emitted,
    regexp: bool,
) {
    let written: Vec<&str> = emitted
        .classes
        .iter()
        .map(|class| class.binary_name.as_str())
        .collect();
    let holder = written
        .iter()
        .find(|name| name.ends_with("/Holder"))
        .unwrap_or_else(|| {
            panic!(
                "`Holder` is not written: {written:?}; {:?}",
                emitted.diagnostics
            )
        });
    for class in &emitted.classes {
        for named in nts_jvm_emitter::read::class_references(&class.bytes).unwrap() {
            assert!(
                !named.starts_with("nts/gen/") || written.contains(&named.as_str()),
                "{} names `{named}`, which is not written; {:?}",
                class.binary_name,
                emitted.diagnostics
            );
        }
    }
    let implementation = common::implementation_name(program, "Holder#matches");
    let declared: Vec<_> = emitted
        .classes
        .iter()
        .filter(|class| class.binary_name.ends_with("/Program"))
        .flat_map(|class| {
            nts_jvm_emitter::read::class_file(&class.bytes)
                .unwrap()
                .methods
        })
        .filter(|method| method.name == implementation)
        .map(|method| method.descriptor)
        .collect();
    let descriptor = format!("(L{holder};Ljava/lang/String;)Z");
    assert_eq!(
        declared,
        std::slice::from_ref(&descriptor),
        "`{implementation}`, which `ask` calls, is not declared once as {descriptor}; {:?}",
        emitted.diagnostics
    );
    let Some(listing) = program_listing(name, emitted) else {
        return;
    };
    let ask = common::method_listing(&listing, &common::implementation_name(program, "ask"));
    let target = format!("{implementation}:{descriptor}");
    assert!(
        ask.lines()
            .any(|line| line.contains("invoke") && line.contains(&target)),
        "`ask` does not call {target}:\n{ask}"
    );
    let body = common::method_listing(&listing, &implementation);
    assert_eq!(body.contains("nts/rt/NtsRegExp.test:"), regexp, "{body}");
    assert!(!body.contains("nts/rt/NtsRuntime.refused:"), "{body}");
}

#[test]
fn a_class_holding_a_regexp_is_written_and_links() {
    let (program, emitted) = emitted("jvm-regexp-storage", SUBJECT);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    assert_linked("jvm-regexp-storage-classes", &program, &emitted, true);
}

#[test]
fn the_same_class_holding_a_string_is_written_and_links() {
    let (program, emitted) = emitted("jvm-regexp-storage-control", CONTROL);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    assert_linked(
        "jvm-regexp-storage-control-classes",
        &program,
        &emitted,
        false,
    );
    assert!(
        !emitted
            .classes
            .iter()
            .any(|class| class.binary_name.contains("/regexp/"))
    );
}

#[test]
fn equal_regexp_literals_share_one_generated_matcher() {
    let (_, emitted) = emitted(
        "jvm-regexp-literal",
        "export function first(value: string): boolean { return /a{2}/.test(value); }\n\
         export function second(value: string): boolean { return /a{2}/.test(value); }\n",
    );
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    let matchers: Vec<_> = emitted
        .classes
        .iter()
        .filter(|class| class.binary_name.starts_with("nts/gen/regexp/Matcher"))
        .collect();
    assert_eq!(matchers.len(), 1);
    let class = nts_jvm_emitter::read::class_file(&matchers[0].bytes).unwrap();
    assert!(class.methods.iter().any(|method| {
        method.name == "search" && method.descriptor == "(Ljava/lang/String;I)I"
    }));
}

#[test]
fn regexp_matcher_classes_are_in_the_producer_inventory() {
    let (_, emitted) = emitted(
        "jvm-regexp-inventory",
        "export function accepts(value: string): boolean { return /abc/.test(value); }\n",
    );
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
    assert!(
        emitted
            .classes
            .iter()
            .any(|class| class.binary_name.contains("/regexp/Matcher")),
        "the verifier must receive a generated matcher class"
    );
    let Some(java) = common::tool("java") else {
        eprintln!("SKIP regexp_matcher_classes_are_in_the_producer_inventory: no JDK");
        return;
    };
    let dir = scratch::StdScratchDir::in_std_target("jvm-regexp-inventory-classes");
    write_classes(&dir, &emitted);
    let jar = dir.join("nts-runtime.jar");
    std::fs::write(&jar, nts_codegen_jvm::program_runtime(&emitted).jar).unwrap();
    let class_path = std::env::join_paths([&*dir, &jar]).unwrap();
    let output = nts_codegen_jvm::toolchain::command(java)
        .args(["-Xverify:all", "-cp"])
        .arg(class_path)
        .arg(crate::repo_input::file(
            "tooling/conformance/JvmVerify.java",
        ))
        .arg(&*dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let listing = String::from_utf8(output.stdout).unwrap();
    let count = emitted.classes.len();
    assert!(
        listing.contains(&format!("VERIFIED {count} OF {count}")),
        "{listing}"
    );
    assert!(!listing.contains("UNPAIRED"), "{listing}");
}

#[test]
fn supplementary_regexp_sets_can_exceed_one_classfile_constant() {
    let Some(java) = common::tool("java") else {
        eprintln!("SKIP supplementary_regexp_sets_can_exceed_one_classfile_constant: no JDK");
        return;
    };
    let pattern = |count| -> String {
        (0..count)
            .map(|index| char::from_u32(0x10000 + 2 * index).unwrap())
            .collect()
    };
    let source = format!(
        "export function small(s: string): boolean {{ return /^[{}]$/u.test(s); }}\n\
         export function huge(s: string): boolean {{ return /^[{}]$/u.test(s); }}",
        pattern(8000),
        pattern(9000),
    );
    let (_, emitted) = emitted("jvm-large-regexp-set", &source);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    let dir = scratch::StdScratchDir::in_std_target("jvm-large-regexp-set-classes");
    write_classes(&dir, &emitted);
    let jar = dir.join("nts-runtime.jar");
    std::fs::write(&jar, nts_codegen_jvm::program_runtime(&emitted).jar).unwrap();
    let driver = dir.join("CheckLargeRegExp.java");
    std::fs::write(
        &driver,
        "import nts.gen.Program;
         class CheckLargeRegExp {
             public static void main(String[] args) {
                 for (int point : new int[] {0x10000, 0x10001, 0x12aaa, 0x12aab,
                                            0x13e80, 0x1464e, 0x1464f}) {
                     String text = new String(Character.toChars(point));
                     System.out.println(Program.small(text) + \" \" + Program.huge(text));
                 }
             }
         }",
    )
    .unwrap();
    let class_path = std::env::join_paths([&*dir, &jar]).unwrap();
    let output = nts_codegen_jvm::toolchain::command(java)
        .args(["-Xverify:all", "-cp"])
        .arg(class_path)
        .arg(driver)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "true true\nfalse false\ntrue true\nfalse false\nfalse true\nfalse true\nfalse false\n"
    );
}
