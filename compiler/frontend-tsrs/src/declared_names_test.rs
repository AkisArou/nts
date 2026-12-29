//! The declared-name rules against node's own parse of the same source.
//!
//! Each case is a whole file and node's verdict on it in the goal nts compiles:
//! strict mode, a script unless it exports. Node decides: `reject` cases are
//! the ones `node --check` refuses (a script with `"use strict";` prepended, a
//! module as `.mjs`), `accept` cases the ones it takes. A case node accepts
//! must draw no error, so the rules can never refuse valid JavaScript.

use std::collections::BTreeMap;
use std::num::NonZeroU16;

use super::Rule;
use crate::*;

/// The case, and the rule node's refusal is (`None`: node accepts it).
const CASES: &[(&str, Option<Rule>)] = &[
    ("{ let f; function f() {} }", Some(Rule::DuplicateLexical)),
    (
        "{ function f() {} function f() {} }",
        Some(Rule::DuplicateLexical),
    ),
    ("let x; var x;", Some(Rule::LexicalAndVar)),
    ("let x; { var x; }", Some(Rule::LexicalAndVar)),
    (
        "function g() { let x; { var x; } }",
        Some(Rule::LexicalAndVar),
    ),
    ("const x = 1; function x() {}", Some(Rule::LexicalAndVar)),
    (
        "switch (0) { case 1: let a; case 2: let a; }",
        Some(Rule::DuplicateLexical),
    ),
    (
        "switch (0) { case 1: let a; default: var a; }",
        Some(Rule::LexicalAndVar),
    ),
    ("function f(a) { let a; }", Some(Rule::ParameterAndLexical)),
    ("(a) => { const a = 1; };", Some(Rule::ParameterAndLexical)),
    ("function f(a, a) {}", Some(Rule::DuplicateParameter)),
    ("try {} catch (e) { let e; }", Some(Rule::CatchParameter)),
    ("try {} catch ([e]) { var e; }", Some(Rule::CatchParameter)),
    ("for (let i = 0; ; ) var i;", Some(Rule::LoopHead)),
    ("for (let [a, a] of []) {}", Some(Rule::LoopHead)),
    ("if (true) function f() {}", Some(Rule::DeclarationAsBody)),
    ("while (false) class C {}", Some(Rule::DeclarationAsBody)),
    ("l: function f() {}", Some(Rule::LabelledFunction)),
    ("export function f() {} var f;", Some(Rule::LexicalAndVar)),
    (
        "export {}; function f() {} function f() {}",
        Some(Rule::DuplicateLexical),
    ),
    (
        "class C { static { let x; var x; } }",
        Some(Rule::LexicalAndVar),
    ),
    ("class C { #m; #m; }", Some(Rule::DuplicatePrivateName)),
    (
        "class C { get #m() {} get #m() {} }",
        Some(Rule::DuplicatePrivateName),
    ),
    (
        "class C { #m() {} get #m() {} }",
        Some(Rule::DuplicatePrivateName),
    ),
    (
        "class C { static get #m() {} set #m(v) {} }",
        Some(Rule::DuplicatePrivateName),
    ),
    (
        "class C { get #m() {} set #m(v) {} #m; }",
        Some(Rule::DuplicatePrivateName),
    ),
    (
        "class C { static #m() {} static #m() {} }",
        Some(Rule::DuplicatePrivateName),
    ),
    ("class C { get #m() {} set #m(v) {} }", None),
    ("class C { #m; } class D { #m; }", None),
    ("class C { #m; f() { class D { #m; } } }", None),
    (
        "class C { #a; #\\u0061; }",
        Some(Rule::DuplicatePrivateName),
    ),
    ("class C { #\\u0061; #b; }", None),
    // Two names starting with Unicode 16 letters, which the scanner's tables
    // predate: it cannot read them, but they are distinct.
    ("class C { #\u{1C89}; #\u{1C8A}; }", None),
    ("var x; var x;", None),
    ("function f() {} var f;", None),
    ("function f() {} function f() {}", None),
    ("function g() { function f() {} var f; }", None),
    ("{ let x; } { let x; }", None),
    ("try {} catch (e) { var e; }", None),
    ("try {} catch (e) { for (var e of []) {} }", None),
    ("try {} catch (e) { for (var e in {}) {} }", None),
    ("try {} catch ({ a = () => { let a; } }) {}", None),
    ("let x; function g() { var x; }", None),
    ("for (let i of []) { let i; }", None),
    ("function f(a) { var a; }", None),
    ("if (true) { function f() {} }", None),
    ("switch (0) { case 1: { let a; } case 2: let a; }", None),
    (
        "class C { x = arguments; }",
        Some(Rule::InitializerContents),
    ),
    (
        "class C { x = () => arguments; }",
        Some(Rule::InitializerContents),
    ),
    ("class C { x = function () { return arguments; }; }", None),
    ("class C { x = { m() { return arguments; } }; }", None),
    ("class C { x = { get g() { return arguments; } }; }", None),
    (
        "class C { x = { [arguments]: 1 }; }",
        Some(Rule::InitializerContents),
    ),
    ("class C { x = { arguments: 1 }; }", None),
    (
        "class C { x = { arguments }; }",
        Some(Rule::InitializerContents),
    ),
    ("class C { x = this.arguments; }", None),
    (
        "class C { x = class { [arguments] = 1; }; }",
        Some(Rule::InitializerContents),
    ),
    (
        "class C { x = class { y = arguments; }; }",
        Some(Rule::InitializerContents),
    ),
    ("class C { x = class { m() { return arguments; } }; }", None),
    (
        "class C { x = class { static { arguments; } }; }",
        Some(Rule::InitializerContents),
    ),
    (
        "class C { static { arguments; } }",
        Some(Rule::InitializerContents),
    ),
    (
        "class C { static { () => arguments; } }",
        Some(Rule::InitializerContents),
    ),
    ("class C { static { (function () { arguments; }); } }", None),
    ("function f() { class C { [arguments[0]] = 1; } }", None),
    (
        "function f() { class C { static [arguments[0]] = 1; } }",
        None,
    ),
    (
        "class A {} class C extends A { x = super(); }",
        Some(Rule::InitializerContents),
    ),
    (
        "class A {} class C extends A { x = () => super(); }",
        Some(Rule::InitializerContents),
    ),
    ("class A {} class C extends A { x = super.x; }", None),
    ("class A {} class C extends A { x = () => super.x; }", None),
    (
        "class A {} class C extends A { static { super(); } }",
        Some(Rule::InitializerContents),
    ),
    ("class A {} class C extends A { static x = super.x; }", None),
    (
        "class A {} class C extends A { constructor() { super(); this.x = () => arguments; } }",
        None,
    ),
    (
        "class C { x = typeof arguments; }",
        Some(Rule::InitializerContents),
    ),
    (
        "class C { x = (a = arguments) => a; }",
        Some(Rule::InitializerContents),
    ),
    (
        "function f() { return class { [arguments.length] = 1; }; }",
        None,
    ),
];

#[test]
fn every_rule_agrees_with_node_on_its_cases() {
    let mut options = SessionOptions::new("/__nts_declared_names_test__");
    options.checker_count = NonZeroU16::new(1);
    let errors = run(options, |session| {
        let mut spec = ProjectSpec::new("tsconfig.json");
        let files: Vec<String> = (0..CASES.len())
            .map(|i| format!("\"case{i}.js\""))
            .collect();
        spec.overlays.insert(
            "tsconfig.json".into(),
            format!(
                r#"{{"compilerOptions":{{"allowJs":true,"noEmit":true,"noLib":true,"target":"ESNext"}},"files":[{}]}}"#,
                files.join(",")
            ),
        );
        for (i, (source, _)) in CASES.iter().enumerate() {
            spec.overlays
                .insert(format!("case{i}.js").into(), (*source).to_owned());
        }
        session
            .open(spec)
            .expect("JS project")
            .diagnose_fixture_files()
            .finish()
            .declaration_errors()
    });
    let mut by_case: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for error in errors {
        let case = error
            .path
            .file_stem()
            .and_then(|stem| stem.strip_prefix("case"))
            .and_then(|n| n.parse().ok())
            .expect("an error names its case file");
        by_case.entry(case).or_default().push(error.message);
    }
    for (i, &(source, rule)) in CASES.iter().enumerate() {
        let found = by_case.remove(&i).unwrap_or_default();
        match rule {
            None => assert!(found.is_empty(), "node accepts `{source}`, but: {found:?}"),
            Some(rule) => {
                let stem = super::stem(rule);
                assert!(
                    found.iter().any(|message| message.contains(stem)),
                    "node refuses `{source}` ({rule:?}); found {found:?}"
                );
            }
        }
    }
}

#[test]
fn a_name_declared_twice_names_where_it_was_first_declared() {
    let mut options = SessionOptions::new("/__nts_declared_names_position_test__");
    options.checker_count = NonZeroU16::new(1);
    let errors = run(options, |session| {
        let mut spec = ProjectSpec::new("tsconfig.json");
        spec.overlays.insert(
            "tsconfig.json".into(),
            r#"{"compilerOptions":{"allowJs":true,"noEmit":true,"noLib":true},"files":["index.js"]}"#
                .to_owned(),
        );
        spec.overlays.insert(
            "index.js".into(),
            "{\n  let f;\n  function f() {}\n}\n".to_owned(),
        );
        session
            .open(spec)
            .expect("JS project")
            .diagnose_fixture_files()
            .finish()
            .declaration_errors()
    });
    let [error] = errors.as_slice() else {
        panic!("one error, got {errors:?}");
    };
    assert_eq!(
        error.message,
        "`f` is declared twice in one scope: it was first declared at 2:7"
    );
    let first = error.first.expect("the first declaration's span");
    assert!(first.start.0 < error.span.start.0);
}

/// A `.cjs` file is `CommonJS`, which node runs as a function's body: its top-level
/// functions are var-scoped, so a `var` or a second function of one name is
/// valid, while a `let` beside a `var` is not. TypeScript marks the file a module
/// all the same, and the ES module rules would refuse what node accepts.
#[test]
fn a_commonjs_file_is_a_function_body() {
    let mut options = SessionOptions::new("/__nts_declared_names_commonjs_test__");
    options.checker_count = NonZeroU16::new(1);
    let errors = run(options, |session| {
        let mut spec = ProjectSpec::new("tsconfig.json");
        spec.overlays.insert(
            "tsconfig.json".into(),
            r#"{"compilerOptions":{"allowJs":true,"noEmit":true,"noLib":true},"files":["ok.cjs","bad.cjs"]}"#
                .to_owned(),
        );
        spec.overlays.insert(
            "ok.cjs".into(),
            "function f() {}\nvar f;\nfunction g() {}\nfunction g() {}\n".to_owned(),
        );
        spec.overlays
            .insert("bad.cjs".into(), "let h;\nvar h;\n".to_owned());
        session
            .open(spec)
            .expect("JS project")
            .diagnose_fixture_files()
            .finish()
            .declaration_errors()
    });
    let [error] = errors.as_slice() else {
        panic!("one error, in bad.cjs, got {errors:?}");
    };
    assert!(error.path.as_str().ends_with("bad.cjs"), "{error:?}");
    assert!(
        error.message.starts_with("`h` is declared both with `var`"),
        "{error:?}"
    );
}
