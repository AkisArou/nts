//! Attribute hidden writes to the inspection calls whose receivers can see
//! them. A write to another Error of the same type does not affect a print.

use std::collections::{BTreeMap, BTreeSet};

use super::{Builder, Limits, Purpose, Slot, ValueSite, solved};
use crate::hir::{Callee, HirType, ManagedType, OpKind, Program, PropertyKey, TypeId};

pub(in crate::hir) fn hidden_field_readers(
    program: &Program,
    is_walk: impl Fn(&str) -> bool,
    reads_hidden: impl Fn(&str) -> bool,
    names: &[&'static str],
) -> BTreeMap<ValueSite, &'static str> {
    let slots: BTreeMap<Slot, &str> = names
        .iter()
        .map(|&name| {
            (
                Slot::Field(format!("{:?}@None", PropertyKey::from(name.to_owned()))),
                name,
            )
        })
        .collect();
    let Some(written) = first_hidden_write(program, names) else {
        return BTreeMap::new();
    };
    let build = solved(program, Limits::default(), Purpose::ArrayLayout);
    if build.graph.failure.is_some() {
        return potential_hidden_readers(program, &is_walk, reads_hidden, written);
    }

    let mut hidden = BTreeMap::new();
    for store in &build.graph.stores {
        if let Some(&name) = slots.get(&store.slot) {
            for &object in &build.graph.values[store.base].objects {
                hidden.insert(build.graph.representative(object), name);
            }
        }
    }
    let mut affected = BTreeMap::new();
    for (index, context) in build.contexts.iter().enumerate() {
        let function = &program.funcs[context.function];
        if !reads_hidden(&function.name) {
            continue;
        }
        let Some(&(param, _)) = build.parameters[context.function].first() else {
            continue;
        };
        let objects = &build.graph.values[context.values[&param]].objects;
        if let Some(name) = objects
            .iter()
            .find_map(|&object| hidden.get(&build.graph.representative(object)))
        {
            affected.insert(index, *name);
        }
    }
    inspection_roots(&build, is_walk, affected)
}

fn first_hidden_write(program: &Program, names: &[&'static str]) -> Option<&'static str> {
    program.funcs.iter().find_map(|function| {
        function.values.iter().find_map(|op| match &op.kind {
            OpKind::FieldSet { object, field, .. } => {
                let HirType::Managed(ManagedType::Object(ty)) = function.value(*object).ty else {
                    return None;
                };
                hidden_field_name(program, ty, *field, names)
            }
            OpKind::OpenFieldSet { arms, .. } => arms
                .iter()
                .find_map(|arm| hidden_field_name(program, arm.ty, arm.field, names)),
            _ => None,
        })
    })
}

fn hidden_field_name(
    program: &Program,
    ty: TypeId,
    field: u32,
    names: &[&'static str],
) -> Option<&'static str> {
    let field = program.layout(ty)?.fields.get(field as usize)?;
    let name = field.name.public_name()?;
    names.iter().copied().find(|&hidden| hidden == name)
}

fn inspection_roots(
    build: &Builder<'_>,
    is_walk: impl Fn(&str) -> bool,
    mut affected: BTreeMap<usize, &'static str>,
) -> BTreeMap<ValueSite, &'static str> {
    let mut incoming = BTreeMap::<_, Vec<_>>::new();
    for &(parent, child, value) in &build.calls {
        incoming.entry(child).or_default().push((parent, value));
    }
    let mut pending: Vec<_> = affected.keys().copied().collect();
    let mut roots = BTreeMap::new();
    while let Some(child) = pending.pop() {
        let name = affected[&child];
        for &(parent, value) in incoming.get(&child).into_iter().flatten() {
            let function = build.contexts[parent].function;
            if is_walk(&build.program.funcs[function].name) {
                if affected.insert(parent, name).is_none() {
                    pending.push(parent);
                }
            } else {
                roots.insert((function, value), name);
            }
        }
    }
    roots
}

fn potential_hidden_readers(
    program: &Program,
    is_walk: impl Fn(&str) -> bool,
    reads_hidden: impl Fn(&str) -> bool,
    name: &'static str,
) -> BTreeMap<ValueSite, &'static str> {
    let mut incoming = BTreeMap::<_, Vec<_>>::new();
    for (at, function) in program.funcs.iter().enumerate() {
        for &value in function.blocks.iter().flat_map(|block| &block.ops) {
            if let OpKind::Call {
                callee: Callee::Direct(target),
                ..
            } = &function.value(value).kind
                && is_walk(target)
            {
                incoming
                    .entry(target.as_str())
                    .or_default()
                    .push((at, value));
            }
        }
    }
    let mut affected: BTreeSet<_> = incoming
        .keys()
        .copied()
        .filter(|name| reads_hidden(name))
        .collect();
    let mut pending: Vec<_> = affected.iter().copied().collect();
    let mut roots = BTreeMap::new();
    while let Some(child) = pending.pop() {
        for &(at, value) in incoming.get(child).into_iter().flatten() {
            let parent = program.funcs[at].name.as_str();
            if is_walk(parent) {
                if affected.insert(parent) {
                    pending.push(parent);
                }
            } else {
                roots.insert((at, value), name);
            }
        }
    }
    roots
}
