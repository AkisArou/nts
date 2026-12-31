//! Where a loop reads a string's units through one view of its header.
//!
//! A string's data pointer, length and width are fixed for as long as the
//! string lives (`NtsUnits` in `nts_runtime.h`), but a backend cannot know
//! that: a byte stored anywhere may alias the header, so a loop that reads a
//! unit per iteration reloads all three after every store it makes. This
//! module is the one decision both native backends read: which reads of a
//! string (`str.unit`, its `length`, and a copy's string part, keyed by the
//! copy and the part) in a loop share one load of its header made before the
//! loop.
//!
//! # Where a view is made
//!
//! At the end of the block entering a loop
//! ([`super::loops::NaturalLoop::entry`]), for every read inside the loop of
//! a string defined outside it -- outermost loop first, so a view made for an
//! outer loop serves the loops inside it. The load happens even when the loop
//! runs no iteration, which the program did not do, so it is made only where
//! the string is proved a string there ([`super::reference_presence`]):
//! present wherever it is defined, or dominated by a test or a read that
//! would have stopped on a null.
//!
//! A view is made only where the backend's compiler cannot keep the header
//! in registers itself: in a loop that may write memory ([`stores`]), or for
//! a checked read, whose data pointer and width are loaded only when the
//! index is in range -- a load no compiler moves out of the loop without
//! knowing the string is there, which is what presence proves. A loop that
//! stores nothing and reads only in range lets clang and LLVM hoist the
//! loads themselves, so a view there adds only code: measured, it moved
//! `expectWord` in json-parse-typed past LLVM's inlining threshold, and its
//! calls with a constant word lost their unrolled loops.
//!
//! Reads outside a loop are left to the backend's compiler. Sharing a header
//! load between two reads with no loop around them was measured as a loss on
//! both backends: clang already shares what nothing stores between, and the
//! view's three values held across the reads only add register pressure.
//!
//! # Why a view's loads stay valid
//!
//! Every read a view serves is a read of the same SSA value, at the place it
//! stands now; the view only moves the header's loads earlier, never past the
//! value's definition. While a string is live and read later, its header does
//! not change: a string is flat (its data pointer is set when it is made),
//! and the one operation that changes a header in place -- an append into a
//! uniquely owned string -- consumes the value it changes, so no read of that
//! value follows it, and its result is a new value with views of its own. A
//! release that frees the string is placed after the value's last read, which
//! is a read the view serves, so no view outlives its string.
//!
//! A function that suspends is left alone: a view would have to survive the
//! suspension in the function's frame.

use std::cell::{LazyCell, OnceCell};

use rustc_hash::{FxHashMap, FxHashSet};

use super::reachable::Roots;
use super::reference_presence::{self, Guards, Presence};
use super::{BlockId, Func, HirType, ManagedType, OpKind, Program, ValueId};

const STRING: HirType = HirType::Managed(ManagedType::String);

/// One load of a string's header, at the end of the block entering a loop,
/// shared by the loop's reads of the string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub string: ValueId,
    /// The block at whose end, before its terminator, the header is loaded.
    pub at: BlockId,
}

/// The views of one function.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FuncViews {
    pub views: Vec<View>,
    /// Each unit or length read served by a view, and its view's index.
    reads: FxHashMap<ValueId, usize>,
    /// Each concatenation part served by a view: the copy, the part's string,
    /// and its view's index. A copy may read several strings, so the part is
    /// in the key.
    parts: FxHashMap<(ValueId, ValueId), usize>,
    ends: FxHashMap<BlockId, Vec<usize>>,
}

impl FuncViews {
    /// The view serving the read `op`, by index, if one does.
    #[must_use]
    pub fn read(&self, op: ValueId) -> Option<(usize, &View)> {
        let at = *self.reads.get(&op)?;
        Some((at, &self.views[at]))
    }

    /// The view serving the part `string` of the copy `op`, if one does.
    #[must_use]
    pub fn part(&self, op: ValueId, string: ValueId) -> Option<(usize, &View)> {
        let at = *self.parts.get(&(op, string))?;
        Some((at, &self.views[at]))
    }

    /// The views made at the end of `block`.
    #[must_use]
    pub fn at_end(&self, block: BlockId) -> &[usize] {
        self.ends.get(&block).map_or(&[], Vec::as_slice)
    }

    /// How many reads view `at` serves.
    #[must_use]
    pub fn served_by(&self, at: usize) -> usize {
        self.reads
            .values()
            .chain(self.parts.values())
            .filter(|&&view| view == at)
            .count()
    }

    fn add(&mut self, view: View, reads: impl IntoIterator<Item = Read>) {
        let at = self.views.len();
        let string = view.string;
        self.ends.entry(view.at).or_default().push(at);
        self.views.push(view);
        for read in reads {
            match read {
                Read::Units(op) => self.reads.insert(op, at),
                Read::Part(op) => self.parts.insert((op, string), at),
            };
        }
    }
}

/// Every function's views.
#[derive(Debug, Clone, Default)]
pub struct Views(FxHashMap<String, FuncViews>);

impl Views {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The views of `func`, if it has any.
    #[must_use]
    pub fn of(&self, func: &Func) -> Option<&FuncViews> {
        self.0.get(&func.name)
    }

    /// The view serving the read `op` of `func`, if one does.
    #[must_use]
    pub fn read(&self, func: &Func, op: ValueId) -> Option<(usize, &View)> {
        self.of(func)?.read(op)
    }
}

/// Plan the views of a prepared program.
#[must_use]
pub fn plan(program: &Program, roots: Roots<'_>) -> Views {
    plan_bodies(&program.funcs, || {
        reference_presence::analyze(program, roots)
    })
}

/// Replan views after a backend has removed or edited bodies. Presence and
/// placement both depend on the operations that the backend will emit.
#[must_use]
pub fn plan_selected(program: &Program, roots: Roots<'_>, bodies: &[&Func]) -> Views {
    plan_bodies(bodies.iter().copied(), || {
        reference_presence::analyze_selected(program, roots, bodies)
    })
}

fn plan_bodies<'f>(
    bodies: impl IntoIterator<Item = &'f Func>,
    presence: impl FnOnce() -> Presence,
) -> Views {
    // Presence is a whole-program question, asked only when a loop has a
    // string to view.
    let presence = LazyCell::new(presence);
    let present = |func: &Func, string: ValueId| presence.holds(func, string);
    Views(
        bodies
            .into_iter()
            .filter_map(|func| {
                let views = plan_func(func, &present);
                (!views.views.is_empty()).then(|| (func.name.clone(), views))
            })
            .collect(),
    )
}

/// One read of a string's header a view can serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Read {
    /// A unit or length read, `op`.
    Units(ValueId),
    /// A string part of the copy `op` (`ConcatParts`), which reads its data,
    /// length and width.
    Part(ValueId),
}

/// The strings `op` reads the header of, and how: the one string of a unit
/// or length read, or each distinct string part of a copy.
fn reads_of(func: &Func, op: ValueId) -> Vec<(ValueId, Read)> {
    let string = |value: ValueId| func.values[value.0 as usize].ty == STRING;
    match &func.values[op.0 as usize].kind {
        OpKind::StringUnitAt { string: of, .. } | OpKind::Length(of) if string(*of) => {
            vec![(*of, Read::Units(op))]
        }
        OpKind::ConcatParts(parts) => {
            let mut strings: Vec<_> = parts.iter().copied().filter(|&part| string(part)).collect();
            strings.sort_unstable_by_key(|part| part.0);
            strings.dedup();
            strings
                .into_iter()
                .map(|part| (part, Read::Part(op)))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn plan_func(func: &Func, present: &impl Fn(&Func, ValueId) -> bool) -> FuncViews {
    let mut views = FuncViews::default();
    let placed = || func.blocks.iter().flat_map(|block| &block.ops).copied();
    let suspends = placed().any(|op| {
        matches!(
            func.values[op.0 as usize].kind,
            OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. }
        )
    });
    if suspends || !placed().any(|op| !reads_of(func, op).is_empty()) {
        return views;
    }
    let reachable = super::verify::reachable_blocks(func);
    let idom = super::verify::dominators(func, &reachable);
    let dominates = |over: BlockId, under: BlockId| {
        let mut at = Some(under);
        while let Some(block) = at {
            if block == over {
                return true;
            }
            at = idom[block.0 as usize];
        }
        false
    };
    let mut defined: FxHashMap<ValueId, BlockId> = FxHashMap::default();
    for (index, block) in func.blocks.iter().enumerate() {
        let id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        for &value in block.params.iter().chain(&block.ops) {
            defined.insert(value, id);
        }
    }
    let guards = OnceCell::new();
    let mut served: FxHashSet<(ValueId, Read)> = FxHashSet::default();
    for found in super::loops::natural_loops(func) {
        if !reachable.contains(&found.header) {
            continue;
        }
        let ops = || {
            found
                .members
                .iter()
                .flat_map(|block| &func.blocks[block.0 as usize].ops)
                .copied()
        };
        let writes = ops().any(|op| stores(func, op));
        let mut reads: FxHashMap<ValueId, Vec<Read>> = FxHashMap::default();
        let mut order = Vec::new();
        for &block in &found.members {
            for &op in &func.blocks[block.0 as usize].ops {
                for (string, read) in reads_of(func, op) {
                    let outside = defined
                        .get(&string)
                        .is_some_and(|block| !found.members.contains(block));
                    if served.contains(&(string, read)) || !outside {
                        continue;
                    }
                    let entry = reads.entry(string).or_default();
                    if entry.is_empty() {
                        order.push(string);
                    }
                    entry.push(read);
                }
            }
        }
        // Value order, so the plan does not depend on hashing.
        order.sort_unstable_by_key(|string| string.0);
        for string in order {
            let made_before = defined
                .get(&string)
                .is_some_and(|&block| dominates(block, found.entry));
            let reads = reads.remove(&string).unwrap_or_default();
            let hoisted_anyway = !writes
                && !reads
                    .iter()
                    .any(|&read| matches!(read, Read::Units(op) if checked(func, op)));
            if !made_before || hoisted_anyway {
                continue;
            }
            let guarded = guards
                .get_or_init(|| Guards::of(func))
                .at_end(func, string, found.entry);
            if !guarded && !present(func, string) {
                continue;
            }
            served.extend(reads.iter().map(|&read| (string, read)));
            views.add(
                View {
                    string,
                    at: found.entry,
                },
                reads,
            );
        }
    }
    views
}

/// Whether `op` may write memory once emitted: anything but a load,
/// arithmetic on scalars, or a call to a helper the header marks
/// `NTS_READS_ONLY` (`memory(read)` to LLVM). A computation of a managed
/// value may allocate, which writes the new value's header, as may one that
/// converts an erased operand; an operation this does not name counts as a
/// store, so a new one keeps its loop's views.
pub(super) fn stores(func: &Func, op: ValueId) -> bool {
    let value = &func.values[op.0 as usize];
    match &value.kind {
        OpKind::Param(_)
        | OpKind::BlockParam(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstFloat(_)
        | OpKind::ConstBool(_)
        | OpKind::ConstNull
        | OpKind::RefusedString
        | OpKind::ConstUndefined
        | OpKind::ConstString(_)
        | OpKind::StringUnitAt { .. }
        | OpKind::KeyIndex { .. }
        | OpKind::Length(_)
        | OpKind::ArrayGet { .. }
        | OpKind::FieldGet { .. }
        | OpKind::SharedFieldGet { .. }
        | OpKind::OpenFieldGet { .. }
        | OpKind::GlobalGet(_)
        | OpKind::TagOf { .. }
        | OpKind::InstanceOf { .. }
        | OpKind::Unerase { .. } => false,
        OpKind::Binary { lhs, rhs, .. } => !arithmetic(func, op, &[*lhs, *rhs]),
        OpKind::Unary { operand, .. } | OpKind::Convert(operand) => {
            !arithmetic(func, op, &[*operand])
        }
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } => !super::runtime::reads_only(name),
        _ => true,
    }
}

/// Whether `op` computes a scalar from scalar `operands` alone.
fn arithmetic(func: &Func, op: ValueId, operands: &[ValueId]) -> bool {
    func.values[op.0 as usize].ty.is_scalar()
        && operands
            .iter()
            .all(|operand| func.values[operand.0 as usize].ty.is_scalar())
}

/// Whether `op` is a unit read whose index may be out of range, so that its
/// header's data and width are loaded only on the in-range path.
fn checked(func: &Func, op: ValueId) -> bool {
    matches!(
        func.values[op.0 as usize].kind,
        OpKind::StringUnitAt { checked: true, .. }
    )
}
