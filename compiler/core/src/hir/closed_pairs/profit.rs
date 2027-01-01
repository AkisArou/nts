//! Price only cycles for which live HIR shows a way to leave the members
//! linked. Reciprocal layout types alone also describe lists and trees.

use std::collections::{BTreeMap, BTreeSet};

use super::{Plan, Test, add_test, may_reach_object};
use crate::hir::{
    BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, Terminator, ValueId,
    carried_source, fields::LayoutIndex, loops, slot_effects::SlotEffects, verify,
};

const LOOP_WEIGHT: u64 = 8;
const MAX_WEIGHT: u64 = 512;

type Slot = (usize, usize);

/// A self edge and a two-object cycle can use the same physical slot.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Pair(Slot, Option<Slot>);

impl Pair {
    fn tests(self) -> impl Iterator<Item = (usize, Test)> {
        let (layout, field) = self.0;
        let other = self.1.map(|(peer, back)| {
            (
                peer,
                Test::Pair {
                    field: back,
                    peer: layout,
                    back: field,
                },
            )
        });
        let test = self
            .1
            .map_or(Test::SelfEdge(field), |(peer, back)| Test::Pair {
                field,
                peer,
                back,
            });
        std::iter::once((layout, test)).chain(other)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct End {
    value: ValueId,
    slot: Slot,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Cycle(End, Option<End>);

impl Cycle {
    fn pair(self) -> Pair {
        let first = self.0.slot;
        self.1.map_or(Pair(first, None), |other| {
            Pair(first.min(other.slot), Some(first.max(other.slot)))
        })
    }

    fn ends(self) -> impl Iterator<Item = End> {
        std::iter::once(self.0).chain(self.1)
    }

    fn links(self) -> impl Iterator<Item = (u8, End, ValueId)> {
        let target = self.1.unwrap_or(self.0);
        std::iter::once((1, self.0, target.value))
            .chain(self.1.map(|other| (2, other, self.0.value)))
    }
}

pub(super) fn select(program: &Program, licensed: &Plan, effects: &SlotEffects) -> Plan {
    if licensed.is_empty() {
        return Plan::default();
    }
    let layouts = LayoutIndex::build(program);
    let bodies: Vec<_> = program.native_funcs().collect();
    let witnesses: Vec<_> = bodies
        .iter()
        .map(|func| witnesses(func, &layouts, licensed))
        .collect();
    if witnesses.iter().all(BTreeSet::is_empty) {
        return Plan::default();
    }
    let mut budget = Budget::default();
    let frequencies = frequencies(&bodies);
    for ((func, witnesses), weights) in bodies.into_iter().zip(witnesses).zip(frequencies) {
        let order = verify::reverse_postorder(func);
        budget.releases(func, &layouts, &order, &weights);
        for cycle in witnesses {
            let opportunities = opportunities(func, cycle, &layouts, effects, &order, &weights);
            *budget.pairs.entry(cycle.pair()).or_default() += opportunities;
        }
    }
    budget.plan()
}

/// The written value and the receiver name the same instances through a view.
/// A block parameter itself can name an instance, but alternatives entering
/// it are never identified with one another.
fn identity(func: &Func, mut value: ValueId) -> ValueId {
    while let Some(from) = carried_source(&func.value(value).kind) {
        value = from;
    }
    value
}

fn witnesses(func: &Func, layouts: &LayoutIndex, licensed: &Plan) -> BTreeSet<Cycle> {
    let mut stores: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for &id in func.blocks.iter().flat_map(|block| &block.ops) {
        let OpKind::FieldSet {
            object,
            field,
            value,
        } = func.value(id).kind
        else {
            continue;
        };
        let Some(layout) = layouts.of(&func.value(object).ty) else {
            continue;
        };
        let field = field as usize;
        if licensed.for_layout(layout).iter().any(|test| match *test {
            Test::SelfEdge(at) | Test::Pair { field: at, .. } => at == field,
        }) {
            stores
                .entry((identity(func, object), identity(func, value)))
                .or_default()
                .push((layout, field));
        }
    }
    let mut cycles = BTreeSet::new();
    for (&(object, value), slots) in &stores {
        if !heap_object(func, object) && !heap_object(func, value) {
            continue;
        }
        for &slot in slots {
            let end = End {
                value: object,
                slot,
            };
            for &test in licensed.for_layout(slot.0) {
                match test {
                    Test::SelfEdge(field) if field == slot.1 && object == value => {
                        cycles.insert(Cycle(end, None));
                    }
                    Test::Pair { field, peer, back } if field == slot.1 && object != value => {
                        let back = (peer, back);
                        if stores
                            .get(&(value, object))
                            .is_some_and(|slots| slots.contains(&back))
                        {
                            let other = End { value, slot: back };
                            let (first, second) = if end <= other {
                                (end, other)
                            } else {
                                (other, end)
                            };
                            cycles.insert(Cycle(first, Some(second)));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    cycles
}

fn heap_object(func: &Func, value: ValueId) -> bool {
    matches!(
        func.value(value).kind,
        OpKind::ObjectNew {
            frame: false,
            region: None
        }
    )
}

/// Relative frequency of a site. Each nesting step distinguishes a repeated
/// path from its setup or exit. Cap the estimate since loop trip counts are
/// generally unknown and even a deeply nested loop can run once.
fn weights(func: &Func) -> Vec<u64> {
    let mut weights = vec![1_u64; func.blocks.len()];
    for loop_ in loops::natural_loops(func) {
        for member in loop_.members {
            let weight = &mut weights[member.0 as usize];
            *weight = (*weight * LOOP_WEIGHT).min(MAX_WEIGHT);
        }
    }
    weights
}

/// Include loops in callers as well. A small out-of-line method can be the
/// hot release path even when none of its own blocks is a loop. A recursive
/// call graph can only raise a weight to the same cap as nested local loops.
fn frequencies(bodies: &[&Func]) -> Vec<Vec<u64>> {
    let by_name: BTreeMap<_, _> = bodies
        .iter()
        .enumerate()
        .map(|(index, func)| (func.name.as_str(), index))
        .collect();
    let local: Vec<_> = bodies.iter().map(|func| weights(func)).collect();
    let calls: Vec<_> = bodies
        .iter()
        .zip(&local)
        .map(|(func, weights)| direct_calls(func, weights, &by_name))
        .collect();
    let graph: Vec<_> = calls
        .iter()
        .map(|body| body.iter().map(|&(callee, _)| callee).collect())
        .collect();
    let component = crate::hir::strongly_connected(&graph);
    let count = component.iter().copied().max().map_or(0, |last| last + 1);
    let mut groups = vec![Vec::new(); count];
    for (body, &at) in component.iter().enumerate() {
        groups[at].push(body);
    }

    // Tarjan numbers callees before callers. Each direct call contributes to
    // the callee's weight, including when several sites call the same factory.
    // Charge recursive components like a loop and count incoming sites once.
    let mut entry = vec![0_u64; bodies.len()];
    for (at, members) in groups.iter().enumerate().rev() {
        let incoming = members.iter().map(|&body| entry[body]).sum::<u64>().max(1);
        let recursive = members.len() > 1 || graph[members[0]].contains(&members[0]);
        let weight = (incoming * if recursive { LOOP_WEIGHT } else { 1 }).min(MAX_WEIGHT);
        for &body in members {
            entry[body] = weight;
            for &(callee, local) in &calls[body] {
                if component[callee] != at {
                    entry[callee] = (entry[callee] + weight * local).min(MAX_WEIGHT);
                }
            }
        }
    }
    local
        .into_iter()
        .zip(entry)
        .map(|(mut blocks, weight)| {
            for local in &mut blocks {
                *local = (*local * weight).min(MAX_WEIGHT);
            }
            blocks
        })
        .collect()
}

fn direct_calls(
    func: &Func,
    weights: &[u64],
    by_name: &BTreeMap<&str, usize>,
) -> Vec<(usize, u64)> {
    let mut calls = Vec::new();
    for (block, &weight) in func.blocks.iter().zip(weights) {
        for &id in &block.ops {
            if let OpKind::Call {
                callee: Callee::Direct(name),
                ..
            } = &func.value(id).kind
                && let Some(&callee) = by_name.get(name.as_str())
            {
                calls.push((callee, weight));
            }
        }
    }
    calls
}

/// Each bit is a possible state of the two links on one path. Merging paths
/// unions states, so writes in exclusive arms cannot manufacture a cycle.
/// An allocation or a new block argument ends the old SSA instance. A
/// closed pair reaching that point, or a return, can be left to collection.
fn opportunities(
    func: &Func,
    cycle: Cycle,
    layouts: &LayoutIndex,
    effects: &SlotEffects,
    order: &[BlockId],
    weights: &[u64],
) -> u64 {
    let mut inputs = vec![0_u8; func.blocks.len()];
    let Some(entry) = order.first() else {
        return 0;
    };
    inputs[entry.0 as usize] = 1;
    let closed = if cycle.1.is_some() { 1 << 3 } else { 1 << 1 };
    let mut can_leave = false;
    let mut allocation_weight = u64::MAX;
    loop {
        let mut changed = false;
        for &block in order {
            let at = block.0 as usize;
            if inputs[at] == 0 {
                continue;
            }
            let body = &func.blocks[at];
            let mut states = inputs[at];
            for &id in body.params.iter().chain(&body.ops) {
                if cycle.ends().any(|end| end.value == id) {
                    can_leave |= states & closed != 0;
                    states = 1;
                    allocation_weight = allocation_weight.min(weights[at]);
                }
                states = update(func, cycle, layouts, effects, id, states);
            }
            if matches!(body.terminator, Terminator::Return(_)) {
                can_leave |= states & closed != 0;
            }
            for successor in body.terminator.successors() {
                let into = &mut inputs[successor.0 as usize];
                changed |= *into | states != *into;
                *into |= states;
            }
        }
        if !changed {
            break;
        }
    }
    if can_leave {
        allocation_weight.min(MAX_WEIGHT)
    } else {
        0
    }
}

fn update(
    func: &Func,
    cycle: Cycle,
    layouts: &LayoutIndex,
    effects: &SlotEffects,
    id: ValueId,
    states: u8,
) -> u8 {
    // The external helpers that reached this analysis already passed the
    // fixed-field writer licence. Authored calls and aliased field writes
    // must preserve the instance's links to keep the formation witness.
    let store = match func.value(id).kind {
        OpKind::FieldSet {
            object,
            field,
            value,
        } => Some((
            identity(func, object),
            (layouts.of(&func.value(object).ty), field as usize),
            identity(func, value),
        )),
        OpKind::Call {
            callee: Callee::Direct(_) | Callee::Virtual { .. } | Callee::Closure { .. },
            ..
        } => None,
        _ => return states,
    };
    let access = effects.access(func, id);
    let mut cleared = 0;
    let mut installed = 0;
    for (bit, end, target) in cycle.links() {
        let field = u32::try_from(end.slot.1).expect("HIR field index");
        let key = effects.field(func, end.value, field);
        if let Some((receiver, slot, value)) = store {
            if receiver == end.value && slot == (Some(end.slot.0), end.slot.1) {
                cleared |= bit;
                if value == target {
                    installed |= bit;
                }
                continue;
            }
            if distinct(func, receiver, end.value) {
                continue;
            }
        }
        if effects.reaches(&access.stores, key) {
            cleared |= bit;
        }
    }
    (0..4)
        .filter(|&state| states & (1 << state) != 0)
        .fold(0, |answer, state| {
            answer | (1 << ((state & !cleared) | installed))
        })
}

/// Two local allocations, or an allocation and an incoming parameter,
/// cannot be the same object in this activation.
fn distinct(func: &Func, one: ValueId, two: ValueId) -> bool {
    let parameter = |value| matches!(func.value(value).kind, OpKind::Param(_));
    one != two
        && ((heap_object(func, one) && (heap_object(func, two) || parameter(two)))
            || (heap_object(func, two) && parameter(one)))
}

#[derive(Default)]
struct Budget {
    pairs: BTreeMap<Pair, u64>,
    checks: u64,
    probes: BTreeMap<usize, u64>,
}

impl Budget {
    fn releases(&mut self, func: &Func, layouts: &LayoutIndex, order: &[BlockId], weights: &[u64]) {
        for &block in order {
            let at = block.0 as usize;
            for &id in &func.blocks[at].ops {
                let Some(ty) = released_type(func, id) else {
                    continue;
                };
                if !may_reach_object(ty) {
                    continue;
                }
                self.checks += weights[at];
                let payload: &HirType = match ty {
                    HirType::Managed(ManagedType::Array(element)) => element,
                    _ => ty,
                };
                if let Some(layout) = layouts.of(payload) {
                    *self.probes.entry(layout).or_default() += weights[at];
                }
            }
        }
    }

    fn plan(self) -> Plan {
        // Trial deletion marks, scans and gathers each member and traverses
        // both edges at each stage. Price those visits against one release
        // guard and the work of checking the peer. Keep the estimates coarse:
        // a static count cannot predict a branch's taken frequency.
        const VISIT: u64 = 12;
        const PROBE: u64 = 8;
        let mut plan = Plan::default();
        let mut margin = 0;
        for (pair, opportunities) in self.pairs {
            let layouts: BTreeSet<_> = pair.tests().map(|(layout, _)| layout).collect();
            let attempts: u64 = layouts
                .iter()
                .filter_map(|layout| self.probes.get(layout))
                .sum();
            let visits = if pair.1.is_some() { 6 } else { 3 };
            let saving = opportunities * visits * VISIT;
            let cost = attempts * PROBE;
            if saving > cost {
                margin += saving - cost;
                for (layout, test) in pair.tests() {
                    add_test(plan.0.entry(layout).or_default(), test);
                }
            }
        }
        if margin <= self.checks {
            Plan::default()
        } else {
            plan
        }
    }
}

/// RC has already given replacing stores their own Release operation.
fn released_type(func: &Func, id: ValueId) -> Option<&HirType> {
    match func.value(id).kind {
        OpKind::Release(value) => (!matches!(
            func.value(identity(func, value)).kind,
            OpKind::ConstNull | OpKind::ConstUndefined
        ))
        .then(|| &func.value(value).ty),
        OpKind::Call {
            callee: Callee::External(ref name),
            ref args,
            ..
        } if matches!(
            name.as_str(),
            "nts_array_fill_ref"
                | "nts_array_fill_value"
                | "nts_array_set_length_ref"
                | "nts_array_set_length_value"
        ) =>
        {
            array_element(func, *args.first()?)
        }
        _ => None,
    }
}

fn array_element(func: &Func, array: ValueId) -> Option<&HirType> {
    match &func.value(array).ty {
        HirType::Managed(ManagedType::Array(element)) => Some(element),
        _ => None,
    }
}
