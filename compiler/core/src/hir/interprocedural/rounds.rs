//! Full sweeps used to check the scheduled solve at each frozen epoch.

use super::*;
use crate::hir::{BlockId, HirType, Terminator, TypeId, strongly_connected};

pub(super) struct Sweeps<'a> {
    inputs: &'a Inputs<'a>,
    by_name: FxHashMap<&'a str, usize>,
    thresholds: Vec<Vec<f64>>,
    cyclic: Vec<bool>,
    crossing: Crossing,
    changes: Changes,
}

pub(super) struct Epoch {
    analyses: Vec<Analysis>,
    raw: Crossing,
    settled: bool,
}

pub(super) struct CheckedEpoch<'a> {
    pub(super) analyses: &'a [Analysis],
    pub(super) raw: &'a Crossing,
    pub(super) crossing: &'a Crossing,
    pub(super) changes: &'a Changes,
    pub(super) settled: bool,
}

impl<'a> Sweeps<'a> {
    pub(super) fn new(inputs: &'a Inputs<'a>) -> Self {
        let program = inputs.storage.program;
        let by_name = program
            .funcs
            .iter()
            .enumerate()
            .map(|(index, func)| (func.name.as_str(), index))
            .collect();
        Self {
            inputs,
            thresholds: program.funcs.iter().map(comparison_thresholds).collect(),
            cyclic: on_a_call_cycle(program, &by_name, inputs.in_slot),
            by_name,
            crossing: inputs.initial(),
            changes: Changes::default(),
        }
    }

    pub(super) fn step(&mut self, caps: &[FxHashMap<ValueId, Facts>]) -> Epoch {
        let analyses = self.inputs.analyze_all(&self.crossing, caps);
        let raw = self.project(&analyses);
        let next = self.publish(raw.clone());
        let settled = self.crossing == next;
        self.crossing = next;
        Epoch {
            analyses,
            raw,
            settled,
        }
    }

    fn project(&self, analyses: &[Analysis]) -> Crossing {
        let Inputs {
            storage,
            exposed,
            in_slot,
            outward,
            shaped,
            ..
        } = self.inputs;
        let program = storage.program;
        let growable = shaped.growable;
        Crossing {
            params: arguments(program, analyses, &self.by_name, in_slot, outward),
            param_lengths: if growable {
                no_lengths(program)
            } else {
                super::super::fields::parameter_lengths(program, analyses, outward)
            },
            whole: flow::Whole {
                returns: return_facts(program, analyses),
                field_facts: super::super::fields::analyze(storage, analyses, &exposed.fields),
                element_facts: super::super::elements::analyze(
                    program,
                    analyses,
                    &exposed.elements,
                ),
                global_facts: super::super::globals::analyze(program, analyses),
                growable,
                ..flow::Whole::default()
            },
        }
    }

    fn publish(&mut self, mut next: Crossing) -> Crossing {
        let previous = &self.crossing;
        let params = widened_slots(
            &mut self.changes.params,
            &previous.params,
            next.params,
            &self.thresholds,
            Some(&self.cyclic),
        );
        let param_lengths = if next.whole.growable {
            next.param_lengths
        } else {
            widened_slots(
                &mut self.changes.lengths,
                &previous.param_lengths,
                next.param_lengths,
                &[],
                None,
            )
        };
        let whole = &mut next.whole;
        whole.returns = widened(
            &mut self.changes.returns,
            &previous.whole.returns,
            std::mem::take(&mut whole.returns),
        );
        whole.slot_returns = slot_return_facts(
            self.inputs.storage.program,
            self.inputs.in_slot,
            &whole.returns,
        );
        whole.field_facts = widened(
            &mut self.changes.fields,
            &previous.whole.field_facts,
            std::mem::take(&mut whole.field_facts),
        );
        whole.element_facts = widened(
            &mut self.changes.elements,
            &previous.whole.element_facts,
            std::mem::take(&mut whole.element_facts),
        );
        whole.global_facts = widened(
            &mut self.changes.globals,
            &previous.whole.global_facts,
            std::mem::take(&mut whole.global_facts),
        );
        Crossing {
            params,
            param_lengths,
            whole: next.whole,
        }
    }
}

impl Sweeps<'_> {
    pub(super) fn inputs(&self) -> &Inputs<'_> {
        self.inputs
    }

    pub(super) fn check_barrier(
        &self,
        expected: &Epoch,
        actual: &CheckedEpoch<'_>,
        location: &str,
    ) {
        let program = self.inputs.storage.program;
        assert_eq!(
            expected.settled, actual.settled,
            "{location}: stop decision"
        );
        compare_crossing(program, &expected.raw, actual.raw, "raw", location);
        compare_crossing(
            program,
            &self.crossing,
            actual.crossing,
            "published",
            location,
        );
        compare_changes(&self.changes, actual.changes, location);
        compare_analyses(program, &expected.analyses, actual.analyses, location);
    }
}

fn compare_crossing(program: &Program, before: &Crossing, after: &Crossing, stage: &str, at: &str) {
    for (index, func) in program.funcs.iter().enumerate() {
        for (slot, (left, right)) in before.params[index]
            .iter()
            .zip(&after.params[index])
            .enumerate()
        {
            assert_eq!(left, right, "{at}: {stage} {} parameter {slot}", func.name);
        }
        for (slot, (left, right)) in before.param_lengths[index]
            .iter()
            .zip(&after.param_lengths[index])
            .enumerate()
        {
            assert_eq!(
                left, right,
                "{at}: {stage} {} parameter length {slot}",
                func.name
            );
        }
    }
    let a = &before.whole;
    let b = &after.whole;
    assert_eq!(a.growable, b.growable, "{at}: {stage} array growth");
    compare_map(&a.returns, &b.returns, stage, "return", at);
    compare_map(
        &a.slot_returns,
        &b.slot_returns,
        stage,
        "dispatch return",
        at,
    );
    compare_map(&a.field_facts, &b.field_facts, stage, "field", at);
    compare_map(&a.element_facts, &b.element_facts, stage, "element", at);
    compare_map(&a.global_facts, &b.global_facts, stage, "global", at);
}

fn compare_map<K: Eq + std::hash::Hash + std::fmt::Debug>(
    before: &FxHashMap<K, Facts>,
    after: &FxHashMap<K, Facts>,
    stage: &str,
    kind: &str,
    at: &str,
) {
    for key in before.keys().chain(after.keys()) {
        assert_eq!(
            before.get(key),
            after.get(key),
            "{at}: {stage} {kind} {key:?}"
        );
    }
}

fn compare_changes(expected: &Changes, actual: &Changes, at: &str) {
    fn compare<K: Eq + std::hash::Hash + std::fmt::Debug>(
        expected: &FxHashMap<K, u32>,
        actual: &FxHashMap<K, u32>,
        kind: &str,
        at: &str,
    ) {
        for key in expected.keys().chain(actual.keys()) {
            assert_eq!(
                expected.get(key).copied().unwrap_or(0),
                actual.get(key).copied().unwrap_or(0),
                "{at}: {kind} widening {key:?}"
            );
        }
    }
    compare(&expected.params, &actual.params, "parameter", at);
    compare(&expected.lengths, &actual.lengths, "parameter length", at);
    compare(&expected.returns, &actual.returns, "return", at);
    compare(&expected.fields, &actual.fields, "field", at);
    compare(&expected.elements, &actual.elements, "element", at);
    compare(&expected.globals, &actual.globals, "global", at);
}

pub(super) fn compare_analyses(
    program: &Program,
    expected: &[Analysis],
    actual: &[Analysis],
    at: &str,
) {
    assert_eq!(expected.len(), actual.len(), "{at}: local analysis count");
    for ((func, expected), actual) in program.funcs.iter().zip(expected).zip(actual) {
        expected.assert_same(actual, at, &func.name);
    }
}
/// How many rounds each whole-program fact has changed in. See [`WIDEN_AFTER`].
#[derive(Default)]
pub(super) struct Changes {
    /// By function and parameter slot.
    pub(super) params: FxHashMap<(usize, usize), u32>,
    /// By function and parameter slot.
    pub(super) lengths: FxHashMap<(usize, usize), u32>,
    pub(super) returns: FxHashMap<String, u32>,
    pub(super) fields: FxHashMap<(TypeId, u32), u32>,
    pub(super) elements: FxHashMap<HirType, u32>,
    pub(super) globals: FxHashMap<u32, u32>,
}

/// [`widen_one`] over a map of facts, an absent entry being TOP.
pub(super) fn widened<K: Clone + Eq + std::hash::Hash>(
    changes: &mut FxHashMap<K, u32>,
    previous: &FxHashMap<K, Facts>,
    next: FxHashMap<K, Facts>,
) -> FxHashMap<K, Facts> {
    for gone in previous.keys().filter(|key| !next.contains_key(*key)) {
        *changes.entry(gone.clone()).or_default() += 1;
    }
    next.into_iter()
        .filter_map(|(key, facts)| {
            let count = changes.entry(key.clone()).or_default();
            widen_one(count, previous.get(&key).copied(), Some(facts)).map(|facts| (key, facts))
        })
        .collect()
}

/// [`widen_one`] over facts by function and parameter slot.
///
/// `only`, where given, names the functions whose slots widen at all; every
/// other slot takes this round's join as it is. See [`on_a_call_cycle`] for
/// why that is sound for parameters.
fn widened_slots(
    changes: &mut FxHashMap<(usize, usize), u32>,
    previous: &[Vec<Facts>],
    mut next: Vec<Vec<Facts>>,
    thresholds: &[Vec<f64>],
    only: Option<&[bool]>,
) -> Vec<Vec<Facts>> {
    for (func, (next, previous)) in next.iter_mut().zip(previous).enumerate() {
        if only.is_some_and(|widens| !widens.get(func).copied().unwrap_or(true)) {
            continue;
        }
        let toward = thresholds.get(func).map_or(&[][..], Vec::as_slice);
        for (slot, (next, previous)) in next.iter_mut().zip(previous).enumerate() {
            let count = changes.entry((func, slot)).or_default();
            *next =
                widen_one_toward(count, Some(*previous), Some(*next), toward).unwrap_or(Facts::TOP);
        }
    }
    next
}

/// Which functions can reach themselves through calls: the only ones whose
/// parameters need widening.
///
/// A parameter's facts are the join of what its callers pass, so a chain of
/// parameters can feed itself only around a cycle of calls. Every other cycle
/// in this fixpoint runs through a return, a field, an element or a global,
/// and each of those widens on its own. So a parameter of a function on no
/// call cycle follows its callers exactly and settles when they do.
///
/// Widening it anyway is what lost `awfy-queens`. `placeQueen(c)` recurses
/// and settles at `c` in `[0, 7]` once it widens toward 7 -- but it climbs one
/// step a round to get there, and `getRowColumn(r, c)` and `setRowColumn`,
/// called with that `c` and comparing against nothing themselves, changed on
/// the same rounds, widened first, jumped to the `i32` limit and never came
/// back. Their `c + r` then took an `i64`, and every index made from it kept
/// its bounds check.
///
/// The edges are [`targets_of`]'s from every call in a block, the edges
/// [`arguments`] carries facts along; the components are
/// [`strongly_connected`]'s.
fn on_a_call_cycle(
    program: &Program,
    by_name: &FxHashMap<&str, usize>,
    in_slot: &FxHashMap<u32, Vec<usize>>,
) -> Vec<bool> {
    let edges: Vec<Vec<usize>> = program
        .funcs
        .iter()
        .map(|func| {
            let mut out: Vec<usize> = func
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .filter_map(|value| match &func.values[value.0 as usize].kind {
                    OpKind::Call { callee, .. } => Some(targets_of(callee, by_name, in_slot)),
                    _ => None,
                })
                .flatten()
                .collect();
            out.sort_unstable();
            out.dedup();
            out
        })
        .collect();
    let component = strongly_connected(&edges);
    let mut size: FxHashMap<usize, usize> = FxHashMap::default();
    for id in &component {
        *size.entry(*id).or_default() += 1;
    }
    (0..edges.len())
        .map(|func| size[&component[func]] > 1 || edges[func].contains(&func))
        .collect()
}

/// What every caller hands each parameter this round: the join over every call
/// that can reach it, from what the caller knew at the call.
///
/// Rebuilt from nothing each round rather than accumulated, so that this is a
/// Kleene iteration over the whole system and not a monotone drift that can
/// never take anything back. What keeps it from climbing forever is
/// [`widened_slots`], not this.
fn arguments(
    program: &Program,
    analyses: &[Analysis],
    by_name: &FxHashMap<&str, usize>,
    in_slot: &FxHashMap<u32, Vec<usize>>,
    outward: &rustc_hash::FxHashSet<&str>,
) -> Vec<Vec<Facts>> {
    let mut params: Vec<Vec<Facts>> = seed(program, outward);

    for (caller, func) in program.funcs.iter().enumerate() {
        // By block, because what an argument is worth is what is known
        // *where the call happens* rather than where the value was defined.
        // A loop counter is `[0, 8]` at its definition -- the exit value is
        // one of the things it can be -- and `[0, 7]` inside the body,
        // which is the only place the call is. Joining the definition's
        // fact hands the callee a bound one past the end, and an index one
        // past the end is exactly the one a bounds check cannot remove.
        for (at, block) in func.blocks.iter().enumerate() {
            let at = BlockId(u32::try_from(at).unwrap_or(0));
            for value in &block.ops {
                let OpKind::Call { callee, args, .. } = &func.values[value.0 as usize].kind else {
                    continue;
                };
                for callee in targets_of(callee, by_name, in_slot) {
                    if outward.contains(program.funcs[callee].name.as_str()) {
                        continue;
                    }
                    for (slot, arg) in args.iter().enumerate() {
                        if let Some(slot) = params[callee].get_mut(slot) {
                            *slot = slot.join(analyses[caller].get_at(at, *arg));
                        }
                    }
                }
            }
        }
    }
    params
}

/// What a call through each dispatch slot can return.
///
/// The join over every implementation the slot holds. A slot with no
/// implementations is absent rather than BOTTOM: it means the tables are not
/// built yet, which is TOP at the use.
fn slot_return_facts(
    program: &Program,
    in_slot: &FxHashMap<u32, Vec<usize>>,
    returns: &FxHashMap<String, Facts>,
) -> FxHashMap<u32, Facts> {
    let mut found = FxHashMap::default();
    for (slot, targets) in in_slot {
        let mut joined = Facts::BOTTOM;
        for target in targets {
            joined = joined.join(
                returns
                    .get(&program.funcs[*target].name)
                    .copied()
                    .unwrap_or(Facts::TOP),
            );
        }
        found.insert(*slot, joined);
    }
    found
}

/// What each function was proven to return, by name.
fn return_facts(program: &Program, analyses: &[Analysis]) -> FxHashMap<String, Facts> {
    let mut returns = FxHashMap::default();
    for (index, func) in program.funcs.iter().enumerate() {
        let mut result = Facts::BOTTOM;
        for (at, block) in func.blocks.iter().enumerate() {
            // A `return` with no value is not a number, and a function that
            // never returns one has nothing to say here.
            //
            // What the value is worth *where it is returned*, as an argument is
            // worth what is known where the call happens (see [`arguments`]). A
            // scan returns its position from inside the loop, under the
            // `at < value.length` that kept it going: the loop counter is
            // `[from, +inf]` where it is defined and `[from, length - 1]`
            // there. Joining the definition's fact said a JSON string's first
            // escape could be anywhere up to infinity, so the position handed
            // back for the next scan was not provably an `int32`, the scan's
            // parameter stayed a double, and its loop counted in floating point
            // -- `json-build-append` spent a fifth of its time there.
            if let Terminator::Return(Some(value)) = block.terminator {
                let at = BlockId(u32::try_from(at).unwrap_or(0));
                result = result.join(analyses[index].get_at(at, value));
            }
        }
        returns.insert(func.name.clone(), result);
    }
    returns
}
