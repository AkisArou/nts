//! Determinize the ordered continuations of a matcher that has no observable
//! state. The order (earlier start, then ECMAScript choice order) matters:
//! an accepting path rules out every path behind it, and every path before it
//! can still produce a preferred end.

use nts_core::hir::regexp::{CharacterSet, Matcher, STICKY, Step};
use std::collections::{BTreeMap, BTreeSet};

use super::Reach;

const MAX_STATES: usize = 192;
// Charge intervals as well as edges: arbitrarily fragmented classes cannot
// cause unbounded construction or emitted membership data at a fixed state count.
const MAX_TRANSITIONS: usize = 4096;

#[derive(Debug)]
pub struct Automaton {
    pub states: Vec<State>,
    pub remembers_end: bool,
    pub shared_entry: bool,
}

#[derive(Debug)]
pub struct State {
    pub edges: Vec<Edge>,
    pub decodes: bool,
    miss: Miss,
}

#[derive(Debug)]
enum Miss {
    Fail,
    Accept {
        remember: bool,
    },
    Advance,
    /// Pass the character already in hand to entry's dispatch.
    Entry,
}

impl State {
    #[must_use]
    pub const fn accepts(&self) -> bool {
        matches!(self.miss, Miss::Accept { .. })
    }

    #[must_use]
    pub const fn remembers_end(&self) -> bool {
        matches!(self.miss, Miss::Accept { remember: true })
    }

    #[must_use]
    pub const fn searches(&self) -> bool {
        matches!(self.miss, Miss::Advance | Miss::Entry)
    }

    #[must_use]
    pub const fn restarts(&self) -> bool {
        matches!(self.miss, Miss::Entry)
    }
}

#[derive(Debug)]
pub struct Edge {
    pub set: CharacterSet,
    pub target: usize,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Frontier {
    steps: Vec<usize>,
    accepts: bool,
    searches: bool,
}

impl Automaton {
    pub(super) fn build(matcher: &Matcher, reach: &Reach) -> Option<Self> {
        if matcher.matches_nothing()
            || matcher.state_slots != 0
            || reach.resumes.is_empty()
            || reach.steps.iter().any(|&index| {
                !matches!(
                    matcher.steps[index],
                    Step::Consume { .. } | Step::Choice { .. } | Step::Accept
                )
            })
        {
            return None;
        }
        let entry = frontier(matcher, [matcher.entry], matcher.flags & STICKY == 0);
        let mut builder = Builder {
            matcher,
            indices: BTreeMap::new(),
            frontiers: Vec::new(),
            transitions_left: MAX_TRANSITIONS,
        };
        builder.intern(entry)?;
        let mut states = Vec::new();
        while let Some(current) = builder.frontiers.get(states.len()).cloned() {
            let edges = builder.edges(&current)?;
            let decodes = edges.iter().any(|edge| matcher.decodes(&edge.set));
            let miss = if current.accepts {
                Miss::Accept { remember: false }
            } else if current.searches {
                Miss::Advance
            } else {
                Miss::Fail
            };
            states.push(State {
                edges,
                decodes,
                miss,
            });
        }
        let accepts: Vec<_> = states.iter().map(State::accepts).collect();
        let mut remembers_end = false;
        for state in &mut states {
            if let Miss::Accept { remember } = &mut state.miss {
                *remember = state.edges.iter().any(|edge| !accepts[edge.target]);
                remembers_end |= *remember;
            }
        }
        let shared_entry = share_entry(&mut states);
        Some(Self {
            states,
            remembers_end,
            shared_entry,
        })
    }
}

/// A searching frontier also holds the entry frontier at this offset. When
/// none of its older starts changes the destination of a character, the
/// entry can handle that character. Share those comparisons without loading
/// the input twice. Both sites must already read the character the same way.
fn share_entry(states: &mut [State]) -> bool {
    let Some((entry, rest)) = states.split_first_mut() else {
        return false;
    };
    let mut shared_entry = false;
    for state in rest {
        if !state.searches() || state.decodes != entry.decodes {
            continue;
        }
        for edge in &mut state.edges {
            if let Some(same) = entry.edges.iter().find(|other| other.target == edge.target) {
                edge.set = edge.set.difference(&same.set);
            }
        }
        state.edges.retain(|edge| !edge.set.ranges().is_empty());
        state.miss = Miss::Entry;
        shared_entry |= !state.edges.is_empty();
    }
    shared_entry
}

/// Follow epsilon edges in choice order. At a given input offset two paths
/// at the same continuation have identical futures, so keep the first one.
fn frontier(
    matcher: &Matcher,
    entries: impl IntoIterator<Item = usize>,
    searches: bool,
) -> Frontier {
    let mut pending: Vec<_> = entries.into_iter().collect();
    if searches {
        pending.push(matcher.entry);
    }
    pending.reverse();
    let mut steps = Vec::new();
    let mut seen = BTreeSet::new();
    while let Some(index) = pending.pop() {
        if !seen.insert(index) {
            continue;
        }
        match &matcher.steps[index] {
            Step::Accept => {
                return Frontier {
                    steps,
                    accepts: true,
                    searches: false,
                };
            }
            Step::Choice { first, second } => pending.extend([*second, *first]),
            Step::Consume { set, .. } => {
                if !set.ranges().is_empty() {
                    steps.push(index);
                }
            }
            _ => unreachable!("a state-free continuation"),
        }
    }
    Frontier {
        steps,
        accepts: false,
        searches,
    }
}

struct Builder<'a> {
    matcher: &'a Matcher,
    indices: BTreeMap<Frontier, usize>,
    frontiers: Vec<Frontier>,
    transitions_left: usize,
}

impl Builder<'_> {
    fn intern(&mut self, state: Frontier) -> Option<usize> {
        if let Some(&known) = self.indices.get(&state) {
            return Some(known);
        }
        let index = self.frontiers.len();
        if index == MAX_STATES {
            return None;
        }
        self.indices.insert(state.clone(), index);
        self.frontiers.push(state);
        Some(index)
    }

    fn edges(&mut self, current: &Frontier) -> Option<Vec<Edge>> {
        let consumes: Vec<_> = current
            .steps
            .iter()
            .map(|&index| match &self.matcher.steps[index] {
                Step::Consume { set, next } => (set, *next),
                _ => unreachable!("frontier stores consuming continuations"),
            })
            .collect();
        if let [(set, next)] = consumes.as_slice() {
            self.transitions_left = self.transitions_left.checked_sub(set.ranges().len())?;
            let next = frontier(self.matcher, [*next], current.searches);
            return Some(vec![Edge {
                set: (*set).clone(),
                target: self.intern(next)?,
            }]);
        }
        self.partition(&consumes, current.searches)
    }

    /// The possible next continuations change only at a range endpoint.
    /// Each interval consequently has one destination, even when several
    /// ordered arms consume it.
    fn partition(
        &mut self,
        consumes: &[(&CharacterSet, usize)],
        searches: bool,
    ) -> Option<Vec<Edge>> {
        let mut bounds = BTreeSet::new();
        for (set, _) in consumes {
            for &(start, end) in set.ranges() {
                bounds.extend([start, end]);
                if bounds.len() > self.transitions_left + 1 {
                    return None;
                }
            }
        }
        let mut ranges = BTreeMap::<usize, Vec<_>>::new();
        for (&start, &end) in bounds.iter().zip(bounds.iter().skip(1)) {
            let mut matching = consumes
                .iter()
                .filter_map(|(set, next)| {
                    let found = set.ranges().partition_point(|&(_, end)| end <= start);
                    (set.ranges()
                        .get(found)
                        .is_some_and(|&(low, _)| low <= start))
                    .then_some(*next)
                })
                .peekable();
            if matching.peek().is_some() {
                self.transitions_left = self.transitions_left.checked_sub(1)?;
                let target = self.intern(frontier(self.matcher, matching, searches))?;
                ranges.entry(target).or_default().push((start, end));
            }
        }
        Some(
            ranges
                .into_iter()
                .map(|(target, intervals)| Edge {
                    set: CharacterSet::from_ranges(intervals),
                    target,
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::Automaton;
    use nts_core::hir::{
        JsText,
        regexp::{literal, reach},
    };

    fn automaton(pattern: &str) -> Option<Automaton> {
        let matcher = literal(&JsText::from(pattern)).expect("literal");
        Automaton::build(&matcher, &reach(&matcher.steps, matcher.entry))
    }

    #[test]
    fn disjoint_and_overlapping_consumes_have_deterministic_edges() {
        for pattern in ["/ab|cd/g", "/ab|ad/g", "/[ab]+c/g", "/[ab]+b/g"] {
            assert!(automaton(pattern).is_some(), "{pattern}");
        }
        // Only a higher-priority partial match can require remembering an
        // earlier acceptance. Switching the alternatives removes that need.
        assert!(automaton("/abc|a/y").expect("ordered states").remembers_end);
        assert!(!automaton("/a|abc/y").expect("ordered states").remembers_end);
    }

    #[test]
    fn observable_state_keeps_the_continuation_matcher() {
        assert!(automaton("/(a)+b/y").is_some());
        assert!(automaton(r"/(a)+\1/y").is_none());
        assert!(automaton("/a*b/y").is_some());
        assert!(automaton("/(?:a?)*b/y").is_none());
    }

    #[test]
    fn only_a_searching_state_with_the_same_decoder_can_reuse_entry() {
        assert!(automaton("/ax|b/gu").expect("search states").shared_entry);
        assert!(!automaton("/ax|b/yu").expect("sticky states").shared_entry);
        assert!(
            !automaton("/a𐐀|b/gu")
                .expect("different decoders")
                .shared_entry
        );
    }

    #[test]
    fn fragmented_edges_have_a_separate_budget() {
        let token = |n: usize| format!(r"/a{}|b/uy", r"\p{L}".repeat(n));
        assert!(automaton(&token(2)).is_some());
        assert!(automaton(&token(12)).is_none());
    }

    #[test]
    fn an_exponential_frontier_falls_back_as_a_whole() {
        // The automaton has to remember which of the last n symbols were
        // a. Spelling out the fixed suffix isolates the DFA bound from the
        // runtime counter for a braced quantifier.
        let token = |n: usize| format!("/[ab]*a{}/y", "[ab]".repeat(n));
        assert!(automaton(&token(4)).is_some());
        assert!(automaton(&token(12)).is_none());
    }
}
