//! Holes in an array of erased values.
//!
//! A slot of one is a tagged value, and its hole is the tag every reader
//! already asks: `undefined`, with a mark in the payload on the native backends
//! and the null slot on the JVM. So unlike an array of references (`holey`),
//! nothing has to stop at one: an operation that never heard of holes reads
//! `undefined`, which is what JavaScript answers for most of them. The
//! lowering marks the few that tell a hole from a stored `undefined`:
//!
//! - [`MADE`], where a program makes holes: an elision, `new Array(n)`, a
//!   checked store that can skip past the length, or a `map` whose callback
//!   shortens the array ([`maps_over_less`]);
//! - [`AT`], in the walks that visit only the elements an array has
//!   (`forEach`, `some`, `every`, `filter`, `map`, `reduce`, `indexOf`): a hole
//!   is none, and neither is an index a callback left past the end;
//! - [`FROM`], where a `reduce` with no seed looks for its first element;
//! - [`KEPT`], where `map` passes over one, which `widened_arrays` makes the
//!   hole in the result ([`PUT`]) or, for a result that cannot say it has one,
//!   the stop;
//! - [`CHECKED`] and [`DENSE`], which stop by name where the operation has no
//!   answer for a missing element: `map` into references or into an array a
//!   host reads, a `sort`;
//! - [`FILLED`], after a copy made by iterating, whose holes are `undefined`.
//!
//! In a program that makes no hole in such an array, [`AT`] is the comparison
//! with the length alone, [`FROM`] is the index it is given, the other marks fold away, and its reads compile as
//! they did before holes existed. In one
//! that does, each element read on a native backend drops the mark, so that
//! storing what was read stores an `undefined`; the JVM's reads do that
//! already, of a slot nothing was stored in.

use super::super::backend::Backend;
use super::super::initialized;
use super::super::slot_effects::{Shortened, SlotEffects};
use super::super::{BinOp, Callee, Func, HirType, ManagedType, OpKind, Program, ValueId};
use rustc_hash::FxHashMap;

pub(in crate::hir) const MADE: &str = "nts_array_holes_made_value";
pub(in crate::hir) const AT: &str = "nts_array_hole_at_value";
pub(in crate::hir) const PUT: &str = "nts_array_hole_put_value";
/// The lowering's mark: `map`'s result, its receiver and the index the receiver
/// has no element at. `hir::widened_arrays` leaves none.
pub(in crate::hir) const KEPT: &str = "nts_array_hole_kept";
/// The first index from one on, by a step of one either way, that an array has
/// an element at, or its length.
pub(in crate::hir) const FROM: &str = "nts_array_present_from_value";
pub(in crate::hir) const CHECKED: &str = "nts_array_hole_checked_value";
pub(in crate::hir) const DENSE: &str = "nts_array_dense_value";
pub(in crate::hir) const FILLED: &str = "nts_array_holes_filled_value";
/// `index in array`, which asks the range as well and so is never folded.
pub(in crate::hir) const HAS_INDEX: &str = "nts_array_has_index_value";
const READ: &str = "nts_array_hole_read_value";
/// Growth by `length`, which makes holes.
const GROWS: &str = "nts_array_set_length_value";

/// Fold the marks of a program that makes no hole, or place the reads' own.
pub(super) fn settle(program: &mut Program) {
    let jvm = program.backend == Some(Backend::Jvm);
    for func in &mut program.funcs {
        drop_unseen(func);
    }
    let made = program.funcs.iter().any(makes_holes) || maps_over_less(program);
    for func in &mut program.funcs {
        if !made {
            fold_marks(func);
        } else if !jvm {
            read_through(func);
        }
    }
}

/// Remove [`MADE`] from an array whose every read follows a store to its slot,
/// as `new Array(n)` filled by the loop below it: no hole of it is ever seen.
pub(in crate::hir) fn drop_unseen(func: &mut Func) {
    let made: Vec<(usize, ValueId, ValueId)> = func
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(block, held)| held.ops.iter().map(move |&op| (block, op)))
        .filter_map(|(block, op)| match super::holey::external(func.value(op)) {
            Some((MADE, args)) => Some((block, op, args[0])),
            _ => None,
        })
        .collect();
    if made.is_empty() {
        return;
    }
    // Asked of the function without the marks, which name the arrays too.
    let marks: Vec<OpKind> = made
        .iter()
        .map(|&(_, mark, _)| {
            std::mem::replace(
                &mut func.values[mark.0 as usize].kind,
                OpKind::ConstUndefined,
            )
        })
        .collect();
    let reads = initialized::Reads::analyze(func);
    let seen: Vec<bool> = made
        .iter()
        .map(|&(_, _, array)| !initialized::never_reads_a_hole(func, &reads, array))
        .collect();
    for ((&(block, mark, _), kind), seen) in made.iter().zip(marks).zip(seen) {
        if seen {
            func.values[mark.0 as usize].kind = kind;
        } else {
            func.blocks[block].ops.retain(|&op| op != mark);
        }
    }
}

pub(in crate::hir) fn makes_holes(func: &Func) -> bool {
    marks(func)
        .any(|(name, args)| name == MADE || name == GROWS && !super::holey::shrinks(func, args))
        || super::super::bounds::indexed_store_may_make_holes(func, |_, array| {
            holds_values(&func.value(array).ty)
        })
}

pub(in crate::hir) fn holds_values(ty: &HirType) -> bool {
    matches!(ty, HirType::Managed(ManagedType::Array(element)) if **element == HirType::Erased)
}

/// Whether a `map` may meet the end of its array early, which leaves its
/// result the holes: it is as long as the array was when the walk started.
/// Only a function that both maps and may shorten an array can.
fn maps_over_less(program: &Program) -> bool {
    let maps = |func: &Func| marks(func).any(|(name, _)| name == PUT);
    if !program.funcs.iter().any(maps) {
        return false;
    }
    let effects = SlotEffects::of(program);
    effects.shortens_anywhere()
        && program.funcs.iter().any(|func| {
            maps(func)
                && func
                    .blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .any(|&op| effects.shortened(func, op) != Shortened::Nothing)
        })
}

/// The runtime helpers a function calls.
fn marks(func: &Func) -> impl Iterator<Item = (&str, &[ValueId])> {
    func.blocks
        .iter()
        .flat_map(|block| block.ops.iter())
        .filter_map(|&id| super::holey::external(func.value(id)))
}

/// Leave a mark that was taken out naming no array: a later pass asks every
/// value, placed or not, which arrays it hands on, and an array handed on
/// loses what is known of its length.
pub(in crate::hir) fn forget(func: &mut Func, mark: ValueId) {
    func.values[mark.0 as usize].kind = OpKind::ConstUndefined;
}

fn fold_marks(func: &mut Func) {
    let mut started: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for block in 0..func.blocks.len() {
        let ops = std::mem::take(&mut func.blocks[block].ops);
        let mut placed = Vec::with_capacity(ops.len());
        for id in ops {
            match super::holey::external(func.value(id)) {
                Some((AT, args)) => {
                    let (array, index) = (args[0], args[1]);
                    let mut length = func.value(id).clone();
                    length.kind = OpKind::Length(array);
                    length.ty = HirType::NUMBER;
                    let length = super::holey::push(func, length);
                    placed.push(length);
                    func.values[id.0 as usize].kind = OpKind::Binary {
                        op: BinOp::Ge,
                        lhs: index,
                        rhs: length,
                    };
                }
                Some((FROM, args)) => {
                    started.insert(id, args[1]);
                    forget(func, id);
                    continue;
                }
                Some((PUT | DENSE | FILLED, _)) => {
                    forget(func, id);
                    continue;
                }
                _ => {}
            }
            placed.push(id);
        }
        func.blocks[block].ops = placed;
    }
    super::holey::substitute(func, &started, |_| true);
}

/// Every element read of an erased array, followed by the read that drops a
/// hole's mark, which every use then takes. A slot a store is known to have
/// reached holds no hole, so its read stays the read `unerase` narrows.
fn read_through(func: &mut Func) {
    let written = initialized::Reads::analyze(func);
    let mut through: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for block in 0..func.blocks.len() {
        let ops = std::mem::take(&mut func.blocks[block].ops);
        let mut placed = Vec::with_capacity(ops.len());
        for id in ops {
            placed.push(id);
            let op = func.value(id);
            let OpKind::ArrayGet { array, .. } = op.kind else {
                continue;
            };
            if op.ty != HirType::Erased
                || !matches!(&func.value(array).ty,
                    HirType::Managed(ManagedType::Array(element)) if **element == HirType::Erased)
                || written.contains(id)
            {
                continue;
            }
            let mut read = op.clone();
            read.kind = OpKind::Call {
                callee: Callee::External(READ.to_owned()),
                args: vec![id],
                frame: None,
            };
            let read = super::holey::push(func, read);
            placed.push(read);
            through.insert(id, read);
        }
        func.blocks[block].ops = placed;
    }
    let reads: rustc_hash::FxHashSet<ValueId> = through.values().copied().collect();
    super::holey::substitute(func, &through, |id| !reads.contains(&id));
}
