//! Each epoch runs local solvers against one frozen crossing state. Only
//! writers of changed facts and readers of the resulting publications move.

use std::collections::BTreeSet;

use rustc_hash::FxHashMap;

use super::flow::WholeKey;
use super::joins::{Joins, Leaf, Node, State};
use super::{
    Analysis, Crossing, Facts, Inputs, ROUND_CAP, ValueId, comparison_thresholds, widen_one_toward,
};
use crate::hir::{BlockId, HirType, OpKind, Terminator, flow};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Destination<'p> {
    Param(usize, usize),
    Length(usize, usize),
    Whole(WholeKey<'p>),
}

impl Destination<'_> {
    fn get(self, facts: &Crossing) -> Option<Facts> {
        match self {
            Self::Param(func, slot) => Some(facts.params[func][slot]),
            Self::Length(func, slot) => Some(facts.param_lengths[func][slot]),
            Self::Whole(key) => key.get(&facts.whole),
        }
    }

    fn set(self, facts: &mut Crossing, next: Option<Facts>) {
        match self {
            Self::Param(func, slot) => facts.params[func][slot] = next.unwrap_or(Facts::TOP),
            Self::Length(func, slot) => {
                facts.param_lengths[func][slot] = next.unwrap_or(Facts::TOP);
            }
            Self::Whole(key) => key.set(&mut facts.whole, next),
        }
    }
}

pub(super) enum Source {
    At(BlockId, ValueId),
    Value(ValueId),
    Observed((HirType, u32)),
    Fixed(Facts),
}

impl Source {
    fn read(&self, analysis: &Analysis) -> Facts {
        match self {
            Self::At(block, value) => analysis.get_at(*block, *value),
            Self::Value(value) => analysis.get(*value),
            Self::Observed(key) => analysis
                .observed()
                .get(key)
                .copied()
                .unwrap_or(Facts::BOTTOM),
            Self::Fixed(value) => *value,
        }
    }
}

struct Write {
    leaf: Leaf,
    value: Source,
}

struct Reader {
    function: usize,
    contract: Facts,
}

struct Publication<'p> {
    node: Node,
    to: Destination<'p>,
    readers: Vec<Reader>,
    dispatch: Vec<Leaf>,
    force_top: bool,
}

pub(super) struct Inventory<'p> {
    pub(super) joins: Joins,
    pub(super) cyclic: Vec<bool>,
    writes: Vec<Vec<Write>>,
    outputs: Vec<Publication<'p>>,
    dispatch: Joins,
    slots: Vec<u32>,
    slot_readers: Vec<Vec<Reader>>,
    exhausted_outputs: Vec<usize>,
    thresholds: Vec<Vec<f64>>,
}

impl<'p> Inventory<'p> {
    pub(super) fn build(inputs: &Inputs<'p>) -> Self {
        let program = inputs.storage.program;
        let mut plan = Self {
            joins: Joins::default(),
            cyclic: Vec::new(),
            writes: program.funcs.iter().map(|_| Vec::new()).collect(),
            outputs: Vec::new(),
            dispatch: Joins::default(),
            slots: Vec::new(),
            slot_readers: Vec::new(),
            exhausted_outputs: Vec::new(),
            thresholds: Vec::new(),
        };
        super::sites::Calls::build(inputs, &mut plan);
        plan.thresholds = program
            .funcs
            .iter()
            .zip(&plan.cyclic)
            .map(|(func, &cyclic)| {
                if cyclic {
                    comparison_thresholds(func)
                } else {
                    Vec::new()
                }
            })
            .collect();
        plan.returns(inputs);
        super::stores::inventory(inputs, &mut plan);
        plan.index_readers(inputs);
        plan
    }

    pub(super) fn write(&mut self, func: usize, node: Node, value: Source) {
        if let Source::Fixed(fact) = value {
            self.joins.seed(node, fact);
        } else {
            let leaf = self.joins.leaf(node);
            self.writes[func].push(Write { leaf, value });
        }
    }

    pub(super) fn publish(&mut self, node: Node, to: Destination<'p>) -> usize {
        let index = self.outputs.len();
        self.joins.nodes[node].outputs.push(index);
        self.outputs.push(Publication {
            node,
            to,
            readers: Vec::new(),
            dispatch: Vec::new(),
            force_top: false,
        });
        if matches!(to, Destination::Length(..)) {
            self.exhausted_outputs.push(index);
        }
        index
    }

    pub(super) fn exhausted(&mut self, output: usize) {
        self.outputs[output].force_top = true;
        self.exhausted_outputs.push(output);
    }

    fn returns(&mut self, inputs: &Inputs<'p>) {
        let program = inputs.storage.program;
        let returned: FxHashMap<_, _> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(index, func)| (func.name.as_str(), index))
            .collect();
        let indices: Vec<_> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(index, func)| {
                if returned[func.name.as_str()] != index {
                    return None;
                }
                let node = self.joins.node(Facts::BOTTOM);
                for (at, block) in func.blocks.iter().enumerate() {
                    if let Terminator::Return(Some(value)) = block.terminator {
                        let at = BlockId(u32::try_from(at).unwrap_or(0));
                        self.write(index, node, Source::At(at, value));
                    }
                }
                Some(self.publish(node, Destination::Whole(WholeKey::Return(&func.name))))
            })
            .collect();

        for (&slot, targets) in inputs.in_slot {
            let node = self.dispatch.node(Facts::BOTTOM);
            self.dispatch.nodes[node].outputs.push(self.slots.len());
            self.slots.push(slot);
            for &target in targets {
                let name = program.funcs[target].name.as_str();
                if let Some(output) = indices[returned[name]] {
                    self.outputs[output].dispatch.push(self.dispatch.leaf(node));
                }
            }
        }
    }

    fn index_readers(&mut self, inputs: &Inputs<'p>) {
        let mut readers: FxHashMap<Destination<'p>, Vec<Reader>> = FxHashMap::default();
        for (index, func) in inputs.storage.program.funcs.iter().enumerate() {
            let mut keys = FxHashMap::default();
            for op in &func.values {
                if let OpKind::Param(slot) = op.kind {
                    keys.insert(
                        Destination::Param(index, slot as usize),
                        flow::parameter_contract(func, inputs.written, slot),
                    );
                }
            }
            // Even a presently unreachable block or locally resolved read
            // can need its whole-program fallback when a guard changes.
            for op in func.blocks.iter().flat_map(|block| &block.ops) {
                if let Some((key, contract)) =
                    flow::whole_read(func, &func.value(*op).kind, inputs.written)
                {
                    keys.entry(Destination::Whole(key))
                        .and_modify(|seen| {
                            if *seen != contract {
                                *seen = Facts::TOP;
                            }
                        })
                        .or_insert(contract);
                }
            }
            if !inputs.shaped.growable {
                for (slot, _) in func.params.iter().enumerate() {
                    // Length annotations are themselves part of Analysis.
                    keys.insert(Destination::Length(index, slot), Facts::TOP);
                }
            }
            for (key, contract) in keys {
                readers.entry(key).or_default().push(Reader {
                    function: index,
                    contract,
                });
            }
        }
        for output in &mut self.outputs {
            output.readers = readers.remove(&output.to).unwrap_or_default();
        }
        self.slot_readers = self
            .slots
            .iter()
            .map(|&slot| {
                readers
                    .remove(&Destination::Whole(WholeKey::Slot(slot)))
                    .unwrap_or_default()
            })
            .collect();
    }
}

struct Solve<'a> {
    plan: &'a Inventory<'a>,
    joins: State<'a>,
    dispatch: State<'a>,
    crossing: Crossing,
    analyses: Vec<Analysis>,
    exhausted: usize,
    had_exhaustion: bool,
    queue: Queue,
    pending: BTreeSet<usize>,
    counters: Vec<u32>,
}

struct Queue {
    entries: Vec<usize>,
    queued: Vec<bool>,
}

impl Queue {
    fn all(count: usize) -> Self {
        Self {
            entries: (0..count).collect(),
            queued: vec![true; count],
        }
    }

    fn push(&mut self, index: usize) {
        if !self.queued[index] {
            self.queued[index] = true;
            self.entries.push(index);
        }
    }

    fn drain(&mut self) -> Vec<usize> {
        let entries = std::mem::take(&mut self.entries);
        for &index in &entries {
            self.queued[index] = false;
        }
        entries
    }

    fn notify(&mut self, readers: &[Reader], before: Option<Facts>, after: Option<Facts>) {
        for reader in readers {
            let before = before.unwrap_or(Facts::TOP).narrow(reader.contract);
            let after = after.unwrap_or(Facts::TOP).narrow(reader.contract);
            if before != after {
                self.push(reader.function);
            }
        }
    }
}

impl<'a> Solve<'a> {
    fn new(inputs: &Inputs<'_>, plan: &'a Inventory<'a>) -> Self {
        let count = inputs.storage.program.funcs.len();
        Self {
            plan,
            joins: State::new(&plan.joins),
            dispatch: State::new(&plan.dispatch),
            crossing: inputs.initial(),
            analyses: Vec::with_capacity(count),
            exhausted: 0,
            had_exhaustion: false,
            queue: Queue::all(count),
            pending: BTreeSet::new(),
            counters: vec![0; plan.outputs.len()],
        }
    }

    fn analyze(&mut self, inputs: &Inputs<'_>, caps: &[FxHashMap<ValueId, Facts>], reverse: bool) {
        #[cfg(not(any(test, feature = "verify-numeric-worklist")))]
        let _ = reverse;
        let entries = self.queue.drain();
        #[cfg(any(test, feature = "verify-numeric-worklist"))]
        let mut entries = entries;
        let first = self.analyses.is_empty();
        #[cfg(any(test, feature = "verify-numeric-worklist"))]
        if reverse {
            entries.reverse();
        }
        // Keep only one Analysis per function even when the first queue is
        // reversed. Subsequent epochs replace their results in place.
        let mut initial = if first {
            (0..entries.len()).map(|_| None).collect()
        } else {
            Vec::new()
        };
        for index in entries {
            let next = inputs.analyze_one(index, &self.crossing, caps);
            for write in &self.plan.writes[index] {
                self.joins.replace(write.leaf, write.value.read(&next));
            }
            self.exhausted += usize::from(next.exhausted());
            if first {
                initial[index] = Some(next);
            } else {
                self.exhausted -= usize::from(self.analyses[index].exhausted());
                self.analyses[index] = next;
            }
        }
        if first {
            self.analyses.extend(
                initial
                    .into_iter()
                    .map(|entry| entry.expect("the first epoch visits every function")),
            );
        }
    }

    fn raw(&self, output: &Publication<'_>) -> Facts {
        if self.exhausted != 0 && (output.force_top || matches!(output.to, Destination::Length(..)))
        {
            Facts::TOP
        } else {
            self.joins.raw(output.node)
        }
    }

    fn barrier(&mut self) -> bool {
        self.joins.flush(|index| {
            self.pending.insert(index);
        });
        let disabled = self.exhausted != 0;
        if disabled != self.had_exhaustion {
            self.pending.extend(&self.plan.exhausted_outputs);
            self.had_exhaustion = disabled;
        }
        let mut changed = false;
        for index in std::mem::take(&mut self.pending) {
            changed |= self.publish(index);
        }
        let mut slots = Vec::new();
        self.dispatch.flush(|index| slots.push(index));
        for index in slots {
            let slot = self.plan.slots[index];
            let after = self.dispatch.raw(index);
            let previous = self.crossing.whole.slot_returns.insert(slot, after);
            if previous != Some(after) {
                changed = true;
                self.queue
                    .notify(&self.plan.slot_readers[index], previous, Some(after));
            }
        }
        changed
    }

    fn publish(&mut self, index: usize) -> bool {
        let output = &self.plan.outputs[index];
        let before = output.to.get(&self.crossing);
        let raw = Some(self.raw(output));
        let after = match output.to {
            Destination::Param(func, _) if !self.plan.cyclic[func] => raw,
            Destination::Param(func, _) => widen_one_toward(
                &mut self.counters[index],
                before,
                raw,
                &self.plan.thresholds[func],
            ),
            _ => widen_one_toward(&mut self.counters[index], before, raw, &[]),
        };

        // The raw join can stay put while its widened value differs. The
        // original sweep compares the pair again in every advancing epoch.
        if after != raw {
            self.pending.insert(index);
        }
        if before == after {
            return false;
        }
        output.to.set(&mut self.crossing, after);
        self.queue.notify(&output.readers, before, after);
        for &slot in &output.dispatch {
            self.dispatch.replace(slot, after.unwrap_or(Facts::TOP));
        }
        true
    }
}

pub(super) fn settle(
    inputs: &Inputs<'_>,
    plan: &Inventory<'_>,
    caps: &[FxHashMap<ValueId, Facts>],
) -> Vec<Analysis> {
    let mut solve = Solve::new(inputs, plan);
    #[cfg(any(test, feature = "verify-numeric-worklist"))]
    let (mut reversed, mut oracle) = (Solve::new(inputs, plan), super::rounds::Sweeps::new(inputs));
    for epoch in 0..ROUND_CAP {
        #[cfg(not(any(test, feature = "verify-numeric-worklist")))]
        let _ = epoch;
        solve.analyze(inputs, caps, false);
        let settled = !solve.barrier();
        #[cfg(any(test, feature = "verify-numeric-worklist"))]
        {
            reversed.analyze(inputs, caps, true);
            let reversed_settled = !reversed.barrier();
            let expected = oracle.step(caps);
            solve.check(
                &oracle,
                &expected,
                settled,
                inputs.feedback,
                epoch,
                "forward",
            );
            reversed.check(
                &oracle,
                &expected,
                reversed_settled,
                inputs.feedback,
                epoch,
                "reverse",
            );
        }
        if settled {
            #[cfg(feature = "verify-numeric-worklist")]
            if std::env::var_os("NTS_NUMERIC_RETURN_REVERSE").is_some() {
                return reversed.analyses;
            }
            return solve.analyses;
        }
    }
    drop(solve);
    #[cfg(any(test, feature = "verify-numeric-worklist"))]
    drop(reversed);
    inputs.fallback(caps)
}

#[cfg(any(test, feature = "verify-numeric-worklist"))]
impl Solve<'_> {
    fn check(
        &self,
        oracle: &super::rounds::Sweeps<'_>,
        expected: &super::rounds::Epoch,
        settled: bool,
        feedback: u32,
        epoch: u32,
        order: &str,
    ) {
        let inputs = oracle.inputs();
        let program = inputs.storage.program;
        let mut raw = Crossing {
            params: super::seed(program, inputs.outward),
            param_lengths: super::no_lengths(program),
            whole: flow::Whole {
                growable: inputs.shaped.growable,
                ..flow::Whole::default()
            },
        };
        let mut changes = super::rounds::Changes::default();
        for (index, output) in self.plan.outputs.iter().enumerate() {
            output.to.set(&mut raw, Some(self.raw(output)));
            let count = self.counters[index];
            match output.to {
                Destination::Param(func, slot) => {
                    changes.params.insert((func, slot), count);
                }
                Destination::Length(func, slot) => {
                    changes.lengths.insert((func, slot), count);
                }
                Destination::Whole(WholeKey::Return(name)) => {
                    changes.returns.insert(name.to_owned(), count);
                }
                Destination::Whole(WholeKey::Field(ty, field)) => {
                    changes.fields.insert((ty, field), count);
                }
                Destination::Whole(WholeKey::Element(ty)) => {
                    changes.elements.insert(ty.clone(), count);
                }
                Destination::Whole(WholeKey::Global(global)) => {
                    changes.globals.insert(global, count);
                }
                Destination::Whole(WholeKey::Slot(_)) => {
                    unreachable!("slot joins use published returns")
                }
            }
        }
        let location = format!("numeric feedback {feedback}, epoch {epoch}, {order}");
        oracle.check_barrier(
            expected,
            &super::rounds::CheckedEpoch {
                analyses: &self.analyses,
                raw: &raw,
                crossing: &self.crossing,
                changes: &changes,
                settled,
            },
            &location,
        );
    }
}

#[cfg(test)]
#[path = "worklist_tests.rs"]
mod tests;
