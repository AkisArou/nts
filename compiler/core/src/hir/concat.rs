//! Materialize a tree of string concatenations once, at its last link.
//!
//! The input HIR already evaluates and converts each operand at its source
//! position. Only concatenations and the temporary strings of pure primitive
//! formatters disappear. Calls, raises and all other operands keep their
//! positions, and keeping a string as an operand of the final copy makes
//! ownership hold it (and its slice owner) through that copy.

use super::{
    BinOp, Callee, Func, HirType, ManagedType, Memory, Op, OpKind, Program, StringFormat, ValueId,
    native, operands_of, operands_of_terminator,
};
use rustc_hash::FxHashSet;
use std::collections::BTreeSet;

const STRING: HirType = HirType::Managed(ManagedType::String);
pub(super) const FRAGMENT: HirType = HirType::NativePointer(native::Pointee::Void);

pub(super) fn pass(program: &mut Program, provider: Memory, variants: &BTreeSet<String>) {
    for func in &mut program.funcs {
        if !variants.contains(&func.name) {
            fold(func, provider);
        }
    }
}

#[derive(Clone, Copy)]
enum Read {
    None,
    Once(ValueId),
    Observed,
}

impl Read {
    fn record(&mut self, user: Option<ValueId>) {
        *self = match (*self, user) {
            (Self::None, Some(user)) => Self::Once(user),
            _ => Self::Observed,
        };
    }

    fn only(self, user: ValueId) -> bool {
        matches!(self, Self::Once(at) if at == user)
    }
}

#[derive(Clone, Copy)]
enum Piece {
    Text(ValueId),
    Format(ValueId, StringFormat),
}

fn concat(op: &Op) -> Option<(ValueId, Piece)> {
    if op.ty != STRING {
        return None;
    }
    match &op.kind {
        OpKind::Binary {
            op: BinOp::Concat,
            lhs,
            rhs,
        } => Some((*lhs, Piece::Text(*rhs))),
        // Under RC, destinations has already put these conversions at the
        // append site. They are still ordinary concatenations until ownership
        // decides whether the left operand can be consumed.
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } if name == "nts_str_append_number" => {
            let [lhs, value] = args.as_slice() else {
                return None;
            };
            Some((*lhs, Piece::Format(*value, StringFormat::Number)))
        }
        _ => None,
    }
}

fn conversion(op: &Op) -> Option<(ValueId, StringFormat)> {
    let OpKind::Call {
        callee: Callee::External(name),
        args,
        frame: None,
    } = &op.kind
    else {
        return None;
    };
    let [value] = args.as_slice() else {
        return None;
    };
    let format = match name.as_str() {
        "nts_number_to_string" => StringFormat::Number,
        "nts_bool_to_string" => StringFormat::Bool,
        "nts_bigint_to_string" => StringFormat::BigInt,
        _ => return None,
    };
    Some((*value, format))
}

fn fold(func: &mut Func, provider: Memory) {
    if !func.values.iter().any(|op| concat(op).is_some()) {
        return;
    }
    let order = super::flow::reverse_postorder(func);
    let mut reads = vec![Read::None; func.values.len()];
    let mut operations = Vec::new();
    for block in order {
        let block = &func.blocks[block.0 as usize];
        for &id in &block.ops {
            for operand in operands_of(&func.value(id).kind) {
                reads[operand.0 as usize].record(Some(id));
            }
            if concat(func.value(id)).is_some() {
                operations.push(id);
            }
        }
        for operand in operands_of_terminator(&block.terminator) {
            reads[operand.0 as usize].record(None);
        }
    }
    // A native counted append to a loop-carried prefix has amortized growth.
    // The string built afresh inside a loop can still use the exact copy.
    let mut carriers = FxHashSet::default();
    if provider == Memory::ReferenceCounting
        && func.blocks.iter().any(|block| {
            block
                .params
                .iter()
                .any(|&value| func.value(value).ty == STRING)
        })
    {
        let dominates = super::loops::dominance(func);
        for header in super::loops::headers(func, &dominates) {
            carriers.extend(func.blocks[header.0 as usize].params.iter().copied());
        }
        for &id in &operations {
            if concat(func.value(id)).is_some_and(|(lhs, _)| carriers.contains(&lhs)) {
                carriers.insert(id);
            }
        }
    }

    let mut removed = FxHashSet::default();
    let mut inserted = vec![None; func.values.len()];
    for id in operations.into_iter().rev() {
        if removed.contains(&id) || carriers.contains(&id) {
            continue;
        }
        let (lhs, rhs) = concat(func.value(id)).expect("collected concatenation");
        let mut pending = vec![(id, rhs), (id, Piece::Text(lhs))];
        let mut inner = Vec::new();
        let mut parts = Vec::new();
        while let Some((parent, piece)) = pending.pop() {
            if let Piece::Text(value) = piece
                && reads[value.0 as usize].only(parent)
                && !carriers.contains(&value)
                && let Some((lhs, rhs)) = concat(func.value(value))
            {
                inner.push(value);
                pending.push((value, rhs));
                pending.push((value, Piece::Text(lhs)));
            } else {
                parts.push((parent, piece));
            }
        }
        let formats = |&(parent, piece): &(ValueId, Piece)| match piece {
            Piece::Format(..) => true,
            Piece::Text(value) => {
                reads[value.0 as usize].only(parent) && conversion(func.value(value)).is_some()
            }
        };
        if inner.is_empty() && !parts.iter().any(formats) {
            continue;
        }

        let mut borrowed = Vec::with_capacity(parts.len());
        for (parent, piece) in parts {
            let part = match piece {
                Piece::Text(value) => {
                    if reads[value.0 as usize].only(parent)
                        && let Some((input, format)) = conversion(func.value(value))
                    {
                        let op = &mut func.values[value.0 as usize];
                        op.kind = OpKind::StringFragment { input, format };
                        op.ty = FRAGMENT;
                    }
                    value
                }
                Piece::Format(input, format) => {
                    let fragment = ValueId(u32::try_from(func.values.len()).expect("HIR value id"));
                    let origin = func.value(parent).origin.clone();
                    func.values.push(Op {
                        kind: OpKind::StringFragment { input, format },
                        ty: FRAGMENT,
                        origin,
                    });
                    inserted[parent.0 as usize] = Some(fragment);
                    fragment
                }
            };
            borrowed.push(part);
        }
        func.values[id.0 as usize].kind = OpKind::ConcatParts(borrowed);
        removed.extend(inner);
    }
    for block in &mut func.blocks {
        let mut ops = Vec::with_capacity(block.ops.len());
        for &id in &block.ops {
            ops.extend(inserted[id.0 as usize]);
            if !removed.contains(&id) {
                ops.push(id);
            }
        }
        block.ops = ops;
    }
}
