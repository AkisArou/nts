//! One refusal test for a run of string-building operations.
//!
//! Lowering tests each operation that could build a string past the
//! language's limit, right after it ([`super::string_limit`]). A refusal
//! carries, though: an operation handed the refused string where it only
//! measures it refuses in turn ([`super::string_limit::carries`]), so where
//! the refused string can only flow on into such operations, and nothing
//! anybody could see happens before a later test reads what they built, that
//! later test throws the same `RangeError` the earlier one would have, and
//! the earlier test goes.
//!
//! An earlier test stays where any path from it, before reaching a test of
//! what the refusal carried into, reaches
//!
//! - an operation with an effect, as the compiler's own facts say
//!   ([`super::string_limit::unobservable`]): node would have thrown before
//!   it, so a getter or a call stays after the throw;
//! - any other read of a value the refusal could have reached: a store, a call
//!   argument, a return, a length, an index, a comparison, a key. Each would
//!   see the refused string, which the program must never see;
//! - a loop's back edge. A refusal could then go around a loop that never
//!   ends, where node would have thrown. Stricter than the effects alone ask;
//! - the end of the function: a refusal that reaches no test is lost.
//!
//! One exception: a destination variant's answer is its caller's to test
//! ([`super::destinations`]), so in a variant a return of what the refusal
//! reached ends the path as a test does, and a variant's appends carry no test
//! at all. A call to a variant with a refused string as its caller's string
//! carries it too: the variant only appends to it, and has no effect a caller
//! could see.
//!
//! Another refusal test met on the way throws the same error, so its throwing
//! edge ends that path as well.
//!
//! A covering test, or another refusal met on the way, must also throw where
//! the earlier test would have ([`same_throw`]): to the same handler with the
//! same values, or out of the function. A handler sees the state its throw
//! carries, so a later test that throws to an inner `catch`'s outer one, or
//! with a local reassigned since, is a different answer, and the earlier test
//! stays. A value the refusal reached does not pass either: carried to a
//! handler, it is the refused string itself, where node's handler sees the
//! value from before the operation.

use rustc_hash::FxHashSet;

use super::string_limit::{Edge, same_throw, then_edge};
use super::{BlockId, Callee, Func, OpKind, Program, Terminator, ValueId};

/// How many blocks one test's search may visit before it keeps the test.
const BUDGET: usize = 256;

/// Drop each refusal test a later one covers, in every function of
/// `program`. `variants` names the destination variants. Returns how many
/// tests went.
pub(super) fn carry(program: &mut Program, variants: &FxHashSet<String>) -> usize {
    program
        .funcs
        .iter_mut()
        .map(|func| {
            let variant = variants.contains(&func.name);
            carry_in(func, variant, variants)
        })
        .sum()
}

/// [`carry`] for one function; `variant` when its answer is its caller's to
/// test.
fn carry_in(func: &mut Func, variant: bool, variants: &FxHashSet<String>) -> usize {
    let mut dropped = 0;
    loop {
        let mut changed = false;
        for at in (0..func.blocks.len()).rev() {
            let Some(tested) = test_at(func, at) else {
                continue;
            };
            let Some(throws) = then_edge(func, at) else {
                continue;
            };
            let search = Search {
                func,
                variant,
                variants,
                throws,
                visited: 0,
            };
            if !search.covered(at, tested) {
                continue;
            }
            drop_test(func, at);
            dropped += 1;
            changed = true;
        }
        if !changed {
            break;
        }
    }
    if dropped > 0 {
        super::dce::prune_unreachable(func);
    }
    dropped
}

/// The value block `at`'s terminator tests for refusal, if it does.
fn test_at(func: &Func, at: usize) -> Option<ValueId> {
    let Terminator::Branch { cond, .. } = &func.blocks[at].terminator else {
        return None;
    };
    super::string_limit::refused(func, func.value(*cond))
}

/// Replace block `at`'s refusal test with the way on, and drop the test.
fn drop_test(func: &mut Func, at: usize) {
    let Terminator::Branch {
        cond,
        else_target,
        else_args,
        ..
    } = std::mem::replace(&mut func.blocks[at].terminator, Terminator::Unreachable)
    else {
        return;
    };
    let refused = match &func.value(cond).kind {
        OpKind::Binary { rhs, .. } => Some(*rhs),
        _ => None,
    };
    func.blocks[at].terminator = Terminator::Jump {
        target: else_target,
        args: else_args,
    };
    let still_read = |func: &Func, value: ValueId| {
        func.blocks.iter().any(|block| {
            block
                .ops
                .iter()
                .any(|&op| super::operands_of(&func.value(op).kind).contains(&value))
                || super::operands_of_terminator(&block.terminator).contains(&value)
        })
    };
    func.blocks[at].ops.retain(|&op| op != cond);
    if let Some(refused) = refused
        && !still_read(func, refused)
    {
        func.blocks[at].ops.retain(|&op| op != refused);
    }
}

struct Search<'a> {
    func: &'a Func,
    variant: bool,
    variants: &'a FxHashSet<String>,
    /// Where the test being dropped throws: its then-edge.
    throws: Edge<'a>,
    visited: usize,
}

impl Search<'_> {
    /// Whether every path from block `at`'s way on carries `tested`'s refusal
    /// to a later test before anything could see it.
    fn covered(mut self, at: usize, tested: ValueId) -> bool {
        let Terminator::Branch {
            else_target,
            else_args,
            ..
        } = &self.func.blocks[at].terminator
        else {
            return false;
        };
        let mut reached = FxHashSet::default();
        reached.insert(tested);
        let mut path = vec![false; self.func.blocks.len()];
        path[at] = true;
        self.edge(*else_target, else_args, &reached, &mut path)
    }

    /// Follow an edge to `target` with `args`, the block parameters joining
    /// what the refusal reached where their argument did.
    fn edge(
        &mut self,
        target: BlockId,
        args: &[ValueId],
        reached: &FxHashSet<ValueId>,
        path: &mut [bool],
    ) -> bool {
        let mut reached = reached.clone();
        let params = &self.func.blocks[target.0 as usize].params;
        for (param, arg) in params.iter().zip(args) {
            if reached.contains(arg) {
                reached.insert(*param);
            }
        }
        self.block(target.0 as usize, reached, path)
    }

    fn block(&mut self, at: usize, mut reached: FxHashSet<ValueId>, path: &mut [bool]) -> bool {
        self.visited += 1;
        if self.visited > BUDGET || path[at] {
            return false;
        }
        let func = self.func;
        for &id in &func.blocks[at].ops {
            let op = func.value(id);
            if super::string_limit::refused(func, op).is_some() {
                continue;
            }
            let reads = super::operands_of(&op.kind)
                .iter()
                .any(|operand| reached.contains(operand));
            if reads {
                if !self.carries(id, &reached) {
                    return false;
                }
                reached.insert(id);
                continue;
            }
            if !super::string_limit::unobservable(op) {
                return false;
            }
        }
        path[at] = true;
        let covered = match &func.blocks[at].terminator {
            Terminator::Return(Some(value)) => self.variant && reached.contains(value),
            Terminator::Return(None) | Terminator::Unreachable | Terminator::FellThrough => false,
            Terminator::Jump { target, args } => self.edge(*target, args, &reached, path),
            Terminator::Branch {
                cond,
                then_target,
                then_args,
                else_target,
                else_args,
            } => {
                let thrown = Edge {
                    target: *then_target,
                    args: then_args,
                };
                match super::string_limit::refused(func, func.value(*cond)) {
                    // A later test covers this one where it throws the same
                    // error to the same place with the same state.
                    Some(tested) if reached.contains(&tested) => {
                        same_throw(func, self.throws, thrown)
                    }
                    // Another refusal throws the same error on its own edge, where
                    // that edge is this one's.
                    Some(_) => {
                        same_throw(func, self.throws, thrown)
                            && self.edge(*else_target, else_args, &reached, path)
                    }
                    None => {
                        self.edge(*then_target, then_args, &reached, path)
                            && self.edge(*else_target, else_args, &reached, path)
                    }
                }
            }
        };
        path[at] = false;
        covered
    }

    /// Whether operation `id`, which reads a value the refusal reached, only
    /// carries it on.
    fn carries(&self, id: ValueId, reached: &FxHashSet<ValueId>) -> bool {
        let op = self.func.value(id);
        if super::string_limit::carries(op, |value| reached.contains(&value)) {
            return true;
        }
        // A destination variant's string, the last argument, is only appended
        // to, and the variant has no other effect.
        match &op.kind {
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } if self.variants.contains(name) => args.split_last().is_some_and(|(into, rest)| {
                reached.contains(into) && !rest.iter().any(|arg| reached.contains(arg))
            }),
            _ => false,
        }
    }
}
