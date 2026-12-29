//! A program built for a string limit, on both native backends.
//!
//! The over-long string fixture's cases, built for a limit of kilobytes
//! (`string_limit_escapes`), throw node's `RangeError` at each escape of a
//! refused string, the cases that build onto a builder included, with the
//! runtime compiled for the same limit (`-DNTS_STRING_LIMIT`). A program
//! built for one limit cannot link against a runtime compiled for another
//! (`NTS_STRING_LIMIT_IS`), and a program built by default names the
//! language's limit.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime_objects::RuntimeObjects as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use nts_core::hir::{self, string_limit::StringLimit};
use nts_frontend_ts::Frontend;

use crate::string_limit_escapes::{self, EXPECTED, LIMIT};

const DRIVER: &str = r#"#include <stdio.h>
#include "nts_runtime.h"
NtsString *escapes(void);
void module__init(void);
int main(void) {
  module__init();
  NtsString *lines = escapes();
  const char *text = nts_string_to_cstring(lines);
  fputs(text, stdout);
  nts_cstring_release(lines, text);
  return 0;
}
"#;

/// The C and LLVM IR of `source` built for `limit`, written into `dir` with
/// the runtime's sources; answers the runtime's compiled sources.
fn emit(dir: &Path, source: &str, limit: StringLimit) -> Option<Vec<PathBuf>> {
    if Command::new("clang").arg("--version").output().is_err() {
        eprintln!("SKIP: clang is not on PATH");
        return None;
    }
    let tsconfig = string_limit_escapes::write_project(dir, source);
    let snapshot = Frontend::new(tsconfig.parent().expect("the project directory"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    assert!(!snapshot.has_errors(), "the program should typecheck");
    let options = hir::Options {
        string_limit: limit,
        ..hir::Options::new(hir::backend::Backend::Llvm, hir::EntryUnwind::Terminal)
    };
    let prepared = hir::prepare_with(&snapshot, &options).expect("prepared HIR should verify");
    assert_eq!(prepared.program.string_limit, limit);
    let llvm = nts_codegen_llvm::emit(&prepared.program, nts_codegen_llvm::Platform::SYSV_X86_64);
    assert!(llvm.diagnostics.is_empty(), "{:?}", llvm.diagnostics);
    std::fs::write(dir.join("program.ll"), &llvm.text).unwrap();
    let c = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
    assert!(c.diagnostics.is_empty(), "{:?}", c.diagnostics);
    std::fs::write(dir.join("program.c"), c.writer.text()).unwrap();
    std::fs::write(dir.join("drive.c"), DRIVER).unwrap();
    let mut runtime = Vec::new();
    for file in nts_codegen_c::support_files(c.unicode_needs()) {
        let written = file.write(dir).unwrap();
        if file.compiled {
            runtime.push(written);
        }
    }
    Some(runtime)
}

/// `clang` over `inputs` with `flags`, answering its failure's `stderr`.
fn clang(dir: &Path, flags: &[&str], inputs: &[PathBuf], out: &str) -> Result<PathBuf, String> {
    let output = dir.join(out);
    let result = Command::new("clang")
        .args(["-w", "-O1"])
        .args(flags)
        .arg("-I")
        .arg(dir)
        .args(inputs)
        .arg("-lm")
        .arg("-o")
        .arg(&output)
        .output_with_runtime_objects()
        .unwrap();
    if result.status.success() {
        Ok(output)
    } else {
        Err(String::from_utf8_lossy(&result.stderr).into_owned())
    }
}

/// The IR's object, compiled alone.
fn ir_object(dir: &Path) -> PathBuf {
    clang(
        dir,
        &["-x", "ir", "-c"],
        &[dir.join("program.ll")],
        "program.o",
    )
    .expect("clang should compile the emitted IR")
}

fn run(binary: &Path) -> String {
    let output = Command::new(binary).output().unwrap();
    assert!(
        output.status.success(),
        "{}: {:?}: {}\n{}",
        binary.display(),
        output.status,
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn each_escape_of_a_refused_string_throws_at_a_small_limit_on_both_native_backends() {
    let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-llvm-string-limit-escapes");
    let limit = StringLimit::new(LIMIT);
    let Some(runtime) = emit(&dir, &string_limit_escapes::source(), limit) else {
        return;
    };
    let define = format!("-DNTS_STRING_LIMIT={LIMIT}");
    let mut c = vec![dir.join("program.c"), dir.join("drive.c")];
    c.extend(runtime.iter().cloned());
    let c = clang(&dir, &[&define], &c, "run_c").expect("the C builds");
    let mut llvm = vec![ir_object(&dir), dir.join("drive.c")];
    llvm.extend(runtime.iter().cloned());
    let llvm = clang(&dir, &[&define], &llvm, "run_llvm").expect("the IR links");
    assert_eq!(run(&c), EXPECTED, "C");
    assert_eq!(run(&llvm), EXPECTED, "LLVM");
}

/// A program that builds a string the runtime could refuse: a concatenation of
/// two strings whose lengths lowering does not know.
const BUILDS_A_STRING: &str = "const parts: string[] = [\"no\", \"ne\"];\n\
     export function escapes(): string { return parts[0] + parts[1]; }\n";

/// Built for a small limit, a program links only against a runtime compiled
/// for it: the C unit's own header is checked when it compiles, and the
/// runtime's refused string is named by its limit, which both backends'
/// programs reference. The control links the same program against the
/// runtime compiled for its limit.
#[test]
fn a_program_built_for_one_limit_does_not_link_against_a_runtime_for_another() {
    let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-llvm-string-limit-link");
    let Some(runtime) = emit(&dir, BUILDS_A_STRING, StringLimit::new(LIMIT)) else {
        return;
    };
    let define = format!("-DNTS_STRING_LIMIT={LIMIT}");
    let compile = |flags: &[&str], inputs: &[PathBuf], out: &str| {
        let mut flags = flags.to_vec();
        flags.push("-c");
        inputs
            .iter()
            .enumerate()
            .map(|(at, input)| {
                clang(
                    &dir,
                    &flags,
                    std::slice::from_ref(input),
                    &format!("{out}{at}.o"),
                )
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let default_runtime = compile(&[], &runtime, "default").expect("the runtime compiles");
    let own_runtime = compile(&[&define], &runtime, "own").expect("the runtime compiles");
    let program = compile(&[&define], &[dir.join("program.c")], "program").unwrap();
    let drive = compile(&[&define], &[dir.join("drive.c")], "drive").unwrap();

    let header = compile(&[], &[dir.join("program.c")], "unchecked")
        .expect_err("the unit's header is for another limit");
    assert!(header.contains("another string limit"), "{header}");
    for (name, object) in [("C", program[0].clone()), ("LLVM", ir_object(&dir))] {
        let mut inputs = vec![object.clone(), drive[0].clone()];
        inputs.extend(default_runtime.iter().cloned());
        let refused = clang(&dir, &[], &inputs, "mismatched").expect_err(name);
        assert!(
            refused.contains(&format!("nts_string_refused_{LIMIT}")),
            "{name}: {refused}"
        );
        let mut inputs = vec![object, drive[0].clone()];
        inputs.extend(own_runtime.iter().cloned());
        let linked = clang(&dir, &[], &inputs, "matched").expect(name);
        assert_eq!(run(&linked), "none", "{name}");
    }
}

/// Built by default, a program that builds a string names the language's limit
/// on both backends, and the runtime header's fallback is the compiler's. The
/// control builds no string: it names no limit, so it can link without the
/// runtime.
#[test]
fn a_program_built_by_default_names_the_languages_limit() {
    let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-llvm-string-limit-default");
    let Some(_) = emit(&dir, BUILDS_A_STRING, StringLimit::default()) else {
        return;
    };
    assert_eq!(StringLimit::default().units(), 536_870_888);
    let c = std::fs::read_to_string(dir.join("program.c")).unwrap();
    assert!(
        c.contains("NTS_STRING_LIMIT_IS(536870888);"),
        "the C names it"
    );
    let ir = std::fs::read_to_string(dir.join("program.ll")).unwrap();
    assert!(
        ir.contains("@nts_string_refused_536870888 = external constant")
            && ir.contains(
                "@nts_string_limit_witness = internal constant ptr @nts_string_refused_536870888"
            ),
        "the IR names it"
    );

    let control =
        crate::scratch::StdScratchDir::path_in_std_target("nts-llvm-string-limit-stringless");
    let source = "export function escapes(): number { return 1; }\n";
    let Some(_) = emit(&control, source, StringLimit::default()) else {
        return;
    };
    let c = std::fs::read_to_string(control.join("program.c")).unwrap();
    assert!(!c.contains("NTS_STRING_LIMIT_IS"), "the C names no limit");
    let ir = std::fs::read_to_string(control.join("program.ll")).unwrap();
    assert!(
        !ir.contains("@nts_string_limit_witness"),
        "the IR names no limit"
    );
}
