//! The case-insensitive `RegExp` model: the two canonicalizations ECMA-262's
//! `Canonicalize` chooses between, and the classes of characters each makes
//! equal ("orbits"), so a pattern compiler can close a character set under
//! case at compile time.
//!
//! - With `u` or `v`: simple case folding, `scf`, the `C` and `S` records of
//!   `CaseFolding.txt`.
//! - Otherwise, the legacy rule over UTF-16 code units: a unit's full
//!   uppercase mapping when that is a single code unit, except that a
//!   non-ASCII unit never becomes an ASCII one.
//!
//! Only orbits with more than one member are emitted, each with its
//! canonical value first, with a sorted member index beside them.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::ucd_text::parse_cp;

/// `CaseFolding.txt`: the simple folding (`C` and `S` records).
pub(crate) fn simple_folding(text: &str) -> BTreeMap<u32, u32> {
    let mut fold = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.split('#').next().expect("split").trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(';').map(str::trim).collect();
        assert!(fields.len() >= 3, "CaseFolding: malformed line {raw:?}");
        match fields[1] {
            "C" | "S" => {
                let from = parse_cp(fields[0], "CaseFolding");
                let to = parse_cp(fields[2], "CaseFolding");
                assert!(
                    fold.insert(from, to).is_none(),
                    "CaseFolding: two simple foldings of U+{from:X}"
                );
            }
            "F" | "T" => {}
            status => panic!("CaseFolding: unknown status {status:?}"),
        }
    }
    fold
}

/// The legacy canonicalization of each BMP code unit it changes, from the
/// full uppercase mapping: `single` holds the one-to-one mappings, and
/// `expands` says whether a code point's full mapping is not one code point.
pub(crate) fn legacy_canonicalization(
    single: &BTreeMap<u32, u32>,
    expands: impl Fn(u32) -> bool,
) -> BTreeMap<u32, u32> {
    single
        .range(..0x1_0000)
        .filter(|&(&from, &to)| !expands(from) && to <= 0xFFFF && !(from >= 128 && to < 128))
        .map(|(&from, &to)| (from, to))
        .collect()
}

/// The orbits of a canonicalization, canonical value first and the rest
/// ascending, ordered by canonical value.
pub(crate) fn orbits(canon: &BTreeMap<u32, u32>) -> Vec<Vec<u32>> {
    let mut by_target: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (&from, &to) in canon {
        assert!(
            !canon.contains_key(&to),
            "the canonicalization is not idempotent at U+{from:X} -> U+{to:X}"
        );
        by_target.entry(to).or_default().push(from);
    }
    by_target
        .into_iter()
        .map(|(target, mut members)| {
            members.sort_unstable();
            members.insert(0, target);
            members
        })
        .collect()
}

pub(crate) fn emit(out: &mut String, prefix: &str, orbits: &[Vec<u32>]) {
    let _ = writeln!(out, "pub(crate) static {prefix}_ORBITS: &[&[u32]] = &[");
    for orbit in orbits {
        let members: Vec<String> = orbit.iter().map(|cp| format!("{cp:#x}")).collect();
        let _ = writeln!(out, "    &[{}],", members.join(", "));
    }
    let _ = writeln!(out, "];");
    let mut members: Vec<(u32, usize)> = orbits
        .iter()
        .enumerate()
        .flat_map(|(index, orbit)| orbit.iter().map(move |&cp| (cp, index)))
        .collect();
    members.sort_unstable();
    for pair in members.windows(2) {
        assert!(pair[0].0 != pair[1].0, "U+{:X} is in two orbits", pair[0].0);
    }
    let _ = writeln!(
        out,
        "pub(crate) static {prefix}_MEMBERS: [(u32, u16); {}] = [",
        members.len()
    );
    for (cp, index) in members {
        let index = u16::try_from(index).expect("orbit index fits");
        let _ = write!(out, "({cp:#x}, {index}),");
    }
    let _ = writeln!(out, "];");
}
