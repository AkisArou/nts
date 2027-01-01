use super::*;
use crate::scratch::ScratchDir;
use nts_core::hir::{self, lower, verify};

mod namespaces;

fn application(folder: &ScratchDir, text: &str) -> Utf8PathBuf {
    let path = folder.join("tsconfig.json");
    std::fs::write(
        &path,
        r#"{"compilerOptions":{"target":"ES2022","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .expect("write the fixture tsconfig");
    std::fs::write(folder.join("main.ts"), text).expect("write the fixture application");
    path
}

#[test]
fn console_imports_its_formatter_only_for_aggregate_arguments() {
    for (argument, bundled) in [
        ("n", false),
        ("{ n }", true),
        ("new Point(n)", true),
        (r#"new TypeError("value")"#, true),
        ("new Map<string, number>()", true),
        ("new Set<number>()", true),
    ] {
        let folder = ScratchDir::in_target("console-inspection-provider");
        let config = application(
            &folder,
            &format!(
                "class Point {{ constructor(public x: number) {{}} }}\nexport function print(n: number): void {{ console.log({argument}); }}"
            ),
        );
        let mut frontend = Frontend::new(config.parent().expect("fixture has a directory"));
        let snapshot = capture(
            &mut frontend,
            &config,
            SourceTarget::host("c"),
            |_| Vec::new(),
            None,
        )
        .expect("capture the console call");
        assert_eq!(has_inspect(&snapshot), bundled);
        let lowered = lower::lower(&snapshot);
        assert!(lowered.diagnostics.is_empty(), "{:?}", lowered.diagnostics);
        assert_eq!(
            lowered.program.public_api,
            [("print".to_owned(), "print".to_owned())]
        );
    }
}

#[test]
fn calls_outside_log_do_not_import_the_formatter() {
    let folder = ScratchDir::in_target("console-inspection-unselected");
    let config = application(
        &folder,
        "class Point { constructor(public x: number) {} }
         export function print(n: number): void {
             console.warn({ n });
             console.warn(new Point(n));
         }",
    );
    let mut frontend = Frontend::new(config.parent().expect("fixture has a directory"));
    let snapshot = capture(
        &mut frontend,
        &config,
        SourceTarget::host("c"),
        |_| Vec::new(),
        None,
    )
    .expect("capture the console calls");
    assert!(!has_inspect(&snapshot));
}

fn catalogue(claims: &[(&str, &str, &[&str])]) -> Builtins {
    let mut builtins = Builtins::load().expect("load the builtin catalogue");
    let date = FeatureId::parse("es:Date").expect("Date is a feature name");
    let template = builtins
        .candidates
        .iter()
        .find(|candidate| {
            candidate.key.feature == date && candidate.key.package == "@nts/ecmascript"
        })
        .expect("the catalogue contains the Date source provider")
        .clone();
    for &(feature, path, members) in claims {
        let feature = FeatureId::parse(feature).expect("parse the fixture feature name");
        builtins
            .candidates
            .retain(|candidate| candidate.key.feature != feature);
        let mut candidate = template.clone();
        candidate.key.feature = feature;
        candidate.claim.kind = ProviderKind::Source(format!("./{path}"));
        candidate.claim.members = Some(members.iter().map(|member| (*member).to_owned()).collect());
        builtins.candidates.push(candidate);
    }
    builtins
}

fn with_sources(
    config: &Utf8Path,
    builtins: &Builtins,
    sources: fn(&str, &str) -> Option<SourceClosure>,
) -> Result<SemanticSnapshot> {
    let selection = Selection {
        builtins,
        features: source_features(builtins),
        target: SourceTarget::host("c"),
        sources,
    };
    let mut frontend = Frontend::new(config.parent().expect("the fixture config has a parent"));
    selection.capture(&mut frontend, config, |_| Vec::new(), None)
}

fn provider_cycle(_package: &str, path: &str) -> Option<SourceClosure> {
    const SHARED: (&str, &str) = (
        "shared.ts",
        "export function identity(x: number): number { return x; }",
    );
    const FIRST: SourceClosure = &[
        (
            "utc.ts",
            r#"import { identity } from "./shared.ts";
            export function Date$UTC(x: number): number { return Math.trunc(identity(x)); }"#,
        ),
        SHARED,
    ];
    const SECOND: SourceClosure = &[
        (
            "trunc.ts",
            r#"import { identity } from "./shared.ts";
            export function Math$trunc(x: number): number {
                if (x < 1) return 0;
                return Date.UTC(identity(x) - 1, 0);
            }"#,
        ),
        SHARED,
    ];
    match path {
        "utc.ts" => Some(FIRST),
        "trunc.ts" => Some(SECOND),
        _ => None,
    }
}

#[test]
fn source_calls_in_providers_close_a_cycle_and_share_one_module() {
    let folder = ScratchDir::in_target("source-provider-cycle");
    let config = application(
        &folder,
        "export function run(x: number): number { return Date.UTC(x, 0); }",
    );
    let builtins = catalogue(&[
        ("es:Date", "utc.ts", &["UTC"]),
        ("es:Math", "trunc.ts", &["trunc"]),
    ]);
    let snapshot =
        with_sources(&config, &builtins, provider_cycle).expect("capture the cyclic providers");
    assert_eq!(snapshot.source_builtin_calls.len(), 3);
    assert_eq!(snapshot.modules.len(), 4);
    let linked = lower::lower(&snapshot);
    assert!(linked.diagnostics.is_empty(), "{:?}", linked.diagnostics);
    assert!(
        linked.program.uncompiled.is_empty(),
        "{:?}",
        linked.program.uncompiled
    );
    verify::verify(&linked.program).expect("verify the linked provider calls");
}

fn provider_with_lazy_module(_package: &str, path: &str) -> Option<SourceClosure> {
    (path == "utc.ts").then_some(&[
        (
            "utc.ts",
            r#"
            export function Date$UTC(x: number): number { return x; }
            export async function unused(): Promise<number> {
                const deferred = await import("./deferred.ts");
                return deferred.value;
            }
        "#,
        ),
        ("deferred.ts", "export const value = Math.trunc(3.2);"),
    ])
}

#[test]
fn an_unreached_dynamic_module_does_not_select_another_provider() {
    let folder = ScratchDir::in_target("source-provider-cold-import");
    let config = application(
        &folder,
        "export function run(x: number): number { return Date.UTC(x, 0); }",
    );
    let builtins = catalogue(&[
        ("es:Date", "utc.ts", &["UTC"]),
        ("es:Math", "unused.ts", &["trunc"]),
    ]);
    let snapshot = with_sources(&config, &builtins, provider_with_lazy_module)
        .expect("capture the reached provider only");
    assert_eq!(snapshot.source_builtin_calls.len(), 1);
}

fn bad_provider(_package: &str, path: &str) -> Option<SourceClosure> {
    (path == "broken.ts").then_some(&[(
        "broken.ts",
        r#"export function Date$UTC(x: number): number { return "wrong"; }"#,
    )])
}

#[test]
fn a_provider_type_error_names_its_own_file() {
    let folder = ScratchDir::in_target("source-provider-diagnostic");
    let config = application(
        &folder,
        "export function run(x: number): number { return Date.UTC(x, 0); }",
    );
    let builtins = catalogue(&[("es:Date", "broken.ts", &["UTC"])]);
    let good = with_sources(
        &config,
        &Builtins::load().expect("load the builtin catalogue"),
        source_closure,
    )
    .expect("the real Date source checks");
    assert_eq!(good.diagnostics, []);
    let error = with_sources(&config, &builtins, bad_provider)
        .expect_err("the invalid provider must fail capture")
        .to_string();
    assert!(
        error.starts_with("internal error in source provider @nts/ecmascript"),
        "{error}"
    );
    assert!(
        error.contains("broken.ts:1:") && error.contains("TS2322"),
        "{error}"
    );
}

fn boundary_provider(_package: &str, path: &str) -> Option<SourceClosure> {
    (path == "boundary.ts").then_some(&[(
        "boundary.ts",
        r#"
        export function Object$is(first: Date, second: Date): boolean {
            return first instanceof Date && second instanceof Date && first === second;
        }
        export function Object$defineProperty(first: { value: number }, key: "value", descriptor: { value: number }): { value: number } {
            first[key] = descriptor.value;
            return first;
        }
        export function Array$prototype$reverse(xs: number[]): number[] {
            const first = xs[0];
            xs[0] = xs[1];
            xs[1] = first;
            return xs;
        }
        export function String$prototype$toUpperCase(input: "a" | "b"): "A" | "B" {
            return input === "a" ? "A" : "B";
        }
    "#,
    )])
}

#[test]
fn source_calls_share_runtime_representations_with_the_application() {
    let folder = ScratchDir::in_target("source-provider-abi");
    let config = application(
        &folder,
        r#"
        export function run(input: number): number {
            const date = new Date(input);
            const other = new Date(input);
            if (!Object.is(date, date) || Object.is(date, other)) return -1;

            const list: number[] = [input, input + 1];
            if (list.reverse() !== list || list[0] !== input + 1) return -2;

            const record = { value: input };
            if (Object.defineProperty(record, "value", { value: input + 2 }) !== record || record.value !== input + 2) return -3;

            const letter: "a" | "b" = input > 0 ? "a" : "b";
            const expected = input > 0 ? "A" : "B";
            return letter.toUpperCase() === expected ? list[0] + record.value : -4;
        }
    "#,
    );
    let builtins = catalogue(&[
        ("es:Object", "boundary.ts", &["is", "defineProperty"]),
        ("es:Array", "boundary.ts", &["prototype.reverse"]),
        ("es:String", "boundary.ts", &["prototype.toUpperCase"]),
    ]);
    let snapshot = with_sources(&config, &builtins, boundary_provider)
        .expect("capture the provider with shared values");
    assert_eq!(snapshot.source_builtin_calls.len(), 5);
    let linked = lower::lower(&snapshot);
    assert!(linked.diagnostics.is_empty(), "{:?}", linked.diagnostics);
    assert!(
        linked.program.uncompiled.is_empty(),
        "{:?}",
        linked.program.uncompiled
    );
    verify::verify(&linked.program).expect("verify the linked provider calls");
    // The application run by Node, with the original builtin implementations.
    #[cfg(target_os = "linux")]
    assert_eq!(run_natively(&folder, &snapshot), "-7 13\n");
}

/// What `run(-5)` and `run(5)` answer, compiled through C.
#[cfg(target_os = "linux")]
fn run_natively(folder: &ScratchDir, snapshot: &SemanticSnapshot) -> String {
    let options = hir::Options::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal);
    let prepared = hir::prepare_with(snapshot, &options).expect("prepare the source ABI fixture");
    let emitted = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
    assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);

    let generated = folder.join("program.c");
    let harness = folder.join("main.c");
    let binary = folder.join("run");
    std::fs::write(&generated, emitted.writer.text()).expect("write the emitted C");
    std::fs::write(
        &harness,
        r#"#include <stdio.h>
extern double run(double);
int main(void) {
    printf("%.0f %.0f\n", run(-5), run(5));
    return 0;
}
"#,
    )
    .expect("write the C harness");
    let mut clang = std::process::Command::new("clang");
    clang.args([
        "-std=gnu11",
        "-ffunction-sections",
        "-fdata-sections",
        "-Wl,--gc-sections",
    ]);
    for file in emitted.support_files() {
        let path = file
            .write(folder.as_path().as_std_path())
            .expect("write the runtime file");
        if file.compiled {
            clang.arg(path);
        }
    }
    let built = clang
        .args([&generated, &harness])
        .args(["-lm", "-o"])
        .arg(&binary)
        .output()
        .expect("compile the emitted source ABI fixture");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let actual = std::process::Command::new(binary)
        .output()
        .expect("run the emitted fixture");
    assert!(
        actual.status.success(),
        "{}",
        String::from_utf8_lossy(&actual.stderr)
    );
    String::from_utf8(actual.stdout).expect("the harness prints text")
}
