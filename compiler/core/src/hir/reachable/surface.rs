//! Callable types carried by the selected library surface. Index all matching
//! layouts once, then share visits across signatures, values and record cycles.

use rustc_hash::{FxHashMap, FxHashSet};

use super::Roots;
use crate::hir::{
    Func, HirType, ManagedType, Program, Terminator, TypeId, backend::Backend, carried_values_from,
    has_a_closure_body,
};

/// Source members a published class exposes. A second `#` names a compiler
/// specialization, not another member. Constructors have a separate entry.
pub(super) fn declared_members<'p>(program: &'p Program, class: &str) -> Vec<(&'p Func, &'p str)> {
    program
        .funcs
        .iter()
        .filter_map(|func| {
            let (owner, member) = declared_member(&func.name)?;
            (owner == class).then_some((func, member))
        })
        .collect()
}

pub(super) fn declared_member(name: &str) -> Option<(&str, &str)> {
    let (owner, member) = name.split_once('#')?;
    (member != "constructor" && !member.contains('#')).then_some((owner, member))
}

#[derive(Clone, Copy)]
enum Work {
    RootName,
    Function,
    SurfaceName,
    Global,
    IndexedLayout,
    IndexedType,
    Type,
    LayoutEdge,
    Layout,
    Field,
    Callable,
    Receiver,
}

trait Observer {
    fn visit(&mut self, work: Work);
}

impl Observer for () {
    fn visit(&mut self, _: Work) {}
}

/// Entries reached through the selected surface's callable types. Publication
/// and pruning share this walk, including its exclusion of refused entries.
pub(super) fn entries<'p>(
    program: &'p Program,
    roots: &[&str],
    selection: Roots<'_>,
    by_name: &FxHashMap<&str, usize>,
) -> Vec<&'p str> {
    let Entries { frames, faces } = observed(program, roots, selection, by_name, &mut ());
    frames
        .into_iter()
        .map(|(_, name)| name)
        .chain(faces)
        .collect()
}

/// The same entries, each closure's kept with the layout of its frame.
pub(super) fn frame_entries<'p>(
    program: &'p Program,
    roots: &[&str],
    selection: Roots<'_>,
    by_name: &FxHashMap<&str, usize>,
) -> Entries<'p> {
    observed(program, roots, selection, by_name, &mut ())
}

/// What the surface can call: the entries of each closure layout a surface
/// type carries, by layout, and the JVM callback faces it keeps besides.
///
/// A closure reaches the outside only once something has made it, so pruning
/// roots a frame's entries only where the program makes its layout;
/// publication names all of them.
pub(super) struct Entries<'p> {
    pub(super) frames: Vec<(usize, &'p str)>,
    pub(super) faces: Vec<&'p str>,
}

fn observed<'p>(
    program: &'p Program,
    roots: &[&str],
    selection: Roots<'_>,
    by_name: &FxHashMap<&str, usize>,
    observer: &mut impl Observer,
) -> Entries<'p> {
    let mut pending = Vec::new();
    let roots: FxHashSet<_> = roots
        .iter()
        .inspect(|_| observer.visit(Work::RootName))
        .copied()
        .collect();
    for func in &program.funcs {
        observer.visit(Work::Function);
        if roots.contains(func.name.as_str()) {
            pending.extend(func.params.iter().map(|param| Value::Typed(&param.ty)));
            results(func, &mut pending);
        }
    }
    // Module evaluation can construct a closure without calling it. Only the
    // product's selected value bindings give that closure an outside caller.
    let values = value_names(program, selection, observer);
    for global in &program.globals {
        observer.visit(Work::Global);
        if values.contains(global.name.as_str()) {
            pending.push(Value::Typed(&global.ty));
        }
    }
    let (frames, types) = walk(program, pending, by_name, observer);
    Entries {
        frames,
        faces: keep_jvm_callback_faces(program, &types, Vec::new()),
    }
}

fn value_names<'p>(
    program: &'p Program,
    selection: Roots<'p>,
    observer: &mut impl Observer,
) -> FxHashSet<&'p str> {
    let mut values = FxHashSet::default();
    let mut insert = |name| {
        observer.visit(Work::SurfaceName);
        values.insert(name);
    };
    match selection {
        Roots::Entry(_) => {}
        Roots::Declared(names) => names.iter().for_each(|name| insert(name.as_str())),
        Roots::EntrySurface | Roots::EveryExport => {
            for (emitted, _) in &program.public_api {
                insert(emitted.as_str());
            }
            for (_, members) in &program.public_namespaces {
                for (_, emitted) in members {
                    insert(emitted.as_str());
                }
            }
            if matches!(selection, Roots::EveryExport) {
                for global in &program.globals {
                    observer.visit(Work::Global);
                    if global.exported {
                        observer.visit(Work::SurfaceName);
                        values.insert(global.name.as_str());
                    }
                }
            }
        }
    }
    values
}

enum Value<'p> {
    Typed(&'p HirType),
    Object(TypeId),
}

/// A published value exposes every layout its representation can carry, each
/// layout's fields, and the results of its concrete callable entries. Follow
/// all base and interface implementations in the program, including the
/// structural receivers recorded by field planning. A result publishes the
/// concrete types carried by its returned values through views and joins.
fn walk<'p>(
    program: &'p Program,
    mut pending: Vec<Value<'p>>,
    by_name: &FxHashMap<&str, usize>,
    observer: &mut impl Observer,
) -> (Vec<(usize, &'p str)>, FxHashSet<TypeId>) {
    // A type may inhabit several layouts, and a layout may represent several
    // types. Keep every relation; Program::layout's first match is insufficient.
    let mut layouts: FxHashMap<TypeId, Vec<usize>> = FxHashMap::default();
    for (index, layout) in program.layouts.iter().enumerate() {
        observer.visit(Work::IndexedLayout);
        for ty in layout
            .types
            .iter()
            .chain(&layout.interfaces)
            .chain(layout.base.iter())
        {
            observer.visit(Work::IndexedType);
            layouts.entry(*ty).or_default().push(index);
        }
    }
    let mut types = FxHashSet::default();
    let mut visited_layouts = FxHashSet::default();
    let mut seen_entries = FxHashSet::default();
    let mut entries = vec![[None; 2]; program.layouts.len()];
    let slots = [program.closure_slot, program.erased_call_slot];
    while let Some(value) = pending.pop() {
        observer.visit(Work::Type);
        let id = match value {
            Value::Object(id) => id,
            Value::Typed(HirType::Managed(ManagedType::Object(id))) => *id,
            Value::Typed(
                HirType::PossiblyUndefined(element)
                | HirType::Managed(
                    ManagedType::Array(element)
                    | ManagedType::Promise(element)
                    | ManagedType::Set(element),
                ),
            ) => {
                pending.push(Value::Typed(element));
                continue;
            }
            Value::Typed(HirType::Managed(
                ManagedType::Map(key, value) | ManagedType::Table(key, value),
            )) => {
                pending.extend([Value::Typed(key), Value::Typed(value)]);
                continue;
            }
            Value::Typed(_) => continue,
        };
        if !types.insert(id) {
            continue;
        }
        for &receiver in program
            .interface_access
            .prefix_receivers(id)
            .into_iter()
            .flatten()
            .chain(
                program
                    .interface_access
                    .other_receivers(id)
                    .into_iter()
                    .flatten(),
            )
        {
            observer.visit(Work::Receiver);
            pending.push(Value::Object(receiver));
        }
        for &index in layouts.get(&id).into_iter().flatten() {
            observer.visit(Work::LayoutEdge);
            if !visited_layouts.insert(index) {
                continue;
            }
            observer.visit(Work::Layout);
            let layout = &program.layouts[index];
            pending.extend(
                layout
                    .types
                    .iter()
                    .copied()
                    .filter(|ty| *ty != id)
                    .map(Value::Object),
            );
            for field in &layout.fields {
                observer.visit(Work::Field);
                pending.push(Value::Typed(&field.ty));
            }
            if layout.types.iter().copied().any(has_a_closure_body) {
                for (entry, slot) in entries[index].iter_mut().zip(slots) {
                    if let Some(function) = slot
                        .and_then(|slot| layout.methods.get(slot as usize))
                        .and_then(Option::as_deref)
                        .and_then(|name| by_name.get(name))
                        .copied()
                        && seen_entries.insert(function)
                    {
                        observer.visit(Work::Callable);
                        let func = &program.funcs[function];
                        *entry = Some(func.name.as_str());
                        results(func, &mut pending);
                    }
                }
            }
        }
    }
    (frames(entries), types)
}

fn keep_jvm_callback_faces<'p>(
    program: &'p Program,
    types: &FxHashSet<TypeId>,
    mut entries: Vec<&'p str>,
) -> Vec<&'p str> {
    let (Some(Backend::Jvm), Some(slot)) = (program.backend, program.erased_call_slot) else {
        return entries;
    };
    if program.supplied_call_slots.is_empty() {
        return entries;
    }

    // A published JVM callback face still uses its positional entry. Its
    // supplied entry also needs the reader that extracts borrowed arguments.
    let mut positional = program
        .layouts
        .iter()
        .filter_map(|layout| {
            let ty = layout.types.first()?;
            let face = program.signature_faces.get(ty)?;
            if !types.contains(ty) || face.params.iter().any(|param| param.rest) {
                return None;
            }
            layout.methods.get(slot as usize)?.as_deref()
        })
        .peekable();
    if positional.peek().is_some() {
        entries.extend(program.supplied_call_slots.values().filter_map(|call| {
            call.array_reader
                .as_ref()
                .map(|(_, reader)| reader.as_str())
        }));
    }
    entries.extend(positional);
    entries
}

/// Each layout's entries, with the layout.
fn frames(entries: Vec<[Option<&str>; 2]>) -> Vec<(usize, &str)> {
    entries
        .into_iter()
        .enumerate()
        .flat_map(|(at, slots)| slots.into_iter().flatten().map(move |name| (at, name)))
        .collect()
}

fn results<'p>(func: &'p Func, pending: &mut Vec<Value<'p>>) {
    pending.push(Value::Typed(&func.return_type));
    if func.return_type.may_hold_a_reference() {
        let returned = func
            .blocks
            .iter()
            .filter_map(|block| match block.terminator {
                Terminator::Return(value) => value,
                _ => None,
            })
            .collect();
        pending.extend(
            carried_values_from(func, returned)
                .into_iter()
                .map(|value| &func.value(value).ty)
                .filter(|ty| **ty != func.return_type)
                .map(Value::Typed),
        );
    }
}

#[cfg(test)]
mod tests;
