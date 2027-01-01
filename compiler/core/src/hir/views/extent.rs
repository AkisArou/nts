//! Prove fixed-buffer alignment before emitting a view constructor.
//!
//! The element type of an existing view says nothing about the end of its
//! buffer: an explicit window can cover the first two bytes of a three-byte
//! buffer. Prove alignment from the producers of the bytes instead. In a
//! closed program this follows buffers through aliases, calls and fields
//! without requiring every read to recover the allocation that reached it.

use super::{Func, OpKind, Program, ValueId, calls_runtime, can_hold_buffer};
use crate::hir::{BinOp, Callee, HirType, Terminator};
use rustc_hash::FxHashSet;

pub(super) struct Check {
    function: usize,
    test: ValueId,
    remainder: ValueId,
    width: u8,
}

pub(super) fn checks(program: &Program) -> Vec<Check> {
    program
        .funcs
        .iter()
        .enumerate()
        .flat_map(|(function, func)| {
            checked_extents(func).map(move |(test, remainder, width)| Check {
                function,
                test,
                remainder,
                width,
            })
        })
        .collect()
}

pub(super) fn fold(program: &mut Program, checks: Vec<Check>) -> bool {
    if checks.is_empty() {
        return false;
    }
    let alignment = fixed_buffer_alignment(program);
    let mut changed = false;
    for check in checks.into_iter().filter(|check| check.width <= alignment) {
        let values = &mut program.funcs[check.function].values;
        // Remove the integer use as well as the branch, before width
        // selection considers other users of the buffer's byte length.
        values[check.remainder.0 as usize].kind = OpKind::ConstFloat(0.0);
        values[check.test.0 as usize].kind = OpKind::ConstBool(false);
        changed = true;
    }
    changed
}

fn checked_extents(func: &Func) -> impl Iterator<Item = (ValueId, ValueId, u8)> + '_ {
    func.blocks.iter().filter_map(|block| {
        let Terminator::Branch {
            cond, then_target, ..
        } = block.terminator
        else {
            return None;
        };
        // The odd path checks whether the buffer is resizable. This is the
        // constructor guard, rather than a remainder used in source arithmetic.
        let check = *func.blocks[then_target.0 as usize].ops.first()?;
        if !calls_runtime(&func.value(check).kind, "nts_buffer_resizable") {
            return None;
        }
        let OpKind::Binary {
            op: BinOp::Ne,
            lhs: remainder,
            rhs: zero,
        } = func.value(cond).kind
        else {
            return None;
        };
        let OpKind::Binary {
            op: BinOp::Rem,
            lhs: bytes,
            rhs: width,
        } = func.value(remainder).kind
        else {
            return None;
        };
        if !matches!(func.value(zero).kind, OpKind::ConstFloat(0.0))
            || !calls_runtime(&func.value(bytes).kind, "nts_buffer_byte_length")
        {
            return None;
        }
        element_alignment(func, width).map(|width| (cond, remainder, width))
    })
}

/// The largest element alignment guaranteed for every fixed buffer the program
/// can observe. The caller has already checked host entries, erased projections,
/// buffer transfers and resizing. Treat every opaque producer as unaligned.
fn fixed_buffer_alignment(program: &Program) -> u8 {
    let mut alignment = 8;
    let mut layouts = FxHashSet::default();
    for func in &program.funcs {
        for value in func.placed() {
            if let OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } = &value.kind
            {
                match (name.as_str(), args.as_slice()) {
                    ("nts_buffer_new", &[bytes]) => {
                        alignment = alignment.min(allocation_alignment(func, bytes));
                    }
                    (
                        "nts_view_new"
                        | "nts_bigint_view_new"
                        | "nts_dataview_over"
                        | "nts_view_subarray"
                        | "nts_view_buffer"
                        | "nts_dataview_buffer",
                        _,
                    ) => {}
                    _ if can_hold_buffer(program, &value.ty, &mut layouts) => return 1,
                    _ => {}
                }
            } else if matches!(
                value.kind,
                OpKind::Call {
                    callee: Callee::Native(_),
                    ..
                } | OpKind::DelegateInvoke { .. }
                    | OpKind::NativeLoad { .. }
                    | OpKind::NativeBridge { .. }
            ) {
                return 1;
            }
        }
        if alignment == 1 {
            break;
        }
    }
    alignment
}

fn allocation_alignment(func: &Func, bytes: ValueId) -> u8 {
    match func.value(bytes).kind {
        OpKind::ConstFloat(bytes) if bytes.is_finite() => [8, 4, 2]
            .into_iter()
            .find(|&width| bytes.trunc() % f64::from(width) == 0.0)
            .unwrap_or(1),
        OpKind::Binary {
            op: BinOp::Mul,
            lhs: count,
            rhs: stride,
        } if whole_count(func, count) => element_alignment(func, stride).unwrap_or(1),
        _ => 1,
    }
}

fn element_alignment(func: &Func, width: ValueId) -> Option<u8> {
    match func.value(width).kind {
        OpKind::ConstFloat(2.0) => Some(2),
        OpKind::ConstFloat(4.0) => Some(4),
        OpKind::ConstFloat(8.0) => Some(8),
        _ => None,
    }
}

/// The forms passed to a fresh view allocation before numeric specialization.
fn whole_count(func: &Func, count: ValueId) -> bool {
    let count = func.value(count);
    matches!(count.kind, OpKind::Length(_))
        || matches!(count.kind, OpKind::ConstFloat(value) if value.fract() == 0.0)
        || calls_runtime(&count.kind, "nts_to_index")
        || matches!(count.kind, OpKind::Convert(value)
            if matches!(func.value(value).ty, HirType::Int { .. }))
}
