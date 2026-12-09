//! Types exposed to callers or callees outside the compiled program.
//! Field facts and array storage consume the same transitive classification.

use super::{HirType, ManagedType, OpKind, Program};
use rustc_hash::FxHashSet;

#[derive(Default)]
pub(super) struct Exposure {
    pub fields: FxHashSet<(usize, u32)>,
    pub elements: FxHashSet<HirType>,
}

/// Fields a native caller can supply or mutate, including nested objects and
/// containers. Compute once per analysis, outside its numeric fixpoint.
#[must_use]
pub(super) fn analyze(
    storage: &super::fields::StorageGroups<'_>,
    outward: &FxHashSet<&str>,
) -> Exposure {
    let program = storage.program;
    let layouts = &storage.layouts;
    let mut pending = Vec::new();
    for func in &program.funcs {
        if outward.contains(func.name.as_str()) {
            pending.extend(func.params.iter().map(|param| &param.ty));
            pending.push(&func.return_type);
        }
        for op in &func.values {
            if let OpKind::Call {
                callee: super::Callee::External(_) | super::Callee::Native(_),
                args,
                ..
            } = &op.kind
            {
                pending.push(&op.ty);
                pending.extend(
                    args.iter()
                        .flat_map(|arg| super::carried_values(func, *arg))
                        .map(|arg| &func.values[arg.0 as usize].ty),
                );
            }
        }
    }
    let mut reachable = reachable_types(program, layouts, pending.iter().copied());
    // **An erased value the outside supplies can be anything the program later
    // takes it for.** Reachability follows typed structure, so an `unknown[]`
    // parameter reached `Erased` and stopped -- and `items[0] as Payload` read a
    // `Payload` a native caller built, whose `x` the field facts had settled
    // from the program's own writes: 0 where the caller wrote 0.125. Without a
    // flow from each erased source to each `Unerase`, every type the program
    // unerases into is exposed once anything erased is.
    if reachable.contains(&HirType::Erased) {
        let unerased = program.funcs.iter().flat_map(|func| {
            func.values
                .iter()
                .filter(|op| matches!(op.kind, OpKind::Unerase { .. }))
                .map(|op| &op.ty)
        });
        pending.extend(unerased);
        reachable = reachable_types(program, layouts, pending);
    }
    let mut exposed = Exposure::default();
    let mut exposed_groups = FxHashSet::default();
    for ty in reachable {
        match ty {
            HirType::Managed(ManagedType::Object(_)) => {
                let Some(at) = layouts.of(ty) else {
                    continue;
                };
                exposed_groups.extend(storage.fields(at).map(|(_, group)| group));
            }
            HirType::Managed(ManagedType::Array(element)) => {
                exposed.elements.insert((**element).clone());
            }
            _ => {}
        }
    }
    exposed.fields = exposed_groups
        .into_iter()
        .flat_map(|group| storage.members(group).iter().copied())
        .collect();
    exposed
}

/// Types carried inside a published object or container. Callback reachability
/// uses the same traversal as field and element facts, including nested closures.
pub(super) fn reachable_types<'p>(
    program: &'p Program,
    layouts: &super::fields::LayoutIndex,
    seeds: impl IntoIterator<Item = &'p HirType>,
) -> FxHashSet<&'p HirType> {
    let mut pending: Vec<_> = seeds.into_iter().collect();
    let mut seen = FxHashSet::default();
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match ty {
            HirType::Managed(ManagedType::Object(_)) => {
                if let Some(at) = layouts.of(ty) {
                    pending.extend(program.layouts[at].fields.iter().map(|field| &field.ty));
                }
            }
            HirType::Managed(
                ManagedType::Array(element)
                | ManagedType::Set(element)
                | ManagedType::Promise(element),
            ) => pending.push(element),
            HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
                pending.push(key);
                pending.push(value);
            }
            _ => {}
        }
    }
    seen
}
