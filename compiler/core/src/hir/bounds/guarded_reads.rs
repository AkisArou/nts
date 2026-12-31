//! A previous checking read can prove a slot on every feasible path to a
//! write, even if a merge lost the fact before a later guard reestablishes
//! the conditions on those paths.

use rustc_hash::FxHashSet;

use super::{Access, Analysis, BinOp, BlockId, Facts, Func, HirType, OpKind, ValueId};
use crate::hir::{Terminator, loops, verify};

pub(super) struct Paths {
    incoming: Vec<Vec<(BlockId, Vec<ValueId>)>>,
    rank: Vec<usize>,
    dominators: Vec<Option<BlockId>>,
    definitions: Vec<Option<BlockId>>,
}

impl Paths {
    pub(super) fn of(func: &Func) -> Self {
        let reachable = verify::reachable_blocks(func);
        let mut rank = vec![usize::MAX; func.blocks.len()];
        let mut definitions = vec![None; func.values.len()];
        for (index, block) in verify::reverse_postorder(func).into_iter().enumerate() {
            rank[block.0 as usize] = index;
            let body = &func.blocks[block.0 as usize];
            for &id in body.params.iter().chain(&body.ops) {
                definitions[id.0 as usize] = Some(block);
            }
        }
        Self {
            incoming: loops::predecessors(func),
            rank,
            dominators: verify::dominators(func, &reachable),
            definitions,
        }
    }

    /// The caller has proved that this array cannot shrink. Retain the index
    /// and guards from this activation only: a back edge could execute a
    /// definition again and change the value named by its SSA id.
    pub(super) fn proves(&self, func: &Func, analysis: &Analysis, access: &Access) -> bool {
        if access.read_before {
            return true;
        }
        let mut pending = vec![access.at];
        let mut seen = FxHashSet::default();
        let mut witnessed = false;
        while let Some(at) = pending.pop() {
            if !seen.insert(at) {
                continue;
            }
            if seen.len() > 64 {
                return false;
            }
            match Self::read_in(func, access, at) {
                Earlier::Checked => {
                    witnessed = true;
                    continue;
                }
                Earlier::Definition => return false,
                Earlier::Incoming => {}
            }
            let mut possible = false;
            for &(from, _) in &self.incoming[at.0 as usize] {
                if self.rank[from.0 as usize] >= self.rank[at.0 as usize] {
                    return false;
                }
                if self.feasible(func, analysis, access.at, from, at) {
                    possible = true;
                    pending.push(from);
                }
            }
            if !possible {
                return false;
            }
        }
        witnessed
    }

    fn read_in(func: &Func, access: &Access, at: BlockId) -> Earlier {
        let body = &func.blocks[at.0 as usize];
        let end = if at == access.at {
            body.ops
                .iter()
                .position(|&id| id == access.value)
                .expect("placed array store")
        } else {
            body.ops.len()
        };
        for &id in body.ops[..end].iter().rev() {
            let op = func.value(id);
            if let OpKind::ArrayGet {
                array,
                index,
                checked: true,
            } = op.kind
                && array == access.array
                && index == access.index
                && crate::hir::may_stop(op)
                && !super::answers_undefined_out_of_range(func, array, &op.ty)
            {
                return Earlier::Checked;
            }
            if [access.array, access.index].contains(&id) {
                return Earlier::Definition;
            }
        }
        if body.params.contains(&access.index) || body.params.contains(&access.array) {
            return Earlier::Definition;
        }
        Earlier::Incoming
    }

    fn feasible(
        &self,
        func: &Func,
        analysis: &Analysis,
        store: BlockId,
        from: BlockId,
        to: BlockId,
    ) -> bool {
        let Terminator::Branch {
            cond,
            then_target,
            else_target,
            ..
        } = func.blocks[from.0 as usize].terminator
        else {
            return true;
        };
        if then_target == else_target {
            return true;
        }
        let OpKind::Binary { op, lhs, rhs } = func.value(cond).kind else {
            return true;
        };
        if [lhs, rhs].iter().any(|&value| {
            !matches!(
                func.value(value).ty,
                HirType::Int {
                    bits: 8 | 16 | 32,
                    ..
                } | HirType::Float { .. }
            ) || !self.dominates(value, store)
        }) {
            return true;
        }
        let left = analysis.get_at(store, lhs);
        let right = analysis.get_at(store, rhs);
        comparison(op, left, right).is_none_or(|answer| answer == (then_target == to))
    }

    fn dominates(&self, value: ValueId, mut at: BlockId) -> bool {
        let Some(definition) = self.definitions[value.0 as usize] else {
            return false;
        };
        loop {
            if definition == at {
                return true;
            }
            let Some(parent) = self.dominators[at.0 as usize] else {
                return false;
            };
            if parent == at {
                return false;
            }
            at = parent;
        }
    }
}

enum Earlier {
    Checked,
    Definition,
    Incoming,
}

fn comparison(op: BinOp, left: Facts, right: Facts) -> Option<bool> {
    if left.is_bottom() || right.is_bottom() || left.maybe_nan || right.maybe_nan {
        return None;
    }
    let (a, b, inclusive) = match op {
        BinOp::Lt => (left, right, false),
        BinOp::Le => (left, right, true),
        BinOp::Gt => (right, left, false),
        BinOp::Ge => (right, left, true),
        _ => return None,
    };
    let (always, never) = if inclusive {
        (a.hi <= b.lo, a.lo > b.hi)
    } else {
        (a.hi < b.lo, a.lo >= b.hi)
    };
    if always {
        Some(true)
    } else if never {
        Some(false)
    } else {
        None
    }
}
