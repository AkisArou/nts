//! Call sites enter either a direct parameter's join or one positional join
//! for the entire dispatch slot.

use rustc_hash::FxHashMap;

use super::joins::{Joins, Node};
use super::{Facts, Inputs};
use crate::hir::{BlockId, Callee, HirType, ManagedType, OpKind, ValueId, strongly_connected};

use super::worklist::{Destination, Inventory, Source};

#[derive(Clone, Copy)]
enum Target {
    Direct(usize),
    Slot(usize),
}

type Positions = Vec<Option<Node>>;

#[derive(Default)]
struct Parameters {
    values: Positions,
    lengths: Positions,
}

impl Parameters {
    fn accepts_length(ty: &HirType) -> bool {
        matches!(ty, HirType::Managed(ManagedType::Array(_)))
    }

    fn declare(&mut self, slot: usize, length: bool, joins: &mut Joins) -> Node {
        let positions = if length {
            &mut self.lengths
        } else {
            &mut self.values
        };
        if positions.len() <= slot {
            positions.resize(slot + 1, None);
        }
        *positions[slot].get_or_insert_with(|| joins.node(Facts::BOTTOM))
    }
}

pub(super) struct Calls<'p> {
    by_name: FxHashMap<&'p str, usize>,
    slot_index: FxHashMap<u32, usize>,
    targets: Vec<&'p [usize]>,
    through_slot: Vec<Parameters>,
    direct: Vec<Parameters>,
}

impl<'p> Calls<'p> {
    pub(super) fn build(inputs: &Inputs<'p>, plan: &mut Inventory<'p>) {
        let mut calls = Self {
            by_name: inputs
                .storage
                .program
                .funcs
                .iter()
                .enumerate()
                .map(|(index, func)| (func.name.as_str(), index))
                .collect(),
            slot_index: FxHashMap::default(),
            targets: Vec::new(),
            through_slot: Vec::new(),
            direct: Vec::new(),
        };
        calls.declare_joins(inputs, plan);
        calls.record_sites(inputs, plan);
    }

    fn declare_joins(&mut self, inputs: &Inputs<'p>, plan: &mut Inventory<'p>) {
        let funcs = &inputs.storage.program.funcs;
        for (&slot, targets) in inputs.in_slot {
            self.slot_index.insert(slot, self.targets.len());
            self.targets.push(targets);
            let mut arguments = Parameters::default();
            for &target in targets {
                let func = &funcs[target];
                if inputs.outward.contains(func.name.as_str()) {
                    continue;
                }
                for (index, param) in func.params.iter().enumerate() {
                    arguments.declare(index, false, &mut plan.joins);
                    if !inputs.shaped.growable && Parameters::accepts_length(&param.ty) {
                        arguments.declare(index, true, &mut plan.joins);
                    }
                }
            }
            self.through_slot.push(arguments);
        }

        for (index, func) in funcs.iter().enumerate() {
            let mut params = Parameters::default();
            if !inputs.outward.contains(func.name.as_str()) {
                for (slot, param) in func.params.iter().enumerate() {
                    let node = params.declare(slot, false, &mut plan.joins);
                    plan.publish(node, Destination::Param(index, slot));
                    if !inputs.shaped.growable && Parameters::accepts_length(&param.ty) {
                        let node = params.declare(slot, true, &mut plan.joins);
                        plan.publish(node, Destination::Length(index, slot));
                    }
                }
            }
            self.direct.push(params);
        }

        for (args, targets) in self.through_slot.iter().zip(&self.targets) {
            for &target in *targets {
                let params = &self.direct[target];
                connect_positions(&mut plan.joins, &args.values, &params.values);
                connect_positions(&mut plan.joins, &args.lengths, &params.lengths);
            }
        }
    }

    fn target(&self, callee: &Callee) -> Option<Target> {
        match callee {
            Callee::Direct(name) => self.by_name.get(name.as_str()).copied().map(Target::Direct),
            Callee::Virtual { slot, .. } | Callee::Closure { slot } => {
                self.slot_index.get(slot).copied().map(Target::Slot)
            }
            Callee::External(_) | Callee::Native(_) => None,
        }
    }

    fn params(&self, target: Target) -> &Parameters {
        match target {
            Target::Direct(index) => &self.direct[index],
            Target::Slot(index) => &self.through_slot[index],
        }
    }

    fn record_sites(&self, inputs: &Inputs<'_>, plan: &mut Inventory<'p>) {
        let funcs = &inputs.storage.program.funcs;
        let mut edges = vec![Vec::new(); funcs.len() + self.targets.len()];
        for (caller, func) in funcs.iter().enumerate() {
            for (at, block) in func.blocks.iter().enumerate() {
                let at = BlockId(u32::try_from(at).unwrap_or(0));
                for &value in &block.ops {
                    let Some((target, args)) = self.call(&func.value(value).kind) else {
                        continue;
                    };
                    let vertex = match target {
                        Target::Direct(index) => index,
                        Target::Slot(index) => funcs.len() + index,
                    };
                    edges[caller].push(vertex);
                    record_arguments(plan, caller, &self.params(target).values, args, |arg| {
                        Source::At(at, arg)
                    });
                }
            }
            if !inputs.shaped.growable {
                // Allocation lengths use the definition's fact and include
                // calls outside the block lists, as the length analysis does.
                for op in &func.values {
                    if let Some((target, args)) = self.call(&op.kind) {
                        record_arguments(plan, caller, &self.params(target).lengths, args, |arg| {
                            match crate::hir::fields::length_source(func, arg) {
                                Ok(value) => Source::Value(value),
                                Err(fixed) => Source::Fixed(fixed),
                            }
                        });
                    }
                }
            }
        }
        for (edges, &targets) in edges[funcs.len()..].iter_mut().zip(&self.targets) {
            edges.extend_from_slice(targets);
        }
        plan.cyclic = call_cycles(edges, funcs.len());
    }

    fn call<'a>(&self, kind: &'a OpKind) -> Option<(Target, &'a [ValueId])> {
        let OpKind::Call { callee, args, .. } = kind else {
            return None;
        };
        Some((self.target(callee)?, args))
    }
}

fn connect_positions(joins: &mut Joins, sources: &[Option<Node>], targets: &[Option<Node>]) {
    for (&from, &to) in sources.iter().zip(targets) {
        if let (Some(from), Some(to)) = (from, to) {
            joins.connect(from, to);
        }
    }
}

fn record_arguments<'p>(
    plan: &mut Inventory<'p>,
    caller: usize,
    slots: &[Option<Node>],
    args: &[ValueId],
    source: impl Fn(ValueId) -> Source,
) {
    for (&slot, &arg) in slots.iter().zip(args) {
        if let Some(node) = slot {
            plan.write(caller, node, source(arg));
        }
    }
}

/// A slot vertex preserves paths between the functions while keeping the
/// implementation edges shared by all sites that use that slot.
fn call_cycles(mut edges: Vec<Vec<usize>>, functions: usize) -> Vec<bool> {
    for targets in &mut edges {
        targets.sort_unstable();
        targets.dedup();
    }
    let component = strongly_connected(&edges);
    let mut sizes = vec![0; edges.len()];
    for &id in &component {
        sizes[id] += 1;
    }
    (0..functions)
        .map(|index| sizes[component[index]] > 1 || edges[index].contains(&index))
        .collect()
}
