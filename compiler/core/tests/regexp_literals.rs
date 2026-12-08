#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, JsText, regexp};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, process::Command};

use crate::scratch;

fn shape(expr: &regexp::Expr) -> Value {
    let node = |name, children: &[regexp::Expr]| {
        Value::Array(
            std::iter::once(json!(name))
                .chain(children.iter().map(shape))
                .collect(),
        )
    };
    match expr {
        regexp::Expr::Empty => json!(["empty"]),
        regexp::Expr::Consume(set) => Value::Array(
            std::iter::once(json!("set"))
                .chain(
                    set.ranges()
                        .iter()
                        .flat_map(|&(start, end)| [json!(start), json!(end)]),
                )
                .collect(),
        ),
        regexp::Expr::Assert { end } => json!([if *end { "end" } else { "start" }]),
        regexp::Expr::Sequence(children) => node("sequence", children),
        regexp::Expr::Alternatives(children) => node("alternatives", children),
        regexp::Expr::Group(body) => shape(body),
        regexp::Expr::Capture { index, body } => json!(["capture", index, shape(body)]),
        regexp::Expr::Repeat {
            body,
            min,
            max,
            greedy,
        } => {
            json!(["repeat", min, max, greedy, shape(body)])
        }
    }
}

#[test]
fn test262_literal_grammar_matches_the_typescript_parser() {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let oracle = Command::new("node")
        .arg(root.join("tooling/conformance/ecmascript/regexp-literal-oracle.ts"))
        .arg(root.join("third_party/test262/test/language/literals/regexp"))
        .output()
        .expect("run the TypeScript parser");
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    let rows: Vec<Value> = serde_json::from_slice(&oracle.stdout).expect("parser verdicts");
    let scratch = scratch::ScratchDir::in_target("regexp-literal-grammar");
    let config = scratch.join("tsconfig.json");
    fs::write(
        &config,
        r#"{"compilerOptions":{"target":"esnext","strict":true,"types":[]},"include":["*.ts"]}"#,
    )
    .unwrap();
    for (index, row) in rows.iter().enumerate() {
        let token = row["token"].as_str().unwrap();
        fs::write(
            scratch.join(format!("case{index}.ts")),
            format!("export const value = {token};\n"),
        )
        .unwrap();
    }
    let snapshot = nts_frontend_ts::Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("check Test262 literal tokens");
    let mut invalid = BTreeMap::<_, Vec<_>>::new();
    for diagnostic in &snapshot.diagnostics {
        if diagnostic.severity == nts_diagnostics::Severity::Error {
            let file = &snapshot.sources[diagnostic.primary.file.0 as usize];
            invalid
                .entry(file.display_path.file_name().unwrap())
                .or_default()
                .push(diagnostic);
        }
    }
    let mut accepted = 0;
    let mut rejected = 0;
    let mut compared = 0;
    for (index, row) in rows.iter().enumerate() {
        let token = row["token"].as_str().unwrap();
        let path = row["path"].as_str().unwrap();
        let diagnostics = invalid.remove(format!("case{index}.ts").as_str());
        if row.get("error").is_some() {
            assert_eq!(row["error"], "SyntaxError", "{path}");
            assert!(
                diagnostics.is_some(),
                "checker accepted {token} from {path}"
            );
            if path.contains("invalid-braced-quantifier-") {
                assert!(
                    matches!(
                        regexp::parse_literal(&JsText::from(token)),
                        Err(regexp::Error::Syntax("nothing to repeat"))
                    ),
                    "matcher parser accepted {token} from {path}"
                );
            }
            rejected += 1;
            continue;
        }
        assert!(
            diagnostics.is_none(),
            "checker rejected {token} from {path}: {diagnostics:?}"
        );
        accepted += 1;
        match regexp::parse_literal(&JsText::from(token)) {
            Ok(parsed) => {
                assert_eq!(shape(&parsed.expr), row["ast"], "{token} from {path}");
                compared += 1;
            }
            Err(regexp::Error::Flag(_) | regexp::Error::Unsupported(_)) => {}
            Err(error) => panic!("matcher parser rejected valid {token} from {path}: {error:?}"),
        }
    }
    assert!(invalid.is_empty(), "unexpected checker errors: {invalid:?}");
    assert!(accepted > 0 && rejected > 0 && compared > 0);
    eprintln!("{accepted} accepted, {rejected} syntax errors, {compared} matcher ASTs compared");
}

#[test]
fn unchecked_javascript_braced_quantifier_requires_an_atom() {
    let scratch = scratch::ScratchDir::in_target("regexp-braced-quantifier-js");
    let config = scratch.join("tsconfig.json");
    let source = scratch.join("main.js");
    fs::write(
        &config,
        r#"{"compilerOptions":{"target":"esnext","allowJs":true,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    let mut frontend = nts_frontend_ts::Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN);
    for (pattern, invalid) in [("{2", false), ("{2}", true)] {
        fs::write(
            &source,
            format!("export function test() {{ return /{pattern}/.test('{pattern}'); }}\n"),
        )
        .unwrap();
        let snapshot = frontend
            .snapshot(&config)
            .expect("check JavaScript literal");
        let prepared = hir::prepare(
            &snapshot,
            hir::backend::Backend::C,
            hir::EntryUnwind::Terminal,
        );
        if invalid {
            let Err(hir::Unprepared::Rejected(errors)) = prepared else {
                panic!("a braced quantifier without an atom must stop emission");
            };
            assert_eq!(errors.len(), 1);
            assert_eq!(errors[0].code, "NTS1010");
            assert_eq!(
                errors[0].message,
                "SyntaxError: invalid regular expression: nothing to repeat"
            );
        } else {
            let prepared = prepared.expect("legacy literal opening brace");
            assert!(
                prepared.diagnostics.is_empty(),
                "{:?}",
                prepared.diagnostics
            );
            assert!(
                prepared
                    .program
                    .funcs
                    .iter()
                    .any(|func| func.name == "test")
            );
        }
    }
}
