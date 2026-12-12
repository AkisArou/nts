//! A class holding a `RegExp` is written on the JVM, and a body that tests one
//! declines into a stub its callers link to.
//!
//! The JVM runs no compiled matcher yet (`OpKind::RegExpMatcher` is C's and
//! LLVM's), so `matches` below declines. Before `RegExp` had a JVM class, the
//! field made `Holder` a class this backend could not write, and the decline's
//! stub was skipped because its descriptor named that unwritten class: every
//! caller kept a reference to `Program.Holder$matches` that nothing held, and
//! anything naming `Holder` failed with `NoClassDefFoundError` (runtime/node's
//! glob matcher and web-platform's URL pattern components, ea2bf6bb).
//! The control differs only in the field's type.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::scratch;
use nts_frontend_ts::Frontend;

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
    for class in &emitted.classes {
        let path = dir.join(class.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &class.bytes).unwrap();
    }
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

/// Every generated class some written class names is written; the program
/// class declares `Holder#matches`'s implementation with a `Holder` receiver,
/// a string and a boolean answer; `ask` calls exactly that method; and its
/// body refuses at run time exactly when `refuses` says the backend declined it.
fn assert_linked(
    name: &str,
    program: &nts_core::hir::Program,
    emitted: &nts_codegen_jvm::Emitted,
    refuses: bool,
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
    assert_eq!(
        body.contains("nts/rt/NtsRuntime.refused:"),
        refuses,
        "`{implementation}` should {}refuse at run time:\n{body}",
        if refuses { "" } else { "not " }
    );
}

#[test]
fn a_class_holding_a_regexp_is_written_and_its_declined_method_keeps_a_stub() {
    let (program, emitted) = emitted("jvm-regexp-storage", SUBJECT);
    assert_linked("jvm-regexp-storage-classes", &program, &emitted, true);
    // The decline names what the JVM lacks, and nothing else is refused.
    assert!(
        emitted
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("nts_regexp_test")),
        "{:?}",
        emitted.diagnostics
    );
    assert!(
        emitted
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.message.contains("nts_regexp_")),
        "{:?}",
        emitted.diagnostics
    );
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
}

/// A literal's matcher is the operation the JVM lacks, and the decline names
/// it. Slot assignment once refused its descriptor result first, as "a value
/// of unrepresentable type: a native pointer to void", which named no `RegExp`
/// at all (`tests/programs/regexp-literal-test`).
#[test]
fn a_regexp_literal_declines_by_its_matcher() {
    let (_, emitted) = emitted(
        "jvm-regexp-literal",
        "export function doubled(value: string): boolean { return /a{2}/.test(value); }\n",
    );
    assert!(
        emitted
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "NTS4001"
                && diagnostic.message.contains("`RegExpMatcher`")
                && diagnostic.message.contains("`doubled`")),
        "{:?}",
        emitted.diagnostics
    );
    assert!(
        emitted
            .diagnostics
            .iter()
            .all(|diagnostic| !diagnostic.message.contains("unrepresentable type")),
        "{:?}",
        emitted.diagnostics
    );
}
