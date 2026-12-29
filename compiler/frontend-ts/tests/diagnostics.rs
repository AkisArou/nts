//! The correctness gate: a program that does not typecheck is not compilable.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::scratch;

use camino::Utf8Path;
use nts_diagnostics::Severity;
use nts_frontend_ts::Frontend;
use nts_semantic_schema::SemanticSnapshot;

fn frontend() -> Frontend {
    Frontend::new(env!("CARGO_MANIFEST_DIR")).with_checkers(std::num::NonZeroU16::MIN)
}

fn snapshot_of(fixture: &str) -> SemanticSnapshot {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(fixture)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{fixture} is checked in"));
    frontend()
        .snapshot(&tsconfig)
        .expect("a snapshot is produced even for a broken program")
}

#[test]
fn a_program_with_type_errors_is_reported_as_having_errors() {
    let snapshot = snapshot_of("invalid");
    assert!(
        snapshot.has_errors(),
        "the invalid fixture must not be reported as compilable",
    );
    let errors: Vec<_> = snapshot
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .collect();
    assert_eq!(errors.len(), 2, "the fixture has exactly two type errors");
}

#[test]
fn diagnostics_keep_typescripts_own_codes() {
    let snapshot = snapshot_of("invalid");
    // `TS2322` stays greppable against TypeScript's own documentation. Renumbering
    // into a private scheme would make every error harder to look up.
    assert!(
        snapshot
            .diagnostics
            .iter()
            .all(|d| d.code.starts_with("TS")),
        "diagnostics should carry TypeScript codes",
    );
    assert!(
        snapshot.diagnostics.iter().any(|d| d.code == "TS2322"),
        "assignability errors are TS2322",
    );
}

#[test]
fn a_diagnostic_points_at_a_real_source_and_span() {
    let snapshot = snapshot_of("invalid");
    for diagnostic in &snapshot.diagnostics {
        let source = snapshot
            .sources
            .get(diagnostic.primary.file.0 as usize)
            .expect("diagnostic names a decoded source");
        // A location pointing at the wrong file is worse than none, because it
        // sends a reader somewhere real.
        assert!(source.uri.ends_with("main.ts"));
        assert!(diagnostic.primary.span.start < diagnostic.primary.span.end);
    }
}

#[test]
fn a_clean_program_reports_no_errors() {
    let snapshot = snapshot_of("types");
    assert!(
        !snapshot.has_errors(),
        "clean fixture reported errors: {:?}",
        snapshot.diagnostics,
    );
}

/// **A program's own type error is still reported**, in a file the config
/// names and in one only an import reaches. Diagnostics are asked of the
/// files the frontend compiles, not of the whole program, and checking fewer
/// files reads exactly like checking the right ones until an error goes
/// missing.
#[test]
fn a_type_error_in_any_of_the_programs_files_is_reported() {
    let dir = crate::scratch::ScratchDir::path_in_target("nts-diagnostics-own");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ts"),
        "import { twice } from \"./other\";\nexport const named: string = twice(2);\n",
    )
    .unwrap();
    std::fs::write(dir.join("other.ts"), "export function twice(value: number): number {\n  const wrong: boolean = value;\n  return value * 2;\n}\n").unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{ "compilerOptions": { "strict": true, "noEmit": true, "target": "es2022", "module": "esnext" }, "files": ["main.ts"] }"#,
    )
    .unwrap();
    let tsconfig = dir.join("tsconfig.json").canonicalize_utf8().unwrap();
    let snapshot = frontend()
        .snapshot(&tsconfig)
        .expect("a snapshot is produced even for a broken program");
    let errors: Vec<(&str, &str)> = snapshot
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| {
            (
                diagnostic.code.as_str(),
                snapshot.sources[diagnostic.primary.file.0 as usize]
                    .uri
                    .as_str(),
            )
        })
        .collect();
    for file in ["main.ts", "other.ts"] {
        assert!(
            errors
                .iter()
                .any(|(code, uri)| *code == "TS2322" && uri.ends_with(file)),
            "the type error in {file} was not reported: {errors:?}"
        );
    }
}

/// A plain-JS file's early errors beyond TypeScript's own `plainJSErrors` reach the
/// snapshot: `f() = 1` is a `SyntaxError` in JavaScript and TS2364 to the checker,
/// which drops it for a `.js` file with `checkJs` unset. The adapter separates
/// those facts so only the frontend's measured early-error allowlist adds them.
#[test]
fn a_plain_javascript_early_error_is_reported() {
    let dir = scratch::ScratchDir::in_target("plain-js-early-error");
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{ "compilerOptions": { "allowJs": true, "module": "esnext", "target": "es2022", "noEmit": true }, "include": ["src"] }"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.js"),
        "function f() { return 1; }\nf() = 1;\n",
    )
    .unwrap();
    let snapshot = frontend()
        .snapshot(&dir.join("tsconfig.json"))
        .expect("a snapshot is produced even for a broken program");
    assert!(
        snapshot
            .diagnostics
            .iter()
            .any(|d| d.code == "TS2364" && d.severity == Severity::Error),
        "TS2364 must pass through the plain-JS early-error policy. Got: {:?}",
        snapshot
            .diagnostics
            .iter()
            .map(|d| d.code.as_str())
            .collect::<Vec<_>>()
    );
}

/// An early error is an error whatever category TypeScript gives it: TS1450, an
/// `import()` with a third argument, is a `Message` in TypeScript's table, and a
/// plain-JS program node refuses compiled while it reached the snapshot as a note.
#[test]
fn a_plain_javascript_early_error_filed_as_a_message_is_an_error() {
    let dir = scratch::ScratchDir::in_target("plain-js-early-error-message");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{ "compilerOptions": { "allowJs": true, "module": "esnext", "target": "esnext", "noEmit": true }, "files": ["main.js", "other.js"] }"#,
    )
    .unwrap();
    std::fs::write(dir.join("other.js"), "export const one = 1;\n").unwrap();
    std::fs::write(
        dir.join("main.js"),
        "export const loaded = import(\"./other.js\", {}, 1);\n",
    )
    .unwrap();
    let snapshot = frontend()
        .snapshot(&dir.join("tsconfig.json"))
        .expect("a snapshot is produced even for a broken program");
    let severities: Vec<_> = snapshot
        .diagnostics
        .iter()
        .filter(|d| d.code == "TS1450")
        .map(|d| d.severity)
        .collect();
    assert_eq!(
        severities,
        [Severity::Error],
        "TS1450 must be reported once, as an error. Got: {:?}",
        snapshot
            .diagnostics
            .iter()
            .map(|d| (d.code.as_str(), d.severity))
            .collect::<Vec<_>>()
    );
}

/// Valid plain JS one step from an early error on the list draws no error: each
/// regular expression sits beside a rule from TS1499 to TS1535, and the class
/// deletes a public field, never a private one (TS18011). These forms are here
/// rather than in a compiled control because lowering does not take them yet
/// (the `m` flag, a `\c` escape, `delete` of a field not declared optional) and
/// the JVM declines every `RegExp` literal (#1541); the controls in
/// `tests/programs/valid-*-beside-*` hold the rest.
#[test]
fn valid_plain_javascript_beside_an_early_error_draws_none() {
    let dir = scratch::ScratchDir::in_target("plain-js-beside-early-errors");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{ "compilerOptions": { "allowJs": true, "module": "esnext", "target": "esnext", "noEmit": true }, "files": ["main.js"] }"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("main.js"),
        r"export const flags = [/AB/gimsuy, /(?:ab){1,2}/d, /^(ab){2,3}$/, /b{0}/v];
export const escapes = [/\cA/, /(?<x>x)\k<x>/, /\u{10FFFF}/u, /[\-]/u];
export const classes = [/[a-z\d]/u, /\p{Script=Greek}/u, /\P{L}/u, /[\p{L}--[a-z]]/v];
export class Spare {
  spare = 1;
  #count = 0;
  /** @returns {boolean} */
  drop() {
    this.#count += 1;
    return delete this.spare;
  }
}
",
    )
    .unwrap();
    let snapshot = frontend().snapshot(&dir.join("tsconfig.json")).unwrap();
    let errors: Vec<_> = snapshot
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.message.as_str()))
        .collect();
    assert!(errors.is_empty(), "valid JS drew early errors: {errors:?}");
}

#[test]
fn unchecked_javascript_and_plain_javascript_keep_distinct_diagnostic_policies() {
    let dir = scratch::ScratchDir::in_target("js-checking-policy");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.js"),
        "function f() { return 1; }\nf() = 1;\nconst distinct = 0n === 1n;\n",
    )
    .unwrap();
    for (name, check, expected) in [
        ("plain", "", vec!["TS2364"]),
        ("unchecked", ", \"checkJs\": false", vec![]),
        ("checked", ", \"checkJs\": true", vec!["TS2364", "TS2367"]),
    ] {
        let config = dir.join(format!("{name}.json"));
        std::fs::write(
            &config,
            format!(
                "{{\"compilerOptions\":{{\"allowJs\":true,\"target\":\"es2022\",\"noEmit\":true{check}}},\"files\":[\"main.js\"]}}"
            ),
        )
        .unwrap();
        let snapshot = frontend().snapshot(&config).unwrap();
        let mut codes: Vec<_> = snapshot
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .map(|diagnostic| diagnostic.code.as_str())
            .collect();
        codes.sort_unstable();
        assert_eq!(codes, expected, "{name} checking policy");
    }
}

/// ECMAScript's declared-name early errors (NTS0006) stop every JavaScript file
/// TypeScript does not check, plain or `checkJs: false`, as an error naming both
/// declarations. A checked file is TypeScript's to judge, so it draws none.
#[test]
fn a_name_declared_twice_in_unchecked_javascript_is_an_error() {
    let dir = scratch::ScratchDir::in_target("js-declared-twice");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.js"),
        "export {};\n{\n  let f;\n  function f() {}\n}\n",
    )
    .unwrap();
    for (name, check, expected) in [
        ("plain", "", 1),
        ("unchecked", ", \"checkJs\": false", 1),
        ("checked", ", \"checkJs\": true", 0),
    ] {
        let config = dir.join(format!("{name}.json"));
        std::fs::write(
            &config,
            format!(
                "{{\"compilerOptions\":{{\"allowJs\":true,\"target\":\"es2022\",\"noEmit\":true{check}}},\"files\":[\"main.js\"]}}"
            ),
        )
        .unwrap();
        let snapshot = frontend().snapshot(&config).unwrap();
        let declared: Vec<_> = snapshot
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code == "NTS0006")
            .collect();
        assert_eq!(declared.len(), expected, "{name}: {declared:?}");
        for diagnostic in declared {
            assert_eq!(diagnostic.severity, Severity::Error, "{name}");
            assert_eq!(diagnostic.labels.len(), 1, "{name}: the first declaration");
            assert!(
                diagnostic.message.contains("first declared at 3:7"),
                "{name}: {}",
                diagnostic.message
            );
        }
    }
}
