//! Whether a length read earlier is still at most the array's length.
//!
//! A guard proves an index below the length *it compared with*, and that
//! length may have been read long before:
//!
//! ```text
//! const n = xs.length;
//! for (let i = 0; i < n; i++) { total += xs[i]; xs.pop(); }
//! ```
//!
//! Every iteration's guard holds and half of its reads are past the end. A walk
//! over an array with a callback is that loop, since it visits as many elements
//! as the array had when it started. So a length bounds an index at the top of
//! a block only where nothing on any path from the read of it may have made the
//! array shorter ([`SlotEffects::shortened`]), or moved the buffer of a view.
//! What makes one longer changes nothing: the old length is still in range.
//! Neither does shortening an array that cannot be this one: `filter` empties
//! the result it has just allocated before it walks its receiver.

use std::cell::{OnceCell, RefCell};

use rustc_hash::{FxHashMap, FxHashSet};

use super::bounds::{ProgramLengths, may_move_a_length};
use super::slot_effects::Shortened;
use super::{BlockId, Func, HirType, ManagedType, OpKind, ValueId, verify};

/// The lengths one function reads, and where each has gone stale.
///
/// Every question hands in the function, whose `checked` flags its caller
/// clears between two of them: that moves no length, so what is kept here
/// stays true.
pub(super) struct StaleLengths<'a> {
    lengths: &'a ProgramLengths,
    /// Where each operation that a block holds is.
    places: OnceCell<FxHashMap<ValueId, (usize, usize)>>,
    /// Per block, in order, the operations that may move a length.
    moves: OnceCell<Vec<Moves>>,
    dominators: OnceCell<Vec<Option<BlockId>>>,
    stale: RefCell<FxHashMap<(ValueId, ValueId), FxHashSet<usize>>>,
}

#[derive(Default)]
struct Moves {
    /// With the one array it shortens, or `None` for one that may shorten any.
    arrays: Vec<(usize, Option<ValueId>)>,
    /// The last that may move a view's buffer.
    view: Option<usize>,
}

impl<'a> StaleLengths<'a> {
    pub(super) fn of(lengths: &'a ProgramLengths) -> Self {
        Self {
            lengths,
            places: OnceCell::new(),
            moves: OnceCell::new(),
            dominators: OnceCell::new(),
            stale: RefCell::default(),
        }
    }

    /// Whether `length`, which was read of `array`, still bounds it at the top
    /// of `block`.
    pub(super) fn holds(
        &self,
        func: &Func,
        block: BlockId,
        length: ValueId,
        array: ValueId,
    ) -> bool {
        let view = match &func.value(array).ty {
            // A string keeps its length.
            HirType::Managed(ManagedType::String) => return true,
            HirType::Managed(ManagedType::View(_) | ManagedType::AnyView) => true,
            _ => false,
        };
        let never = if view {
            self.lengths.views_hold
        } else {
            !self.lengths.effects.shortens_anywhere()
        };
        if never {
            return true;
        }
        !self
            .stale
            .borrow_mut()
            .entry((length, array))
            .or_insert_with(|| self.stale_blocks(func, length, (!view).then_some(array)))
            .contains(&(block.0 as usize))
    }

    /// The blocks some path reaches from the read of `length` past an
    /// operation that may have moved it, without reading it again. `array` is
    /// what it is the length of, or `None` for a view.
    fn stale_blocks(
        &self,
        func: &Func,
        length: ValueId,
        array: Option<ValueId>,
    ) -> FxHashSet<usize> {
        let mut stale = FxHashSet::default();
        let Some(&(home, at)) = self.places(func).get(&length) else {
            // A length no block reads was removed with its block.
            return stale;
        };
        // The value the length was read of, which is the array as it was then.
        let array = match func.value(length).kind {
            OpKind::Length(read) => array.and(Some(read)),
            _ => array,
        };
        let last_move = |block: usize| {
            let moves = &self.moves(func)[block];
            let Some(array) = array else {
                return moves.view;
            };
            moves
                .arrays
                .iter()
                .rev()
                .find(|(_, shortened)| {
                    shortened.is_none_or(|shortened| self.may_be_one(func, array, shortened))
                })
                .map(|&(at, _)| at)
        };
        let mut current = FxHashSet::default();
        let mut work = Vec::new();
        let moved = last_move(home).is_some_and(|last| last > at);
        leave(func, home, moved, &mut work);
        while let Some((block, moved)) = work.pop() {
            // A stale arrival covers a current one, and the read itself makes
            // the length current again.
            let seen = if moved {
                !stale.insert(block)
            } else {
                stale.contains(&block) || !current.insert(block)
            };
            if seen || block == home {
                continue;
            }
            leave(func, block, moved || last_move(block).is_some(), &mut work);
        }
        stale
    }

    /// Whether `shortened` may be the array `array` was when its length was
    /// read. One allocated in this function after `array` was a value is not:
    /// nothing named it before.
    fn may_be_one(&self, func: &Func, array: ValueId, shortened: ValueId) -> bool {
        let allocated = |value: ValueId| matches!(func.value(value).kind, OpKind::ArrayNew { .. });
        array == shortened
            || !(allocated(shortened)
                && (allocated(array) || self.defined_before(func, array, shortened)))
    }

    /// Whether every path to `second` passes `first`.
    fn defined_before(&self, func: &Func, first: ValueId, second: ValueId) -> bool {
        let places = self.places(func);
        let (Some(&(above, at)), Some(&(below, then))) = (places.get(&first), places.get(&second))
        else {
            return false;
        };
        if above == below {
            return at < then;
        }
        let dominators = self.dominators.get_or_init(|| {
            verify::dominators_with_rejections(func, &verify::reachable_blocks(func))
        });
        let mut block = dominators[below];
        while let Some(over) = block {
            if over.0 as usize == above {
                return true;
            }
            block = dominators[over.0 as usize];
        }
        false
    }

    /// The block and position of every value: a block's parameters come before
    /// its operations.
    fn places(&self, func: &Func) -> &FxHashMap<ValueId, (usize, usize)> {
        self.places.get_or_init(|| {
            func.blocks
                .iter()
                .enumerate()
                .flat_map(|(block, held)| {
                    held.params
                        .iter()
                        .chain(&held.ops)
                        .enumerate()
                        .map(move |(at, &value)| (value, (block, at)))
                })
                .collect()
        })
    }

    fn moves(&self, func: &Func) -> &[Moves] {
        self.moves.get_or_init(|| {
            func.blocks
                .iter()
                .map(|block| {
                    let mut moves = Moves::default();
                    for (at, &op) in block.params.iter().chain(&block.ops).enumerate() {
                        match self.lengths.effects.shortened(func, op) {
                            Shortened::Nothing => {}
                            Shortened::Array(array) => moves.arrays.push((at, Some(array))),
                            Shortened::Any => moves.arrays.push((at, None)),
                        }
                        if may_move_a_length(&func.value(op).kind) {
                            moves.view = Some(at);
                        }
                    }
                    moves
                })
                .collect()
        })
    }
}

/// Every way out of a block, with whether the length has moved by then.
fn leave(func: &Func, block: usize, moved: bool, work: &mut Vec<(usize, bool)>) {
    let block = &func.blocks[block];
    work.extend(
        block
            .terminator
            .successors()
            .into_iter()
            .map(|target| (target.0 as usize, moved)),
    );
    // A rejection arrives after whatever ran while the function waited.
    for op in &block.ops {
        if let OpKind::Await {
            rejects_to: Some(rejection),
            ..
        } = &func.value(*op).kind
        {
            work.push((rejection.handler.0 as usize, true));
        }
    }
}
