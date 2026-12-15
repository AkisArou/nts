//! Reachability from literal arguments of a resolved HIR call.

use crate::hir::{BinOp, Block, BlockId, HirType, Op, OpKind, Terminator, UnOp, ValueId, tags};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Literal {
    Null,
    Undefined,
    Boolean(bool),
    TypeofName(tags::TagTest),
}

impl Literal {
    fn truthy(self) -> bool {
        matches!(self, Self::Boolean(true) | Self::TypeofName(_))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fact {
    Pending,
    Exact(Literal),
    Unknown,
}

impl Fact {
    fn join(&mut self, incoming: Self) -> bool {
        let joined = match (*self, incoming) {
            (Self::Pending, incoming) => incoming,
            (previous, Self::Pending) => previous,
            (previous, incoming) if previous == incoming => previous,
            _ => Self::Unknown,
        };
        let changed = *self != joined;
        *self = joined;
        changed
    }

    fn exact(self) -> Option<Literal> {
        match self {
            Self::Exact(literal) => Some(literal),
            Self::Unknown | Self::Pending => None,
        }
    }
}

pub(super) struct Reachable {
    blocks: Vec<bool>,
    facts: Vec<Fact>,
}

impl Reachable {
    pub(super) fn analyze(values: &[Op], blocks: &[Block], arguments: &[Option<Literal>]) -> Self {
        let mut state = Self {
            blocks: vec![false; blocks.len()],
            facts: vec![Fact::Pending; values.len()],
        };
        // At entry only the placed call's literal arguments are facts.
        // Discover edges and join their SSA arguments to a fixed point before
        // asking which blocks contribute writes. A backedge can widen a fact
        // and make the other arm reachable on a later iteration.
        state.blocks[0] = true;
        let mut changed = true;
        while changed {
            changed = false;
            for (index, block) in blocks.iter().enumerate() {
                if !state.blocks[index] {
                    continue;
                }
                for &value in &block.ops {
                    let op = &values[value.0 as usize];
                    let input = |value: ValueId| state.facts[value.0 as usize];
                    let fact = match op.kind {
                        OpKind::Param(index) => arguments
                            .get(index as usize)
                            .copied()
                            .flatten()
                            .map_or(Fact::Unknown, Fact::Exact),
                        OpKind::BlockParam(_) => continue,
                        OpKind::ConstNull => Fact::Exact(Literal::Null),
                        OpKind::ConstUndefined => Fact::Exact(Literal::Undefined),
                        OpKind::ConstBool(value) => Fact::Exact(Literal::Boolean(value)),
                        // A nullable reference's typeof arms place their
                        // spellings as string constants and join them in SSA.
                        OpKind::ConstString(ref value) => value
                            .as_utf8()
                            .and_then(tags::of_spelling)
                            .map_or(Fact::Unknown, |name| Fact::Exact(Literal::TypeofName(name))),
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
                                let ty = &values[lhs.0 as usize].ty;
                                let equal = left == right
                                    || matches!(ty, HirType::Managed(_))
                                        && matches!(left, Literal::Null | Literal::Undefined)
                                        && matches!(right, Literal::Null | Literal::Undefined);
                                Fact::Exact(Literal::Boolean(equal == (bin == BinOp::Eq)))
                            }
                            _ => Fact::Unknown,
                        },
                        _ => Fact::Unknown,
                    };
                    changed |= state.facts[value.0 as usize].join(fact);
                    if let OpKind::Await {
                        rejects_to: Some(rejection),
                        ..
                    } = &op.kind
                    {
                        changed |= state.edge(
                            blocks,
                            rejection.handler,
                            &rejection.args,
                            Some(rejection.reason_at),
                        );
                    }
                }
                changed |= state.follow_terminator(blocks, &block.terminator);
            }
        }
        // A missing producer is no proof of dead control. This also covers
        // an incomplete probe before source cuts and ordinary CFG cleanup.
        if blocks.iter().enumerate().any(|(index, block)| {
            state.blocks[index]
                && matches!(&block.terminator, Terminator::Branch { cond, .. }
                if state.facts[cond.0 as usize] == Fact::Pending)
        }) {
            state.blocks.fill(true);
            state.facts.fill(Fact::Unknown);
        }
        state
    }

    fn follow_terminator(&mut self, blocks: &[Block], terminator: &Terminator) -> bool {
        match terminator {
            Terminator::Jump { target, args } => self.edge(blocks, *target, args, None),
            Terminator::Branch {
                cond,
                then_target,
                then_args,
                else_target,
                else_args,
            } => {
                let mut changed = false;
                let fact = self.facts[cond.0 as usize];
                if !matches!(fact, Fact::Exact(Literal::Boolean(false)) | Fact::Pending) {
                    changed |= self.edge(blocks, *then_target, then_args, None);
                }
                if !matches!(fact, Fact::Exact(Literal::Boolean(true)) | Fact::Pending) {
                    changed |= self.edge(blocks, *else_target, else_args, None);
                }
                changed
            }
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

    pub(super) fn value(&self, value: ValueId) -> Option<Literal> {
        self.facts[value.0 as usize].exact()
    }
}
