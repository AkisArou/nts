//! A library's export adopts each string a host hands it through the
//! runtime's inline `nts_string_adopt`: the emitter calls the header's test
//! and never spells it, so the test has one owner, and the export's own
//! runtime's string takes no call. Only another runtime's string calls the
//! cold copy, `nts_string_adopt_foreign`. Its control: the same module built
//! into a program, whose functions only its own code calls, adopts nothing.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use crate::scratch::ScratchDir;
use nts_codegen_c::emit::Product;
use nts_core::hir;
use std::process::Command;

const SOURCE: &str = "export function longer(key: string, n: number): number {
  if (key.length > n) return 1;
  return key.length + n;
}
";

/// The module's C for `product`, written into `dir` beside its support files.
fn emitted(dir: &ScratchDir, product: Product) -> String {
    let fixture_config = crate::repo_input::file("tsconfig.fixtures.json");
    let config = dir.join("adoption.tsconfig.json");
    std::fs::write(
        &config,
        format!(
            "{{\"extends\":\"{}\",\"files\":[\"main.ts\"]}}",
            fixture_config.display()
        ),
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), SOURCE).unwrap();
    let snapshot = nts_frontend_ts::Frontend::new(dir.as_path())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal),
    )
    .unwrap();
    let plan = nts_codegen_c::EntryAbi::new(&prepared.program);
    let emitted = nts_codegen_c::emit::emit_planned_for_census(
        &plan,
        hir::native::NativeAbi::LP64,
        None,
        product,
    );
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    let text = emitted.writer.text().to_owned();
    std::fs::write(dir.join("program.c"), &text).unwrap();
    for file in emitted.support_files() {
        file.write(dir.as_std_path()).unwrap();
    }
    text
}

#[test]
fn a_librarys_export_tests_its_strings_inline() {
    let dir = ScratchDir::in_target("library-adoption");
    let text = emitted(&dir, Product::Library);
    // The emitter calls the header's test, once per string parameter, and
    // spells neither the descriptors nor the cold copy itself.
    let adopts: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("nts_string_adopt"))
        .collect();
    assert_eq!(adopts.len(), 1, "{text}");
    let (copy, rest) = adopts[0]
        .strip_prefix("NtsString *")
        .and_then(|line| line.split_once(" = nts_string_adopt("))
        .unwrap_or_else(|| panic!("not the inline test: {}", adopts[0]));
    assert!(rest.ends_with(");"), "{text}");
    assert!(!text.contains("nts_string_adopt_foreign"), "{text}");
    assert!(!text.contains("nts_desc_string1 ||"), "{text}");
    let returns = text
        .lines()
        .filter(|line| line.trim_start().starts_with("return"))
        .count();
    let releases = text
        .matches(&format!(
            "if (__builtin_expect({copy} != NULL, 0)) nts_release((NtsHeader *){copy});"
        ))
        .count();
    assert!(
        releases >= 1 && releases <= returns,
        "{releases} releases, {returns} returns: {text}"
    );

    // Compiled, the test is inlined: no call names it, and the only call
    // that adopts is the cold copy's.
    if Command::new("clang").arg("--version").output().is_err() {
        return;
    }
    let compiled = Command::new("clang")
        .current_dir(&dir)
        .args([
            "-std=c11",
            "-O2",
            "-S",
            "-emit-llvm",
            "-w",
            "-I.",
            "program.c",
            "-o",
            "-",
        ])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let ir = String::from_utf8_lossy(&compiled.stdout);
    assert!(!ir.contains("@nts_string_adopt("), "{ir}");
    assert_eq!(
        ir.lines()
            .filter(|line| line.contains("call") && line.contains("@nts_string_adopt_foreign("))
            .count(),
        1,
        "{ir}"
    );
}

#[test]
fn a_programs_function_adopts_nothing() {
    let dir = ScratchDir::in_target("program-adoption");
    let text = emitted(&dir, Product::Program);
    assert!(!text.contains("nts_string_adopt"), "{text}");
}
