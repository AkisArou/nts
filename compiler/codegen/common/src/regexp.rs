//! A single matcher descriptor per pattern and flags in the generated module,
//! and one membership table per distinct character set.

use nts_core::hir::{
    JsText, OpKind, Program,
    regexp::{CharacterSet, Matcher, Step, UNIT_END},
};
use std::collections::{BTreeMap, BTreeSet};

/// Continuations that can be restored by a backtracking choice.
#[must_use]
pub fn resume_points(matcher: &Matcher) -> BTreeSet<usize> {
    matcher
        .steps
        .iter()
        .filter_map(|step| match *step {
            Step::Choice { second, .. } => Some(second),
            Step::Repeat {
                greedy, body, next, ..
            } => Some(if greedy { next } else { body }),
            _ => None,
        })
        .collect()
}

/// A set of this many ranges or fewer is tested inline, one compare a range.
/// A larger one is a [`Table`], whose membership test costs the same at any
/// size.
pub const INLINE_RANGES: usize = 4;

/// How a consuming step tests its character.
#[derive(Clone, Copy, Debug)]
pub enum Membership<'a> {
    /// Compare against each half-open range.
    Ranges(&'a [(u32, u32)]),
    /// Test the program's table of this index (see [`Pool::tables`]).
    Table(usize),
}

/// A character set's membership in the shape the runtime's `NtsRegExpSet`
/// declares: a bit per character below 0x10000, as 256 pages each naming a
/// 256-bit block, with equal blocks stored once; the supplementary members as
/// sorted half-open ranges; and the Latin-1 members themselves when there are
/// at most four, which a search finds with a byte scan.
#[derive(Debug, PartialEq, Eq)]
pub struct Table {
    pub pages: [u8; 256],
    pub blocks: Vec<[u64; 4]>,
    pub supplementary: Vec<(u32, u32)>,
    /// The Latin-1 members, when there are at most four.
    pub needles: Option<Vec<u8>>,
    /// Whether a search scans for the set, through the runtime's
    /// `NtsRegExpSet`; a set only consumed is tested inline alone.
    pub prefilter: bool,
}

impl Table {
    /// The members below 0x10000 as a bitmap: two loads and a bit test.
    #[must_use]
    pub fn new(set: &CharacterSet, prefilter: bool) -> Self {
        let mut bits = vec![[0u64; 4]; 256];
        let mut supplementary = Vec::new();
        for &(start, end) in set.ranges() {
            for unit in start..end.min(UNIT_END) {
                let unit = unit as usize;
                bits[unit >> 8][(unit >> 6) & 3] |= 1 << (unit & 63);
            }
            if end > UNIT_END {
                supplementary.push((start.max(UNIT_END), end));
            }
        }
        let mut blocks: Vec<[u64; 4]> = Vec::new();
        let mut pages = [0u8; 256];
        for (page, block) in bits.into_iter().enumerate() {
            let index = blocks
                .iter()
                .position(|seen| *seen == block)
                .unwrap_or_else(|| {
                    blocks.push(block);
                    blocks.len() - 1
                });
            pages[page] = u8::try_from(index).expect("at most 256 distinct pages");
        }
        let latin1: Vec<u8> = set
            .ranges()
            .iter()
            .take_while(|&&(start, _)| start < 256)
            .flat_map(|&(start, end)| start..end.min(256))
            .map(|unit| u8::try_from(unit).expect("a Latin-1 unit"))
            .take(5)
            .collect();
        Self {
            pages,
            blocks,
            supplementary,
            needles: (latin1.len() <= 4).then_some(latin1),
            prefilter,
        }
    }
}

#[derive(Debug)]
pub struct Pool<'a> {
    matchers: Vec<&'a Matcher>,
    indices: BTreeMap<(&'a JsText, u8), usize>,
    sets: BTreeMap<&'a CharacterSet, usize>,
    prefilters: BTreeSet<&'a CharacterSet>,
}

impl<'a> Pool<'a> {
    #[must_use]
    pub fn new(program: &'a Program) -> Self {
        let by_key: BTreeMap<_, _> = program
            .funcs
            .iter()
            .flat_map(|func| &func.values)
            .filter_map(|op| match &op.kind {
                OpKind::RegExpMatcher(matcher) => {
                    Some(((&matcher.source, matcher.flags), matcher.as_ref()))
                }
                _ => None,
            })
            .collect();
        let mut matchers = Vec::new();
        let mut indices = BTreeMap::new();
        let mut sets = BTreeMap::new();
        let mut prefilters = BTreeSet::new();
        for (key, matcher) in by_key {
            indices.insert(key, matchers.len());
            matchers.push(matcher);
            if matcher.matches_nothing() {
                // Its search reads nothing, so it tests no set.
                continue;
            }
            let consumed = matcher.steps.iter().filter_map(|step| match step {
                Step::Consume { set, .. } if set.ranges().len() > INLINE_RANGES => Some(set),
                _ => None,
            });
            // A search scans for a prefilter set through its table at any size.
            for set in consumed.chain(&matcher.first).chain(&matcher.required) {
                let next = sets.len();
                sets.entry(set).or_insert(next);
            }
            prefilters.extend(matcher.first.iter().chain(&matcher.required));
        }
        Self {
            matchers,
            indices,
            sets,
            prefilters,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (usize, &'a Matcher)> + '_ {
        self.matchers.iter().copied().enumerate()
    }

    /// Whether the emitted matchers print UCD-derived sets, so the program
    /// owes the Unicode data notice. A matcher that matches nothing emits no
    /// set ([`Matcher::matches_nothing`]).
    #[must_use]
    pub fn prints_unicode_data(&self) -> bool {
        self.matchers
            .iter()
            .any(|matcher| matcher.unicode_data && !matcher.matches_nothing())
    }

    #[must_use]
    pub fn index(&self, matcher: &Matcher) -> usize {
        self.indices[&(&matcher.source, matcher.flags)]
    }

    /// Every distinct table the program's matchers test, by index.
    pub fn tables(&self) -> impl Iterator<Item = (usize, Table)> + '_ {
        let mut sets: Vec<_> = self
            .sets
            .iter()
            .map(|(set, &index)| (index, *set))
            .collect();
        sets.sort_unstable_by_key(|&(index, _)| index);
        sets.into_iter()
            .map(|(index, set)| (index, Table::new(set, self.prefilters.contains(set))))
    }

    /// The table of a prefilter set.
    #[must_use]
    pub fn table(&self, set: &CharacterSet) -> usize {
        self.sets[set]
    }

    /// How a consuming step tests membership of `set`.
    #[must_use]
    pub fn membership<'s>(&self, set: &'s CharacterSet) -> Membership<'s> {
        if set.ranges().len() > INLINE_RANGES {
            Membership::Table(self.sets[set])
        } else {
            Membership::Ranges(set.ranges())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Table;
    use nts_core::hir::regexp::CharacterSet;

    #[test]
    fn a_table_shares_equal_pages_and_keeps_the_supplementary_ranges() {
        let set = CharacterSet::from_ranges(vec![
            (0x41, 0x5B),
            (0x61, 0x7B),
            (0x3000, 0x4000),
            (0xFFFF, 0x1_0400),
        ]);
        let table = Table::new(&set, false);
        // Pages: empty, the ASCII letters' page, all-ones, page 0xFF's
        // last unit alone.
        assert_eq!(table.blocks.len(), 4);
        assert_eq!(table.pages[0x01], table.pages[0x02]);
        assert_eq!(table.pages[0x30], table.pages[0x3F]);
        assert_eq!(table.blocks[usize::from(table.pages[0x30])], [u64::MAX; 4]);
        assert_eq!(table.blocks[usize::from(table.pages[0xFF])][3], 1 << 63);
        assert_eq!(table.supplementary, vec![(0x1_0000, 0x1_0400)]);
        assert_eq!(table.needles, None);
        let few = Table::new(
            &CharacterSet::from_ranges(vec![(0x30, 0x32), (0xE9, 0xEA), (0x100, 0x200)]),
            true,
        );
        assert_eq!(few.needles, Some(vec![0x30, 0x31, 0xE9]));
    }
}
