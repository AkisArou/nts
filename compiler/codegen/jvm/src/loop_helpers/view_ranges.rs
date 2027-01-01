//! A run-time proof for affine typed-view indices in a counted loop.
//!
//! With a unit stride on the counter, each access has the form
//! `first + iteration * step + offset`. Checking both endpoints suffices
//! even for a negative or run-time step. The arithmetic of the proof stays
//! in a signed long, with at most `i32::MAX` iterations and i32 coefficients.
//! Checking the carried value also keeps every intermediate index calculation
//! in its int representation, even when the JVM emitter widens it to a double.

use super::{LONG, binary};
use nts_core::hir::{BinOp, Block, BlockId, Func, HirType, Op, OpKind, Terminator, UnOp, ValueId};

const INT: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

pub(super) struct ViewRanges {
    count: Count,
    ranges: Vec<Range>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Value(ValueId),
    Literal(i64),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Step {
    operand: Input,
    subtract: bool,
}

impl Step {
    const ZERO: Self = Self {
        operand: Input::Literal(0),
        subtract: false,
    };

    fn constant(self) -> Option<i64> {
        match self.operand {
            Input::Literal(value) => Some(if self.subtract { -value } else { value }),
            Input::Value(_) => None,
        }
    }
}

struct Count {
    start: ValueId,
    bound: Input,
    descending: bool,
}

struct Range {
    view: ValueId,
    start: ValueId,
    step: Step,
    low: i64,
    high: i64,
}

impl ViewRanges {
    pub(super) fn plan(
        func: &Func,
        header: &Block,
        body: &Block,
        work: BlockId,
        invariants: &[ValueId],
    ) -> Option<Self> {
        let Terminator::Jump { args, .. } = &body.terminator else {
            return None;
        };
        // The indices must refer directly to the header parameters, with
        // no intervening merge that alters their values.
        if !body.params.is_empty() || header.params.len() != args.len() {
            return None;
        }
        let count = Count::of(func, header, work, invariants, args)?;
        let mut ranges: Vec<Range> = Vec::new();
        let mut accesses = 0;
        for &id in &body.ops {
            let (OpKind::ArrayGet {
                array: view,
                index,
                checked: true,
            }
            | OpKind::ArraySet {
                array: view,
                index,
                checked: true,
                ..
            }) = func.value(id).kind
            else {
                continue;
            };
            if !invariants.contains(&view) {
                return None;
            }
            let (start, offset) = index_base(func, index, &header.params, invariants)?;
            let step = match header.params.iter().position(|&id| id == start) {
                Some(at) => step(func, start, args[at], invariants)?,
                None => Step::ZERO,
            };
            if let Some(range) = ranges
                .iter_mut()
                .find(|r| r.view == view && r.start == start && r.step == step)
            {
                range.low = range.low.min(offset);
                range.high = range.high.max(offset);
            } else {
                ranges.push(Range {
                    view,
                    start,
                    step,
                    low: offset,
                    high: offset,
                });
            }
            accesses += 1;
        }
        // Only the body may access a view. The header's test is evaluated
        // once more than the body, even when the body never runs.
        if header.ops.iter().any(|&id| {
            matches!(
                func.value(id).kind,
                OpKind::ArrayGet { .. } | OpKind::ArraySet { .. }
            )
        }) || accesses < 2
        {
            return None;
        }
        Some(Self { count, ranges })
    }

    pub(super) fn emit(&self, func: &mut Func, head: BlockId, proved: BlockId, checked: BlockId) {
        let mut guard = Guard::new(func);
        let (span, valid) = self.count.span(&mut guard);
        let enter = std::mem::take(&mut guard.ops);
        let mut next = proved;
        for range in self.ranges.iter().rev() {
            let within = range.within(&mut guard, span);
            let bounds = guard.finish(within, next, checked);
            // Length lookup on an absent view must not preempt the original
            // access or any side effects that came before it.
            let present = guard.push(
                OpKind::Unary {
                    op: UnOp::Truthy,
                    operand: range.view,
                },
                HirType::Bool,
            );
            next = guard.finish(present, bounds, checked);
        }
        let header = &mut func.blocks[head.0 as usize];
        header.ops = enter;
        header.terminator = branch(valid, next, checked);
    }
}

impl Count {
    fn of(
        func: &Func,
        header: &Block,
        work: BlockId,
        invariants: &[ValueId],
        back: &[ValueId],
    ) -> Option<Self> {
        let Terminator::Branch {
            cond, then_target, ..
        } = header.terminator
        else {
            return None;
        };
        let OpKind::Binary { op, lhs, rhs } = func.value(cond).kind else {
            return None;
        };
        let descending = match (op, then_target == work) {
            (BinOp::Lt, true) | (BinOp::Ge, false) => false,
            (BinOp::Ge, true) | (BinOp::Lt, false) => true,
            _ => return None,
        };
        let at = header.params.iter().position(|&id| id == lhs)?;
        let stride = step(func, lhs, back[at], invariants)?;
        if stride.constant()? != if descending { -1 } else { 1 } {
            return None;
        }
        Some(Self {
            start: lhs,
            bound: invariant(func, rhs, invariants)?,
            descending,
        })
    }

    fn span(&self, guard: &mut Guard<'_>) -> (ValueId, ValueId) {
        let start = guard.wide(Input::Value(self.start));
        let bound = guard.wide(self.bound);
        let one = guard.literal(1);
        let span = if self.descending {
            guard.long(BinOp::Sub, start, bound)
        } else {
            let distance = guard.long(BinOp::Sub, bound, start);
            guard.long(BinOp::Sub, distance, one)
        };
        let zero = guard.literal(0);
        let max = guard.literal(i64::from(i32::MAX));
        let nonempty = guard.test(BinOp::Ge, span, zero);
        let small = guard.test(BinOp::Lt, span, max);
        let mut valid = guard.and(nonempty, small);
        if self.descending {
            // If the comparison is inclusive at i32::MIN, decrementing the
            // counter can wrap instead of exiting after the last iteration.
            let min = guard.literal(i64::from(i32::MIN));
            let exits = guard.test(BinOp::Gt, bound, min);
            valid = guard.and(valid, exits);
        }
        (span, valid)
    }
}

impl Range {
    fn within(&self, guard: &mut Guard<'_>, span: ValueId) -> ValueId {
        let first = guard.wide(Input::Value(self.start));
        let (min, max) = if self.step == Step::ZERO {
            (first, first)
        } else {
            let step = guard.wide(self.step.operand);
            let distance = guard.long(BinOp::Mul, span, step);
            let last = guard.long(
                if self.step.subtract {
                    BinOp::Sub
                } else {
                    BinOp::Add
                },
                first,
                distance,
            );
            (
                guard.long(BinOp::Min, first, last),
                guard.long(BinOp::Max, first, last),
            )
        };
        let low = guard.literal(self.low);
        let high = guard.literal(self.high);
        let low = guard.long(BinOp::Add, min, low);
        let high = guard.long(BinOp::Add, max, high);
        let zero = guard.literal(0);
        let len = guard.push(OpKind::Length(self.view), LONG);
        let above = guard.test(BinOp::Ge, low, zero);
        let below = guard.test(BinOp::Lt, high, len);
        let within = guard.and(above, below);
        if self.step == Step::ZERO {
            return within;
        }
        let int_min = guard.literal(i64::from(i32::MIN));
        let int_max = guard.literal(i64::from(i32::MAX));
        let no_underflow = guard.test(BinOp::Ge, min, int_min);
        let no_overflow = guard.test(BinOp::Le, max, int_max);
        let in_int = guard.and(no_underflow, no_overflow);
        guard.and(within, in_int)
    }
}

fn invariant(func: &Func, id: ValueId, invariants: &[ValueId]) -> Option<Input> {
    let value = func.value(id);
    if value.ty != INT {
        return None;
    }
    if let OpKind::ConstInt(n) = value.kind {
        Some(Input::Literal(i64::from(i32::try_from(n).ok()?)))
    } else {
        invariants.contains(&id).then_some(Input::Value(id))
    }
}

/// A carried value may stay unchanged or advance by an invariant signed int.
fn step(func: &Func, start: ValueId, next: ValueId, invariants: &[ValueId]) -> Option<Step> {
    if func.value(start).ty != INT || func.value(next).ty != INT {
        return None;
    }
    if next == start {
        return Some(Step::ZERO);
    }
    let OpKind::Binary { op, lhs, rhs } = func.value(next).kind else {
        return None;
    };
    let (id, subtract) = match (op, lhs == start, rhs == start) {
        (BinOp::Add | BinOp::Sub, true, _) => (rhs, op == BinOp::Sub),
        (BinOp::Add, _, true) => (lhs, false),
        _ => return None,
    };
    Some(Step {
        operand: invariant(func, id, invariants)?,
        subtract,
    })
}

fn index_base(
    func: &Func,
    index: ValueId,
    params: &[ValueId],
    invariants: &[ValueId],
) -> Option<(ValueId, i64)> {
    if params.contains(&index) || invariants.contains(&index) {
        return (func.value(index).ty == INT).then_some((index, 0));
    }
    let OpKind::Binary { lhs, rhs, .. } = func.value(index).kind else {
        return None;
    };
    for base in [lhs, rhs] {
        if params.contains(&base) || invariants.contains(&base) {
            let offset = step(func, base, index, invariants)?.constant()?;
            return Some((base, offset));
        }
    }
    None
}

fn branch(cond: ValueId, then_target: BlockId, else_target: BlockId) -> Terminator {
    Terminator::Branch {
        cond,
        then_target,
        then_args: Vec::new(),
        else_target,
        else_args: Vec::new(),
    }
}

struct Guard<'a> {
    func: &'a mut Func,
    ops: Vec<ValueId>,
}

impl<'a> Guard<'a> {
    fn new(func: &'a mut Func) -> Self {
        Self {
            func,
            ops: Vec::new(),
        }
    }

    fn push(&mut self, kind: OpKind, ty: HirType) -> ValueId {
        let value = ValueId(u32::try_from(self.func.values.len()).expect("HIR value index"));
        self.func.values.push(Op {
            kind,
            ty,
            origin: self.func.origin.clone(),
        });
        self.ops.push(value);
        value
    }

    fn wide(&mut self, input: Input) -> ValueId {
        match input {
            Input::Literal(value) => self.literal(value),
            Input::Value(value) => self.push(OpKind::Convert(value), LONG),
        }
    }

    fn literal(&mut self, value: i64) -> ValueId {
        self.push(OpKind::ConstInt(i128::from(value)), LONG)
    }

    fn long(&mut self, op: BinOp, lhs: ValueId, rhs: ValueId) -> ValueId {
        self.push(binary(op, lhs, rhs), LONG)
    }

    fn test(&mut self, op: BinOp, lhs: ValueId, rhs: ValueId) -> ValueId {
        self.push(binary(op, lhs, rhs), HirType::Bool)
    }

    fn and(&mut self, lhs: ValueId, rhs: ValueId) -> ValueId {
        self.test(BinOp::BitAnd, lhs, rhs)
    }

    fn finish(&mut self, cond: ValueId, success: BlockId, fallback: BlockId) -> BlockId {
        let id = BlockId(u32::try_from(self.func.blocks.len()).expect("HIR block index"));
        self.func.blocks.push(Block {
            params: Vec::new(),
            ops: std::mem::take(&mut self.ops),
            terminator: branch(cond, success, fallback),
        });
        id
    }
}
