//! A single matcher descriptor per pattern and flags in the generated module,
//! and one membership table per distinct character set.

use nts_core::hir::{
    JsText, OpKind, Program,
    regexp::{CharacterSet, Matcher, Reach, Step, UNIT_END},
};
use nts_unicode::{Canonicalization, FoldRange, fold_ranges};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

mod automaton;
pub use automaton::{Automaton, State};

/// Continuations that can be restored by a backtracking choice.
#[must_use]
pub fn resume_points(matcher: &Matcher) -> BTreeSet<usize> {
    matcher.steps.iter().filter_map(Step::resume).collect()
}

/// What a search can reach from its entry.
#[must_use]
pub fn reach(matcher: &Matcher) -> Reach {
    nts_core::hir::regexp::reach(&matcher.steps, matcher.entry)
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

/// The program-local data for one `Canonicalize` rule.
#[derive(Debug)]
pub struct FoldTable {
    pub symbol: &'static str,
    pub ranges: Vec<FoldRange>,
}

impl FoldTable {
    fn new(rule: Canonicalization) -> Self {
        Self {
            symbol: match rule {
                Canonicalization::Legacy => "__nts_regexp_legacy_fold",
                Canonicalization::SimpleFolding => "__nts_regexp_unicode_fold",
            },
            ranges: fold_ranges(rule),
        }
    }
}

#[derive(Default, Debug)]
struct References {
    captures: bool,
    exact: bool,
    folds: BTreeMap<Canonicalization, FoldTable>,
}

impl References {
    fn observe(&mut self, step: &Step, matcher: &Matcher) {
        match step {
            Step::Capture { .. } | Step::ClearCaptures { .. } => self.captures = true,
            Step::Backreference { .. } => {
                if let Some(rule) = matcher.backreference_folding() {
                    self.folds
                        .entry(rule)
                        .or_insert_with(|| FoldTable::new(rule));
                } else {
                    self.exact = true;
                }
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
pub struct Pool<'a> {
    matchers: Vec<(usize, &'a Matcher)>,
    /// The reach of C matchers and LLVM matchers with capture state.
    reaches: BTreeMap<usize, Reach>,
    indices: BTreeMap<(&'a JsText, u8), usize>,
    sets: BTreeMap<Cow<'a, CharacterSet>, usize>,
    automata: BTreeMap<usize, Automaton>,
    prefilters: BTreeSet<&'a CharacterSet>,
    references: References,
}

/// Matcher names available while the backend renders bodies speculatively.
/// This assigns IDs only. The final pool builds search and character tables
/// for the IDs named by the settled emission.
#[derive(Debug)]
pub struct MatcherIndex<'a> {
    entries: BTreeMap<(&'a JsText, u8), (usize, &'a Matcher)>,
}

impl<'a> MatcherIndex<'a> {
    #[must_use]
    pub fn placed(program: &'a Program) -> Self {
        let entries = matchers(program.funcs.iter().flat_map(|func| {
            func.blocks
                .iter()
                .flat_map(|block| &block.ops)
                .map(|id| func.value(*id))
        }))
        .into_iter()
        .enumerate()
        .map(|(id, (key, matcher))| (key, (id, matcher)))
        .collect();
        Self { entries }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn index(&self, matcher: &Matcher) -> usize {
        self.entries[&(&matcher.source, matcher.flags)].0
    }

    /// The matchers a surviving emission names, retaining their IDs. Emit
    /// only the steps and character sets each search reaches ([`reach`]).
    #[must_use]
    pub fn select(&self, ids: &BTreeSet<usize>) -> Pool<'a> {
        self.select_for(ids, false)
    }

    #[must_use]
    pub fn select_native(&self, ids: &BTreeSet<usize>) -> Pool<'a> {
        self.select_for(ids, true)
    }

    fn select_for(&self, ids: &BTreeSet<usize>, native: bool) -> Pool<'a> {
        Pool::from_matchers(
            self.entries
                .values()
                .copied()
                .filter(|(id, _)| ids.contains(id)),
            true,
            native,
        )
    }
}

fn matchers<'a>(
    ops: impl Iterator<Item = &'a nts_core::hir::Op>,
) -> BTreeMap<(&'a JsText, u8), &'a Matcher> {
    ops.filter_map(|op| match &op.kind {
        OpKind::RegExpMatcher(matcher) => {
            Some(((&matcher.source, matcher.flags), matcher.as_ref()))
        }
        _ => None,
    })
    .collect()
}

impl<'a> Pool<'a> {
    /// The LLVM matcher pool. Capture helpers and folding data are selected
    /// from reached steps.
    #[must_use]
    pub fn new(program: &'a Program) -> Self {
        let by_key = matchers(program.funcs.iter().flat_map(|func| &func.values));
        Self::from_matchers(by_key.into_values().enumerate(), false, true)
    }

    fn from_matchers(
        matchers: impl IntoIterator<Item = (usize, &'a Matcher)>,
        prune: bool,
        native: bool,
    ) -> Self {
        let matchers: Vec<_> = matchers.into_iter().collect();
        let mut reaches = BTreeMap::new();
        let mut indices = BTreeMap::new();
        let mut sets = BTreeMap::new();
        let mut automata = BTreeMap::new();
        let mut prefilters = BTreeSet::new();
        let mut references = References::default();
        for &(id, matcher) in &matchers {
            indices.insert((&matcher.source, matcher.flags), id);
            let prune = prune
                || matcher
                    .steps
                    .iter()
                    .any(|step| matches!(step, Step::Backreference { .. }));
            let walk = (native || prune).then(|| reach(matcher));
            let automaton = walk
                .as_ref()
                .filter(|_| native)
                .and_then(|walk| Automaton::build(matcher, walk));
            let walk = walk.filter(|_| prune);
            // A search that matches nothing reads nothing, so it tests no set.
            if !matcher.matches_nothing() {
                let reached_steps = walk
                    .as_ref()
                    .map(|walk| walk.steps.iter().map(|&index| &matcher.steps[index]));
                let every_step = walk.is_none().then(|| matcher.steps.iter());
                let emitted = reached_steps
                    .into_iter()
                    .flatten()
                    .chain(every_step.into_iter().flatten());
                let consumed = emitted.filter_map(|step| {
                    references.observe(step, matcher);
                    match step {
                        Step::Consume { set, .. } if set.ranges().len() > INLINE_RANGES => {
                            Some(set)
                        }
                        _ => None,
                    }
                });
                // A search scans for a prefilter set through its table at any
                // size.
                let uses_first = automaton
                    .as_ref()
                    .is_none_or(|automaton| automaton.states[0].searches());
                let first = matcher.first.iter().filter(|_| uses_first);
                if let Some(automaton) = automaton {
                    for edge in automaton.states.iter().flat_map(|state| &state.edges) {
                        if edge.set.ranges().len() > INLINE_RANGES {
                            let next = sets.len();
                            if !sets.contains_key(&edge.set) {
                                sets.insert(Cow::Owned(edge.set.clone()), next);
                            }
                        }
                    }
                    automata.insert(id, automaton);
                } else {
                    for set in consumed {
                        let next = sets.len();
                        sets.entry(Cow::Borrowed(set)).or_insert(next);
                    }
                }
                let first = first.chain(&matcher.required);
                for set in first.clone() {
                    let next = sets.len();
                    sets.entry(Cow::Borrowed(set)).or_insert(next);
                }
                prefilters.extend(first);
            }
            if let Some(walk) = walk {
                reaches.insert(id, walk);
            }
        }
        Self {
            matchers,
            reaches,
            indices,
            sets,
            automata,
            prefilters,
            references,
        }
    }

    /// The [`Reach`] of the matcher of index `id`, in a pool built by
    /// [`MatcherIndex::select`].
    #[must_use]
    pub fn reach(&self, id: usize) -> &Reach {
        &self.reaches[&id]
    }

    /// Reached steps when the matcher is emitted with pruning.
    #[must_use]
    pub fn pruned_reach(&self, id: usize) -> Option<&Reach> {
        self.reaches.get(&id)
    }

    pub fn fold_tables(&self) -> impl Iterator<Item = &FoldTable> {
        self.references.folds.values()
    }

    #[must_use]
    pub fn folding_for(&self, matcher: &Matcher) -> Option<&FoldTable> {
        matcher
            .backreference_folding()
            .map(|rule| &self.references.folds[&rule])
    }

    pub fn capture_helpers(&self) -> impl Iterator<Item = &'static str> {
        self.references
            .captures
            .then_some("nts_regexp_capture")
            .into_iter()
            .chain(
                self.references
                    .captures
                    .then_some("nts_regexp_clear_captures"),
            )
            .chain(self.references.exact.then_some("nts_regexp_backreference"))
            .chain((!self.references.folds.is_empty()).then_some("nts_regexp_backreference_folded"))
    }

    #[must_use]
    pub fn automaton(&self, id: usize) -> Option<&Automaton> {
        self.automata.get(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (usize, &'a Matcher)> + '_ {
        self.matchers.iter().copied()
    }

    /// Whether the emitted matchers print UCD-derived sets or fold tables,
    /// so the program owes the Unicode data notice. A matcher that matches nothing emits no
    /// set ([`Matcher::matches_nothing`]).
    #[must_use]
    pub fn prints_unicode_data(&self) -> bool {
        !self.references.folds.is_empty()
            || self
                .matchers
                .iter()
                .any(|(_, matcher)| matcher.unicode_data && !matcher.matches_nothing())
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
            .map(|(set, &index)| (index, set.as_ref()))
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
    use super::{Table, reach};
    use nts_core::hir::regexp::{CharacterSet, Matcher, Step, literal};
    use nts_semantic_schema::JsText;

    fn matcher(token: &str) -> Matcher {
        literal(&JsText::from(token)).expect("a supported literal")
    }

    fn reached_consumes(matcher: &Matcher) -> usize {
        reach(matcher)
            .steps
            .iter()
            .filter(|&&index| matches!(matcher.steps[index], Step::Consume { .. }))
            .count()
    }

    #[test]
    fn a_saved_alternative_is_reached_only_where_a_reached_step_can_fail() {
        // The empty first alternative accepts: nothing fails, so the saved
        // second alternative and its set are never reached.
        let first = matcher("/(?:|[acegi])/g");
        let walk = reach(&first);
        assert!(!walk.fails);
        assert!(walk.resumes.is_empty());
        assert_eq!(reached_consumes(&first), 0);
        // Its control tries the set first, which can fail and so resumes the
        // empty alternative.
        let control = matcher("/(?:[acegi]|)/g");
        let walk = reach(&control);
        assert!(walk.fails);
        assert_eq!(walk.resumes.len(), 1);
        assert_eq!(reached_consumes(&control), 1);
    }

    #[test]
    fn a_flat_disjunction_reaches_every_arm() {
        let arms: Vec<String> = (0..64).map(|arm| format!("a{arm}")).collect();
        let disjunction = matcher(&format!("/{}/", arms.join("|")));
        let walk = reach(&disjunction);
        assert!(walk.fails);
        assert_eq!(walk.steps.len(), disjunction.steps.len());
        assert_eq!(walk.resumes.len(), arms.len() - 1);
    }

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
