//! The properties of strings that `v`-mode property escapes name
//! (`\p{RGI_Emoji}` and the rest), from the emoji data files. Each is a set
//! of strings: its one-code-point members as sorted, merged inclusive
//! ranges, and its longer members as code-point sequences, sorted.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::ucd_text::{parse_cp, parse_mapping};

/// ECMA-262's table of binary Unicode properties of strings. `RGI_Emoji` is
/// the union of the other six.
pub(crate) const PROPERTIES: &[&str] = &[
    "Basic_Emoji",
    "Emoji_Keycap_Sequence",
    "RGI_Emoji",
    "RGI_Emoji_Flag_Sequence",
    "RGI_Emoji_Modifier_Sequence",
    "RGI_Emoji_Tag_Sequence",
    "RGI_Emoji_ZWJ_Sequence",
];

#[derive(Default)]
pub(crate) struct StringSet {
    pub(crate) code_points: Vec<(u32, u32)>,
    pub(crate) strings: BTreeSet<Vec<u32>>,
}

/// `emoji-sequences.txt` and `emoji-zwj-sequences.txt`: `span-or-sequence ;
/// property ; name`.
pub(crate) fn build(files: &[(&str, &str)]) -> BTreeMap<&'static str, StringSet> {
    let mut sets: BTreeMap<&'static str, StringSet> = PROPERTIES
        .iter()
        .map(|&name| (name, StringSet::default()))
        .collect();
    for &(ctx, text) in files {
        for raw in text.lines() {
            let line = raw.split('#').next().expect("split").trim();
            if line.is_empty() {
                continue;
            }
            let fields: Vec<&str> = line.split(';').map(str::trim).collect();
            assert!(fields.len() >= 2, "{ctx}: malformed line {raw:?}");
            let name = PROPERTIES
                .iter()
                .copied()
                .find(|&name| name == fields[1] && name != "RGI_Emoji")
                .unwrap_or_else(|| panic!("{ctx}: unknown property {:?}", fields[1]));
            let set = sets.get_mut(name).expect("listed");
            if let Some((lo, hi)) = fields[0].split_once("..") {
                let (lo, hi) = (parse_cp(lo, ctx), parse_cp(hi, ctx));
                assert!(lo <= hi, "{ctx}: inverted range {raw:?}");
                set.code_points.push((lo, hi));
            } else {
                let sequence = parse_mapping(fields[0], ctx);
                match sequence[..] {
                    [cp] => set.code_points.push((cp, cp)),
                    _ => {
                        set.strings.insert(sequence);
                    }
                }
            }
        }
    }
    let mut union = StringSet::default();
    for (&name, set) in &sets {
        if name != "RGI_Emoji" {
            assert!(
                !set.code_points.is_empty() || !set.strings.is_empty(),
                "{name} is empty"
            );
            union.code_points.extend(&set.code_points);
            union.strings.extend(set.strings.iter().cloned());
        }
    }
    sets.insert("RGI_Emoji", union);
    for set in sets.values_mut() {
        set.code_points = crate::properties::normalize(std::mem::take(&mut set.code_points));
    }
    sets
}

pub(crate) fn emit(out: &mut String, sets: &BTreeMap<&'static str, StringSet>) {
    for (index, set) in sets.values().enumerate() {
        let _ = write!(
            out,
            "static STRINGS_{index}_CODE_POINTS: [(u32, u32); {}] = [",
            set.code_points.len()
        );
        for (lo, hi) in &set.code_points {
            let _ = write!(out, "({lo:#x}, {hi:#x}),");
        }
        let _ = writeln!(out, "];");
        let _ = writeln!(out, "static STRINGS_{index}: &[&[u32]] = &[");
        for string in &set.strings {
            let units: Vec<String> = string.iter().map(|cp| format!("{cp:#x}")).collect();
            let _ = writeln!(out, "    &[{}],", units.join(", "));
        }
        let _ = writeln!(out, "];");
    }
    let _ = writeln!(
        out,
        "pub(crate) fn string_property(name: &str) -> Option<(&'static [(u32, u32)], &'static [&'static [u32]])> {{"
    );
    let _ = writeln!(out, "    match name {{");
    for (index, name) in sets.keys().enumerate() {
        let _ = writeln!(
            out,
            "        {name:?} => Some((&STRINGS_{index}_CODE_POINTS, STRINGS_{index})),"
        );
    }
    let _ = writeln!(out, "        _ => None,");
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, "}}");
}
