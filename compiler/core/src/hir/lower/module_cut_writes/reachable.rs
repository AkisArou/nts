//! Reachability from literal arguments of a resolved HIR call.

use crate::hir::{BinOp, Block, BlockId, Op, OpKind, Terminator, UnOp, ValueId};

use super::{promises::Promises, source_facts::Literal};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fact {
    Pending,
    Exact(Literal),
    Primitive,
    Unknown,
}

impl Fact {
    pub(super) fn join(&mut self, incoming: Self) -> bool {
        let joined = match (*self, incoming) {
            (Self::Pending, incoming) => incoming,
            (previous, Self::Pending) => previous,
            (previous, incoming) if previous == incoming => previous,
            (Self::Exact(_) | Self::Primitive, Self::Exact(_) | Self::Primitive) => Self::Primitive,
            _ => Self::Unknown,
        };
        let changed = *self != joined;
        *self = joined;
        changed
    }

    fn may_be_thenable(self, pending_is_unknown: bool) -> bool {
        self == Self::Unknown || (self == Self::Pending && pending_is_unknown)
    }
}

pub(super) struct Reachable {
    blocks: Vec<bool>,
    facts: Vec<Fact>,
    stop_at: Option<BlockId>,
}

impl Reachable {
    pub(super) fn analyze(
        values: &[Op],
        blocks: &[Block],
        arguments: &[Fact],
        promises: &Promises,
        stop_at: Option<BlockId>,
    ) -> Self {
        let mut state = Self {
            blocks: vec![false; blocks.len()],
            facts: vec![Fact::Pending; values.len()],
            stop_at,
        };
        // At entry only the placed call's literal arguments are facts.
        // Discover edges and join their SSA arguments to a fixed point before
        // asking which blocks contribute writes. A backedge can widen a fact
        // and make the other arm reachable on a later iteration.
        state.blocks[0] = true;
        let mut pending_is_unknown = false;
        loop {
            let mut changed = false;
            for (index, block) in blocks.iter().enumerate() {
                if !state.blocks[index] {
                    continue;
                }
                for &value in &block.ops {
                    let op = &values[value.0 as usize];
                    let fact = state.operation(values, op, arguments);
                    changed |= state.facts[value.0 as usize].join(fact);
                    if let OpKind::Await {
                        rejects_to: Some(rejection),
                        promise,
                    } = &op.kind
                        && promises.may_reject(*promise, |payload| {
                            state.facts[payload.0 as usize].may_be_thenable(pending_is_unknown)
                        })
                    {
                        changed |= state.edge(
                            blocks,
                            rejection.handler,
                            &rejection.args,
                            Some(rejection.reason_at),
                        );
                    }
                }
                changed |= state.follow_terminator(blocks, &block.terminator, pending_is_unknown);
            }
            if !changed && pending_is_unknown {
                break;
            }
            // An incomplete probe can leave a branch condition or promise
            // resolution without a producer. Visit those possible edges once
            // known facts stop changing, then propagate any new block inputs.
            pending_is_unknown = !changed;
        }
        state
    }

    fn operation(&self, values: &[Op], op: &Op, arguments: &[Fact]) -> Fact {
        let input = |value: ValueId| self.facts[value.0 as usize];
        match op.kind {
            OpKind::Param(index) => arguments
                .get(index as usize)
                .copied()
                .unwrap_or(Fact::Unknown),
            OpKind::BlockParam(_) => Fact::Pending,
            OpKind::Erase { value, .. } => match input(value) {
                Fact::Exact(value) => Fact::Exact(Literal::Truthiness(value.truthy())),
                other => other,
            },
            OpKind::Unary {
                op: UnOp::Truthy | UnOp::Not,
                operand,
            } => match input(operand) {
                Fact::Exact(value) => Fact::Exact(Literal::Boolean(
                    value.truthy()
                        == matches!(
                            op.kind,
                            OpKind::Unary {
                                op: UnOp::Truthy,
                                ..
                            }
                        ),
                )),
                other => other,
            },
            OpKind::Binary {
                op: bin @ (BinOp::Eq | BinOp::Ne),
                lhs,
                rhs,
            } => match (input(lhs), input(rhs)) {
                (Fact::Pending, _) | (_, Fact::Pending) => Fact::Pending,
                (Fact::Exact(left), Fact::Exact(right))
                    if values[lhs.0 as usize].ty == values[rhs.0 as usize].ty =>
                {
                    left.equal(right, &values[lhs.0 as usize].ty)
                        .map_or(Fact::Unknown, |equal| {
                            Fact::Exact(Literal::Boolean(equal == (bin == BinOp::Eq)))
                        })
                }
                _ => Fact::Unknown,
            },
            _ => Literal::of(op).map_or(Fact::Unknown, Fact::Exact),
        }
    }

    fn follow_terminator(
        &mut self,
        blocks: &[Block],
        terminator: &Terminator,
        pending_is_unknown: bool,
    ) -> bool {
        match terminator {
            Terminator::Jump { target, args } => self.edge(blocks, *target, args, None),
            Terminator::Branch {
                cond,
                then_target,
                then_args,
                else_target,
                else_args,
            } => match self.facts[cond.0 as usize] {
                Fact::Exact(value) if value.truthy() => {
                    self.edge(blocks, *then_target, then_args, None)
                }
                Fact::Exact(_) => self.edge(blocks, *else_target, else_args, None),
                Fact::Pending if !pending_is_unknown => false,
                Fact::Primitive | Fact::Unknown | Fact::Pending => {
                    self.edge(blocks, *then_target, then_args, None)
                        | self.edge(blocks, *else_target, else_args, None)
                }
            },
            Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => false,
        }
    }

    fn edge(
        &mut self,
        blocks: &[Block],
        target: BlockId,
        args: &[ValueId],
        unknown: Option<usize>,
    ) -> bool {
        if self.stop_at == Some(target) {
            return false;
        }
        let target = target.0 as usize;
        let mut changed = !std::mem::replace(&mut self.blocks[target], true);
        for (index, (&param, &arg)) in blocks[target].params.iter().zip(args).enumerate() {
            let input = if Some(index) == unknown {
                Fact::Unknown
            } else {
                self.facts[arg.0 as usize]
            };
            changed |= self.facts[param.0 as usize].join(input);
        }
        changed
    }

    pub(super) fn placed<'a>(&'a self, blocks: &'a [Block]) -> impl Iterator<Item = ValueId> + 'a {
        self.blocks
            .iter()
            .zip(blocks)
            .filter(|(live, _)| **live)
            .flat_map(|(_, block)| block.ops.iter().copied())
    }

    pub(super) fn value(&self, value: ValueId) -> Fact {
        match self.facts[value.0 as usize] {
            Fact::Pending => Fact::Unknown,
            fact => fact,
        }
    }

    pub(super) fn reaches(&self, block: BlockId) -> bool {
        self.blocks[block.0 as usize]
    }
}
