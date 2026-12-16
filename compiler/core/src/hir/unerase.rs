//! Removing erasure from a site that never needed it.
//!
//! # The measurement this exists for
//!
//! An erased array costs about 11% against a typed one, and the cost is the
//! per-element tag test — NaN-boxing the value to half its size was built,
//! measured, and moved the number by 0.1%, which is what proved it. The only
//! thing that removes a tag test is not having a tag.
//!
//! `docs/records/0019` counts what real code does with `unknown`: 41% of
//! parameters are *carried* and never read, 14% are *tested* and read only
//! through the test. Both of those want a representation smaller than the
//! general one, and this is the first pass that gives one.
//!
//! # What it does, and the one thing it must not get wrong
//!
//! An array whose element type is erased, allocated here and never escaping,
//! every store of which erases a value of the same representation `R`: the
//! element becomes `R`, the erasures before the stores go, and the reads come
//! back as `R` rather than as a tag and a payload.
//!
//! The thing it must not get wrong is *aliasing*. If the array escapes, some
//! other function may store a string into it, and an element typed `f64` would
//! then be read as a double that was never written — silently. So escape
//! analysis decides, and a value it cannot prove frame-local is left alone.
//!
//! Store agreement also says nothing about a hole: an erased slot nothing wrote
//! reads `undefined`, a typed one reads zero. So each read of a narrowed array
//! needs `initialized`'s proof that a store reached its slot first.
//!
//! Conservative twice over: every use of a read must be an unerase or a tag
//! read. A read that flows anywhere else is a use that expects the general
//! representation, and one of those sinks the whole array.

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};

use super::escape::Escapes;
use super::{
    Absent, Callee, Func, HirType, ManagedType, OpKind, Program, SignatureFace, TypeId, ValueId,
};

/// Give a fixed local erased array its scalar element type before closure
/// devirtualization. Keep an `Erase` at each old read site so the existing
/// written-entry proof can take its payload, while uses that need the erased
/// value still see the same tag and value.
pub(super) fn type_scalar_arrays(program: &mut Program) {
    for func in &mut program.funcs {
        let arrays: Vec<_> = func
            .blocks
            .iter()
            .flat_map(|block| block.ops.iter().copied())
            .filter(|&id| {
                let op = func.value(id);
                matches!(op.kind, OpKind::ArrayNew { .. })
                    && matches!(&op.ty, HirType::Managed(ManagedType::Array(element)) if **element == HirType::Erased)
            })
            .collect();
        if arrays.is_empty() {
            continue;
        }
        let readers = super::ArrayReaders::new();
        let initialized = super::initialized::Reads::analyze(func);
        let columns: Vec<_> = arrays
            .into_iter()
            .filter_map(|array| scalar_column(func, &readers, &initialized, array))
            .collect();
        expose_scalar_reads(func, columns);
    }
}

struct ScalarColumn {
    array: ValueId,
    element: HirType,
    stores: Vec<(ValueId, ValueId)>,
    reads: Vec<ValueId>,
}

fn scalar_column(
    func: &Func,
    readers: &super::ArrayReaders,
    initialized: &super::initialized::Reads,
    array: ValueId,
) -> Option<ScalarColumn> {
    let OpKind::ArrayNew { length, .. } = func.value(array).kind else {
        return None;
    };
    let length = constant_slot(func, length)?;
    if readers.read_by_a_terminator(func, array) {
        return None;
    }
    let mut element = None;
    let mut written = FxHashSet::default();
    let mut stores = Vec::new();
    let mut reads = Vec::new();
    for &id in readers.readers(func, array) {
        let op = func.value(id);
        match op.kind {
            OpKind::ArraySet {
                array: of,
                index,
                value,
                ..
            } if of == array => {
                let slot = constant_slot(func, index)?;
                let payload = payload_without_absence(func, value)?;
                let ty = &func.value(payload).ty;
                // A fixed column only takes its initializer stores. In
                // particular, a write through a coalesced alias can revisit
                // a slot while still naming the original allocation's ID.
                if slot >= length
                    || !written.insert(slot)
                    || !matches!(
                        ty,
                        HirType::Bool | HirType::Int { .. } | HirType::Float { .. }
                    )
                    || element.is_some_and(|known| known != ty)
                {
                    return None;
                }
                element = Some(ty);
                stores.push((id, payload));
            }
            OpKind::ArrayGet { array: of, .. }
                if of == array && op.ty == HirType::Erased && initialized.contains(id) =>
            {
                reads.push(id);
            }
            OpKind::Length(of) if of == array => {}
            // An uninitialized read needs the undefined tag. Any other use
            // of the array can observe its identity or change its contents
            // or length outside the stores checked here.
            _ => return None,
        }
    }
    if reads.is_empty() {
        return None;
    }
    Some(ScalarColumn {
        array,
        element: element?.clone(),
        stores,
        reads,
    })
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn constant_slot(func: &Func, value: ValueId) -> Option<u32> {
    match func.value(value).kind {
        OpKind::ConstInt(value) => u32::try_from(value).ok(),
        OpKind::ConstFloat(value)
            if value.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&value) =>
        {
            Some(value as u32)
        }
        _ => None,
    }
}

fn expose_scalar_reads(func: &mut Func, columns: Vec<ScalarColumn>) {
    let mut reads = FxHashMap::default();
    for column in columns {
        func.values[column.array.0 as usize].ty =
            HirType::Managed(ManagedType::Array(Box::new(column.element.clone())));
        for (store, payload) in column.stores {
            if let OpKind::ArraySet { value, .. } = &mut func.values[store.0 as usize].kind {
                *value = payload;
            }
        }
        for read in column.reads {
            reads.insert(read, column.element.clone());
        }
    }
    if reads.is_empty() {
        return;
    }
    for block in &mut func.blocks {
        let ops = std::mem::take(&mut block.ops);
        let mut placed = Vec::with_capacity(ops.len());
        for id in ops {
            if let Some(ty) = reads.remove(&id) {
                let mut load = func.values[id.0 as usize].clone();
                load.ty = ty;
                let value = ValueId(u32::try_from(func.values.len()).expect("a value index"));
                func.values.push(load);
                placed.push(value);
                func.values[id.0 as usize].kind = OpKind::Erase {
                    value,
                    absent: Absent::Impossible,
                    slots: Absent::Impossible,
                };
            }
            placed.push(id);
        }
        block.ops = placed;
    }
}

/// Removing an erasure must preserve its tag as well as its payload storage.
/// A nullable reference carries an absence that its machine type alone cannot
/// distinguish. Keep that value erased. Valid primitive erasures already carry
/// `Impossible`, so zero and false can still recover their concrete storage.
fn payload_without_absence(func: &Func, erased: ValueId) -> Option<ValueId> {
    let OpKind::Erase { value, absent, .. } = func.value(erased).kind else {
        return None;
    };
    (absent == Absent::Impossible && !matches!(func.value(value).ty, HirType::PossiblyUndefined(_)))
        .then_some(value)
}

/// Specialize the erased arrays a function allocates and keeps. Reports how
/// many.
pub fn narrow_arrays(
    func: &mut Func,
    escapes: &Escapes,
    faces: &BTreeMap<TypeId, SignatureFace>,
) -> usize {
    let initialized = super::initialized::Reads::analyze(func);
    let candidates: Vec<ValueId> = (0..func.values.len())
        .map(|index| ValueId(u32::try_from(index).unwrap_or(0)))
        .filter(|value| {
            matches!(func.value(*value).kind, OpKind::ArrayNew { .. })
                && func.value(*value).ty
                    == HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)))
                && escapes.is_frame_local(*value)
        })
        .collect();
    if candidates.is_empty() {
        return 0;
    }

    let mut narrowed = 0;
    for array in candidates {
        if let Some(element) = single_representation(func, array, &initialized) {
            rewrite(func, array, &element, faces);
            narrowed += 1;
        }
    }
    narrowed
}

/// Whether an unerase claiming `claimed` of an element stored as `stored` is
/// one the narrowed read can stand in for.
fn unwraps_to(stored: &HirType, claimed: &HirType) -> bool {
    let number = |ty: &HirType| matches!(ty, HirType::Int { .. } | HirType::Float { .. });
    stored == claimed || (number(stored) && number(claimed))
}

/// The one representation every store puts into an array, if there is one.
///
/// `None` the moment two disagree, or a store is of something other than a
/// fresh erasure, or a read is used as anything but an unerase or a tag. Each
/// of those is a use that wants the general representation, and wanting it once
/// is wanting it.
fn single_representation(
    func: &Func,
    array: ValueId,
    initialized: &super::initialized::Reads,
) -> Option<HirType> {
    let mut found: Option<HirType> = None;
    let mut reads: FxHashSet<ValueId> = FxHashSet::default();

    for index in 0..func.values.len() {
        let id = ValueId(u32::try_from(index).unwrap_or(0));
        match &func.value(id).kind {
            OpKind::ArraySet {
                array: target,
                value,
                ..
            } if *target == array => {
                // Only a *fresh* erasure. A value that was already erased
                // elsewhere has a tag this pass did not choose, and unwrapping
                // it would be asserting something about the other site.
                let source = payload_without_absence(func, *value)?;
                let representation = func.value(source).ty.clone();
                match &found {
                    Some(seen) if *seen != representation => return None,
                    Some(_) => {}
                    None => found = Some(representation),
                }
            }
            OpKind::ArrayGet { array: target, .. } if *target == array => {
                if !initialized.contains(id) {
                    return None;
                }
                reads.insert(id);
            }
            _ => {}
        }
    }

    // **A use of the array itself, not of a read.**
    //
    // Narrowing rewrites the array's *type*, so every consumer of it has to be
    // one `rewrite` fixes up. A call argument is not: the callee's parameter is
    // declared `[erased]` and cannot be renegotiated from here, so a narrowed
    // array reached it as
    // `CallArgumentType { expected: Array(Erased), found: Array(Managed(String)) }`
    // -- invalid HIR rather than a wrong answer, and caught only because the
    // verifier looks.
    //
    // Escape analysis did not stop it and should not have: an array a callee
    // only reads *is* frame-local, which is a true statement about aliasing and
    // says nothing about a signature. The two questions are different and this
    // pass was asking only the first.
    //
    // Uses `as` the array are counted and allowed -- a store, a read, a length.
    // Anything mentioning it beyond those slots wants the declared type.
    for index in 0..func.values.len() {
        let id = ValueId(u32::try_from(index).unwrap_or(0));
        let kind = &func.value(id).kind;
        let as_the_array = match kind {
            OpKind::ArraySet {
                array: target,
                index: at,
                value,
                ..
            } if *target == array => {
                // The array stored into itself, or used as its own index, is
                // not a use `rewrite` can fix.
                if *at == array || *value == array {
                    return None;
                }
                1
            }
            OpKind::ArrayGet {
                array: target,
                index: at,
                ..
            } if *target == array => {
                if *at == array {
                    return None;
                }
                1
            }
            OpKind::Length(target) if *target == array => 1,
            _ => 0,
        };
        let mentions = super::verify::operands(kind)
            .iter()
            .filter(|operand| **operand == array)
            .count();
        if mentions > as_the_array {
            return None;
        }
    }
    // And through a terminator, for the same reason a read is.
    for block in &func.blocks {
        if super::verify::terminator_operands(&block.terminator).contains(&array) {
            return None;
        }
    }

    // Every read has to be consumed by something that would have unwrapped it
    // anyway.
    for index in 0..func.values.len() {
        let id = ValueId(u32::try_from(index).unwrap_or(0));
        let uses_a_read = |value: &ValueId| reads.contains(value);
        match &func.value(id).kind {
            // An unerase claiming what was stored is the unwrapping narrowing
            // does, and so is one claiming a number where a number of another
            // width was stored, which `reconcile` converts. One claiming
            // something else is not, and replacing it with the read changed its
            // type under its users: `held[0] as unknown[]` over a stored
            // `number[]` became an `f64` element read where an erased one was
            // declared -- invalid HIR on every backend
            // (`outcomes/an-array-taken-out-of-an-unknown-array-is-read-at-its-old-element`).
            OpKind::Unerase { value, .. }
                if uses_a_read(value)
                    && found
                        .as_ref()
                        .is_some_and(|stored| unwraps_to(stored, &func.value(id).ty)) => {}
            OpKind::TagOf { value } if uses_a_read(value) => {}
            other => {
                if super::verify::operands(other).iter().any(uses_a_read) {
                    return None;
                }
            }
        }
    }
    // A read whose value leaves through a terminator is the same problem.
    for block in &func.blocks {
        if super::verify::terminator_operands(&block.terminator)
            .iter()
            .any(|value| reads.contains(value))
        {
            return None;
        }
    }

    found
}

/// Retype the array and unwrap every erasure around it.
fn rewrite(
    func: &mut Func,
    array: ValueId,
    element: &HirType,
    faces: &BTreeMap<TypeId, SignatureFace>,
) {
    let Some(tag) = super::tags::of_registered(faces, element) else {
        return;
    };
    func.values[array.0 as usize].ty =
        HirType::Managed(ManagedType::Array(Box::new(element.clone())));

    // The stores lose their erasure, the reads come back concrete.
    let mut reads: FxHashSet<ValueId> = FxHashSet::default();
    for index in 0..func.values.len() {
        let id = ValueId(u32::try_from(index).unwrap_or(0));
        match func.values[index].kind.clone() {
            OpKind::ArraySet {
                array: target,
                index: at,
                value,
                checked,
            } if target == array => {
                let OpKind::Erase { value: source, .. } = func.value(value).kind else {
                    continue;
                };
                func.values[index].kind = OpKind::ArraySet {
                    array,
                    index: at,
                    value: source,
                    checked,
                };
            }
            OpKind::ArrayGet { array: target, .. } if target == array => {
                func.values[index].ty = element.clone();
                reads.insert(id);
            }
            _ => {}
        }
    }

    // An unerase of a concrete read is the identity; a tag read is a constant.
    // Both are left as operations rather than deleted, because `simplify` and
    // `fold` remove those and this pass should not also be a peephole.
    let mut replacements: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for index in 0..func.values.len() {
        let id = ValueId(u32::try_from(index).unwrap_or(0));
        match func.values[index].kind {
            OpKind::Unerase { value, .. } if reads.contains(&value) => {
                replacements.insert(id, value);
            }
            OpKind::TagOf { value } if reads.contains(&value) => {
                func.values[index].kind = OpKind::ConstInt(i128::from(tag));
            }
            _ => {}
        }
    }
    if replacements.is_empty() {
        return;
    }
    let of = |value: ValueId| replacements.get(&value).copied().unwrap_or(value);
    for index in 0..func.values.len() {
        let mut kind = func.values[index].kind.clone();
        super::simplify::substitute(&mut kind, of);
        func.values[index].kind = kind;
    }
    for block in &mut func.blocks {
        super::simplify::substitute_terminator(&mut block.terminator, of);
    }
}

/// Specialize erased *parameters* whose every caller passes the same kind.
///
/// The other half of the same idea, across functions rather than within one.
/// `docs/records/0019` counts 41% of `unknown` parameters as carried and 14%
/// as tested; both pay the general representation today, and both are
/// unnecessary when every reachable caller hands over the same thing.
///
/// This is monomorphization with a different driver. `generics.rs` copies a
/// function per set of type arguments; this retypes one per reaching
/// representation, and the reason it can retype rather than copy is that it
/// only fires when *every* caller agrees -- so there is one copy to make.
///
/// # What has to be true, and why each one is a wrong answer rather than a
/// missed one
///
/// - The function is **not exported**. An external caller is one this pass
///   cannot see, and it may hand over anything.
/// - Every call to it is **direct**. A dispatched call reaches it through a
///   method table, where the signature belongs to the class that declared the
///   method and not to this implementation.
/// - Every call passes a **fresh erasure of the same representation**. A value
///   erased somewhere else carries a tag this pass did not choose.
/// - Inside, every use of the parameter is an **unerase or a tag read**.
///   Anything else is a use that wants the general representation.
pub fn narrow_parameters(program: &mut Program) -> usize {
    let dispatched: FxHashSet<&str> = program.dispatch_targets().collect();

    // What each candidate's callers agree on, by function index and parameter.
    let mut agreed: FxHashMap<(usize, usize), HirType> = FxHashMap::default();
    let mut sunk: FxHashSet<usize> = FxHashSet::default();
    let by_name: FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(index, func)| (func.name.as_str(), index))
        .collect();

    let outside = super::reachable::outside_callers(program);
    let candidates: Vec<usize> = program
        .funcs
        .iter()
        .enumerate()
        .filter(|(_, func)| {
            !outside.contains(func.name.as_str())
                && !dispatched.contains(func.name.as_str())
                && func.params.iter().any(|p| p.ty == HirType::Erased)
        })
        .map(|(index, _)| index)
        .collect();
    if candidates.is_empty() {
        return 0;
    }
    let candidate_set: FxHashSet<usize> = candidates.iter().copied().collect();

    survey_callers(program, &by_name, &candidate_set, &mut agreed, &mut sunk);

    // And the callee's own uses have to be ones that would unwrap it anyway.
    for &at in &candidates {
        if sunk.contains(&at) {
            continue;
        }
        for position in 0..program.funcs[at].params.len() {
            if let Some(representation) = agreed.get(&(at, position))
                && !only_unwrapped(&program.funcs[at], position, representation)
            {
                sunk.insert(at);
            }
        }
    }

    let chosen: Vec<((usize, usize), HirType)> = agreed
        .into_iter()
        .filter(|((at, _), _)| !sunk.contains(at))
        .collect();
    if chosen.is_empty() {
        return 0;
    }

    for ((at, position), representation) in &chosen {
        retype_parameter(
            &mut program.funcs[*at],
            *position,
            representation,
            &program.signature_faces,
        );
    }
    let targets: FxHashMap<(&str, usize), HirType> = chosen
        .iter()
        .map(|((at, position), representation)| {
            (
                (program.funcs[*at].name.as_str(), *position),
                representation.clone(),
            )
        })
        .collect();
    let targets: Vec<(String, usize)> =
        targets.keys().map(|(n, p)| ((*n).to_owned(), *p)).collect();
    for caller in &mut program.funcs {
        unwrap_arguments(caller, &targets);
    }
    chosen.len()
}

/// Specialize an erased *return* whose every `return` produces the same kind.
///
/// The third face of one idea. [`narrow_arrays`] fires when every store into a
/// slot agrees; [`narrow_parameters`] when every caller agrees about what goes
/// in; this when the function agrees with itself about what comes out.
///
/// The two conditions swap ends. For a parameter the producers are the callers
/// and the consumer is the body; for a return the producer is the body and the
/// consumers are the callers. So this asks the same two questions of the
/// opposite sides:
///
/// - every `return` gives a **fresh erasure of one representation**, and
/// - every use of the result, at every call site, is an **unerase or a tag
///   read**.
///
/// And the same three things make it a wrong answer rather than a missed one:
/// an exported function has callers this pass cannot see, a dispatched one is
/// reached through a table whose signature belongs to the class that declared
/// the method, and a call that is not direct is not one this pass can rewrite.
///
/// `docs/records/0019` measures why it is worth having: a returned `unknown`
/// in the node profile is almost always a value the caller immediately tests
/// and unwraps, which is the shape where the tag is written and read and never
/// otherwise looked at.
pub fn narrow_returns(program: &mut Program) -> usize {
    let dispatched: FxHashSet<&str> = program.dispatch_targets().collect();
    let outside = super::reachable::outside_callers(program);

    // What each candidate returns, where that is one thing.
    let mut agreed: FxHashMap<usize, HirType> = FxHashMap::default();
    for (at, func) in program.funcs.iter().enumerate() {
        if outside.contains(func.name.as_str())
            || dispatched.contains(func.name.as_str())
            || func.return_type != HirType::Erased
        {
            continue;
        }
        if let Some(representation) = returned_representation(func) {
            agreed.insert(at, representation);
        }
    }
    if agreed.is_empty() {
        return 0;
    }

    let by_name: FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(index, func)| (func.name.as_str(), index))
        .collect();

    // And every call site has to be one that would unwrap the result anyway.
    let mut sunk: FxHashSet<usize> = FxHashSet::default();
    for caller in &program.funcs {
        for index in 0..caller.values.len() {
            let OpKind::Call {
                callee: Callee::Direct(name),
                ..
            } = &caller.values[index].kind
            else {
                continue;
            };
            let Some(&at) = by_name.get(name.as_str()) else {
                continue;
            };
            if let Some(representation) = agreed.get(&at)
                && !only_unwrapped_value(
                    caller,
                    ValueId(u32::try_from(index).unwrap_or(0)),
                    representation,
                )
            {
                sunk.insert(at);
            }
        }
    }

    let chosen: Vec<(usize, HirType)> = agreed
        .into_iter()
        .filter(|(at, _)| !sunk.contains(at))
        .collect();
    if chosen.is_empty() {
        return 0;
    }

    for (at, representation) in &chosen {
        retype_return(&mut program.funcs[*at], representation);
    }
    let targets: FxHashMap<String, HirType> = chosen
        .iter()
        .map(|(at, representation)| (program.funcs[*at].name.clone(), representation.clone()))
        .collect();
    for caller in &mut program.funcs {
        unwrap_results(caller, &targets, &program.signature_faces);
    }
    chosen.len()
}

/// The one representation a function returns, where there is one.
///
/// Every `return` has to be returning something it erased *here*: a value
/// erased somewhere else carries a tag this pass did not choose, and dropping
/// the erasure would hand the caller a payload under the wrong one.
///
/// A function with no `return` of a value is not a candidate. It cannot be
/// wrong, but there is nothing to narrow and saying so keeps the caller-side
/// rewrite from having to ask.
fn returned_representation(func: &Func) -> Option<HirType> {
    let mut found: Option<HirType> = None;
    for block in &func.blocks {
        let super::Terminator::Return(Some(returned)) = block.terminator else {
            continue;
        };
        let value = payload_without_absence(func, returned)?;
        let representation = func.value(value).ty.clone();
        if representation == HirType::Erased {
            return None;
        }
        match &found {
            None => found = Some(representation),
            Some(seen) if *seen == representation => {}
            Some(_) => return None,
        }
    }
    found
}

/// Return the value that was about to be erased, rather than the erasure.
fn retype_return(func: &mut Func, representation: &HirType) {
    func.return_type = representation.clone();
    for block in &mut func.blocks {
        let super::Terminator::Return(Some(returned)) = block.terminator else {
            continue;
        };
        if let OpKind::Erase { value, .. } = func.values[returned.0 as usize].kind {
            block.terminator = super::Terminator::Return(Some(value));
        }
    }
}

/// Take the result of a narrowed call as what it now is.
fn unwrap_results(
    caller: &mut Func,
    targets: &FxHashMap<String, HirType>,
    faces: &BTreeMap<TypeId, SignatureFace>,
) {
    let mut narrowed: FxHashMap<ValueId, HirType> = FxHashMap::default();
    for index in 0..caller.values.len() {
        let OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } = &caller.values[index].kind
        else {
            continue;
        };
        if let Some(representation) = targets.get(name.as_str()) {
            narrowed.insert(
                ValueId(u32::try_from(index).unwrap_or(0)),
                representation.clone(),
            );
        }
    }
    if narrowed.is_empty() {
        return;
    }
    for (id, representation) in &narrowed {
        caller.values[id.0 as usize].ty = representation.clone();
    }
    unwrap_uses(caller, &narrowed, faces);
}

/// What every direct caller passes to each candidate's erased parameters.
///
/// Fills `agreed` with the one representation a position sees, and `sunk` with
/// every candidate where that is not one thing: two callers disagreeing, a
/// caller passing a value erased somewhere else, or a call that is not direct
/// and therefore not the whole set of callers.
fn survey_callers(
    program: &Program,
    by_name: &FxHashMap<&str, usize>,
    candidates: &FxHashSet<usize>,
    agreed: &mut FxHashMap<(usize, usize), HirType>,
    sunk: &mut FxHashSet<usize>,
) {
    for caller in &program.funcs {
        for op in &caller.values {
            let OpKind::Call { callee, args, .. } = &op.kind else {
                continue;
            };
            let Callee::Direct(name) = callee else {
                // A dispatched or external call naming a candidate means the
                // set of callers is not the set this loop can see.
                if let Callee::External(name) | Callee::Direct(name) = callee
                    && let Some(at) = by_name.get(name.as_str())
                {
                    sunk.insert(*at);
                }
                continue;
            };
            let Some(&at) = by_name.get(name.as_str()) else {
                continue;
            };
            if !candidates.contains(&at) {
                continue;
            }
            for (position, argument) in args.iter().enumerate() {
                if program.funcs[at].params.get(position).map(|p| &p.ty) != Some(&HirType::Erased) {
                    continue;
                }
                let Some(value) = payload_without_absence(caller, *argument) else {
                    sunk.insert(at);
                    continue;
                };
                let representation = caller.value(value).ty.clone();
                match agreed.get(&(at, position)) {
                    Some(seen) if *seen != representation => {
                        sunk.insert(at);
                    }
                    Some(_) => {}
                    None => {
                        agreed.insert((at, position), representation);
                    }
                }
            }
        }
    }
}

/// Whether a parameter is only ever unerased or asked for its tag.
fn only_unwrapped(func: &Func, position: usize, representation: &HirType) -> bool {
    let Some(parameter) = func
        .values
        .iter()
        .position(|op| matches!(op.kind, OpKind::Param(at) if at as usize == position))
    else {
        return false;
    };
    only_unwrapped_value(
        func,
        ValueId(u32::try_from(parameter).unwrap_or(0)),
        representation,
    )
}

/// Whether every use of one value would unwrap it anyway.
///
/// Keyed on the value rather than on where it came from, because the question
/// is asked at both ends: of a *parameter* inside the callee, and of a *call's
/// result* inside each caller. It is the same question either way -- does
/// anything here want the general representation -- and having it in one place
/// is what makes the return pass the parameter pass read backwards rather than
/// a second implementation of it.
fn only_unwrapped_value(func: &Func, value: ValueId, representation: &HirType) -> bool {
    for op in &func.values {
        match &op.kind {
            // **And the unerase has to want what the callers agreed on.** A
            // `typeof` chain unerases the same value once per arm -- to `f64` in
            // one and to `managed<str>` in the next -- and only the arm matching
            // the chosen representation is reachable. `unwrap_uses` makes *every*
            // unerase of a narrowed value the identity, so the other arm's became
            // the `f64` itself, and `concat` was handed a double:
            //
            //     error: passing 'double' to parameter of incompatible type
            //            'const NtsString *'
            //
            // from `function describe(value: unknown)` called once with a number,
            // which is the commonest `unknown` shape there is. `verify` had no
            // rule about `Concat`'s operands, so the program reached `cc`.
            //
            // The arm is statically dead -- `TagOf` becomes a constant here and
            // the test beside it is a comparison of two constants -- but nothing
            // folds that comparison, so the block survives to be emitted. **A
            // pass may not rest on a later one it does not run**, so this
            // declines instead. Folding an `eq` of two integer constants would
            // let the arm be pruned and this population narrow again, which is a
            // capability change and not this guard's business.
            OpKind::Unerase { value: used, .. } if *used == value => {
                if &op.ty != representation {
                    return false;
                }
            }
            OpKind::TagOf { value: used } if *used == value => {}
            other => {
                if super::verify::operands(other).contains(&value) {
                    return false;
                }
            }
        }
    }
    !func
        .blocks
        .iter()
        .any(|block| super::verify::terminator_operands(&block.terminator).contains(&value))
}

/// Give a parameter its concrete representation and unwrap its uses.
fn retype_parameter(
    func: &mut Func,
    position: usize,
    representation: &HirType,
    faces: &BTreeMap<TypeId, SignatureFace>,
) {
    func.params[position].ty = representation.clone();

    let mut parameter = None;
    for index in 0..func.values.len() {
        if matches!(func.values[index].kind, OpKind::Param(at) if at as usize == position) {
            func.values[index].ty = representation.clone();
            parameter = Some(ValueId(u32::try_from(index).unwrap_or(0)));
        }
    }
    let Some(parameter) = parameter else { return };
    unwrap_uses(
        func,
        &FxHashMap::from_iter([(parameter, representation.clone())]),
        faces,
    );
}

/// Rewrite the uses of values that have stopped being erased.
///
/// An unerase of one is now the identity and a tag read of one is now a
/// constant. Neither is removed here: that is `simplify`'s job and `fold`'s,
/// and a pass that swept up after itself would be two passes wearing one name.
///
/// Batched over every narrowed value at once, because the substitution walks
/// the whole function and doing it per value made the pass quadratic in the
/// number of calls a function makes.
fn unwrap_uses(
    func: &mut Func,
    narrowed: &FxHashMap<ValueId, HirType>,
    faces: &BTreeMap<TypeId, SignatureFace>,
) {
    let mut replacements: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for index in 0..func.values.len() {
        let id = ValueId(u32::try_from(index).unwrap_or(0));
        match func.values[index].kind {
            OpKind::Unerase { value, .. } if narrowed.contains_key(&value) => {
                replacements.insert(id, value);
            }
            OpKind::TagOf { value } => {
                if let Some(representation) = narrowed.get(&value)
                    && let Some(tag) = super::tags::of_registered(faces, representation)
                {
                    func.values[index].kind = OpKind::ConstInt(i128::from(tag));
                }
            }
            _ => {}
        }
    }
    if replacements.is_empty() {
        return;
    }
    let of = |value: ValueId| replacements.get(&value).copied().unwrap_or(value);
    for index in 0..func.values.len() {
        let mut kind = func.values[index].kind.clone();
        super::simplify::substitute(&mut kind, of);
        func.values[index].kind = kind;
    }
    for block in &mut func.blocks {
        super::simplify::substitute_terminator(&mut block.terminator, of);
    }
}

/// Pass the value that was about to be erased, rather than the erasure.
fn unwrap_arguments(caller: &mut Func, targets: &[(String, usize)]) {
    for index in 0..caller.values.len() {
        let OpKind::Call {
            callee,
            args,
            frame,
        } = caller.values[index].kind.clone()
        else {
            continue;
        };
        let Callee::Direct(name) = &callee else {
            continue;
        };
        let mut args = args;
        let mut changed = false;
        for (position, argument) in args.iter_mut().enumerate() {
            if !targets
                .iter()
                .any(|(target, at)| target == name && *at == position)
            {
                continue;
            }
            if let OpKind::Erase { value, .. } = caller.values[argument.0 as usize].kind {
                *argument = value;
                changed = true;
            }
        }
        if changed {
            caller.values[index].kind = OpKind::Call {
                callee,
                args,
                frame,
            };
        }
    }
}
