//! Inventory the storage writers of this immutable program once.

use rustc_hash::{FxHashMap, FxHashSet};

use super::flow::WholeKey;
use super::joins::Node;
use super::worklist::{Destination, Inventory, Source};
use super::{Facts, Inputs};
use crate::hir::{HirType, ManagedType, OpKind, TypeId, elements, fields, globals};

pub(super) fn inventory<'p>(inputs: &Inputs<'p>, plan: &mut Inventory<'p>) {
    let program = inputs.storage.program;
    let globals: FxHashMap<_, _> = globals::initial(program)
        .into_iter()
        .map(|(key, seed)| {
            let join = plan.joins.node(seed);
            plan.publish(join, Destination::Whole(WholeKey::Global(key)));
            (key, join)
        })
        .collect();
    for (index, func) in program.funcs.iter().enumerate() {
        for op in &func.values {
            if let OpKind::GlobalSet { global, value } = op.kind
                && let Some(&node) = globals.get(&global)
            {
                plan.write(index, node, Source::Value(value));
            }
        }
    }
    element_stores(inputs, plan);
    FieldStores::build(inputs, plan);
}

fn element_stores<'p>(inputs: &Inputs<'p>, plan: &mut Inventory<'p>) {
    let mut opaque: FxHashSet<&HirType> = inputs.exposed.elements.iter().collect();
    let mut arrivals = Vec::new();
    for (index, func) in inputs.storage.program.funcs.iter().enumerate() {
        for op in &func.values {
            match elements::arrival(func, op) {
                Some(elements::Arrival::Opaque(element)) => {
                    opaque.insert(element);
                }
                Some(elements::Arrival::Store(element, value)) => {
                    arrivals.push((index, element, value));
                }
                None => {}
            }
        }
    }
    let mut nodes = FxHashMap::default();
    for (index, element, value) in arrivals {
        if opaque.contains(element) {
            continue;
        }
        let node = *nodes.entry(element).or_insert_with(|| {
            let node = plan.joins.node(Facts::constant(0.0));
            plan.publish(node, Destination::Whole(WholeKey::Element(element)));
            node
        });
        if let Some(value) = value {
            plan.write(index, node, Source::Value(value));
        }
    }
}

struct FieldStores<'p> {
    storage: &'p fields::StorageGroups<'p>,
    joins: FxHashMap<usize, Node>,
}

impl<'p> FieldStores<'p> {
    fn build(inputs: &Inputs<'p>, plan: &mut Inventory<'p>) {
        let mut fields = Self {
            storage: inputs.storage,
            joins: FxHashMap::default(),
        };
        fields.publish(inputs, plan);
        for (index, func) in fields.storage.program.funcs.iter().enumerate() {
            let mut observed = FxHashSet::default();
            // The converged solver only observes held FieldGet/FieldSet
            // values. Include the extra arms advertised by its fallback.
            for op in &func.values {
                match &op.kind {
                    OpKind::FieldGet { object, field } | OpKind::FieldSet { object, field, .. } => {
                        if let HirType::Managed(ManagedType::Object(ty)) = func.value(*object).ty {
                            observed.insert((ty, *field));
                        }
                    }
                    OpKind::SharedFieldGet { arms, field, .. } => {
                        observed.extend(arms.iter().map(|ty| (*ty, *field)));
                    }
                    OpKind::OpenFieldGet { arms, .. } | OpKind::OpenFieldSet { arms, .. } => {
                        observed.extend(arms.iter().map(|arm| (arm.ty, arm.field)));
                    }
                    _ => {}
                }
            }
            for (ty, field) in observed {
                if let Some(node) = fields
                    .group(ty, field)
                    .and_then(|group| fields.joins.get(&group))
                {
                    plan.write(
                        index,
                        *node,
                        Source::Observed((HirType::Managed(ManagedType::Object(ty)), field)),
                    );
                }
            }
        }
    }

    fn group(&self, ty: TypeId, field: u32) -> Option<usize> {
        let layout = self.storage.layouts.of_class(ty)?;
        if !fields::is_number(self.storage.program, layout, field) {
            return None;
        }
        self.storage.of(layout, field)
    }

    fn publish(&mut self, inputs: &Inputs<'_>, plan: &mut Inventory<'p>) {
        let program = self.storage.program;
        let mut keys = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            for (field, group) in self.storage.fields(at) {
                if !fields::is_number(program, at, field) {
                    continue;
                }
                let exposed = inputs.exposed.fields.contains(&(at, field));
                for &ty in &layout.types {
                    keys.insert((ty, field), (group, exposed));
                }
            }
        }

        // Exhaustion publishes TOP observations for every key supported by
        // the crossing state and every written field contract. Those keys
        // remain present throughout the solve.
        let exhausted: FxHashSet<_> = keys
            .keys()
            .chain(inputs.written.fields.keys())
            .filter_map(|&(ty, field)| self.group(ty, field))
            .collect();
        let mut top = None;
        for ((ty, field), (group, exposed)) in keys {
            let node = if exposed {
                *top.get_or_insert_with(|| plan.joins.node(Facts::TOP))
            } else {
                *self
                    .joins
                    .entry(group)
                    .or_insert_with(|| plan.joins.node(Facts::constant(0.0)))
            };
            let output = plan.publish(node, Destination::Whole(WholeKey::Field(ty, field)));
            if !exposed && exhausted.contains(&group) {
                plan.exhausted(output);
            }
        }
    }
}
