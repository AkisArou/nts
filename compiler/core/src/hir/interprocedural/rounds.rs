//! Full sweeps used to check the scheduled solve at each frozen epoch.

use super::*;

pub(super) struct Sweeps<'a> {
    inputs: &'a Inputs<'a>,
    by_name: FxHashMap<&'a str, usize>,
    thresholds: Vec<Vec<f64>>,
    cyclic: Vec<bool>,
    crossing: Crossing,
    changes: Changes,
}

pub(super) struct Epoch {
    pub(super) analyses: Vec<Analysis>,
    pub(super) raw: Crossing,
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

#[cfg(any(test, feature = "verify-numeric-worklist"))]
impl Sweeps<'_> {
    pub(super) fn check(&self, actual: &Self, expected: &Epoch, found: &Epoch, epoch: u32) {
        let location = format!("numeric feedback {}, epoch {epoch}", self.inputs.feedback);
        self.check_barrier(
            expected,
            &found.analyses,
            &found.raw,
            &actual.crossing,
            &actual.changes,
            found.settled,
            &location,
        );
    }

    pub(super) fn check_barrier(
        &self,
        expected: &Epoch,
        analyses: &[Analysis],
        raw: &Crossing,
        crossing: &Crossing,
        changes: &Changes,
        settled: bool,
        location: &str,
    ) {
        let program = self.inputs.storage.program;
        assert_eq!(expected.settled, settled, "{location}: stop decision");
        compare_crossing(program, &expected.raw, raw, "raw", location);
        compare_crossing(program, &self.crossing, crossing, "published", location);
        compare_changes(&self.changes, changes, location);
        compare_analyses(program, &expected.analyses, analyses, location);
    }
}

#[cfg(any(test, feature = "verify-numeric-worklist"))]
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

#[cfg(any(test, feature = "verify-numeric-worklist"))]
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

#[cfg(any(test, feature = "verify-numeric-worklist"))]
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

#[cfg(any(test, feature = "verify-numeric-worklist"))]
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
