//! Text-destination classification over the completed carrier proof.

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{Callee, Func, OpKind, Plan, ValueId};
use crate::hir::{ParamShape, string_accumulators::Analysis};

type Bodies<'a> = BTreeMap<&'a str, (&'a Func, Analysis)>;
type Root<'a> = (&'a str, u32);
type Edges<'a> = FxHashMap<Root<'a>, Vec<Root<'a>>>;

pub(super) fn select<'a>(
    plan: &Plan<'a>,
    bodies: &Bodies<'a>,
) -> BTreeMap<&'a str, FxHashSet<ValueId>> {
    let parameters: FxHashMap<_, _> = plan
        .admitted()
        .filter_map(|(name, slot)| {
            let (&name, (func, analysis)) = bodies.get_key_value(name)?;
            let value = func.parameter_values()?.get(slot as usize).copied()??;
            Some((name, (slot, (name, analysis.roots[value.0 as usize]))))
        })
        .collect();
    let mut pending: Vec<_> = parameters
        .values()
        .filter(|&&(slot, (name, _))| {
            bodies[name].0.params[slot as usize].shape == ParamShape::TextDestination
        })
        .map(|&(_, root)| root)
        .collect();
    if pending.is_empty() {
        return BTreeMap::new();
    }
    let edges = call_edges(bodies, &parameters);
    let mut selected = FxHashSet::default();
    while let Some(root) = pending.pop() {
        if selected.insert(root) {
            pending.extend(edges.get(&root).into_iter().flatten().copied());
        }
    }
    bodies
        .iter()
        .filter_map(|(&name, (_, analysis))| {
            let held: FxHashSet<_> = analysis
                .held
                .iter()
                .copied()
                .filter(|value| selected.contains(&(name, analysis.roots[value.0 as usize])))
                .collect();
            (!held.is_empty()).then_some((name, held))
        })
        .collect()
}

fn call_edges<'a>(
    bodies: &Bodies<'a>,
    parameters: &FxHashMap<&'a str, (u32, Root<'a>)>,
) -> Edges<'a> {
    let mut edges = Edges::default();
    for (&caller, (func, analysis)) in bodies {
        for value in func.blocks.iter().flat_map(|block| &block.ops) {
            if let OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } = &func.value(*value).kind
                && let Some(&(slot, target)) = parameters.get(name.as_str())
                && let Some(argument) = args.get(slot as usize)
            {
                let source = (caller, analysis.roots[argument.0 as usize]);
                edges.entry(source).or_default().push(target);
                edges.entry(target).or_default().push(source);
            }
        }
    }
    edges
}
