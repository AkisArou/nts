//! Case-insensitive `RegExp` matching, decided at compile time: ECMA-262's
//! `Canonicalize` under its two rules, and the closure of a character set
//! under it, generated from the vendored UCD by `build.rs`.

use std::collections::HashSet;

use crate::properties::generated;

/// Which `Canonicalize` a pattern uses.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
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

/// A run of non-ASCII points with the same canonicalization delta.
/// An alternating run covers every second point between its endpoints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRange {
    pub first: u32,
    pub last: u32,
    pub delta: i32,
    pub step: u32,
}

/// The runs a program emits for a case-insensitive backreference. ASCII can
/// be computed arithmetically. Canonicalization preserves the UTF-16 width
/// of each point, so the two spans in a comparison have equal unit lengths.
#[must_use]
pub fn fold_ranges(rule: Canonicalization) -> Vec<FoldRange> {
    let (orbits, members) = tables(rule);
    let mut ranges: Vec<FoldRange> = Vec::new();
    for &(point, orbit) in members {
        let target = orbits[usize::from(orbit)][0];
        assert_eq!(point < 0x10000, target < 0x10000);
        if point < 0x80 || point == target {
            continue;
        }
        let delta = target.cast_signed() - point.cast_signed();
        if let Some(last) = ranges.last_mut() {
            let step = point - last.last;
            if last.delta == delta && (step == last.step || last.first == last.last && step == 2) {
                last.step = step;
                last.last = point;
                continue;
            }
        }
        ranges.push(FoldRange {
            first: point,
            last: point,
            delta,
            step: 1,
        });
    }
    ranges
}

/// The characters whose canonical value is that of some member of `set`:
/// what a case-insensitive `CharacterSetMatcher` accepts for `set`. Input
/// and output are sorted, merged half-open ranges. An unchanged set has no
/// replacement.
#[must_use]
pub fn case_closure(rule: Canonicalization, set: &[(u32, u32)]) -> Option<Vec<(u32, u32)>> {
    let (orbits, mut members) = tables(rule);
    let mut seen = HashSet::new();
    let mut ranges = Vec::new();
    for &(start, end) in set {
        // Jump directly to the folding members inside this range. Uncased
        // points and orbits disjoint from the set need no work.
        let first = members.partition_point(|&(cp, _)| cp < start);
        members = &members[first..];
        let past = members.partition_point(|&(cp, _)| cp < end);
        for &(_, orbit) in &members[..past] {
            if seen.insert(orbit) {
                for &cp in orbits[usize::from(orbit)] {
                    let range = set.partition_point(|&(_, end)| end <= cp);
                    if set.get(range).is_none_or(|&(start, _)| cp < start) {
                        ranges.push((cp, cp + 1));
                    }
                }
            }
        }
        members = &members[past..];
    }
    if ranges.is_empty() {
        return None;
    }
    ranges.extend_from_slice(set);
    ranges.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        match out.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    Some(out)
}

/// `scf` applied to every member of `set`: the canonical values its members
/// fold to, which is what a `v` pattern under `i` computes its class set
/// operations over (ECMA-262's `MaybeSimpleCaseFolding`). Input and output
/// are sorted, merged half-open ranges.
#[must_use]
pub fn simple_fold(set: &[(u32, u32)]) -> Vec<(u32, u32)> {
    let (orbits, mut members) = tables(Canonicalization::SimpleFolding);
    // The members inside the set that fold to another point, ascending,
    // and the points they fold to.
    let mut moved = Vec::new();
    let mut targets = Vec::new();
    for &(start, end) in set {
        let first = members.partition_point(|&(cp, _)| cp < start);
        members = &members[first..];
        let past = members.partition_point(|&(cp, _)| cp < end);
        for &(cp, orbit) in &members[..past] {
            let canonical = orbits[usize::from(orbit)][0];
            if canonical != cp {
                moved.push(cp);
                targets.push((canonical, canonical + 1));
            }
        }
        members = &members[past..];
    }
    let mut ranges = Vec::with_capacity(set.len() + moved.len() + targets.len());
    let mut moved = moved.into_iter().peekable();
    for &(start, end) in set {
        let mut at = start;
        while let Some(cp) = moved.next_if(|&cp| cp < end) {
            if at < cp {
                ranges.push((at, cp));
            }
            at = cp + 1;
        }
        if at < end {
            ranges.push((at, end));
        }
    }
    ranges.extend(targets);
    ranges.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(ranges.len());
    for (lo, hi) in ranges {
        match out.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => out.push((lo, hi)),
        }
    }
    out
}

/// The code points `scf` leaves unchanged, as sorted half-open ranges:
/// ECMA-262's `AllCharacters` for a pattern with both `v` and `i`, which a
/// complemented class set is taken against.
#[must_use]
pub fn simple_fold_fixed_points() -> Vec<(u32, u32)> {
    let (orbits, members) = tables(Canonicalization::SimpleFolding);
    let mut out = Vec::new();
    let mut at = 0;
    for &(cp, orbit) in members {
        if orbits[usize::from(orbit)][0] != cp {
            if at < cp {
                out.push((at, cp));
            }
            at = cp + 1;
        }
    }
    if at < 0x11_0000 {
        out.push((at, 0x11_0000));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Canonicalization::Legacy, Canonicalization::SimpleFolding, *};

    #[test]
    fn simple_fold_maps_each_member_to_its_canonical_value() {
        // A-Z and a-z fold onto a-z; Kelvin and long s onto k and s.
        assert_eq!(simple_fold(&[(0x41, 0x5B)]), vec![(0x61, 0x7B)]);
        assert_eq!(
            simple_fold(&[(0x41, 0x43), (0x212A, 0x212B)]),
            vec![(0x61, 0x63), (0x6B, 0x6C)]
        );
        assert_eq!(simple_fold(&[(0x30, 0x3A)]), vec![(0x30, 0x3A)]);
        let fixed = simple_fold_fixed_points();
        let has = |cp: u32| fixed.iter().any(|&(lo, hi)| (lo..hi).contains(&cp));
        assert!(has(0x61) && has(0x30) && has(0x1_0428) && has(0xD800));
        assert!(!has(0x41) && !has(0x212A) && !has(0x17F) && !has(0x1_0400));
        // Folding the fixed points changes nothing.
        assert_eq!(simple_fold(&fixed), fixed);
    }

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
    fn backreference_ranges_encode_every_non_ascii_mapping() {
        for rule in [SimpleFolding, Legacy] {
            let ranges = fold_ranges(rule);
            let domain = if rule == Legacy { 0x1_0000 } else { 0x11_0000 };
            for point in 0..domain {
                let index = ranges.partition_point(|range| range.last < point);
                let actual = if point < 0x80 {
                    let ascii = u8::try_from(point).expect("ASCII");
                    u32::from(if rule == Legacy {
                        ascii.to_ascii_uppercase()
                    } else {
                        ascii.to_ascii_lowercase()
                    })
                } else {
                    ranges
                        .get(index)
                        .filter(|range| {
                            range.first <= point && (point - range.first).is_multiple_of(range.step)
                        })
                        .map_or(point, |range| point.wrapping_add_signed(range.delta))
                };
                assert_eq!(actual, canonicalize(rule, point), "{rule:?}, {point:#x}");
            }
        }
    }

    #[test]
    fn closure_adds_whole_orbits() {
        let closed = case_closure(SimpleFolding, &[(0x61, 0x7B)]);
        assert_eq!(
            closed,
            Some(vec![
                (0x41, 0x5B),
                (0x61, 0x7B),
                (0x17F, 0x180),
                (0x212A, 0x212B)
            ])
        );
        let closed = case_closure(Legacy, &[(0x61, 0x7B)]);
        assert_eq!(closed, Some(vec![(0x41, 0x5B), (0x61, 0x7B)]));
        // Sigma's three forms are one class under both rules.
        assert_eq!(
            case_closure(SimpleFolding, &[(0x3C2, 0x3C3)]),
            Some(vec![(0x3A3, 0x3A4), (0x3C2, 0x3C4)])
        );
        assert_eq!(
            case_closure(Legacy, &[(0x3A3, 0x3A4), (0x3C3, 0x3C4)]),
            Some(vec![(0x3A3, 0x3A4), (0x3C2, 0x3C4)])
        );
        assert_eq!(case_closure(SimpleFolding, &[(0, 0x11_0000)]), None);
        assert_eq!(case_closure(Legacy, &[(0xDF, 0xE0)]), None);
    }
}
