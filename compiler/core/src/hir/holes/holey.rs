//! Which arrays may hold a hole, and what a read of one does.
//!
//! JavaScript leaves a hole where `a.length = n` grows an array: a slot the
//! array does not have, which reads as `undefined`, which `forEach` and its
//! family skip, and which `slice` and `concat` keep. An array of references
//! marks one with an immortal sentinel (`NTS_ARRAY_HOLE`), distinct from a
//! stored `undefined`; every other element kind still refuses to grow.
//!
//! # Packed and holey, by proof
//!
//! An element type is **holey** where a growth by `length`
//! (`nts_array_set_length_ref`) that is not proved to shrink reaches an array
//! of it, or of an element type it is seen as, and **packed** otherwise. Keyed
//! by the element type, for the reason [`super::super::elements`] gives: any
//! array of one element type can stand where another of it is expected. And
//! an array of references is not confined to one element type: a `Sub[]`
//! passes where a `Base[]` is wanted with no conversion between, so
//! [`super::views`] joins the element types every such edge relates, and a
//! growth makes its whole class holey. A packed type compiles exactly as it
//! did before holes existed. The lowering leaves marks where a hole changes
//! the answer, and this pass folds each away for a packed type:
//!
//! - `nts_array_hole_read`, after a read whose type admits `undefined`: a hole
//!   reads as `undefined` (the null pointer). Folded to the read itself.
//! - `nts_array_hole_is`, in the walks that skip holes (`forEach`, `some`,
//!   `every`, `filter`, a seeded `reduce`): the walk skips the slot. Folded to
//!   `false`.
//! - after a copy made by iterating (a spread, `Array.from`, a rest element),
//!   which reads a hole as `undefined` where the `slice` it is made with keeps
//!   it: `nts_array_holes_filled` where the element type admits `undefined`,
//!   which makes the copy's holes that, and `nts_array_dense` where it does
//!   not, which stops by name as a read of one does. Folded to nothing.
//!
//! In a holey type, two more obligations are placed here:
//!
//! - every other read of an element is followed by `nts_array_hole_checked`,
//!   which stops by name on a hole. The lowering folded such a read's uses on
//!   the type's word that `undefined` is impossible, so answering it would
//!   reach a test already decided; stopping is what an out-of-range read does
//!   today, and the read that may be undefined despite its type will turn
//!   both into `undefined`.
//! - every operation on the array that does not know holes is preceded by
//!   `nts_array_dense`, which stops by name where the array carries
//!   `NTS_ARRAY_HOLEY`, and a copy that keeps holes (`slice`, `concat`) is
//!   followed by `nts_array_holes_carried`.
//!
//! The JVM's arrays of these types have no hole: their `setLength` refuses to
//! grow, so every type is packed there.

use super::super::backend::Backend;
use super::super::{BinOp, Callee, Func, HirType, ManagedType, Op, OpKind, Program, UnOp, ValueId};
use rustc_hash::{FxHashMap, FxHashSet};

/// A hole's three questions, answered for one element.
pub(in crate::hir) const HOLE_IS: &str = "nts_array_hole_is";
pub(in crate::hir) const HOLE_READ: &str = "nts_array_hole_read";
const HOLE_CHECKED: &str = "nts_array_hole_checked";
/// The stop for an array that holds a hole, before an operation that does not
/// know them; and the lowering's mark after a copy by iteration whose element
/// type excludes `undefined`.
pub(in crate::hir) const DENSE: &str = "nts_array_dense";
const CARRIED: &str = "nts_array_holes_carried";
/// The lowering's mark after a copy by iteration whose element type admits
/// `undefined`: the copy's holes become it.
pub(in crate::hir) const HOLES_FILLED: &str = "nts_array_holes_filled";
/// The slice of an array of references, which keeps holes.
const KEEPS_SLICE: &str = "nts_array_slice_ref";
/// The one writer that makes a hole.
const GROWS: &str = "nts_array_set_length_ref";

/// Operations on an array that know holes: the grower, an append after the
/// holes, and the marks themselves.
const KNOWS_HOLES: &[&str] = &[
    GROWS,
    "nts_array_push_ref",
    HOLE_IS,
    HOLE_READ,
    HOLE_CHECKED,
    DENSE,
    CARRIED,
    HOLES_FILLED,
];

/// Copies that keep every hole where it was, as `slice` and `concat` do. A
/// copy by iteration made with one (a spread, `Array.from`, a rest element or
/// parameter) is followed by its own mark.
pub(in crate::hir) const KEEPS_HOLES: &[&str] = &[
    KEEPS_SLICE,
    "nts_array_concat_ref",
    KEEPS_SLICE_VALUE,
    "nts_array_concat_value",
];
/// The same slice of an array of erased values (`super::values`).
const KEEPS_SLICE_VALUE: &str = "nts_array_slice_value";

/// Decide the holey element types, fold the marks of the packed ones, and
/// place the holey ones' obligations.
pub(in crate::hir) fn settle(program: &mut Program) {
    super::values::settle(program);
    let holey = holey_elements(program);
    for func in &mut program.funcs {
        fold_marks(func, &holey);
        if !holey.is_empty() {
            check_reads(func, &holey);
            guard_uses(func, &holey);
        }
    }
    program.holey_elements = holey;
}

/// The element types a growth by `length` may reach, with every element type
/// an array of one is seen as; none on the JVM.
fn holey_elements(program: &Program) -> FxHashSet<HirType> {
    let mut grown = FxHashSet::default();
    if program.backend == Some(Backend::Jvm) {
        return grown;
    }
    for func in &program.funcs {
        for block in &func.blocks {
            for &id in &block.ops {
                let OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } = &func.value(id).kind
                else {
                    continue;
                };
                if name != GROWS || shrinks(func, args) {
                    continue;
                }
                if let Some(element) = args.first().and_then(|array| element_of(func, *array)) {
                    grown.insert(element.clone());
                }
            }
        }
    }
    if grown.is_empty() {
        return grown;
    }
    super::views::Views::of(program).holding(&grown)
}

/// Whether a length store is proved not to grow: a constant 0.
pub(super) fn shrinks(func: &Func, args: &[ValueId]) -> bool {
    args.get(1)
        .is_some_and(|length| super::constant_length(func, *length) == Some(0))
}

fn element_of(func: &Func, array: ValueId) -> Option<&HirType> {
    match &func.value(array).ty {
        HirType::Managed(ManagedType::Array(element)) => Some(element),
        _ => None,
    }
}

pub(super) fn external(op: &Op) -> Option<(&str, &[ValueId])> {
    match &op.kind {
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => Some((name.as_str(), args.as_slice())),
        _ => None,
    }
}

/// A packed type's marks answer as though there were no holes, which there
/// are not: `hole_is` is `false`, `hole_read` is the read, and a copy by
/// iteration has nothing to fill or stop for.
fn fold_marks(func: &mut Func, holey: &FxHashSet<HirType>) {
    let mut same: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for block in 0..func.blocks.len() {
        let ops = func.blocks[block].ops.clone();
        let mut kept = Vec::with_capacity(ops.len());
        for id in ops {
            let Some((name, args)) = external(func.value(id)) else {
                kept.push(id);
                continue;
            };
            let read = args.first().copied();
            let packed = read.is_some_and(|read| !holey.contains(&func.value(read).ty));
            let copy_packed = read.is_some_and(|copy| {
                element_of(func, copy).is_some_and(|element| !holey.contains(element))
            });
            match (name, read) {
                (HOLE_IS, Some(_)) if packed => {
                    func.values[id.0 as usize].kind = OpKind::ConstBool(false);
                    kept.push(id);
                }
                (HOLE_READ, Some(read)) if packed => {
                    same.insert(id, read);
                }
                (HOLES_FILLED | DENSE, Some(_)) if copy_packed => {}
                _ => kept.push(id),
            }
        }
        func.blocks[block].ops = kept;
    }
    substitute(func, &same, |_| true);
}

/// Check every read of a holey element that no mark answers, where it is
/// used: in each block, before the first operation there that uses it (or
/// before the block's end, for its terminator). Not at the read, since a walk
/// that skips holes reads the slot, asks `hole_is`, and uses the element only
/// on the branch where it is not one.
fn check_reads(func: &mut Func, holey: &FxHashSet<HirType>) {
    let reads: FxHashSet<ValueId> = func
        .blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .filter(|&id| {
            matches!(func.value(id).kind, OpKind::ArrayGet { array, .. }
                if element_of(func, array).is_some_and(|element| holey.contains(element)))
        })
        .collect();
    if reads.is_empty() {
        return;
    }
    let mark = |func: &Func, id: ValueId| {
        external(func.value(id))
            .is_some_and(|(name, _)| matches!(name, HOLE_IS | HOLE_READ | HOLE_CHECKED))
    };
    for block in 0..func.blocks.len() {
        let ops = std::mem::take(&mut func.blocks[block].ops);
        let mut placed = Vec::with_capacity(ops.len());
        let mut checked: FxHashMap<ValueId, ValueId> = FxHashMap::default();
        let mut check = |func: &mut Func, placed: &mut Vec<ValueId>, read: ValueId| {
            *checked.entry(read).or_insert_with(|| {
                let op = func.value(read);
                let made = push(
                    func,
                    Op {
                        kind: call(HOLE_CHECKED, vec![read]),
                        ty: op.ty.clone(),
                        origin: op.origin.clone(),
                    },
                );
                placed.push(made);
                made
            })
        };
        for id in ops {
            if !mark(func, id) {
                let used: Vec<ValueId> = super::super::operands_of(&func.value(id).kind)
                    .into_iter()
                    .filter(|value| reads.contains(value))
                    .collect();
                if !used.is_empty() {
                    let map: FxHashMap<ValueId, ValueId> = used
                        .into_iter()
                        .map(|read| (read, check(func, &mut placed, read)))
                        .collect();
                    let of = |value: ValueId| map.get(&value).copied().unwrap_or(value);
                    super::super::simplify::substitute(&mut func.values[id.0 as usize].kind, of);
                }
            }
            placed.push(id);
        }
        let used: Vec<ValueId> =
            super::super::operands_of_terminator(&func.blocks[block].terminator)
                .into_iter()
                .filter(|value| reads.contains(value))
                .collect();
        if !used.is_empty() {
            let map: FxHashMap<ValueId, ValueId> = used
                .into_iter()
                .map(|read| (read, check(func, &mut placed, read)))
                .collect();
            let of = |value: ValueId| map.get(&value).copied().unwrap_or(value);
            super::super::simplify::substitute_terminator(&mut func.blocks[block].terminator, of);
        }
        func.blocks[block].ops = placed;
    }
}

/// Before each operation on a holey array that does not know holes, the stop
/// for an array that holds one; after each copy that keeps them, the carry.
fn guard_uses(func: &mut Func, holey: &FxHashSet<HirType>) {
    // A constant `null` typed as an array is no array, so nothing to guard.
    let is_holey = |func: &Func, value: ValueId| {
        !matches!(
            func.value(value).kind,
            OpKind::ConstNull | OpKind::ConstUndefined
        ) && element_of(func, value).is_some_and(|element| holey.contains(element))
    };
    for block in 0..func.blocks.len() {
        let ops = std::mem::take(&mut func.blocks[block].ops);
        let mut placed = Vec::with_capacity(ops.len());
        for id in ops {
            let arrays: Vec<ValueId> = super::super::operands_of(&func.value(id).kind)
                .into_iter()
                .filter(|&value| is_holey(func, value))
                .collect();
            if arrays.is_empty() {
                placed.push(id);
                continue;
            }
            let origin = func.value(id).origin.clone();
            match knowledge(func, id, holey) {
                Knows::Holes => placed.push(id),
                Knows::Keeps => {
                    placed.push(id);
                    for from in arrays {
                        let carry = push(
                            func,
                            Op {
                                kind: call(CARRIED, vec![id, from]),
                                ty: HirType::Void,
                                origin: origin.clone(),
                            },
                        );
                        placed.push(carry);
                    }
                }
                Knows::Nothing => {
                    let mut seen = FxHashSet::default();
                    for array in arrays {
                        if !seen.insert(array) {
                            continue;
                        }
                        let dense = push(
                            func,
                            Op {
                                kind: call(DENSE, vec![array]),
                                ty: HirType::Void,
                                origin: origin.clone(),
                            },
                        );
                        placed.push(dense);
                    }
                    placed.push(id);
                }
            }
        }
        func.blocks[block].ops = placed;
    }
}

enum Knows {
    /// It reads or moves the array as an array, hole and all.
    Holes,
    /// A copy that keeps the holes, whose result carries them.
    Keeps,
    /// Anything else, which must not meet one.
    Nothing,
}

fn knowledge(func: &Func, id: ValueId, holey: &FxHashSet<HirType>) -> Knows {
    let op = func.value(id);
    match &op.kind {
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => {
            if KNOWS_HOLES.contains(&name.as_str()) {
                Knows::Holes
            } else if KEEPS_HOLES.contains(&name.as_str()) {
                Knows::Keeps
            } else {
                Knows::Nothing
            }
        }
        // Its element reads are checked or marked; its stores and length are
        // the array's own. A program function's body is held to this same
        // rule, by the type, since its parameter's element type is joined to
        // the argument's (`views`). Identity and presence see the array's
        // pointer, never its slots.
        OpKind::ArrayGet { .. }
        | OpKind::ArraySet { .. }
        | OpKind::Length(_)
        | OpKind::Retain(_)
        | OpKind::Release(_)
        | OpKind::FieldSet { .. }
        | OpKind::GlobalSet { .. }
        | OpKind::Call { .. }
        | OpKind::Binary {
            op: BinOp::Eq | BinOp::Ne,
            ..
        }
        | OpKind::Unary {
            op: UnOp::Truthy, ..
        }
        | OpKind::InstanceOf { .. } => Knows::Holes,
        // Another name for the same array, as an array of an element type
        // `views` joined to its own, so holey too.
        OpKind::Convert(_) | OpKind::FieldView { .. }
            if element_of(func, id).is_some_and(|element| holey.contains(element)) =>
        {
            Knows::Holes
        }
        _ => Knows::Nothing,
    }
}

fn call(name: &str, args: Vec<ValueId>) -> OpKind {
    OpKind::Call {
        callee: Callee::External(name.to_owned()),
        args,
        frame: None,
    }
}

pub(super) fn push(func: &mut Func, op: Op) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).expect("a function's values fit a u32"));
    func.values.push(op);
    id
}

/// Replace each use of a key by its value, in every op `rewrite` admits and in
/// every terminator.
pub(super) fn substitute(
    func: &mut Func,
    map: &FxHashMap<ValueId, ValueId>,
    rewrite: impl Fn(ValueId) -> bool,
) {
    if map.is_empty() {
        return;
    }
    let of = |value: ValueId| map.get(&value).copied().unwrap_or(value);
    let live: Vec<ValueId> = func
        .blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .collect();
    for id in live {
        if rewrite(id) {
            super::super::simplify::substitute(&mut func.values[id.0 as usize].kind, of);
        }
    }
    for block in &mut func.blocks {
        super::super::simplify::substitute_terminator(&mut block.terminator, of);
    }
}
