//! What a value is read for after its count moved into a container.
//!
//! A value holds one count, and storing it can hand that count to the slot:
//! `const items = [item]` counts nothing. Reads of `item` further down then
//! lean on the slot. They are good only while the slot still holds the value
//! and something still holds the slot's container. `items[0] = other` ends the
//! first, and with it the object, whoever writes it: this function, a callee
//! handed the array, another name for the array.
//!
//! **So a count moves only where nothing after the move needs it, or where the
//! slot provably keeps the value for whatever does.** Anywhere else the store
//! takes a count of its own, and the value's is given back after its last read
//! (`rc::last_use`). Three facts decide, read once per block:
//!
//! - **The last read** of the value or of anything leaning on it: a borrowed
//!   field of it, a view, a value whose count moved into it. It is the walk a
//!   release's placement uses ([`Leaning`]), so what keeps a release waiting
//!   is what keeps a count from leaving.
//! - **What may write the slot** before that read, by the slot's storage and
//!   through calls, as a take asks it ([`super::super::slot_effects`]). A store
//!   over a zero replaces nothing, and no call writes a `readonly` slot, which
//!   every closure's captures are. A load that takes a slot's count ends it too.
//! - **What holds the container** ([`MovedSlots::held`]). A count of this
//!   frame's own does: its release waits for the same last read. A container
//!   that itself moved, or was itself loaded out of something, is good only
//!   while *its* slot is, so the question repeats there.
//!
//! **A release can write a slot where it can run program code**, which is in a
//! program that counts foreign handles. There only a `readonly` slot keeps a
//! value.
//!
//! A count handed to a *call* goes to a container nothing here can name, which
//! may be gone by the time the call returns. That one moves only where nothing
//! leaning on the value is read again ([`MovedSlots::read_after`]).

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::rc::last_use::{self, Holding, Leaning};
use super::super::slot_effects::{Key, Reach};
use super::super::{
    BlockId, Callee, Func, HirType, Layout, ManagedType, OpKind, Terminator, ValueId,
};
use super::{HelperEffect, Map, Ownership, Summaries, liveness};

/// Slot questions one block may ask: a write in a window, or a step to the
/// container's own container. Past it every store read after takes a count.
const BUDGET: usize = 1 << 18;

/// Where a value's count went.
#[derive(Clone, Copy)]
enum Moved {
    /// Into a slot of this container.
    Into(ValueId, Slot),
    /// Into a module binding.
    Global(u32),
    /// Into another name for the same object.
    Name(ValueId),
}

/// A slot, by its storage.
#[derive(Clone, Copy)]
struct Slot {
    key: Key,
    /// `readonly`, which no call can write.
    settled: bool,
}

/// The part of a block a slot has to survive: the operations after `after`,
/// up to and including `last`.
#[derive(Clone, Copy)]
struct Window {
    after: usize,
    last: usize,
}

/// What one block reads after each move, and what may change a slot there.
struct Reads {
    /// The last operation that reads each value or anything leaning on it: the
    /// block's length where the terminator does, and `usize::MAX` where it is
    /// read past the block.
    last: FxHashMap<ValueId, usize>,
    /// The operations that may write a slot something holds, or take the
    /// count out of one, in order.
    writes: Vec<usize>,
}

/// The counts one block has moved, and the questions about the next.
pub(in crate::hir) struct MovedSlots<'a> {
    summaries: &'a Summaries,
    layouts: &'a [Layout],
    map: &'a Map,
    live: &'a liveness::Liveness,
    arriving: &'a FxHashMap<ValueId, Vec<ValueId>>,
    at: BlockId,
    ops: &'a [ValueId],
    terminator: &'a Terminator,
    /// Read by the first operation that has a count to move.
    reads: Option<Reads>,
    moved: FxHashMap<ValueId, Moved>,
    budget: usize,
}

impl<'a> MovedSlots<'a> {
    pub(in crate::hir) fn of(
        (summaries, layouts): (&'a Summaries, &'a [Layout]),
        (map, live): (&'a Map, &'a liveness::Liveness),
        arriving: &'a FxHashMap<ValueId, Vec<ValueId>>,
        (at, ops, terminator): (BlockId, &'a [ValueId], &'a Terminator),
    ) -> Self {
        Self {
            summaries,
            layouts,
            map,
            live,
            arriving,
            at,
            ops,
            terminator,
            reads: None,
            moved: FxHashMap::default(),
            budget: BUDGET,
        }
    }

    /// Whether `value`, or anything leaning on it, is read after the
    /// operation at `index`.
    pub(in crate::hir) fn read_after(&mut self, func: &Func, index: usize, value: ValueId) -> bool {
        self.last_read(func, value) > index
    }

    /// Whether the call at `index` is given `given`, or something leaning on
    /// it, through an argument it is not handed the count of. A callee may
    /// overwrite the copy it keeps while it still reads the other. And a helper
    /// that puts the value in an array the value itself holds
    /// (`tree.kids.push(tree)`) would close a cycle with its last outside
    /// count, which no collection ever hears of (`rc`'s `StoreMoves`).
    ///
    /// Not a string, which holds nothing, and which an append reads before it
    /// writes.
    pub(in crate::hir) fn read_beside(
        &mut self,
        func: &Func,
        index: usize,
        given: ValueId,
        handed: &[ValueId],
    ) -> bool {
        let OpKind::Call { callee, args, .. } = &func.value(self.ops[index]).kind else {
            return false;
        };
        let string = matches!(func.value(given).ty, HirType::Managed(ManagedType::String));
        if string && !matches!(callee, Callee::Direct(_)) {
            return false;
        }
        let times = |of: &[ValueId], value: ValueId| of.iter().filter(|&&arg| arg == value).count();
        if times(args, given) > times(handed, given) {
            return true;
        }
        let mut leaning = self.leaning(func);
        args.iter()
            .any(|&arg| arg != given && !handed.contains(&arg) && leaning.of(arg).contains(&given))
    }

    /// Whether the store at `index` can take over `value`'s count: nothing
    /// reads the value afterwards, or its slot keeps it until the last read.
    pub(in crate::hir) fn keeps(&mut self, func: &Func, index: usize, value: ValueId) -> bool {
        let last = self.last_read(func, value);
        if last <= index {
            return true;
        }
        if last == usize::MAX {
            return false;
        }
        let Some(moved) = self.taken_by(func, self.ops[index]) else {
            return false;
        };
        let window = Window { after: index, last };
        self.survives(func, moved, window, &mut FxHashSet::default())
    }

    /// The store at `index` took over `value`'s count.
    pub(in crate::hir) fn stored(&mut self, func: &Func, index: usize, value: ValueId) {
        if let Some(moved) = self.taken_by(func, self.ops[index]) {
            self.record(func, value, moved);
        }
    }

    /// `name`, which answers the same object, took over `value`'s count.
    pub(in crate::hir) fn renamed(&mut self, func: &Func, value: ValueId, name: ValueId) {
        self.record(func, value, Moved::Name(name));
    }

    /// Remember where a count went. Whatever holds it there is read for as
    /// long as the value is, so a later move of the holder asks about those
    /// reads too.
    fn record(&mut self, func: &Func, value: ValueId, moved: Moved) {
        let last = self.last_read(func, value);
        self.moved.insert(value, moved);
        let mut pending: Vec<ValueId> = holder(moved).into_iter().collect();
        if pending.is_empty() {
            return;
        }
        let mut leaning = self.leaning(func);
        let mut seen = FxHashSet::default();
        let mut extended = Vec::new();
        while let Some(next) = pending.pop() {
            for &on in leaning.of(next).iter() {
                if seen.insert(on) {
                    extended.push(on);
                    pending.extend(self.moved.get(&on).copied().and_then(holder));
                }
            }
        }
        if let Some(reads) = &mut self.reads {
            for on in extended {
                let known = reads.last.entry(on).or_insert(last);
                *known = last.max(*known);
            }
        }
    }

    /// Where the count of what `store` stores goes.
    fn taken_by(&self, func: &Func, store: ValueId) -> Option<Moved> {
        Some(match func.value(store).kind {
            OpKind::FieldSet { object, field, .. } => {
                Moved::Into(object, self.field(func, object, field))
            }
            OpKind::ArraySet { array, .. } => Moved::Into(array, ELEMENT),
            OpKind::GlobalSet { global, .. } => Moved::Global(global),
            _ => return None,
        })
    }

    fn field(&self, func: &Func, object: ValueId, field: u32) -> Slot {
        Slot {
            key: self.summaries.effects.field(func, object, field),
            settled: super::field_is_settled(func, self.layouts, object, field),
        }
    }

    /// Whether a count moved there still holds its object through `window`.
    fn survives(
        &mut self,
        func: &Func,
        moved: Moved,
        window: Window,
        seen: &mut FxHashSet<ValueId>,
    ) -> bool {
        match moved {
            Moved::Into(container, slot) => {
                self.unwritten(func, slot, window) && self.held(func, container, window, seen)
            }
            Moved::Global(global) => self.unwritten(func, binding(global), window),
            Moved::Name(name) => self.held(func, name, window, seen),
        }
    }

    /// Whether `value`'s object is alive through `window`, given that a
    /// release of its own waits until after it.
    ///
    /// A value on a chain that comes back to itself is held by nothing.
    fn held(
        &mut self,
        func: &Func,
        value: ValueId,
        window: Window,
        seen: &mut FxHashSet<ValueId>,
    ) -> bool {
        if !seen.insert(value) || !self.spend() {
            return false;
        }
        if let Some(&moved) = self.moved.get(&value) {
            return self.survives(func, moved, window, seen);
        }
        if matches!(
            self.map.of(value),
            Ownership::Produced | Ownership::Copied | Ownership::Taken
        ) {
            return true;
        }
        match func.value(value).kind {
            // The caller holds it for the length of the call, and a frame
            // object lives as long as its frame.
            OpKind::Param(_)
            | OpKind::OwnFrame
            | OpKind::ClosureStatic
            | OpKind::ObjectNew { frame: true, .. } => true,
            OpKind::FieldGet { object, field } => {
                let slot = self.field(func, object, field);
                self.unwritten(func, slot, window) && self.held(func, object, window, seen)
            }
            OpKind::ArrayGet { array, .. } => {
                self.unwritten(func, ELEMENT, window) && self.held(func, array, window, seen)
            }
            OpKind::GlobalGet(global) => self.unwritten(func, binding(global), window),
            OpKind::Convert(inner)
            | OpKind::FieldView { value: inner, .. }
            | OpKind::Erase { value: inner, .. }
            | OpKind::Unerase { value: inner, .. } => self.held(func, inner, window, seen),
            // Held by something in another block, or by an argument: whatever
            // it is, nothing written leaves it holding.
            _ => !self.summaries.foreign_counts && self.writes_in(func, window).is_empty(),
        }
    }

    /// Whether nothing in `window` can take the value out of this slot.
    fn unwritten(&mut self, func: &Func, slot: Slot, window: Window) -> bool {
        if self.summaries.foreign_counts && !slot.settled {
            return false;
        }
        for write in self.writes_in(func, window) {
            if !self.spend() {
                return false;
            }
            let op = self.ops[self.reads(func).writes[write]];
            if slot.settled && matches!(func.value(op).kind, OpKind::Call { .. }) {
                continue;
            }
            if self.helper(func, op) == Some(HelperEffect::Elements) {
                if matches!(slot.key, Key::Element) {
                    return false;
                }
                continue;
            }
            let access = self.summaries.effects.access(func, op);
            let takes = self.map.of(op) == Ownership::Taken;
            if self.summaries.effects.reaches(&access.stores, slot.key)
                || (takes && self.summaries.effects.reaches(&access.loads, slot.key))
            {
                return false;
            }
        }
        true
    }

    /// Which of [`Reads::writes`] fall in `window`.
    fn writes_in(&mut self, func: &Func, window: Window) -> std::ops::Range<usize> {
        let writes = &self.reads(func).writes;
        let from = writes.partition_point(|&at| at <= window.after);
        let to = writes.partition_point(|&at| at <= window.last);
        from..to
    }

    fn spend(&mut self) -> bool {
        self.budget = self.budget.saturating_sub(1);
        self.budget > 0
    }

    fn last_read(&mut self, func: &Func, value: ValueId) -> usize {
        self.reads(func).last.get(&value).copied().unwrap_or(0)
    }

    /// What a value leans on before any count moved in this block. Moves are
    /// followed through [`Self::moved`], as they are made.
    fn leaning<'f>(&self, func: &'f Func) -> Leaning<'a, 'f> {
        Leaning::new(func, Holding::Unmoved(self.map), self.arriving, &[])
    }

    fn reads(&mut self, func: &Func) -> &Reads {
        let reads = match self.reads.take() {
            Some(reads) => reads,
            None => self.read_block(func),
        };
        self.reads.insert(reads)
    }

    fn read_block(&self, func: &Func) -> Reads {
        let mut leaning = self.leaning(func);
        let mut last = FxHashMap::default();
        for &value in self.live.live_out(self.at) {
            for &on in leaning.of(value).iter() {
                last.insert(on, usize::MAX);
            }
        }
        for value in super::super::operands_of_terminator(self.terminator) {
            for &on in leaning.of(value).iter() {
                last.entry(on).or_insert(self.ops.len());
            }
        }
        let names = FxHashMap::default();
        for (at, &op) in self.ops.iter().enumerate().rev() {
            for on in last_use::reads_of(&mut leaning, &names, op) {
                last.entry(on).or_insert(at);
            }
        }
        let writes = (0..self.ops.len())
            .filter(|&at| self.may_write(func, self.ops[at]))
            .collect();
        Reads { last, writes }
    }

    /// What a runtime helper may end of what a slot holds, as a borrowed load
    /// asks it: an array helper that runs no program code writes elements only,
    /// and here one that only reads them ends nothing.
    fn helper(&self, func: &Func, op: ValueId) -> Option<HelperEffect> {
        let kind = &func.value(op).kind;
        match kind {
            OpKind::Call {
                callee: Callee::External(name),
                ..
            } if super::super::reads_elements(name) => Some(HelperEffect::Nothing),
            OpKind::Call {
                callee: Callee::External(name),
                ..
            } => Some(HelperEffect::of(
                kind,
                name,
                self.summaries.exit,
                self.summaries.foreign_counts,
            )),
            _ => None,
        }
    }

    /// Whether an operation may replace what some slot holds. A store over a
    /// zero, and a constructor that does nothing else, replace nothing. Nor
    /// does a suspension: it queues the resumption, which runs once this
    /// function has returned, and reads nothing here afterwards.
    fn may_write(&self, func: &Func, op: ValueId) -> bool {
        let replaces_nothing = self.map.initializes(op)
            || match &func.value(op).kind {
                OpKind::Call {
                    callee: Callee::Direct(name),
                    ..
                } => self.summaries.harmless.contains(name),
                OpKind::Suspend { .. } => true,
                _ => false,
            };
        !replaces_nothing
            && self.helper(func, op) != Some(HelperEffect::Nothing)
            && (self.map.of(op) == Ownership::Taken
                || !matches!(
                    self.summaries.effects.access(func, op).stores,
                    Reach::Nothing
                ))
    }
}

const ELEMENT: Slot = Slot {
    key: Key::Element,
    settled: false,
};

const fn binding(global: u32) -> Slot {
    Slot {
        key: Key::Global(global),
        settled: false,
    }
}

const fn holder(moved: Moved) -> Option<ValueId> {
    match moved {
        Moved::Into(container, _) => Some(container),
        Moved::Name(name) => Some(name),
        Moved::Global(_) => None,
    }
}
