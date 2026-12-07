//! A native table's physical columns: tagged values, or raw doubles where
//! the contents proof licenses them.
//!
//! A `Map` keeps its keys and values, and a `Set` its keys, in columns of
//! `NtsValue` by default. When every writer of one fresh, closed allocation
//! stores a number into a column, and no alias views the allocation at a
//! different type (`memory::Contents`), that column is a run of
//! doubles instead: the allocation and every access to it are rewritten
//! together to the column's raw runtime forms, so a write releases nothing and
//! a read retains nothing. Anything the proof cannot see keeps the tagged
//! column. Only native backends have the raw forms; the JVM keeps its tables.
//!
//! The pass is keyed by collection and column, not by `Map`: each row of
//! [`COLUMN_HELPERS`] names one helper's tagged and raw forms, the column it
//! touches and how. A collection gains a raw column by adding its rows and the
//! contents proof for that column.

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::{
    Absent, BinOp, BlockId, Callee, Func, HirType, ManagedType, Op, OpKind, Program, Terminator,
    UnOp, ValueId, contents::CollectionSlot, memory::Contents,
};

pub(in crate::hir) const NEW_F64: &str = "nts_map_new_f64";
pub(in crate::hir) const GET_F64: &str = "nts_map_get_f64";
pub(in crate::hir) const SET_F64: &str = "nts_map_set_f64";
pub(in crate::hir) const ENTRY_GET_F64: &str = "nts_map_entry_get_f64";
pub(in crate::hir) const ENTRY_SET_F64: &str = "nts_map_entry_set_f64";
pub(in crate::hir) const VALUE_AT_F64: &str = "nts_map_value_at_f64";

/// What a column helper does to its table. Its tagged and raw runtime forms
/// share operands even where the column's ABI differs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::hir) enum ColumnAccess {
    /// Makes the table; the column's layout is fixed here for its lifetime.
    Allocation,
    /// Stores a key at `key_at` and, for a table with values, a value at
    /// `value_at`.
    Write {
        key_at: usize,
        value_at: Option<usize>,
    },
    /// Reads one entry of the column; `optional` when a miss answers
    /// `undefined`.
    Read { optional: bool },
}

/// One helper's effect on one column of a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::hir) struct ColumnUse {
    pub column: CollectionSlot,
    pub access: ColumnAccess,
}

impl ColumnUse {
    /// The operand a write stores into this use's column.
    pub(in crate::hir) fn stored_at(self) -> Option<usize> {
        match (self.access, self.column) {
            (ColumnAccess::Write { key_at, .. }, CollectionSlot::Key) => Some(key_at),
            (ColumnAccess::Write { value_at, .. }, CollectionSlot::Value) => value_at,
            _ => None,
        }
    }
}

struct ColumnHelper {
    tagged: &'static str,
    raw: &'static str,
    use_: ColumnUse,
}

const fn value(tagged: &'static str, raw: &'static str, access: ColumnAccess) -> ColumnHelper {
    ColumnHelper {
        tagged,
        raw,
        use_: ColumnUse {
            column: CollectionSlot::Value,
            access,
        },
    }
}

/// Every helper with a raw column form. A `Map`'s value column; a `Set`'s
/// key column joins with its own rows and proof.
const COLUMN_HELPERS: &[ColumnHelper] = &[
    value("nts_map_new", NEW_F64, ColumnAccess::Allocation),
    value(
        "nts_map_get",
        GET_F64,
        ColumnAccess::Read { optional: true },
    ),
    value(
        super::super::entries::ENTRY_GET,
        ENTRY_GET_F64,
        ColumnAccess::Read { optional: true },
    ),
    value(
        "nts_map_value_at",
        VALUE_AT_F64,
        ColumnAccess::Read { optional: false },
    ),
    value(
        "nts_map_set",
        SET_F64,
        ColumnAccess::Write {
            key_at: 1,
            value_at: Some(2),
        },
    ),
    value(
        super::super::entries::ENTRY_SET,
        ENTRY_SET_F64,
        ColumnAccess::Write {
            key_at: 2,
            value_at: Some(3),
        },
    ),
];

fn column_helper(name: &str) -> Option<&'static ColumnHelper> {
    if !name.starts_with("nts_map_") && !name.starts_with("nts_set_") {
        return None;
    }
    COLUMN_HELPERS
        .iter()
        .find(|helper| helper.tagged == name || helper.raw == name)
}

/// What `name`, in either its tagged or raw form, does to which column.
pub(in crate::hir) fn column_use(name: &str) -> Option<ColumnUse> {
    column_helper(name).map(|helper| helper.use_)
}

/// What `name` does, whichever column it touches.
pub(in crate::hir) fn column_access(name: &str) -> Option<ColumnAccess> {
    column_use(name).map(|use_| use_.access)
}

/// Whether a bulk copy's destination array can take a raw column: the runtime
/// copies doubles into a floating-point array and boxes them into an erased
/// one. Any other destination widens the source's identity.
pub(in crate::hir) fn accepts_raw_column(func: &Func, args: &[ValueId]) -> bool {
    args.get(1).is_some_and(|&out| {
        matches!(&func.value(out).ty, HirType::Managed(ManagedType::Array(element))
            if matches!(**element, HirType::Erased | HirType::Float { bits: 32 | 64 }))
    })
}

/// Raw layout choices planned against one immutable HIR revision.
#[derive(Default)]
pub(in crate::hir) struct NativeLayouts {
    functions: Vec<(usize, RawCalls)>,
}

type RawCalls = FxHashMap<ValueId, (&'static str, ColumnUse)>;

/// A raw read's replacement operation and the original operation whose
/// contents proof it consumes.
pub(in crate::hir) struct RewrittenRead {
    pub function: usize,
    pub original: ValueId,
    pub replacement: ValueId,
}

pub(in crate::hir) fn plan_native_layouts(
    program: &Program,
    facts: &Contents<'_>,
) -> NativeLayouts {
    let mut plan = NativeLayouts::default();
    for (function, func) in program.funcs.iter().enumerate() {
        let mut calls = FxHashMap::default();
        for id in func.blocks.iter().flat_map(|block| &block.ops).copied() {
            let OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } = &func.value(id).kind
            else {
                continue;
            };
            let Some(helper) = column_helper(name) else {
                continue;
            };
            if name != helper.tagged {
                continue;
            }
            let receiver = if helper.use_.access == ColumnAccess::Allocation {
                id
            } else {
                args[0]
            };
            if matches!(
                func.value(receiver).ty,
                HirType::Managed(ManagedType::Map(..))
            ) && facts.raw_number_column(function, receiver)
            {
                calls.insert(id, (helper.raw, helper.use_));
            }
        }
        if !calls.is_empty() {
            plan.functions.push((function, calls));
        }
    }
    plan
}

impl NativeLayouts {
    pub(in crate::hir) fn is_empty(&self) -> bool {
        self.functions.is_empty()
    }

    pub(in crate::hir) fn apply(self, program: &mut Program) -> Vec<RewrittenRead> {
        let mut rewritten_reads = Vec::new();
        for (function, calls) in self.functions {
            let func = &mut program.funcs[function];
            let mut reads = FxHashMap::default();
            for at in 0..func.blocks.len() {
                let ops = std::mem::take(&mut func.blocks[at].ops);
                let mut rewritten = Vec::with_capacity(ops.len());
                for id in ops {
                    if let Some(&(name, column)) = calls.get(&id) {
                        rewrite_access(func, id, name, column, &mut rewritten, &mut reads);
                    }
                    rewritten.push(id);
                }
                func.blocks[at].ops = rewritten;
            }
            rewrite_reads(func, &reads);
            super::super::dce::collect(func);
            let erasures: FxHashSet<_> = func
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .copied()
                .filter(|id| reads.get(id).is_some_and(|read| read.defined.is_some()))
                .collect();
            super::super::possibly_undefined::lower_selected_erasures(func, &erasures);
            rewritten_reads.extend(reads.into_iter().map(|(original, read)| RewrittenRead {
                function,
                original,
                replacement: read.value,
            }));
        }
        rewritten_reads
    }
}

#[derive(Clone, Copy)]
struct Read {
    value: ValueId,
    defined: Option<ValueId>,
}

fn push(func: &mut Func, origin: &super::super::Origin, ty: HirType, kind: OpKind) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
    func.values.push(Op {
        kind,
        ty,
        origin: origin.clone(),
    });
    id
}

fn rewrite_access(
    func: &mut Func,
    id: ValueId,
    name: &str,
    column: ColumnUse,
    ops: &mut Vec<ValueId>,
    reads: &mut FxHashMap<ValueId, Read>,
) {
    let original = func.value(id).clone();
    let OpKind::Call {
        mut args, frame, ..
    } = original.kind
    else {
        unreachable!("only table calls are selected");
    };
    if let Some(stored_at) = column.stored_at() {
        let value = args[stored_at];
        args[stored_at] = match func.value(value).kind {
            _ if func.value(value).ty == HirType::NUMBER => value,
            OpKind::Erase { value: number, .. } if func.value(number).ty == HirType::NUMBER => {
                number
            }
            _ => {
                let kind = if func.value(value).ty == HirType::Erased {
                    OpKind::Unerase {
                        value,
                        failure: None,
                    }
                } else {
                    OpKind::Convert(value)
                };
                let number = push(func, &original.origin, HirType::NUMBER, kind);
                ops.push(number);
                number
            }
        };
    }
    let call = OpKind::Call {
        callee: Callee::External(name.into()),
        args,
        frame,
    };
    let ColumnAccess::Read { optional } = column.access else {
        func.values[id.0 as usize].kind = call;
        return;
    };
    let ty = if optional {
        HirType::PossiblyUndefined(Box::new(HirType::NUMBER))
    } else {
        HirType::NUMBER
    };
    let value = push(func, &original.origin, ty, call);
    ops.push(value);
    let defined = optional.then(|| {
        let defined = push(
            func,
            &original.origin,
            HirType::Bool,
            OpKind::OptionalDefined(value),
        );
        ops.push(defined);
        defined
    });
    reads.insert(id, Read { value, defined });
    // Existing consumers that genuinely need a dynamic value still see the
    // same erased tag and payload, through the shared optional boundary.
    func.values[id.0 as usize].kind = OpKind::Erase {
        value,
        absent: Absent::Impossible,
        slots: Absent::Impossible,
    };
}

fn rewrite_reads(func: &mut Func, reads: &FxHashMap<ValueId, Read>) {
    if reads.is_empty() {
        return;
    }
    for at in 0..func.values.len() {
        let OpKind::Binary {
            op: op @ (BinOp::Eq | BinOp::Ne),
            lhs,
            rhs,
        } = func.values[at].kind
        else {
            continue;
        };
        let Some((read, tag)) =
            tag_comparison(func, reads, lhs, rhs).or_else(|| tag_comparison(func, reads, rhs, lhs))
        else {
            continue;
        };
        let equal = op == BinOp::Eq;
        func.values[at].kind = match (read.defined, tag, equal) {
            (Some(defined), super::super::tags::NUMBER, true)
            | (Some(defined), super::super::tags::UNDEFINED, false) => OpKind::Convert(defined),
            (Some(defined), super::super::tags::NUMBER, false)
            | (Some(defined), super::super::tags::UNDEFINED, true) => OpKind::Unary {
                op: UnOp::Not,
                operand: defined,
            },
            _ => OpKind::ConstBool(equal == (tag == super::super::tags::NUMBER)),
        };
    }
    for block in &mut func.blocks {
        if let Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } = &mut block.terminator
        {
            let kind = |id: ValueId| &func.values[id.0 as usize].kind;
            if let OpKind::Binary {
                op: BinOp::BitOr,
                lhs,
                rhs,
            } = *kind(*cond)
            {
                if matches!(kind(lhs), OpKind::ConstBool(false)) {
                    *cond = rhs;
                } else if matches!(kind(rhs), OpKind::ConstBool(false)) {
                    *cond = lhs;
                }
            }
            match *kind(*cond) {
                OpKind::Convert(defined) if matches!(kind(defined), OpKind::OptionalDefined(_)) => {
                    *cond = defined;
                }
                OpKind::Unary {
                    op: UnOp::Not,
                    operand: defined,
                } if matches!(kind(defined), OpKind::OptionalDefined(_)) => {
                    *cond = defined;
                    std::mem::swap(then_target, else_target);
                    std::mem::swap(then_args, else_args);
                }
                _ => {}
            }
        }
    }
    project_reads(func, reads);
}

fn project_reads(func: &mut Func, reads: &FxHashMap<ValueId, Read>) {
    let reachable = super::super::verify::reachable_blocks(func);
    let mut proof = super::super::possibly_undefined::DefinedPaths::new(func, &reachable);
    let mut projections = Vec::new();
    let mut substitutions = FxHashMap::default();
    for (at, block) in func.blocks.iter().enumerate() {
        let block_id = BlockId(u32::try_from(at).expect("HIR block limit"));
        for &id in &block.ops {
            if let OpKind::Unerase { value, .. } = func.value(id).kind
                && func.value(id).ty == HirType::NUMBER
                && let Some(read) = reads.get(&value)
            {
                if read.defined.is_none() {
                    substitutions.insert(id, read.value);
                } else if proof.defined(func, read.value, block_id) {
                    projections.push((id, read.value));
                }
            }
        }
    }
    for (id, value) in projections {
        func.values[id.0 as usize].kind = OpKind::OptionalPayload(value);
    }
    if !substitutions.is_empty() {
        let replace = |value| substitutions.get(&value).copied().unwrap_or(value);
        for block in &mut func.blocks {
            for &id in &block.ops {
                super::super::simplify::substitute(&mut func.values[id.0 as usize].kind, replace);
            }
            super::super::simplify::substitute_terminator(&mut block.terminator, replace);
        }
    }
}

fn tag_comparison(
    func: &Func,
    reads: &FxHashMap<ValueId, Read>,
    tag: ValueId,
    constant: ValueId,
) -> Option<(Read, u32)> {
    let OpKind::TagOf { value } = func.value(tag).kind else {
        return None;
    };
    let OpKind::ConstInt(constant) = func.value(constant).kind else {
        return None;
    };
    Some((*reads.get(&value)?, u32::try_from(constant).ok()?))
}
