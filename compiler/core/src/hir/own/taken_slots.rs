//! A taken slot tells the truth wherever the cycle collector can look.
//!
//! A load that takes a slot's reference ([`super::taking`]) leaves the slot
//! naming an object the slot no longer counts, until a store overwrites it.
//! Trial deletion walks slots: it takes one count off every object a slot
//! names, and frees what nothing outside is left holding. So a slot whose
//! count is gone must not be walked. A live object it names would be found at
//! zero and freed, and one already freed would be read.
//!
//! **While the taken value holds the count, a walk is safe.** The slot's edge
//! has its count in that value. The container is alive, since the store below
//! still writes through it, so something outside the walk holds it, and
//! putting the counts back from there reaches the object through the slot. The
//! same argument covers a closed pair's probe ([`super::super::closed_pairs`]),
//! the other reader of a slot that is not an operation of the program.
//!
//! The danger is the stretch between the operation where the count leaves the
//! value -- its release, or its move into another slot, a call, an append --
//! and the store. Three answers keep a collection out of it, and each take
//! gets the first that holds ([`settle`]):
//!
//! - **Undisturbed.** Nothing in the stretch can start a collection, whatever
//!   blocks it crosses: its operations start none, and every value they read,
//!   make or let go of is a scalar or a string. That is `this.text += piece`,
//!   whose append takes the string and whose store follows the length check.
//! - **Quiet.** The stretch lies in one block, and none of its operations can
//!   start a collection. What reference counting itself puts there still can:
//!   the value's own release, another value's, the old value of a store. Those
//!   are only counts to give back, so `rc` places them after the store.
//! - **Held.** Anything else. The value keeps its count to the store, as
//!   though the store read it. Where the count would have been released this
//!   costs nothing, since the release only moves; where it would have been
//!   moved, it costs the retain and the release that not taking it would.
//!
//! **What can start a collection.** Every release of anything but a string: a
//! count that survives may buffer a candidate, and one that reaches zero ends
//! in `nts_destroy`, whose drain polls. A string's release does neither. A frame
//! suspended on a promise is offered as it is handed over
//! (`nts_promise_suspend`), which polls too. An allocation polls nothing. A call may do anything its callee may, unless the
//! callee is counted already and holds none of these ([`Quiet`]), or is a
//! runtime helper listed as releasing nothing
//! ([`super::super::runtime::polls_no_collector`]).
//!
//! **Ways out.** `arriving_at` drops a take on any edge that does not reach the
//! store, unless the value is null there, and so is the slot, or the program
//! ends. A block that ends the program runs before it does, so an undisturbed
//! stretch asks of one that it start no collection either, and a held value's
//! count is never given back on that way out (`rc`), where no store follows.
//!
//! **A program that counts foreign handles takes only where the stretch is
//! undisturbed.** Giving up a handle can run program code, and the slot facts
//! (`contents::slots`) charge that to the value's last use. A release moved
//! past it would run the code where nothing expects it.

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::memory::outcomes::Exit;
use super::super::{
    Block, BlockId, Callee, Func, HirType, ManagedType, OpKind, Terminator, ValueId, liveness,
};

/// Functions of the program that can start no collection, by name. Filled as
/// `rc` counts them, callees first, so each answer reads code that has its
/// releases in it. A function not listed may collect.
#[derive(Debug, Default)]
pub(in crate::hir) struct Quiet(FxHashSet<String>);

impl Quiet {
    /// Remember `func`, whose counts are in place, if nothing in it can start
    /// a collection.
    pub(in crate::hir) fn record(&mut self, func: &Func, exit: Exit) {
        let quiet = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .all(|&op| self.stays_quiet(func, op, exit));
        if quiet {
            self.0.insert(func.name.clone());
        }
    }

    /// Whether an operation starts no collection by itself. Closed: whatever
    /// is not placed here may. A store's old value is given back by a release
    /// of its own, which this is not asked about before counting.
    fn stays_quiet(&self, func: &Func, op: ValueId, exit: Exit) -> bool {
        let kind = &func.value(op).kind;
        match kind {
            OpKind::Release(value) => releases_quietly(&func.value(*value).ty),
            OpKind::Retain(_)
            | OpKind::FieldSet { .. }
            | OpKind::ArraySet { .. }
            | OpKind::GlobalSet { .. } => true,
            OpKind::Call { callee, .. } => {
                exit.terminates(kind)
                    || match callee {
                        Callee::Direct(name) => self.0.contains(name),
                        Callee::External(name) => super::super::runtime::polls_no_collector(name),
                        Callee::Virtual { .. } | Callee::Closure { .. } | Callee::Native(_) => {
                            false
                        }
                    }
            }
            other => super::writes_no_slot(other),
        }
    }
}

/// Whether giving up a value of this type can start no collection: a string,
/// which is never a candidate and whose memory goes back without a drain.
pub(in crate::hir) fn releases_quietly(ty: &HirType) -> bool {
    match ty {
        HirType::PossiblyUndefined(payload) => releases_quietly(payload),
        other => matches!(other, HirType::Managed(ManagedType::String)),
    }
}

/// How each take's slot is kept from a collection, by the store that
/// overwrites it.
#[derive(Debug, Default)]
pub(in crate::hir) struct Closings {
    /// The load whose value keeps its count until this store.
    held: FxHashMap<ValueId, ValueId>,
    /// The same loads, each with the blocks of its stores.
    holding: FxHashMap<ValueId, Vec<BlockId>>,
    /// The blocks that end the program rather than go on.
    endings: FxHashSet<BlockId>,
    /// The operation the count leaves at, for a quiet stretch.
    quiet: FxHashMap<ValueId, ValueId>,
}

impl Closings {
    /// The value this store releases: it keeps its count until here.
    pub(in crate::hir) fn held_until(&self, store: ValueId) -> Option<ValueId> {
        self.held.get(&store).copied()
    }

    /// Whether some store waits for this value's count, so none may take it.
    pub(in crate::hir) fn holds(&self, value: ValueId) -> bool {
        self.holding.contains_key(&value)
    }

    /// Whether this value's count is not given back in `block`, nor on an edge
    /// into it: the block ends the program and writes none of the stores the
    /// value is held for, so its slot names it to the end.
    pub(in crate::hir) fn abandons(&self, block: BlockId, value: ValueId) -> bool {
        self.endings.contains(&block)
            && self
                .holding
                .get(&value)
                .is_some_and(|stores| !stores.contains(&block))
    }

    /// The quiet stretches of one block, whose operations are `ops`.
    pub(in crate::hir) fn stretches(&self, ops: &[ValueId]) -> Stretches {
        if self.quiet.is_empty() {
            return Stretches::default();
        }
        let mut opened = FxHashMap::default();
        let mut stretches = Vec::new();
        for (at, op) in ops.iter().enumerate() {
            opened.insert(*op, at);
            if let Some(open) = self.quiet.get(op).and_then(|open| opened.get(open)) {
                stretches.push((*open, at));
            }
        }
        Stretches(stretches)
    }
}

/// The stretches of a block where a slot names what it no longer counts: from
/// the operation the count leaves at, up to the store, by position.
#[derive(Debug, Default)]
pub(in crate::hir) struct Stretches(Vec<(usize, usize)>);

impl Stretches {
    /// Where a release that would follow the operation at `at` goes instead:
    /// after the store that ends the stretch, and after the store that ends
    /// any other stretch that one lies in.
    pub(in crate::hir) fn after(&self, mut at: usize, released: &HirType) -> usize {
        if releases_quietly(released) {
            return at;
        }
        // In order of their stores, so one pass follows a chain of them.
        for &(open, store) in &self.0 {
            if open <= at && at < store {
                at = store;
            }
        }
        at
    }
}

/// What [`settle`] reads.
pub(super) struct Around<'a> {
    pub(super) quiet: &'a Quiet,
    pub(super) exit: Exit,
    pub(super) foreign_counts: bool,
    /// Stores over a zero, which give nothing back.
    pub(super) initializing: &'a FxHashSet<ValueId>,
}

impl Around<'_> {
    /// Whether an operation starts no collection, and leaves none of the
    /// counts `rc` may give back at one: nothing it reads, makes or writes
    /// over is a reference to anything but a string.
    fn calm(&self, func: &Func, op: ValueId) -> bool {
        let kind = &func.value(op).kind;
        !matches!(
            kind,
            OpKind::FieldSet { .. } | OpKind::ArraySet { .. } | OpKind::GlobalSet { .. }
        ) && std::iter::once(op)
            .chain(super::super::operands_of(kind))
            .all(|value| calm_type(&func.value(value).ty))
            && self.quiet.stays_quiet(func, op, self.exit)
    }

    /// Whether a block no successor follows starts no collection before the
    /// program ends in it. No value's death gives anything back there.
    fn ends_calmly(&self, func: &Func, block: &Block) -> bool {
        super::super::rc::ends_the_program(func, self.exit, block)
            && block.ops.iter().all(|&op| {
                let stores = matches!(
                    func.value(op).kind,
                    OpKind::FieldSet { .. } | OpKind::ArraySet { .. } | OpKind::GlobalSet { .. }
                );
                (!stores || self.initializing.contains(&op))
                    && self.quiet.stays_quiet(func, op, self.exit)
            })
    }
}

/// Decide what keeps each take's slot from a collection, hold the values that
/// need it live to their stores, and drop the takes no answer fits.
pub(super) fn settle(
    func: &Func,
    live: &mut liveness::Liveness,
    around: &Around<'_>,
    pairs: &mut FxHashMap<ValueId, ValueId>,
) -> Closings {
    let mut closings = Closings::default();
    if pairs.is_empty() {
        return closings;
    }
    let incoming = super::super::loops::predecessors(func);
    let mut dropped = FxHashSet::default();
    for (index, block) in func.blocks.iter().enumerate() {
        let here = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        for (at, store) in block.ops.iter().enumerate() {
            let Some(&load) = pairs.get(store) else {
                continue;
            };
            if !walked(func, *store) {
                continue;
            }
            let leaves = leaves_at(func, live, here, at, load);
            if matches!(leaves, Leaves::AfterTheStore)
                || undisturbed(func, live, around, &incoming, (here, at), load)
            {
                continue;
            }
            match leaves {
                _ if around.foreign_counts => {
                    dropped.insert(load);
                }
                Leaves::At(open)
                    if block.ops[open..at]
                        .iter()
                        .all(|&op| around.quiet.stays_quiet(func, op, around.exit)) =>
                {
                    closings.quiet.insert(*store, block.ops[open]);
                }
                _ => {
                    closings.held.insert(*store, load);
                    closings.holding.entry(load).or_default().push(here);
                }
            }
        }
    }
    pairs.retain(|_, load| !dropped.contains(load));
    if closings.holding.is_empty() {
        return closings;
    }
    for (&load, stores) in &closings.holding {
        for &store in stores {
            live.hold_until(func, &incoming, load, store);
        }
    }
    closings.endings = (0_u32..)
        .zip(&func.blocks)
        .filter(|(_, block)| matches!(block.terminator, Terminator::Unreachable))
        .map(|(index, _)| BlockId(index))
        .collect();
    closings
}

/// Whether the collector can walk the slot a store writes. A module binding is
/// no object's slot, and a frame object is immortal, which ends a walk.
fn walked(func: &Func, store: ValueId) -> bool {
    let container = match func.value(store).kind {
        OpKind::FieldSet { object, .. } => object,
        OpKind::ArraySet { array, .. } => array,
        _ => return false,
    };
    !matches!(
        func.value(container).kind,
        OpKind::ObjectNew { frame: true, .. }
    )
}

enum Leaves {
    /// The value holds its count past the store.
    AfterTheStore,
    /// At this position of the store's block, at the earliest.
    At(usize),
    /// In a block before it.
    Before,
}

/// Where a taken value's count leaves it, seen from the store at `at`.
fn leaves_at(
    func: &Func,
    live: &liveness::Liveness,
    here: BlockId,
    at: usize,
    load: ValueId,
) -> Leaves {
    if live.live_out(here).contains(&load) {
        return Leaves::AfterTheStore;
    }
    let ops = &func.blocks[here.0 as usize].ops[..at];
    let open = opens_at(func, ops, load);
    let stored = open.is_some_and(|open| stores(func, ops[open], load));
    if !stored && !super::dies_at(func, live, here.0 as usize, at, load) {
        return Leaves::AfterTheStore;
    }
    open.map_or(Leaves::Before, Leaves::At)
}

/// The earliest of `ops` a value's count can leave it at: the first store of
/// it, which may take the count while the value is still read further down
/// (`rc`'s store arm), or else its last read, which a release follows.
fn opens_at(func: &Func, ops: &[ValueId], load: ValueId) -> Option<usize> {
    ops.iter()
        .position(|&op| stores(func, op, load))
        .or_else(|| {
            ops.iter().rposition(|&op| {
                op == load || super::super::operands_of(&func.value(op).kind).contains(&load)
            })
        })
}

/// Whether an operation stores this value into a slot.
fn stores(func: &Func, op: ValueId, stored: ValueId) -> bool {
    matches!(
        func.value(op).kind,
        OpKind::FieldSet { value, .. }
        | OpKind::ArraySet { value, .. }
        | OpKind::GlobalSet { value, .. } if value == stored
    )
}

/// Whether nothing between the count leaving `load` and the store at `at` can
/// start a collection, on any way there or out: not an operation, and not a
/// count `rc` gives back at one or on an edge, since each is a string's.
///
/// Read backwards from the store, to where each way in last reads the value.
fn undisturbed(
    func: &Func,
    live: &liveness::Liveness,
    around: &Around<'_>,
    incoming: &[Vec<(BlockId, Vec<ValueId>)>],
    (here, at): (BlockId, usize),
    load: ValueId,
) -> bool {
    let calm = |ops: &[ValueId]| ops.iter().all(|&op| around.calm(func, op));
    let mut pending = vec![(here, at)];
    let mut seen = FxHashSet::from_iter([here]);
    while let Some((block, end)) = pending.pop() {
        let ops = &func.blocks[block.0 as usize].ops[..end];
        if let Some(open) = opens_at(func, ops, load) {
            if !calm(&ops[open..]) {
                return false;
            }
            continue;
        }
        let ways_in = &incoming[block.0 as usize];
        if !calm(ops) || ways_in.is_empty() {
            return false;
        }
        for (from, args) in ways_in {
            let left = live.live_out(*from).difference(live.live_in(block));
            if !args
                .iter()
                .chain(left)
                .all(|&value| calm_type(&func.value(value).ty))
            {
                return false;
            }
            let ends_calmly = func.blocks[from.0 as usize]
                .terminator
                .successors()
                .into_iter()
                .map(|out| &func.blocks[out.0 as usize])
                .filter(|out| matches!(out.terminator, Terminator::Unreachable))
                .all(|out| around.ends_calmly(func, out));
            if !ends_calmly {
                return false;
            }
            // Still read on another way out of there: given back on this edge.
            if !live.live_out(*from).contains(&load) && seen.insert(*from) {
                pending.push((*from, func.blocks[from.0 as usize].ops.len()));
            }
        }
    }
    true
}

/// Whether giving up a value of this type starts no collection, or it has
/// nothing to give up.
fn calm_type(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Void
            | HirType::Never
            | HirType::Bool
            | HirType::Int { .. }
            | HirType::Float { .. }
    ) || releases_quietly(ty)
}
