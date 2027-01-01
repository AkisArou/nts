//! Whether an indexed store may write past an array's end and leave the slots
//! between unwritten.
//!
//! A slot of a `string[]` or a `number[]` has no way to say it is missing, so an
//! `any[]` is only built as one where no store leaves such a gap. A store leaves
//! none where the array is already as long as its index, which holds of an index
//! that is
//!
//! - no more than the length the array was made with, and the elements pushed
//!   on every way here,
//! - one past an index that a store on every way here has written, or
//! - a count, each of whose values is one of these: `n` in `a[n++] = x`, whether
//!   or not every time round steps it,
//!
//! as long as nothing makes the array shorter on the way to the store.
//! [`bounds::indexed_store_may_make_holes`] answers for the rest: an index a
//! length or a guard proves.
//!
//! [`bounds::indexed_store_may_make_holes`]: super::super::bounds::indexed_store_may_make_holes

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::array_helpers::{self, ArrayOp};
use super::super::bounds::{indexed_store_may_make_holes, may_move_a_length};
use super::super::{BinOp, BlockId, Callee, Func, OpKind, Terminator, ValueId, loops, verify};

/// Whether some store into an array of `of` may leave a gap in it.
pub(super) fn may_leave_one(func: &Func, of: impl Fn(ValueId) -> bool) -> bool {
    let mut places = None;
    indexed_store_may_make_holes(func, |store, array| {
        of(array)
            && !places
                .get_or_insert_with(|| Places::of(func))
                .fills(store, array)
    })
}

/// A block, and a position among its operations. A block's parameters are before
/// its first operation.
#[derive(Clone, Copy)]
struct At {
    block: usize,
    op: Option<usize>,
}

/// One `array[index] = ...`.
struct Store {
    at: At,
    array: ValueId,
    index: ValueId,
}

/// Where a function's values and stores are, found once for all of its stores.
struct Places<'a, D> {
    func: &'a Func,
    dominates: D,
    ops: FxHashMap<ValueId, At>,
    /// The block each block parameter is of, and which it is.
    params: FxHashMap<ValueId, (usize, usize)>,
    /// The edges into each block: the block it is from, and what it passes.
    edges: Vec<Vec<(usize, &'a [ValueId])>>,
    stores: Vec<Store>,
    /// Each element put at an end of an array, and the array.
    pushes: Vec<(At, ValueId)>,
}

impl<'a> Places<'a, ()> {
    fn of(func: &'a Func) -> Places<'a, impl Fn(BlockId, BlockId) -> bool> {
        let mut places = Places {
            func,
            dominates: loops::dominance(func),
            ops: FxHashMap::default(),
            params: FxHashMap::default(),
            edges: vec![Vec::new(); func.blocks.len()],
            stores: Vec::new(),
            pushes: Vec::new(),
        };
        for (block, it) in func.blocks.iter().enumerate() {
            let params = it.params.iter().enumerate();
            places
                .params
                .extend(params.map(|(at, &param)| (param, (block, at))));
            let ops = it.ops.iter().enumerate();
            places.ops.extend(ops.map(|(op, &id)| {
                (
                    id,
                    At {
                        block,
                        op: Some(op),
                    },
                )
            }));
            match &it.terminator {
                Terminator::Jump { target, args } => {
                    places.edges[target.0 as usize].push((block, args));
                }
                Terminator::Branch {
                    then_target,
                    then_args,
                    else_target,
                    else_args,
                    ..
                } => {
                    places.edges[then_target.0 as usize].push((block, then_args));
                    places.edges[else_target.0 as usize].push((block, else_args));
                }
                Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => {}
            }
        }
        for &id in func.blocks.iter().flat_map(|block| &block.ops) {
            let (at, kind) = (places.ops[&id], &func.value(id).kind);
            if let OpKind::ArraySet { array, index, .. } = *kind {
                let store = Store {
                    at,
                    array: places.settled(array),
                    index: places.settled(index),
                };
                places.stores.push(store);
            } else if let Some(array) = pushed_onto(kind) {
                places.pushes.push((at, places.settled(array)));
            }
        }
        places
    }
}

impl<D: Fn(BlockId, BlockId) -> bool> Places<'_, D> {
    /// Whether the store is into the slots `array` has, or the one after them.
    fn fills(&self, store: ValueId, array: ValueId) -> bool {
        let (OpKind::ArraySet { index, .. }, Some(&at)) =
            (&self.func.value(store).kind, self.ops.get(&store))
        else {
            return false;
        };
        let array = self.settled(array);
        self.no_longer_than(array, *index, at) && !self.may_have_shrunk(array, at)
    }

    /// Whether `count` is no more than the length `array` has had by `at`.
    fn no_longer_than(&self, array: ValueId, count: ValueId, at: At) -> bool {
        let Some(made) = self.found(array) else {
            return false;
        };
        let mut asked = FxHashSet::default();
        let mut waiting = vec![(count, at)];
        while let Some((count, at)) = waiting.pop() {
            let count = self.settled(count);
            if self.within_what_was_put(array, count, at) || self.follows_a_store(array, count, at)
            {
                continue;
            }
            // A count from before the array was made is of another one: the
            // last time round's, where a loop makes it.
            let Some(&(block, param)) = self.params.get(&count) else {
                return false;
            };
            let entered = &self.edges[block];
            if entered.is_empty() || block == made.block || !self.over(made, At { block, op: None })
            {
                return false;
            }
            if asked.insert(count) {
                waiting.extend(entered.iter().map(|&(from, passed)| {
                    let end = At {
                        block: from,
                        op: Some(self.func.blocks[from].ops.len()),
                    };
                    (passed[param], end)
                }));
            }
        }
        true
    }

    /// Whether `count` is no more than what the array was made with and what has
    /// been pushed on every way to `at`.
    fn within_what_was_put(&self, array: ValueId, count: ValueId, at: At) -> bool {
        let Some(count) = self.constant(count) else {
            return false;
        };
        let made = match self.func.value(array).kind {
            OpKind::ArrayNew { length, .. } => self.constant(length).unwrap_or(0.0),
            _ => 0.0,
        };
        let onto = self.pushes.iter().filter(|(_, onto)| *onto == array);
        let pushed = onto.filter(|(push, _)| self.over(*push, at));
        #[expect(
            clippy::cast_precision_loss,
            reason = "a function has no 2^53 operations"
        )]
        let length = made + pushed.count() as f64;
        (0.0..=length).contains(&count)
    }

    /// Whether every way to `at`, where `count` is known, writes the slot before
    /// it. That is this array's slot and this `count`'s: what dominates a place
    /// has run again since anything it is made from did.
    fn follows_a_store(&self, array: ValueId, count: ValueId, at: At) -> bool {
        let before = self.constant(count).map(|count| count - 1.0);
        let slot = match self.func.value(count).kind {
            OpKind::Binary {
                op: BinOp::Add,
                lhs,
                rhs,
            } if self.constant(rhs) == Some(1.0) => Some(self.settled(lhs)),
            _ => None,
        };
        self.stores.iter().any(|store| {
            store.array == array
                && (Some(store.index) == slot
                    || before.is_some() && self.constant(store.index) == before)
                && self.over(store.at, at)
        })
    }

    /// Whether something may have made the array shorter since it was made and
    /// before the store at `at`: nothing has where only stores and pushes have had
    /// it by then, or where nothing by then moves any array's length.
    fn may_have_shrunk(&self, array: ValueId, at: At) -> bool {
        let made = self.ops.get(&array).copied();
        let before = self.ways_to(at.block, made.map(|made| made.block));
        let earlier = |block: usize, op: usize| {
            before.contains(&block) || block == at.block && Some(op) < at.op
        };
        let had = made.is_none()
            || self.func.blocks.iter().enumerate().any(|(block, it)| {
                let ops = it.ops.iter().map(|&id| &self.func.value(id).kind);
                ops.enumerate().any(|(op, kind)| {
                    earlier(block, op)
                        && !keeps(kind, array)
                        && verify::reads(kind).to_vec().contains(&array)
                }) || earlier(block, it.ops.len())
                    && verify::terminator_operands(&it.terminator).contains(&array)
            });
        had && self.func.blocks.iter().enumerate().any(|(block, it)| {
            let mut ops = it.ops.iter().enumerate();
            ops.any(|(op, &id)| earlier(block, op) && may_move_a_length(&self.func.value(id).kind))
        })
    }

    /// The blocks from whose end control reaches `block` without passing the one
    /// that makes the array, which would be another one.
    fn ways_to(&self, block: usize, made: Option<usize>) -> FxHashSet<usize> {
        let mut found = FxHashSet::default();
        let mut waiting = vec![block];
        while let Some(block) = waiting.pop() {
            if Some(block) != made {
                let from = self.edges[block].iter().map(|&(from, _)| from);
                waiting.extend(from.filter(|&from| found.insert(from)));
            }
        }
        found
    }

    fn found(&self, value: ValueId) -> Option<At> {
        self.ops.get(&value).copied().or_else(|| {
            let &(block, _) = self.params.get(&value)?;
            Some(At { block, op: None })
        })
    }

    /// Whether every way to `under` passes `over`.
    fn over(&self, over: At, under: At) -> bool {
        if over.block == under.block {
            return over.op < under.op;
        }
        let block = |at: At| BlockId(u32::try_from(at.block).unwrap_or(u32::MAX));
        (self.dominates)(block(over), block(under))
    }

    fn constant(&self, value: ValueId) -> Option<f64> {
        let value = match self.func.value(self.settled(value)).kind {
            OpKind::ConstFloat(value) => value,
            #[expect(clippy::cast_precision_loss, reason = "an index past 2^53 is no slot")]
            OpKind::ConstInt(value) => value as f64,
            _ => return None,
        };
        (value.fract() == 0.0).then_some(value)
    }

    /// `value`, or what every edge passes for it where it is a block's parameter
    /// that is always one other value.
    fn settled(&self, mut value: ValueId) -> ValueId {
        for _ in 0..8 {
            let Some(&(block, at)) = self.params.get(&value) else {
                return value;
            };
            let edges = self.edges[block].iter().map(|(_, passed)| passed[at]);
            let mut passed = edges.filter(|&other| other != value);
            match passed.next() {
                Some(first) if passed.all(|other| other == first) => {
                    value = first;
                }
                _ => return value,
            }
        }
        value
    }
}

/// The array `kind` puts one element more in.
fn pushed_onto(kind: &OpKind) -> Option<ValueId> {
    match kind {
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } if matches!(
            array_helpers::operation(name),
            Some((ArrayOp::Push | ArrayOp::Unshift, _))
        ) =>
        {
            args.first().copied()
        }
        _ => None,
    }
}

/// Whether `kind` has the array and makes it no shorter.
fn keeps(kind: &OpKind, array: ValueId) -> bool {
    if pushed_onto(kind) == Some(array) {
        let read = verify::reads(kind).to_vec();
        return read.iter().filter(|&&value| value == array).count() == 1;
    }
    match *kind {
        OpKind::ArraySet {
            array: into, value, ..
        } => into == array && value != array,
        OpKind::ArrayGet { .. } | OpKind::Length(_) | OpKind::Retain(_) | OpKind::Release(_) => {
            true
        }
        _ => false,
    }
}
