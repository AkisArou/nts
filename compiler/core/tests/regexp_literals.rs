#![allow(clippy::unwrap_used, clippy::expect_used)]

use nts_core::hir::{self, JsText, regexp};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, process::Command};

use crate::repo_input;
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
        // The oracle projects a set onto code units, as below, so a `u`
        // pattern's supplementary members are compared elsewhere.
        regexp::Expr::Consume { set, .. } => Value::Array(
            std::iter::once(json!("set"))
                .chain(
                    set.ranges()
                        .iter()
                        .filter(|&&(start, _)| start < regexp::UNIT_END)
                        .flat_map(|&(start, end)| [json!(start), json!(end.min(regexp::UNIT_END))]),
                )
                .collect(),
        ),
        regexp::Expr::Assert { end } => json!([if *end { "end" } else { "start" }]),
        regexp::Expr::Sequence(children) => node("sequence", children),
        regexp::Expr::Alternatives(children) => node("alternatives", children),
        regexp::Expr::Group(body) => shape(body),
        regexp::Expr::Capture { index, body } => json!(["capture", index, shape(body)]),
        regexp::Expr::Backreference { captures, .. } => json!(["reference", captures]),
        regexp::Expr::Repeat {
            body,
            min,
            max,
            greedy,
            ..
        } => {
            json!(["repeat", min, max, greedy, shape(body)])
        }
    }
}

#[test]
fn test262_literal_grammar_matches_the_typescript_parser() {
    let oracle = Command::new("node")
        .arg(repo_input::file(
            "tooling/conformance/ecmascript/regexp-literal-oracle.ts",
        ))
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
    let snapshot = nts_frontend_ts::Frontend::new(scratch.to_path_buf())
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
    let mut frontend = nts_frontend_ts::Frontend::new(scratch.to_path_buf())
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

/// The sets a literal without choices consumes, in matching order: the
/// continuation from its entry, not the steps' storage order.
fn consumed(token: &str) -> Vec<Vec<(u32, u32)>> {
    let matcher = regexp::literal(&JsText::from(token)).expect("a compiled literal");
    let mut sets = Vec::new();
    let mut at = matcher.entry;
    while let regexp::Step::Consume { set, next } = &matcher.steps[at] {
        sets.push(set.ranges().to_vec());
        at = *next;
    }
    assert_eq!(
        matcher.steps[at],
        regexp::Step::Accept,
        "{token} has choices"
    );
    sets
}

#[test]
fn unicode_literals_consume_code_points() {
    // A pair in the source, its escaped halves and a braced escape are one
    // code point; without `u` the source pair is two units.
    let deseret = vec![vec![(0x1_0400, 0x1_0401)]];
    assert_eq!(consumed("/𐐀/u"), deseret);
    assert_eq!(consumed(r"/\uD801\uDC00/u"), deseret);
    assert_eq!(consumed(r"/\u{10400}/u"), deseret);
    assert_eq!(
        consumed("/𐐀/"),
        vec![vec![(0xD801, 0xD802)], vec![(0xDC00, 0xDC01)]]
    );
    // A complement under `u` runs to the last code point.
    assert_eq!(
        consumed("/[^a]/u"),
        vec![vec![(0, 0x61), (0x62, 0x11_0000)]]
    );
    assert_eq!(consumed("/[^a]/"), vec![vec![(0, 0x61), (0x62, 0x1_0000)]]);
    assert_eq!(
        consumed("/./u"),
        vec![vec![(0, 10), (11, 13), (14, 0x2028), (0x202A, 0x11_0000)]]
    );
}

#[test]
fn property_escapes_name_the_unicode_crates_sets() {
    let letters = consumed(r"/\p{L}/u").remove(0);
    let expected: Vec<(u32, u32)> = nts_unicode::property_escape("L", None)
        .unwrap()
        .iter()
        .map(|&(lo, hi)| (lo, hi + 1))
        .collect();
    assert_eq!(letters, expected);
    assert_eq!(consumed(r"/\p{gc=L}/u")[0], letters);
    assert_eq!(consumed(r"/\p{General_Category=Letter}/u")[0], letters);
    // `\P` and a negated class of `\p` are the same complement.
    assert_eq!(consumed(r"/\P{L}/u"), consumed(r"/[^\p{L}]/u"));
    assert_eq!(consumed(r"/[\p{L}\P{L}]/u"), vec![vec![(0, 0x11_0000)]]);
    // Without `u`, `\p` is the letter p.
    assert_eq!(consumed(r"/\p/")[0], vec![(0x70, 0x71)]);
    for token in [
        r"/\p{Letter_}/u",
        r"/\p{letter}/u",
        r"/\p{sc=L}/u",
        r"/\p{L/u",
    ] {
        assert_eq!(
            regexp::literal(&JsText::from(token)),
            Err(regexp::Error::Syntax("invalid property name")),
            "{token}"
        );
    }
}

#[test]
fn ignore_case_closes_the_consumed_set_before_building_the_prefilter() {
    let token = JsText::from("/[a-z]x/iu");
    let matcher = regexp::literal(&token).unwrap();
    assert_eq!(
        matcher.first.as_ref().unwrap().ranges(),
        &[(0x41, 0x5B), (0x61, 0x7B), (0x17F, 0x180), (0x212A, 0x212B)]
    );
    assert_eq!(
        matcher.required.as_ref().unwrap().ranges(),
        &[(0x58, 0x59), (0x78, 0x79)]
    );
    assert_eq!(consumed("/[a-z]/i"), vec![vec![(0x41, 0x5B), (0x61, 0x7B)]]);
    assert_eq!(
        consumed(r"/\u{10400}/iu"),
        vec![vec![(0x1_0400, 0x1_0401), (0x1_0428, 0x1_0429)]]
    );
    for token in ["/k/iu", r"/\W/iu", r"/[\Wk]/iu", "/[^a]/i"] {
        let matcher = regexp::literal(&JsText::from(token)).unwrap();
        assert!(matcher.unicode_data, "{token}");
    }
    for token in ["/ß/i", r"/[\d\s]\w/i", "/1(?:ß){0}/iu", "/./iu"] {
        let matcher = regexp::literal(&JsText::from(token)).unwrap();
        assert!(!matcher.unicode_data, "{token}");
    }
}

#[test]
fn ignore_case_respects_the_three_kinds_of_set_negation() {
    let has = |token, point| {
        consumed(token)[0]
            .iter()
            .any(|&(start, end)| (start..end).contains(&point))
    };
    for point in ['k', 'K', '\u{212A}', 's', 'S', '\u{017F}'].map(u32::from) {
        assert!(has(r"/\w/iu", point));
        assert!(!has(r"/\W/iu", point));
        assert!(!has(r"/[^\w]/iu", point));
        assert!(!has("/[^a-z]/iu", point));
    }
    let kelvin = 0x212A;
    assert!(has(r"/\W/i", kelvin));
    assert!(has(r"/[\Wk]/iu", kelvin));
    assert!(!has(r"/[^\Wk]/iu", kelvin));
    for point in ['a', 'A'].map(u32::from) {
        assert!(has(r"/\P{Ll}/iu", point));
        assert!(!has(r"/[^\p{Ll}]/iu", point));
        assert!(has(r"/\p{Ll}/iu", point));
    }
}

#[test]
fn ignore_case_keeps_unsupported_comparisons_refused() {
    for (token, construct) in [
        (r"/\1/i", "a legacy decimal escape"),
        ("/(?<=a)b/i", "a lookbehind assertion"),
        ("/(?=a)a/i", "a lookahead assertion"),
        ("/(?-i:a)/i", "a scoped flag group"),
        (r"/\b/iu", "a word-boundary assertion"),
    ] {
        assert_eq!(
            regexp::literal(&JsText::from(token)),
            Err(regexp::Error::Unsupported(construct)),
            "{token}"
        );
    }
}

#[test]
fn backreferences_only_observe_completed_live_captures() {
    for token in [
        r"/^\1(.)$/iu",
        r"/^(\1.)$/iu",
        r"/^(.){0}\1$/iu",
        r"/(?:|(.)\1)/iu",
    ] {
        let matcher = regexp::literal(&JsText::from(token)).unwrap();
        assert_eq!(matcher.state_slots, 0, "{token}");
        assert!(
            !matcher
                .steps
                .iter()
                .any(|step| matches!(step, regexp::Step::Backreference { .. })),
            "{token}"
        );
    }
    for token in [
        r"/(x)(?<n>.)(y)\k<n>/i",
        r"/[\(](.)(y)\1/v",
        r"/(?<\u{10400}>.)\k<𐐀>/",
    ] {
        let matcher = regexp::literal(&JsText::from(token)).unwrap();
        assert_eq!(matcher.state_slots, 1, "{token}");
        assert!(
            matcher
                .steps
                .iter()
                .any(|step| matches!(step, regexp::Step::Backreference { slot: 0, .. })),
            "{token}"
        );
    }
    assert!(matches!(
        regexp::literal(&JsText::from(r"/(a)\12/u")),
        Err(regexp::Error::Syntax(_))
    ));
    assert!(matches!(
        regexp::literal(&JsText::from(r"/(?<n>.)\k<m>/")),
        Err(regexp::Error::Syntax(_))
    ));
    assert!(matches!(
        regexp::literal(&JsText::from(r"/(?<n>.)(?:(?<n>.)|.)\k<n>/")),
        Err(regexp::Error::Syntax("duplicate named capture"))
    ));
}

#[test]
fn unicode_sets_classes_compute_their_operations() {
    // `v` reads code points as `u` does.
    assert_eq!(consumed(r"/\p{L}/v"), consumed(r"/\p{L}/u"));
    assert_eq!(consumed("/[^a]/v"), consumed("/[^a]/u"));
    assert!(regexp::literal(&JsText::from("/a/v")).unwrap().unicode());
    assert_eq!(
        consumed(r"/[\p{ASCII}&&\p{L}]/v"),
        vec![vec![(0x41, 0x5B), (0x61, 0x7B)]]
    );
    assert_eq!(
        consumed(r"/[[a-z]--[aeiou]]/v"),
        vec![vec![
            (0x62, 0x65),
            (0x66, 0x69),
            (0x6A, 0x6F),
            (0x70, 0x75),
            (0x76, 0x7B)
        ]]
    );
    assert_eq!(
        consumed(r"/[[a-c][x-z]\q{m}]/v"),
        vec![vec![(0x61, 0x64), (0x6D, 0x6E), (0x78, 0x7B)]]
    );
    assert_eq!(
        consumed(r"/[\-\&]/v"),
        vec![vec![(0x26, 0x27), (0x2D, 0x2E)]]
    );
    // Under `i` a `v` class complements folded characters, so `\P` and a
    // negated class agree, where under `u` they do not.
    let has = |token, point| {
        consumed(token)[0]
            .iter()
            .any(|&(start, end)| (start..end).contains(&point))
    };
    for point in ['a', 'A'].map(u32::from) {
        assert!(!has(r"/\P{Ll}/iv", point));
        assert!(!has(r"/[^\p{Ll}]/iv", point));
        assert!(has(r"/\p{Ll}/iv", point));
        assert!(has(r"/\P{Ll}/iu", point));
    }
    for point in ['k', 'K', '\u{212A}'].map(u32::from) {
        assert!(has(r"/[\w--\q{k}]/iv", 0x61));
        assert!(!has(r"/[\w--\q{K}]/iv", point));
        assert!(!has(r"/\W/iv", point));
        assert!(has(r"/[\p{Lu}&&k]/iv", point));
    }
}

#[test]
fn unicode_sets_classes_try_strings_longest_first() {
    let shape_of = |token| shape(&regexp::parse_literal(&JsText::from(token)).unwrap().expr);
    // A trie: each continuation before its end, then the single
    // characters, then the empty string.
    assert_eq!(
        shape_of(r"/[\q{abc|d||ef|ab}xa]/v"),
        json!([
            "alternatives",
            [
                "sequence",
                ["set", 97, 98],
                [
                    "alternatives",
                    [
                        "sequence",
                        ["set", 98, 99],
                        ["alternatives", ["set", 99, 100], ["empty"]]
                    ],
                    ["empty"]
                ]
            ],
            ["sequence", ["set", 101, 102], ["set", 102, 103]],
            ["set", 100, 101, 120, 121],
            ["empty"]
        ])
    );
    // Strings take part in the operations, and folding under `i`.
    assert_eq!(
        shape_of(r"/[\q{ab|cd}--\q{ab}]/v"),
        json!(["sequence", ["set", 99, 100], ["set", 100, 101]])
    );
    assert_eq!(
        shape_of(r"/[\q{AB}&&\q{ab}]/iv"),
        json!(["sequence", ["set", 65, 66, 97, 98], ["set", 66, 67, 98, 99]])
    );
    // A property of strings: one branch per first code point, each a
    // single consume of the second.
    let parsed = regexp::parse_literal(&JsText::from(r"/^\p{RGI_Emoji_Flag_Sequence}$/v")).unwrap();
    let regexp::Expr::Sequence(terms) = &parsed.expr else {
        panic!("a sequence");
    };
    let regexp::Expr::Alternatives(arms) = &terms[1] else {
        panic!("a class with strings is a choice: {:?}", terms[1]);
    };
    let (_, sequences) = nts_unicode::string_property("RGI_Emoji_Flag_Sequence").unwrap();
    let firsts: std::collections::BTreeSet<u32> = sequences.iter().map(|s| s[0]).collect();
    assert_eq!(arms.len(), firsts.len());
    assert!(arms.iter().all(|arm| matches!(
        arm,
        regexp::Expr::Sequence(pair) if pair.len() == 2
    )));
    assert!(
        regexp::literal(&JsText::from(r"/\p{RGI_Emoji}+/v"))
            .unwrap()
            .unicode_data
    );
}

#[test]
fn unicode_sets_syntax_errors() {
    for token in [
        r"/[^\q{ab}]/v",
        r"/[^\p{RGI_Emoji}]/v",
        r"/\P{RGI_Emoji}/v",
        r"/\p{RGI_Emoji}/u",
        r"/[a&&b--c]/v",
        r"/[ab&&c]/v",
        r"/[a&&bc]/v",
        r"/[a-z&&b]/v",
        r"/[a&&&b]/v",
        r"/[a&&]/v",
        "/[(]/v",
        "/[a-]/v",
        "/[-a]/v",
        "/[a!!b]/v",
        r"/[\q{\d}]/v",
        r"/[\q{ab]/v",
        r"/[\d-z]/v",
        "/[z-a]/v",
        "/a/uv",
    ] {
        assert!(
            matches!(
                regexp::literal(&JsText::from(token)),
                Err(regexp::Error::Syntax(_))
            ),
            "{token}: {:?}",
            regexp::literal(&JsText::from(token))
        );
    }
    for token in [
        r"/[^\q{a|b}]/v",
        r"/[^[\q{a}--b]]/v",
        "/[&!]/v",
        "/[]/v",
        "/[^]/v",
    ] {
        assert!(regexp::literal(&JsText::from(token)).is_ok(), "{token}");
    }
}

#[test]
fn unicode_prefilters_search_the_units_a_character_begins_with() {
    let matcher = regexp::literal(&JsText::from(r"/[\u{10400}-\u{1044F}é]x/u")).unwrap();
    // Deseret's lead surrogate stands for its whole block.
    assert_eq!(
        matcher.first.as_ref().unwrap().ranges(),
        &[(0xE9, 0xEA), (0xD801, 0xD802)]
    );
    assert!(matcher.unicode());
    let set = regexp::CharacterSet::from_ranges(vec![(0x41, 0x5B)]);
    assert!(!matcher.decodes(&set));
    let surrogates = regexp::CharacterSet::from_ranges(vec![(0xDC00, 0xE000)]);
    assert!(matcher.decodes(&surrogates));
}

#[test]
fn a_pattern_whose_prefilter_is_empty_matches_nothing() {
    // An empty `first` (no unit can begin a match) or an empty `required`
    // (one set every match must consume has no members) rules out every
    // subject; a set with one member does not.
    for token in [r"/[]/", r"/\P{Any}/u", r"/[^\p{Any}]/u", r"/x[]/u"] {
        let matcher = regexp::literal(&JsText::from(token)).unwrap();
        assert!(matcher.matches_nothing(), "{token}");
    }
    for token in [r"/[a]/", r"/\p{Any}/u", r"/x[a]/u", r"/[]?/", r"/x|[]/"] {
        let matcher = regexp::literal(&JsText::from(token)).unwrap();
        assert!(!matcher.matches_nothing(), "{token}");
    }
}

#[test]
fn a_property_escape_marks_its_matcher_as_unicode_data() {
    // A step consuming a set generated from the UCD owes the data's notice;
    // a hand-written class, `\s` and `\w` (ECMA-262's own lists), and a
    // property the graph drops with its repeat do not.
    for token in [
        r"/\p{L}/u",
        r"/[\P{Lu}x]/u",
        r"/a|\p{Script=Greek}/u",
        r"/\p{L}?/u",
        r"/x\p{L}{0,1}/u",
        r"/\p{L}{0}\p{N}/u",
    ] {
        let matcher = regexp::literal(&JsText::from(token)).unwrap();
        assert!(matcher.unicode_data, "{token}");
    }
    for token in [
        r"/[a-z]/u",
        r"/\s\w./u",
        r"/\u{1F600}/u",
        r"/\p{L}{0}/u",
        r"/x(?:a|[\p{L}]){0}y/u",
        r"/\p{L}{0}[a-z]/u",
    ] {
        let matcher = regexp::literal(&JsText::from(token)).unwrap();
        assert!(!matcher.unicode_data, "{token}");
    }
}

#[test]
fn an_escaped_lead_without_an_escaped_trail_leaves_the_next_escape_whole() {
    // `\uD800` then `\d`, `\u0041` or `\x41`: the lookahead for a trail
    // gives back everything it read, so the next escape means itself.
    for (token, members) in [
        (r"/\uD800\d/u", [0x31, 0x39, 0x64]),
        (r"/\uD800\u0041/u", [0x41, 0x41, 0x5C]),
        (r"/\uD800\x41/u", [0x41, 0x41, 0x78]),
    ] {
        let parsed = regexp::parse_literal(&JsText::from(token)).unwrap();
        let regexp::Expr::Sequence(terms) = &parsed.expr else {
            panic!("{token} is a sequence");
        };
        let sets: Vec<_> = terms
            .iter()
            .map(|term| match term {
                regexp::Expr::Consume { set, .. } => set,
                other => panic!("{token}: {other:?}"),
            })
            .collect();
        assert_eq!(sets.len(), 2, "{token}");
        assert_eq!(sets[0].ranges(), [(0xD800, 0xD801)], "{token}");
        let has = |point: u32| {
            sets[1]
                .ranges()
                .iter()
                .any(|&(start, end)| (start..end).contains(&point))
        };
        assert!(has(members[0]) && has(members[1]), "{token}");
        assert!(!has(members[2]), "{token} reads the backslash as text");
    }
}
