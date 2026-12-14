//! Case-insensitive `RegExp` matching, decided at compile time: ECMA-262's
//! `Canonicalize` under its two rules, and the closure of a character set
//! under it, generated from the vendored UCD by `build.rs`.

use crate::properties::generated;

/// Which `Canonicalize` a pattern uses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Canonicalization {
    /// With `u` or `v`: simple case folding (`scf`), over code points.
    SimpleFolding,
    /// Without them: the full uppercase mapping when that is one code
    /// unit, never from a non-ASCII unit to an ASCII one, over code units.
    Legacy,
}

fn tables(rule: Canonicalization) -> (&'static [&'static [u32]], &'static [(u32, u16)]) {
    match rule {
        Canonicalization::SimpleFolding => (
            generated::SIMPLE_FOLDING_ORBITS,
            &generated::SIMPLE_FOLDING_MEMBERS,
        ),
        Canonicalization::Legacy => (generated::LEGACY_ORBITS, &generated::LEGACY_MEMBERS),
    }
}

/// The characters `Canonicalize` makes equal to `cp`, its canonical value
/// first; `None` when `cp` is equal only to itself.
#[must_use]
pub fn case_orbit(rule: Canonicalization, cp: u32) -> Option<&'static [u32]> {
    let (orbits, members) = tables(rule);
    let found = members
        .binary_search_by_key(&cp, |&(member, _)| member)
        .ok()?;
    Some(orbits[usize::from(members[found].1)])
}

/// `Canonicalize(cp)` under `rule`.
#[must_use]
pub fn canonicalize(rule: Canonicalization, cp: u32) -> u32 {
    case_orbit(rule, cp).map_or(cp, |orbit| orbit[0])
}

/// The characters whose canonical value is that of some member of `set`:
/// what a case-insensitive `CharacterSetMatcher` accepts for `set`. Both
/// the input and the result are sorted, merged inclusive ranges.
#[must_use]
pub fn case_closure(rule: Canonicalization, set: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let (orbits, _) = tables(rule);
    let contains = |cp: u32| {
        set.binary_search_by(|&(lo, hi)| {
            if hi < cp {
                std::cmp::Ordering::Less
            } else if lo > cp {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
    };
    let mut ranges = set.to_vec();
    for orbit in orbits {
        if orbit.iter().any(|&cp| contains(cp)) {
            ranges.extend(orbit.iter().map(|&cp| (cp, cp)));
        }
    }
    ranges.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        match out.last_mut() {
            Some(last) if lo <= last.1.saturating_add(1) => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Canonicalization::Legacy, Canonicalization::SimpleFolding, *};

    #[test]
    fn kelvin_and_long_s_fold_only_under_unicode() {
        assert_eq!(canonicalize(SimpleFolding, 0x212A), 0x6B); // Kelvin -> k
        assert_eq!(canonicalize(SimpleFolding, 0x4B), 0x6B);
        assert_eq!(canonicalize(SimpleFolding, 0x17F), 0x73); // long s -> s
        // Legacy: K and k meet at K; Kelvin's uppercase is itself, and long s
        // would uppercase to ASCII S, which the legacy rule forbids.
        assert_eq!(canonicalize(Legacy, 0x6B), 0x4B);
        assert_eq!(canonicalize(Legacy, 0x212A), 0x212A);
        assert_eq!(canonicalize(Legacy, 0x17F), 0x17F);
        assert_eq!(case_orbit(Legacy, 0x212A), None);
    }

    #[test]
    fn legacy_is_over_code_units() {
        // Deseret: folds under u; the legacy rule sees two surrogates.
        assert_eq!(canonicalize(SimpleFolding, 0x1_0428), 0x1_0428);
        assert_eq!(canonicalize(SimpleFolding, 0x1_0400), 0x1_0428);
        assert!(
            generated::LEGACY_MEMBERS
                .iter()
                .all(|&(cp, _)| cp <= 0xFFFF)
        );
        // Sharp s uppercases to two letters, so it is its own class.
        assert_eq!(canonicalize(Legacy, 0xDF), 0xDF);
    }

    #[test]
    fn closure_adds_whole_orbits() {
        let closed = case_closure(SimpleFolding, &[(0x61, 0x7A)]);
        assert_eq!(
            closed,
            vec![(0x41, 0x5A), (0x61, 0x7A), (0x17F, 0x17F), (0x212A, 0x212A)]
        );
        let closed = case_closure(Legacy, &[(0x61, 0x7A)]);
        assert_eq!(closed, vec![(0x41, 0x5A), (0x61, 0x7A)]);
        // Sigma's three forms are one class under both rules.
        assert_eq!(
            case_closure(SimpleFolding, &[(0x3C2, 0x3C2)]),
            vec![(0x3A3, 0x3A3), (0x3C2, 0x3C3)]
        );
        assert_eq!(
            case_closure(Legacy, &[(0x3C2, 0x3C2)]),
            vec![(0x3A3, 0x3A3), (0x3C2, 0x3C3)]
        );
    }
}
