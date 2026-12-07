//! Materialize a tree of string concatenations once, at its last link.
//!
//! The input HIR already evaluates and converts each operand at its source
//! position. Only concatenations and the temporary strings of pure primitive
//! formatters disappear. Calls, raises and all other operands keep their
//! positions, and keeping a string as an operand of the final copy makes
//! ownership hold it (and its slice owner) through that copy.

use super::{
    BinOp, Callee, Func, HirType, ManagedType, Memory, Op, OpKind, StringFormat, ValueId, native,
    operands_of, operands_of_terminator,
};
use rustc_hash::FxHashSet;

const STRING: HirType = HirType::Managed(ManagedType::String);
pub(super) const FRAGMENT: HirType = HirType::NativePointer(native::Pointee::Void);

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

fn concat(op: &Op) -> Option<(ValueId, ValueId)> {
    match op.kind {
        OpKind::Binary {
            op: BinOp::Concat,
            lhs,
            rhs,
        } if op.ty == STRING => Some((lhs, rhs)),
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

#[derive(Default)]
pub(super) struct Fold {
    copies: Vec<(ValueId, Vec<ValueId>)>,
    formats: Vec<(ValueId, ValueId, StringFormat)>,
    removed: FxHashSet<ValueId>,
}

impl Fold {
    /// Apply to a fresh copy of the original, after destination variants have
    /// taken what they need from the unchanged body.
    pub(super) fn apply(&self, func: &mut Func) {
        if self.copies.is_empty() {
            return;
        }
        for &(value, input, format) in &self.formats {
            let op = &mut func.values[value.0 as usize];
            op.kind = OpKind::StringFragment { input, format };
            op.ty = FRAGMENT;
        }
        for (root, parts) in &self.copies {
            func.values[root.0 as usize].kind = OpKind::ConcatParts(parts.clone());
        }
        for block in &mut func.blocks {
            block.ops.retain(|id| !self.removed.contains(id));
        }
    }
}

pub(super) fn plan(func: &Func, provider: Memory) -> Fold {
    if !func.values.iter().any(|op| concat(op).is_some()) {
        return Fold::default();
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
    let carriers = if provider == Memory::ReferenceCounting {
        accumulating(func, &operations)
    } else {
        FxHashSet::default()
    };

    let mut plan = Fold::default();
    for id in operations.into_iter().rev() {
        if plan.removed.contains(&id) || carriers.contains(&id) {
            continue;
        }
        let (lhs, rhs) = concat(func.value(id)).expect("collected concatenation");
        let mut pending = vec![(id, rhs), (id, lhs)];
        let mut inner = Vec::new();
        let mut parts = Vec::new();
        while let Some((parent, value)) = pending.pop() {
            if reads[value.0 as usize].only(parent)
                && !carriers.contains(&value)
                && let Some((lhs, rhs)) = concat(func.value(value))
            {
                inner.push(value);
                pending.push((value, rhs));
                pending.push((value, lhs));
            } else {
                parts.push((parent, value));
            }
        }
        let formats = |&(parent, value): &(ValueId, ValueId)| {
            reads[value.0 as usize].only(parent) && conversion(func.value(value)).is_some()
        };
        if inner.is_empty() && !parts.iter().any(formats) {
            continue;
        }
        let mut borrowed = Vec::with_capacity(parts.len());
        for (parent, value) in parts {
            if reads[value.0 as usize].only(parent)
                && let Some((input, format)) = conversion(func.value(value))
            {
                plan.formats.push((value, input, format));
            }
            borrowed.push(value);
        }
        plan.copies.push((id, borrowed));
        plan.removed.extend(inner);
    }
    plan
}

/// Follow the left spine and the identities that can carry it to the next
/// iteration. An append in a cycle can reuse the previous iteration's
/// storage. A separate string built within the loop, or made from its result
/// after the loop, has no path back to its own prefix.
fn accumulating(func: &Func, concats: &[ValueId]) -> FxHashSet<ValueId> {
    if !func.blocks.iter().any(|block| {
        block
            .params
            .iter()
            .any(|&value| func.value(value).ty == STRING)
    }) {
        return FxHashSet::default();
    }
    let mut edges = vec![Vec::new(); func.values.len()];
    for &id in func.blocks.iter().flat_map(|block| &block.ops) {
        let kind = &func.value(id).kind;
        let prefix = concat(func.value(id))
            .map(|(lhs, _)| lhs)
            .or_else(|| super::carried_source(kind));
        if let Some(prefix) = prefix {
            edges[prefix.0 as usize].push(id.0 as usize);
        }
    }
    for (block, incoming) in func.blocks.iter().zip(super::loops::predecessors(func)) {
        for (_, args) in incoming {
            for (&arg, &param) in args.iter().zip(&block.params) {
                edges[arg.0 as usize].push(param.0 as usize);
            }
        }
    }
    let components = super::strongly_connected(&edges);
    concats
        .iter()
        .copied()
        .filter(|&id| {
            let (lhs, _) = concat(func.value(id)).expect("collected concatenation");
            components[lhs.0 as usize] == components[id.0 as usize]
        })
        .collect()
}
