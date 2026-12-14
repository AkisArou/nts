//! The property model behind `RegExp` property escapes (`\p{…}` and `\P{…}`),
//! built from the vendored UCD and emitted as sorted, merged, inclusive
//! code-point ranges with a name lookup per property kind.
//!
//! ECMA-262 accepts exactly the names it lists, with no loose matching:
//!
//! - `General_Category` (`gc`): every value alias in
//!   `PropertyValueAliases.txt`, including the derived groups (`L`, `LC`,
//!   `C`, …), which are unions of the two-letter categories;
//! - `Script` (`sc`) and `Script_Extensions` (`scx`): every value alias
//!   except `Katakana_Or_Hiragana`, which ECMA-262's value table omits;
//! - a lone name: a `General_Category` value or one of the binary
//!   properties in [`BINARY`], under its `PropertyAliases.txt` names except
//!   the ones in [`OMITTED_ALIASES`], which ECMA-262's table leaves out.
//!
//! Every set is built from the files' facts alone. A parse failure, an
//! unknown script name or a property missing from its file fails the build.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::ucd_text::parse_cp;

const CODE_POINTS: usize = 0x11_0000;

/// Where a binary property's membership comes from.
#[derive(Clone, Copy)]
enum Source {
    PropList,
    DerivedCore,
    DerivedNormalization,
    EmojiData,
    /// `UnicodeData.txt` field 9.
    BidiMirrored,
    /// `Any`, `ASCII` and `Assigned`: defined by ECMA-262, not the UCD.
    Ecma,
}

/// ECMA-262's table of binary Unicode properties, by canonical name.
const BINARY: &[(&str, Source)] = &[
    ("ASCII", Source::Ecma),
    ("ASCII_Hex_Digit", Source::PropList),
    ("Alphabetic", Source::DerivedCore),
    ("Any", Source::Ecma),
    ("Assigned", Source::Ecma),
    ("Bidi_Control", Source::PropList),
    ("Bidi_Mirrored", Source::BidiMirrored),
    ("Case_Ignorable", Source::DerivedCore),
    ("Cased", Source::DerivedCore),
    ("Changes_When_Casefolded", Source::DerivedCore),
    ("Changes_When_Casemapped", Source::DerivedCore),
    ("Changes_When_Lowercased", Source::DerivedCore),
    ("Changes_When_NFKC_Casefolded", Source::DerivedNormalization),
    ("Changes_When_Titlecased", Source::DerivedCore),
    ("Changes_When_Uppercased", Source::DerivedCore),
    ("Dash", Source::PropList),
    ("Default_Ignorable_Code_Point", Source::DerivedCore),
    ("Deprecated", Source::PropList),
    ("Diacritic", Source::PropList),
    ("Emoji", Source::EmojiData),
    ("Emoji_Component", Source::EmojiData),
    ("Emoji_Modifier", Source::EmojiData),
    ("Emoji_Modifier_Base", Source::EmojiData),
    ("Emoji_Presentation", Source::EmojiData),
    ("Extended_Pictographic", Source::EmojiData),
    ("Extender", Source::PropList),
    ("Grapheme_Base", Source::DerivedCore),
    ("Grapheme_Extend", Source::DerivedCore),
    ("Hex_Digit", Source::PropList),
    ("IDS_Binary_Operator", Source::PropList),
    ("IDS_Trinary_Operator", Source::PropList),
    ("ID_Continue", Source::DerivedCore),
    ("ID_Start", Source::DerivedCore),
    ("Ideographic", Source::PropList),
    ("Join_Control", Source::PropList),
    ("Logical_Order_Exception", Source::PropList),
    ("Lowercase", Source::DerivedCore),
    ("Math", Source::DerivedCore),
    ("Noncharacter_Code_Point", Source::PropList),
    ("Pattern_Syntax", Source::PropList),
    ("Pattern_White_Space", Source::PropList),
    ("Quotation_Mark", Source::PropList),
    ("Radical", Source::PropList),
    ("Regional_Indicator", Source::PropList),
    ("Sentence_Terminal", Source::PropList),
    ("Soft_Dotted", Source::PropList),
    ("Terminal_Punctuation", Source::PropList),
    ("Unified_Ideograph", Source::PropList),
    ("Uppercase", Source::DerivedCore),
    ("Variation_Selector", Source::PropList),
    ("White_Space", Source::PropList),
    ("XID_Continue", Source::DerivedCore),
    ("XID_Start", Source::DerivedCore),
];

/// The `PropertyAliases.txt` names of ECMA-262's binary properties that its
/// table leaves out: `White_Space` is `White_Space` or `space`, never its
/// UCD short name. V8 accepts `WSpace` as well; TypeScript's checker, like
/// the specification, refuses it. The build asserts each is still a UCD
/// alias.
const OMITTED_ALIASES: &[&str] = &["WSpace"];

/// The script value ECMA-262 leaves out of its Script table. It names no
/// code point in `Scripts.txt`, which the build asserts.
const OMITTED_SCRIPT: &str = "Katakana_Or_Hiragana";

/// The text of every file the model reads.
pub(crate) struct Files<'a> {
    pub(crate) unicode_data: &'a str,
    pub(crate) prop_list: &'a str,
    pub(crate) derived_core: &'a str,
    pub(crate) derived_normalization: &'a str,
    pub(crate) emoji_data: &'a str,
    pub(crate) scripts: &'a str,
    pub(crate) script_extensions: &'a str,
    pub(crate) property_aliases: &'a str,
    pub(crate) property_value_aliases: &'a str,
}

type Ranges = Vec<(u32, u32)>;

/// One property kind's values: the names a pattern may spell, and the set
/// each names.
#[derive(Default)]
pub(crate) struct Kind {
    pub(crate) values: Vec<(Vec<String>, Ranges)>,
}

pub(crate) struct Model {
    pub(crate) general_category: Kind,
    pub(crate) script: Kind,
    pub(crate) script_extensions: Kind,
    pub(crate) binary: Kind,
}

/// The data lines of a UCD file, comments and blanks dropped, as trimmed
/// `;`-separated fields.
fn data_lines(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.lines().filter_map(|raw| {
        let line = raw.split('#').next().expect("split").trim();
        (!line.is_empty()).then(|| line.split(';').map(str::trim).collect())
    })
}

fn parse_span(span: &str, ctx: &str) -> (u32, u32) {
    let (lo, hi) = if let Some((a, b)) = span.split_once("..") {
        (parse_cp(a, ctx), parse_cp(b, ctx))
    } else {
        let cp = parse_cp(span, ctx);
        (cp, cp)
    };
    assert!(lo <= hi, "{ctx}: inverted range {span:?}");
    (lo, hi)
}

/// Sorted, merged inclusive ranges.
pub(crate) fn normalize(mut ranges: Ranges) -> Ranges {
    ranges.sort_unstable();
    let mut out: Ranges = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        match out.last_mut() {
            Some(last) if lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

fn complement(ranges: &[(u32, u32)]) -> Ranges {
    let mut out = Vec::new();
    let mut next = 0;
    for &(lo, hi) in ranges {
        if next < lo {
            out.push((next, lo - 1));
        }
        next = hi + 1;
    }
    if next < 0x11_0000 {
        out.push((next, 0x10_FFFF));
    }
    out
}

/// `span ; Name` files (`PropList`, the derived files, emoji-data, Scripts):
/// each name's ranges. Lines with more fields (a property's value) are kept
/// under their property name and ignored by the binary lookups.
fn spans_by_name<'a>(text: &'a str, ctx: &str) -> BTreeMap<&'a str, Ranges> {
    let mut by_name: BTreeMap<&str, Ranges> = BTreeMap::new();
    for fields in data_lines(text) {
        if fields.len() != 2 {
            continue;
        }
        by_name
            .entry(fields[1])
            .or_default()
            .push(parse_span(fields[0], ctx));
    }
    by_name
        .into_iter()
        .map(|(name, ranges)| (name, normalize(ranges)))
        .collect()
}

/// A per-code-point column read from `UnicodeData.txt`, its `First>`/`Last>`
/// pairs expanded. Unlisted code points keep `default`.
fn unicode_data_column<'a>(text: &'a str, field: usize, default: &'a str) -> Vec<&'a str> {
    let mut column = vec![default; CODE_POINTS];
    let mut first = None;
    for line in text.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split(';').collect();
        let cp = parse_cp(fields[0], "UnicodeData");
        let value = fields[field];
        if fields[1].ends_with(", First>") {
            first = Some(cp);
            continue;
        }
        let lo = if fields[1].ends_with(", Last>") {
            first.take().expect("UnicodeData: Last> without First>")
        } else {
            cp
        };
        for slot in &mut column[lo as usize..=cp as usize] {
            *slot = value;
        }
    }
    assert!(first.is_none(), "UnicodeData: First> without Last>");
    column
}

fn ranges_where(column: &[&str], mut keep: impl FnMut(&str) -> bool) -> Ranges {
    let mut out: Ranges = Vec::new();
    for (cp, value) in column.iter().enumerate() {
        if keep(value) {
            let cp = u32::try_from(cp).expect("code point fits");
            match out.last_mut() {
                Some(last) if last.1 + 1 == cp => last.1 = cp,
                _ => out.push((cp, cp)),
            }
        }
    }
    out
}

/// `PropertyValueAliases.txt`: for one property, each value's names in file
/// order (short name first, then the long name and any extra aliases).
fn value_aliases<'a>(text: &'a str, property: &str) -> Vec<Vec<&'a str>> {
    data_lines(text)
        .filter(|fields| fields[0] == property)
        .map(|fields| fields[1..].to_vec())
        .collect()
}

fn owned(names: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        if !out.iter().any(|seen| seen == name) {
            out.push((*name).to_owned());
        }
    }
    out
}

fn general_category(files: &Files<'_>) -> Kind {
    let column = unicode_data_column(files.unicode_data, 2, "Cn");
    let mut kind = Kind::default();
    let leaves = |prefix: &str| -> Vec<String> {
        value_aliases(files.property_value_aliases, "gc")
            .iter()
            .map(|names| names[0].to_owned())
            .filter(|short| short.len() == 2 && short != "LC" && short.starts_with(prefix))
            .collect()
    };
    for names in value_aliases(files.property_value_aliases, "gc") {
        let short = names[0];
        let members: Vec<String> = match short {
            "LC" => vec!["Ll".into(), "Lt".into(), "Lu".into()],
            _ if short.len() == 1 => leaves(short),
            _ if short.len() == 2 => vec![short.to_owned()],
            _ => panic!("PropertyValueAliases: unexpected gc value {short:?}"),
        };
        assert!(!members.is_empty(), "gc={short} has no categories");
        let ranges = ranges_where(&column, |value| members.iter().any(|m| m == value));
        assert!(!ranges.is_empty(), "gc={short} is empty");
        kind.values.push((owned(&names), ranges));
    }
    kind
}

/// Script and `Script_Extensions`. A code point `ScriptExtensions.txt` does
/// not list has its Script as its only extension.
fn scripts(files: &Files<'_>) -> (Kind, Kind) {
    let aliases = value_aliases(files.property_value_aliases, "sc");
    let index_of_long: BTreeMap<&str, usize> = aliases
        .iter()
        .enumerate()
        .map(|(index, names)| (names[1], index))
        .collect();
    let index_of_short: BTreeMap<&str, usize> = aliases
        .iter()
        .enumerate()
        .map(|(index, names)| (names[0], index))
        .collect();
    let unknown = index_of_short["Zzzz"];
    let mut script = vec![unknown; CODE_POINTS];
    for fields in data_lines(files.scripts) {
        let (lo, hi) = parse_span(fields[0], "Scripts");
        let value = *index_of_long
            .get(fields[1])
            .unwrap_or_else(|| panic!("Scripts: unknown script {:?}", fields[1]));
        for slot in &mut script[lo as usize..=hi as usize] {
            *slot = value;
        }
    }
    let mut extensions: Vec<Option<Vec<usize>>> = vec![None; CODE_POINTS];
    for fields in data_lines(files.script_extensions) {
        let (lo, hi) = parse_span(fields[0], "ScriptExtensions");
        let values: Vec<usize> = fields[1]
            .split_whitespace()
            .map(|short| {
                *index_of_short
                    .get(short)
                    .unwrap_or_else(|| panic!("ScriptExtensions: unknown script {short:?}"))
            })
            .collect();
        for slot in &mut extensions[lo as usize..=hi as usize] {
            *slot = Some(values.clone());
        }
    }
    let mut sc: Vec<Ranges> = vec![Vec::new(); aliases.len()];
    let mut scx: Vec<Ranges> = vec![Vec::new(); aliases.len()];
    let push = |sets: &mut Vec<Ranges>, value: usize, cp: u32| {
        let ranges = &mut sets[value];
        match ranges.last_mut() {
            Some(last) if last.1 + 1 == cp => last.1 = cp,
            _ => ranges.push((cp, cp)),
        }
    };
    for (cp, &value) in script.iter().enumerate() {
        let cp = u32::try_from(cp).expect("code point fits");
        push(&mut sc, value, cp);
        match &extensions[cp as usize] {
            Some(values) => {
                for &value in values {
                    push(&mut scx, value, cp);
                }
            }
            None => push(&mut scx, value, cp),
        }
    }
    let mut script_kind = Kind::default();
    let mut extensions_kind = Kind::default();
    for ((names, sc), scx) in aliases.iter().zip(sc).zip(scx) {
        if names[1] == OMITTED_SCRIPT {
            assert!(
                sc.is_empty(),
                "{OMITTED_SCRIPT} now names code points: ECMA-262's Script table must be read again"
            );
            continue;
        }
        assert!(
            !sc.is_empty() || !scx.is_empty(),
            "script {names:?} is empty"
        );
        script_kind.values.push((owned(names), sc));
        extensions_kind.values.push((owned(names), scx));
    }
    (script_kind, extensions_kind)
}

fn binary(files: &Files<'_>) -> Kind {
    let prop_list = spans_by_name(files.prop_list, "PropList");
    let derived_core = spans_by_name(files.derived_core, "DerivedCoreProperties");
    let derived_normalization =
        spans_by_name(files.derived_normalization, "DerivedNormalizationProps");
    let emoji_data = spans_by_name(files.emoji_data, "emoji-data");
    let column = unicode_data_column(files.unicode_data, 2, "Cn");
    let assigned = ranges_where(&column, |value| value != "Cn");
    let mirrored = ranges_where(&unicode_data_column(files.unicode_data, 9, "N"), |value| {
        value == "Y"
    });
    let names_of: BTreeMap<&str, Vec<&str>> = data_lines(files.property_aliases)
        .map(|fields| (fields[1], fields))
        .collect();
    for omitted in OMITTED_ALIASES {
        assert!(
            names_of.values().flatten().any(|alias| alias == omitted),
            "{omitted} is no longer a PropertyAliases name: ECMA-262's binary table must be read again"
        );
    }
    let mut kind = Kind::default();
    for &(name, source) in BINARY {
        let from = |file: &BTreeMap<&str, Ranges>, ctx: &str| -> Ranges {
            file.get(name)
                .unwrap_or_else(|| panic!("{ctx} has no {name}"))
                .clone()
        };
        let ranges = match source {
            Source::PropList => from(&prop_list, "PropList"),
            Source::DerivedCore => from(&derived_core, "DerivedCoreProperties"),
            Source::DerivedNormalization => {
                from(&derived_normalization, "DerivedNormalizationProps")
            }
            Source::EmojiData => from(&emoji_data, "emoji-data"),
            Source::BidiMirrored => mirrored.clone(),
            Source::Ecma => match name {
                "Any" => vec![(0, 0x10_FFFF)],
                "ASCII" => vec![(0, 0x7F)],
                "Assigned" => assigned.clone(),
                _ => unreachable!("ECMA-262 defines only Any, ASCII and Assigned"),
            },
        };
        let names = match source {
            Source::Ecma => vec![name],
            _ => names_of
                .get(name)
                .unwrap_or_else(|| panic!("PropertyAliases has no {name}"))
                .clone(),
        };
        assert!(
            names.contains(&name),
            "PropertyAliases does not name {name}"
        );
        let names: Vec<&str> = names
            .into_iter()
            .filter(|alias| !OMITTED_ALIASES.contains(alias))
            .collect();
        kind.values.push((owned(&names), ranges));
    }
    kind
}

pub(crate) fn build(files: &Files<'_>) -> Model {
    let general_category = general_category(files);
    let (script, script_extensions) = scripts(files);
    let binary = binary(files);
    let model = Model {
        general_category,
        script,
        script_extensions,
        binary,
    };
    assert_invariants(&model);
    model
}

fn assert_invariants(model: &Model) {
    // The two-letter categories partition the code space.
    let mut seen = 0u64;
    for (names, ranges) in &model.general_category.values {
        if names[0].len() == 2 && names[0] != "LC" {
            seen += ranges
                .iter()
                .map(|(lo, hi)| u64::from(hi - lo + 1))
                .sum::<u64>();
        }
    }
    assert_eq!(
        seen, 0x11_0000,
        "the general categories do not partition the code space"
    );
    let any = model
        .binary
        .values
        .iter()
        .find(|(names, _)| names[0] == "Any")
        .expect("Any");
    assert_eq!(any.1, complement(&[]));
    // A lone name is a general category or a binary property, never both.
    for (names, _) in &model.binary.values {
        for name in names {
            assert!(
                !model
                    .general_category
                    .values
                    .iter()
                    .any(|(gc, _)| gc.contains(name)),
                "{name} is both a general category and a binary property"
            );
        }
    }
}

/// Emit each distinct set once and one lookup function per kind.
pub(crate) fn emit(out: &mut String, model: &Model) {
    let mut statics: BTreeMap<&Ranges, usize> = BTreeMap::new();
    let kinds = [
        ("general_category", &model.general_category),
        ("script", &model.script),
        ("script_extensions", &model.script_extensions),
        ("binary", &model.binary),
    ];
    for (_, kind) in kinds {
        for (_, ranges) in &kind.values {
            let next = statics.len();
            statics.entry(ranges).or_insert(next);
        }
    }
    let mut ordered: Vec<(&Ranges, usize)> = statics.iter().map(|(r, i)| (*r, *i)).collect();
    ordered.sort_by_key(|&(_, index)| index);
    for (ranges, index) in ordered {
        let _ = write!(
            out,
            "static SET_{index}: [(u32, u32); {}] = [",
            ranges.len()
        );
        for (lo, hi) in ranges {
            let _ = write!(out, "({lo:#x}, {hi:#x}),");
        }
        let _ = writeln!(out, "];");
    }
    for (function, kind) in kinds {
        let _ = writeln!(
            out,
            "pub(crate) fn {function}(name: &str) -> Option<&'static [(u32, u32)]> {{"
        );
        let _ = writeln!(out, "    match name {{");
        for (names, ranges) in &kind.values {
            let pattern: Vec<String> = names.iter().map(|name| format!("{name:?}")).collect();
            let _ = writeln!(
                out,
                "        {} => Some(&SET_{}),",
                pattern.join(" | "),
                statics[ranges]
            );
        }
        let _ = writeln!(out, "        _ => None,");
        let _ = writeln!(out, "    }}");
        let _ = writeln!(out, "}}");
        let upper = function.to_uppercase();
        let _ = writeln!(out, "pub(crate) static {upper}_NAMES: &[&[&str]] = &[");
        for (names, _) in &kind.values {
            let quoted: Vec<String> = names.iter().map(|name| format!("{name:?}")).collect();
            let _ = writeln!(out, "    &[{}],", quoted.join(", "));
        }
        let _ = writeln!(out, "];");
    }
}
