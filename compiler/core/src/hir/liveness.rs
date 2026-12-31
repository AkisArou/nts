//! Where each value is still needed.
//!
//! # What it is for
//!
//! Reference counting. A managed value has to be released when nothing will
//! read it again, and "nothing will read it again" is exactly what liveness
//! answers. Getting it wrong in one direction leaks; in the other it frees
//! memory something still holds, which is the risk of reference counting done
//! by a compiler.
//!
//! # The algorithm
//!
//! Backward dataflow to a fixpoint, which is the textbook one:
//!
//! ```text
//! live_out(b) = union of live_in(s) for every successor s
//! live_in(b)  = (used(b) ∪ live_out(b)) \ defined(b)
//! ```
//!
//! SSA makes `defined` trivial — a value is defined once, in one block — and
//! block parameters are defined by the block that declares them, not by the
//! edges that supply them. An argument on an edge is *used* by the block that
//! jumps, which is where it is read.
//!
//! The subtraction covers `used` and not only `live_out`, which is the whole
//! content of the textbook's "upward-exposed uses". A value defined in a block
//! and read by that same block's terminator — every loop-carried value is one,
//! since the back edge passes it — is not live on entry: it does not exist yet.
//! Writing `used ∪ (live_out \ defined)` instead makes such a value live at the
//! top of its own loop, and therefore *available* at the loop header, where it
//! is not yet defined. Dominance says a block cannot name it there, so the
//! mistake shows up as a release the verifier rejects rather than as anything
//! subtle — but only once a program carries an object around a loop.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{BlockId, Callee, Func, OpKind, Terminator, ValueId};

/// Which values are live where.
#[derive(Debug, Clone)]
pub struct Liveness {
    live_in: Vec<FxHashSet<ValueId>>,
    live_out: Vec<FxHashSet<ValueId>>,
    /// Values a block can name: those arriving live, and those it defines.
    ///
    /// Kept here rather than recomputed from the function, so that a caller
    /// rebuilding a function's blocks can still ask where a live range ends —
    /// which is exactly when it needs to.
    available: Vec<FxHashSet<ValueId>>,
}

impl Liveness {
    /// Values that must already hold on entry to a block.
    #[must_use]
    pub fn live_in(&self, block: BlockId) -> &FxHashSet<ValueId> {
        &self.live_in[block.0 as usize]
    }

    /// Values that must still hold when a block ends.
    #[must_use]
    pub fn live_out(&self, block: BlockId) -> &FxHashSet<ValueId> {
        &self.live_out[block.0 as usize]
    }

    /// Values a block can name: those arriving live, and those it defines.
    #[must_use]
    pub fn available(&self, block: BlockId) -> &FxHashSet<ValueId> {
        &self.available[block.0 as usize]
    }

    /// Hold a value live until every exit.
    ///
    /// A borrow is only good while the place it came from is, so a local that
    /// *anchors* one has to outlive it. Stretching the range here rather than
    /// special-casing it where releases are placed means every rule that reads
    /// liveness agrees about it -- where a release goes, and whether handing a
    /// value on is a move or a copy. Two rules disagreeing about one value is
    /// how a reference gets consumed twice.
    ///
    /// Only sound for a value the *entry* block defines, which runs exactly
    /// once, so the value names one object for the whole call. A value defined
    /// in a loop names a different one each time round and must die each time
    /// round with it.
    pub fn hold_to_every_exit(&mut self, func: &Func, value: ValueId) {
        self.hold_through(func, value, |_| true);
    }

    /// Hold a value live through the blocks `through` names, to each exit
    /// among them: [`Self::hold_to_every_exit`] for a value defined partway
    /// through the function, whose blocks are those its definition reaches
    /// and dominates. An exit before the definition has nothing to release.
    pub fn hold_through(&mut self, func: &Func, value: ValueId, through: impl Fn(usize) -> bool) {
        for (index, block) in func.blocks.iter().enumerate() {
            if !through(index) {
                continue;
            }
            self.available[index].insert(value);
            if index != 0 {
                self.live_in[index].insert(value);
            }
            if block.terminator.successors().is_empty() {
                // Nowhere left to go, so this is where it dies and where the
                // release belongs.
                self.live_out[index].remove(&value);
            } else {
                self.live_out[index].insert(value);
            }
        }
    }

    /// Hold a value live from its definition to the block `until`, through
    /// every way there, as a read in that block would.
    pub(super) fn hold_until(
        &mut self,
        func: &Func,
        incoming: &[Vec<(BlockId, Vec<ValueId>)>],
        value: ValueId,
        until: BlockId,
    ) {
        let mut pending = vec![until];
        while let Some(at) = pending.pop() {
            let index = at.0 as usize;
            if func.blocks[index].ops.contains(&value) || !self.live_in[index].insert(value) {
                continue;
            }
            self.available[index].insert(value);
            for (from, _) in &incoming[index] {
                self.live_out[from.0 as usize].insert(value);
                pending.push(*from);
            }
        }
    }

    /// Whether a value's last read is inside this block.
    ///
    /// True when it is available in the block — defined there, or arriving live
    /// — and dead by the end of it. This is where a release belongs.
    #[must_use]
    pub fn dies_in(&self, block: BlockId, value: ValueId) -> bool {
        let index = block.0 as usize;
        self.available[index].contains(&value) && !self.live_out[index].contains(&value)
    }
}

/// Compute liveness for a function.
pub fn analyze(func: &Func) -> Result<Liveness, Failure> {
    analyze_using(func, &|_| None, None, &mut Control { charge: None })
}

/// Compute liveness with additional semantic uses at the named blocks.
///
/// These uses participate in the same backward dataflow as placed operations,
/// so their values stay live across every predecessor edge, not only at the
/// query block itself.
pub(super) fn analyze_with_additional_uses(
    func: &Func,
    additional_uses: &[FxHashSet<ValueId>],
) -> Result<Liveness, Failure> {
    analyze_using(
        func,
        &|_| None,
        Some(additional_uses),
        &mut Control { charge: None },
    )
}

/// Which arguments a callee can store into which others, or `None` if
/// every reference argument has to be treated as a possible destination.
pub(super) type CalleeStores<'a> = dyn Fn(&Callee) -> Option<&'a [(u32, u32)]> + 'a;

/// Both frame placement and RC ask this question on the HIR they receive.
/// Direct calls compose their stores to a fixpoint, including recursive
/// calls. The relation is independent of which allocation sites are framed.
#[derive(Debug)]
pub(super) struct StoreRelations(FxHashMap<String, Vec<(u32, u32)>>);

impl StoreRelations {
    pub(super) fn of(program: &super::Program) -> Self {
        let funcs = &program.funcs;
        let by_name: FxHashMap<_, _> = funcs
            .iter()
            .enumerate()
            .filter(|(_, func)| !func.blocks.is_empty())
            .map(|(index, func)| (func.name.as_str(), index))
            .collect();
        let mut relations = vec![Vec::new(); funcs.len()];
        let mut callers = vec![Vec::new(); funcs.len()];
        let mut queued = vec![false; funcs.len()];
        let mut pending = VecDeque::new();

        for (index, func) in funcs.iter().enumerate() {
            if func.blocks.is_empty()
                || func
                    .params
                    .iter()
                    .filter(|p| p.ty.may_hold_a_reference())
                    .take(2)
                    .count()
                    < 2
            {
                continue;
            }
            queued[index] = true;
            pending.push_front(index);
            for &value in func.blocks.iter().flat_map(|block| &block.ops) {
                if let OpKind::Call {
                    callee: Callee::Direct(name),
                    ..
                } = &func.value(value).kind
                    && let Some(&callee) = by_name.get(name.as_str())
                {
                    callers[callee].push(index);
                }
            }
        }

        while let Some(index) = pending.pop_front() {
            queued[index] = false;
            let stores = |callee: &Callee| match callee {
                Callee::Direct(name) => by_name
                    .get(name.as_str())
                    .map(|&callee| relations[callee].as_slice()),
                _ => None,
            };
            let next = parameter_stores(&funcs[index], &stores);
            if next != relations[index] {
                relations[index] = next;
                for &caller in &callers[index] {
                    if !std::mem::replace(&mut queued[caller], true) {
                        pending.push_back(caller);
                    }
                }
            }
        }

        Self(
            by_name
                .into_iter()
                .map(|(name, index)| (name.to_owned(), std::mem::take(&mut relations[index])))
                .collect(),
        )
    }

    pub(super) fn get(&self, callee: &Callee) -> Option<&[(u32, u32)]> {
        match callee {
            Callee::Direct(name) => self.0.get(name).map(Vec::as_slice),
            _ => None,
        }
    }
}

/// [`analyze`], told what each callee stores where, so a frame object passed
/// to a call is named by the argument it goes into rather than by all of them.
/// See [`object_names_with`].
pub(super) fn analyze_with(func: &Func, stores: &CalleeStores<'_>) -> Result<Liveness, Failure> {
    analyze_using(func, stores, None, &mut Control { charge: None })
}

/// The same solver, with caller charges for optional work only. Exhaustion
/// returns Unknown, never partial liveness. Required analyses use only the
/// structural worklist bound; no valid function can exhaust that bound.
pub fn analyze_limited(
    func: &Func,
    charge: &mut dyn FnMut(usize) -> bool,
) -> Result<Liveness, Failure> {
    analyze_using(
        func,
        &|_| None,
        None,
        &mut Control {
            charge: Some(charge),
        },
    )
}

/// No incomplete answer can license a release, spill omission or optimization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// An optional caller declined more graph/set work.
    Budget,
    /// The monotone solver exceeded its proven finite-lattice bound. This is
    /// a compiler bug, never a size limit on a valid input.
    StructuralInvariant(&'static str),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Budget => f.write_str("liveness: optional work budget exhausted"),
            Self::StructuralInvariant(phase) => write!(
                f,
                "compiler bug: liveness {phase} exceeded its structural work bound"
            ),
        }
    }
}

impl std::error::Error for Failure {}

impl Failure {
    /// Optional work may decline a budget. A broken structural invariant is
    /// a compiler bug: assert in diagnostic builds and in optimized unit tests,
    /// then retain the conservative release fallback.
    pub(super) fn for_optional(self) -> Self {
        #[cfg(any(debug_assertions, test))]
        assert!(matches!(self, Self::Budget), "{self}");
        self
    }

    pub(super) fn diagnostic(self, func: &Func) -> nts_diagnostics::Diagnostic {
        nts_diagnostics::Diagnostic::error("NTS1000", self.to_string(), func.origin.location)
    }
}

struct Control<'a> {
    charge: Option<&'a mut dyn FnMut(usize) -> bool>,
}
impl Control<'_> {
    fn take(&mut self, units: usize) -> Result<(), Failure> {
        if self.charge.as_mut().is_none_or(|charge| charge(units)) {
            Ok(())
        } else {
            Err(Failure::Budget)
        }
    }
}

fn step(remaining: &mut u128, phase: &'static str) -> Result<(), Failure> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or(Failure::StructuralInvariant(phase))?;
    Ok(())
}

fn analyze_using(
    func: &Func,
    stores: &CalleeStores<'_>,
    additional_uses: Option<&[FxHashSet<ValueId>]>,
    control: &mut Control<'_>,
) -> Result<Liveness, Failure> {
    let count = func.blocks.len();
    let values = func.values.len();
    control.take(count.saturating_mul(2))?;
    let mut live_in: Vec<FxHashSet<ValueId>> = vec![FxHashSet::default(); count];
    let mut live_out: Vec<FxHashSet<ValueId>> = vec![FxHashSet::default(); count];

    // Precomputed per block, since the fixpoint revisits them.
    let mut used: Vec<_> = (0..count)
        .map(|index| reads(func, index, control))
        .collect::<Result<_, _>>()?;
    if let Some(additional_uses) = additional_uses {
        if additional_uses.len() != count {
            return Err(Failure::StructuralInvariant("additional-use block count"));
        }
        for (block_uses, extra) in used.iter_mut().zip(additional_uses) {
            control.take(extra.len())?;
            block_uses.extend(extra.iter().copied());
        }
    }
    let defined: Vec<_> = (0..count)
        .map(|index| writes(func, index, control))
        .collect::<Result<_, _>>()?;
    // Only *frame* objects, and only because their retain is a no-op: an
    // immortal header has no count to raise, so a name cannot keep one alive
    // and the frame has to. See `super::undominated_names` for the objects this
    // cannot be done for, which `place_allocations` keeps off the frame.
    let frame_named_by = frame_names(func, stores, control)?;
    // A counted handle converted to a type nothing counts -- a `GObject *`
    // passed where C takes a `GTypeInstance *` or a `void *` -- is read through
    // the conversion afterwards, which holds no reference: the handle is live
    // wherever that view is, exactly as a frame object is wherever a name for
    // it is. Without this the handle's last read is the conversion, and a
    // temporary is released before the call it was converted for.
    //
    // And converted to another counted type -- a `GtkBox *` as the
    // `GtkWidget *` a method's `this` takes -- which may hold no reference of
    // its own either (`own::views_borrow`): the same rule, for the same
    // reason. Where the view does take one, the handle living longer costs a
    // later release and nothing else.
    //
    // **To the root, not one step.** A view of a view keeps the handle alive
    // too: a `GMemoryInputStream *` made as the `GInputStream *` its
    // constructor answers, then passed as the `GInputStream *` a read takes,
    // is two conversions from the handle that owns the reference. Adding
    // only the nearer view left the handle dead in a block that read the
    // outer one, and its release came before the read (gtk-gir's `read`).
    let viewed = counted_views(func, control)?;

    control.take(count.saturating_mul(3))?;
    let mut predecessors = vec![Vec::new(); count];
    let mut edges = 0u128;
    for (index, block) in func.blocks.iter().enumerate() {
        control.take(1)?;
        for successor in block.terminator.successors() {
            control.take(1)?;
            predecessors[successor.0 as usize].push(index);
            edges += 1;
        }
    }
    let mut pending: VecDeque<usize> = (0..count).rev().collect();
    let mut queued = vec![true; count];
    // Every live_in set only grows, at most V times per block. A change
    // schedules each predecessor once. Initial work adds B. u128 also covers
    // the product of the addressable usize-sized edge and value inventories.
    let mut remaining = count as u128 + edges * values as u128;
    while let Some(index) = pending.pop_front() {
        step(&mut remaining, "backward propagation")?;
        queued[index] = false;
        control.take(1)?;
        let mut out = FxHashSet::default();
        for successor in func.blocks[index].terminator.successors() {
            control.take(live_in[successor.0 as usize].len().saturating_add(1))?;
            out.extend(live_in[successor.0 as usize].iter().copied());
        }

        control.take(out.len().saturating_add(used[index].len()))?;
        let mut entering = out.clone();
        entering.extend(used[index].iter().copied());
        // A frame object is kept alive by whatever names it, and a name is
        // not a reference here.
        //
        // The gap this closes is one `throw` wide. `throw new
        // RangeError("Invalid code point " + n)` puts the error in the
        // frame, packs it into an erased value to throw, and the erased
        // value is what the `catch` reads -- so the object died at the
        // `Erase` and `rc::release_value` gave its message string back
        // while the handler was still about to concatenate it. Under
        // `NTS_RC=1` the next allocation reused the freed buffer and the
        // answer came back `range:range:d code point 2147483647` where node
        // says `range:Invalid code point 2147483647`. Six cases, in the one
        // lane that counts, and nothing in the corpus reached it: the shape
        // needs a computed message, a frame-placed error, and a `catch`
        // that reads it back.
        control.take(entering.len().saturating_mul(3))?;
        for value in entering.iter().copied().collect::<Vec<_>>() {
            if let Some(named) = frame_named_by.get(&value) {
                control.take(named.len())?;
                entering.extend(named.iter().copied());
            }
            let mut view = value;
            while let Some(&handle) = viewed.get(&view) {
                control.take(1)?;
                entering.insert(handle);
                view = handle;
            }
        }
        control.take(defined[index].len())?;
        for value in &defined[index] {
            entering.remove(value);
        }

        live_out[index] = out;
        // Hash-set equality visits entries only when the lengths agree.
        if entering.len() == live_in[index].len() {
            control.take(entering.len())?;
        }
        if entering != live_in[index] {
            live_in[index] = entering;
            for &predecessor in &predecessors[index] {
                control.take(1)?;
                if !queued[predecessor] {
                    queued[predecessor] = true;
                    pending.push_back(predecessor);
                }
            }
        }
    }

    let available = (0..count)
        .map(|index| {
            control.take(
                live_in[index]
                    .len()
                    .saturating_add(defined[index].len())
                    .saturating_add(1),
            )?;
            let mut here = live_in[index].clone();
            here.extend(defined[index].iter().copied());
            Ok(here)
        })
        .collect::<Result<_, Failure>>()?;

    Ok(Liveness {
        live_in,
        live_out,
        available,
    })
}

/// Only actual placed frame roots can add ownership liveness. Before placement
/// this column is empty; memory's existing graph owns alias/held reachability.
fn frame_names(
    func: &Func,
    stores: &CalleeStores<'_>,
    control: &mut Control<'_>,
) -> Result<FxHashMap<ValueId, Vec<ValueId>>, Failure> {
    let mut has_frame = false;
    for block in &func.blocks {
        control.take(1)?;
        for id in &block.ops {
            control.take(1)?;
            has_frame |= matches!(
                func.values[id.0 as usize].kind,
                OpKind::ObjectNew { frame: true, .. }
            );
        }
    }
    let mut framed = FxHashMap::default();
    if has_frame {
        for (alias, roots) in object_names_using(func, stores, control)? {
            control.take(roots.len().saturating_add(1))?;
            let roots: Vec<_> = roots
                .into_iter()
                .filter(|id| {
                    matches!(
                        func.values[id.0 as usize].kind,
                        OpKind::ObjectNew { frame: true, .. }
                    )
                })
                .collect();
            if !roots.is_empty() {
                framed.insert(alias, roots);
            }
        }
    }
    Ok(framed)
}

/// A borrowed native view keeps its counted handle alive.
fn counted_views(
    func: &Func,
    control: &mut Control<'_>,
) -> Result<FxHashMap<ValueId, ValueId>, Failure> {
    let mut viewed = FxHashMap::default();
    // Only placed definitions participate in liveness. An unused arena entry
    // has no validated operand domain and cannot justify an ownership fact.
    for block in &func.blocks {
        control.take(block.ops.len().saturating_add(1))?;
        for &id in &block.ops {
            let op = &func.values[id.0 as usize];
            match op.kind {
                OpKind::Convert(operand) | OpKind::FieldView { value: operand, .. }
                    if func.values[operand.0 as usize].ty.counting().is_some() =>
                {
                    control.take(1)?;
                    viewed.insert(id, operand);
                }
                _ => {}
            }
        }
    }
    Ok(viewed)
}

/// Values a block reads, including the arguments its terminator passes on.
///
/// An edge argument is read by the block that *jumps*, not by the one that
/// receives it: that is where the value is loaded from.
fn reads(
    func: &Func,
    index: usize,
    control: &mut Control<'_>,
) -> Result<FxHashSet<ValueId>, Failure> {
    let block = &func.blocks[index];
    let mut used = FxHashSet::default();
    for value in &block.ops {
        let operands = super::operands_of(&func.values[value.0 as usize].kind);
        control.take(operands.len().saturating_add(1))?;
        used.extend(operands);
    }
    let operands = super::operands_of_terminator(&block.terminator);
    control.take(operands.len().saturating_add(1))?;
    used.extend(operands);
    Ok(used)
}

/// Which objects each value can still reach.
///
/// `Erase` and `Unerase` rename rather than copy -- `own::repackages` says so
/// and borrows on the strength of it -- and a block parameter renames whatever
/// each edge hands it. Both are followed, to a fixpoint, because a name of a
/// name is still a name. Conversions preserve the same reference too.
///
/// A field or array slot can also keep an object reachable. A frame object's
/// immortal header cannot take a count when stored, so its fields must stay
/// live until the container and references loaded from it stop reaching it.
/// Following stores here makes that obligation cross block boundaries; the
/// counting pass's block-local store walk alone cannot keep it live on an edge.
///
/// A store a callee makes is one too: `new Holder(item)` stores `item` into
/// the holder inside the constructor. `stores` says which argument a callee
/// stores into which; where it cannot, every argument names every other.
///
/// Two callers, asking opposite questions of the same relation.
/// [`analyze`] uses it to keep a *frame* object live for as long as anything
/// can still reach it; [`super::undominated_names`] uses it to find the objects
/// for which that is impossible.
pub(super) fn object_names_with(
    func: &Func,
    callee_stores: &CalleeStores<'_>,
) -> Result<FxHashMap<ValueId, Vec<ValueId>>, Failure> {
    object_names_using(func, callee_stores, &mut Control { charge: None })
}

fn object_names_using(
    func: &Func,
    callee_stores: &CalleeStores<'_>,
    control: &mut Control<'_>,
) -> Result<FxHashMap<ValueId, Vec<ValueId>>, Failure> {
    let edges = name_edges(func, callee_stores, false, control)?.names;
    let mut named: FxHashMap<ValueId, FxHashSet<ValueId>> = FxHashMap::default();
    let mut pending = VecDeque::new();
    control.take(func.values.len())?;
    for (at, op) in func.values.iter().enumerate() {
        if matches!(op.kind, OpKind::ObjectNew { .. }) {
            let root = ValueId(u32::try_from(at).unwrap_or(u32::MAX));
            // Root seeds are events, not names: the public relation need not
            // contain a reflexive root unless a real alias cycle reaches it.
            pending.push_back((root, root));
        }
    }
    // Each (value, root) is inserted and queued once, plus one seed per root.
    // This is a structural bug backstop, not an optimization budget.
    let mut remaining = pending.len() as u128 * (func.values.len() as u128 + 1);
    while let Some((of, root)) = pending.pop_front() {
        step(&mut remaining, "alias propagation")?;
        control.take(edges[of.0 as usize].len())?;
        for &alias in &edges[of.0 as usize] {
            if named.entry(alias).or_default().insert(root) {
                pending.push_back((alias, root));
            }
        }
    }
    let mut result = FxHashMap::default();
    for (alias, roots) in named {
        control.take(roots.len().saturating_add(1))?;
        let mut roots: Vec<_> = roots.into_iter().collect();
        if control.charge.is_none() {
            roots.sort_unstable_by_key(|root| root.0);
        } else {
            // Canonicalization is bounded by this already charged input row.
            // Meter actual comparisons, not a hypothetical V² sort price.
            let mut comparisons = 0usize;
            roots.sort_unstable_by(|a, b| {
                comparisons = comparisons.saturating_add(1);
                a.0.cmp(&b.0)
            });
            control.take(comparisons)?;
        }
        result.insert(alias, roots);
    }
    Ok(result)
}

/// A parameter's name follows its views and projections. A relation is
/// published only if its path includes a store, so ordinary borrows and
/// joins alone do not claim that a callee writes anything.
fn parameter_stores(func: &Func, callee_stores: &CalleeStores<'_>) -> Vec<(u32, u32)> {
    let control = &mut Control { charge: None };
    let Ok(graph) = name_edges(func, callee_stores, true, control) else {
        unreachable!("building unmetered name edges cannot fail");
    };
    if graph.writes.is_empty() {
        return Vec::new();
    }
    let params: Vec<_> = func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter_map(|&id| {
            let op = func.value(id);
            match op.kind {
                OpKind::Param(slot) if op.ty.may_hold_a_reference() => Some((id, slot)),
                _ => None,
            }
        })
        .collect();
    let mut pairs = Vec::new();
    let mut seen = FxHashSet::default();
    let mut pending = Vec::new();
    for &(root, what) in &params {
        seen.clear();
        pending.push((root, false));
        while let Some((id, stored)) = pending.pop() {
            if !seen.insert((id, stored)) {
                continue;
            }
            pending.extend(
                graph.names[id.0 as usize]
                    .iter()
                    .map(|&name| (name, stored)),
            );
            if !stored && let Some(writes) = graph.writes.get(&id) {
                pending.extend(writes.iter().map(|&into| (into, true)));
            }
        }
        pairs.extend(params.iter().filter_map(|&(id, into)| {
            (what != into && seen.contains(&(id, true))).then_some((what, into))
        }));
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs
}

struct NameEdges {
    names: Vec<FxHashSet<ValueId>>,
    /// Store edges in the summary walk, where they distinguish a store from
    /// merely carrying or borrowing a value. Empty for an ordinary names walk.
    writes: FxHashMap<ValueId, Vec<ValueId>>,
}

fn name_source(kind: &OpKind) -> Option<ValueId> {
    match *kind {
        OpKind::FieldGet { object, .. } | OpKind::OpenFieldGet { object, .. } => Some(object),
        OpKind::ArrayGet { array, .. } => Some(array),
        OpKind::SharedFieldGet { value, .. } => Some(value),
        OpKind::ViewOfClass { view, .. } => Some(view),
        _ => super::carried_source(kind),
    }
}

/// A store through a view or projection also names the value from which we
/// got that storage. The reverse links are used at stores only. In particular
/// a phi doesn't make its unrelated incoming operands names of one another.
#[derive(Default)]
struct StoreTargets {
    owners: FxHashMap<ValueId, Vec<ValueId>>,
    arriving: Option<FxHashMap<ValueId, Vec<ValueId>>>,
}

impl StoreTargets {
    fn of<'a>(
        &'a mut self,
        func: &Func,
        target: ValueId,
        control: &mut Control<'_>,
    ) -> Result<&'a [ValueId], Failure> {
        if let std::collections::hash_map::Entry::Vacant(entry) = self.owners.entry(target) {
            let mut owners = Vec::new();
            let mut pending = vec![target];
            let mut seen = FxHashSet::default();
            while let Some(id) = pending.pop() {
                control.take(1)?;
                if !seen.insert(id) {
                    continue;
                }
                owners.push(id);
                match &func.value(id).kind {
                    OpKind::BlockParam(_) => {
                        if self.arriving.is_none() {
                            control.take(func.blocks.len())?;
                            for block in &func.blocks {
                                control
                                    .take(super::operands_of_terminator(&block.terminator).len())?;
                            }
                        }
                        if let Some(incoming) = self
                            .arriving
                            .get_or_insert_with(|| super::rc::last_use::arriving(func))
                            .get(&id)
                        {
                            control.take(incoming.len())?;
                            pending.extend(incoming);
                        }
                    }
                    OpKind::Call { callee, args, .. }
                        if !matches!(callee, Callee::Native(_) | Callee::External(_)) =>
                    {
                        control.take(args.len())?;
                        pending.extend(
                            args.iter()
                                .copied()
                                .filter(|&arg| func.value(arg).ty.may_hold_a_reference()),
                        );
                    }
                    kind => pending.extend(name_source(kind)),
                }
            }
            entry.insert(owners);
        }
        Ok(&self.owners[&target])
    }
}

impl NameEdges {
    /// A managed call or dispatch can move a name between its arguments:
    /// through the callee's known store pairs, or, where those are unknown,
    /// from any argument into any other that can hold a reference. A
    /// reference result may name every argument.
    fn call(
        &mut self,
        func: &Func,
        targets: &mut StoreTargets,
        value: ValueId,
        callee_stores: &CalleeStores<'_>,
        summarize: bool,
        control: &mut Control<'_>,
    ) -> Result<(), Failure> {
        let op = func.value(value);
        let OpKind::Call { callee, args, .. } = &op.kind else {
            unreachable!("name edges of a call are read off a call");
        };
        control.take(1)?;
        if let Some(pairs) = callee_stores(callee) {
            control.take(pairs.len())?;
            for &(what, into) in pairs {
                if let (Some(&stored), Some(&target)) =
                    (args.get(what as usize), args.get(into as usize))
                    && func.value(target).ty.may_hold_a_reference()
                {
                    self.store(func, targets, stored, target, summarize, control)?;
                }
            }
        } else {
            for (what, &stored) in args.iter().enumerate() {
                control.take(args.len().saturating_add(1))?;
                for (into, &target) in args.iter().enumerate() {
                    if what != into && func.value(target).ty.may_hold_a_reference() {
                        self.store(func, targets, stored, target, summarize, control)?;
                    }
                }
            }
        }
        if op.ty.may_hold_a_reference() {
            control.take(args.len())?;
            for &kept in args {
                self.names[kept.0 as usize].insert(value);
            }
        }
        Ok(())
    }

    fn store(
        &mut self,
        func: &Func,
        targets: &mut StoreTargets,
        stored: ValueId,
        into: ValueId,
        summarize: bool,
        control: &mut Control<'_>,
    ) -> Result<(), Failure> {
        let mut link = |id| {
            self.names[stored.0 as usize].insert(id);
            if summarize {
                self.writes.entry(stored).or_default().push(id);
            }
        };
        match &func.value(into).kind {
            OpKind::BlockParam(_) | OpKind::Call { .. } => {}
            kind if name_source(kind).is_none() => {
                control.take(1)?;
                link(into);
                return Ok(());
            }
            _ => {}
        }
        let owners = targets.of(func, into, control)?;
        control.take(owners.len())?;
        for &id in owners {
            link(id);
        }
        Ok(())
    }
}

fn name_edges(
    func: &Func,
    callee_stores: &CalleeStores<'_>,
    summarize: bool,
    control: &mut Control<'_>,
) -> Result<NameEdges, Failure> {
    control.take(func.values.len())?;
    let mut graph = NameEdges {
        names: vec![FxHashSet::default(); func.values.len()],
        writes: FxHashMap::default(),
    };
    let mut targets = StoreTargets::default();
    for block in &func.blocks {
        control.take(
            block
                .ops
                .len()
                .saturating_add(block.params.len())
                .saturating_add(1),
        )?;
        for &value in &block.ops {
            let op = &func.values[value.0 as usize];
            match &op.kind {
                OpKind::FieldSet {
                    object: into,
                    value: stored,
                    ..
                }
                | OpKind::OpenFieldSet {
                    object: into,
                    value: stored,
                    ..
                }
                | OpKind::ArraySet {
                    array: into,
                    value: stored,
                    ..
                }
                | OpKind::PromiseSubscribe {
                    promise: into,
                    reaction: stored,
                    ..
                } => {
                    graph.store(func, &mut targets, *stored, *into, summarize, control)?;
                }
                // Opaque/native retention crosses the frame boundary and
                // cannot receive a frame object. Managed calls and dispatch
                // can instead transfer a name between caller arguments.
                OpKind::Call { callee, .. }
                    if !matches!(callee, Callee::External(_) | Callee::Native(_)) =>
                {
                    graph.call(func, &mut targets, value, callee_stores, summarize, control)?;
                }
                kind => {
                    if let Some(source) = super::carried_source(kind).or_else(|| {
                        op.ty
                            .may_hold_a_reference()
                            .then(|| name_source(kind))
                            .flatten()
                    }) {
                        graph.names[source.0 as usize].insert(value);
                    }
                }
            }
        }
        let incoming: Vec<(BlockId, &[ValueId])> = match &block.terminator {
            Terminator::Jump { target, args } => vec![(*target, args)],
            Terminator::Branch {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => vec![(*then_target, then_args), (*else_target, else_args)],
            Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => Vec::new(),
        };
        for (target, args) in incoming {
            control.take(args.len())?;
            for (&param, &argument) in func.blocks[target.0 as usize].params.iter().zip(args) {
                graph.names[argument.0 as usize].insert(param);
            }
        }
    }

    Ok(graph)
}

/// Values a block defines: its operations and its own parameters.
fn writes(
    func: &Func,
    index: usize,
    control: &mut Control<'_>,
) -> Result<FxHashSet<ValueId>, Failure> {
    let block = &func.blocks[index];
    control.take(
        block
            .ops
            .len()
            .saturating_add(block.params.len())
            .saturating_add(1),
    )?;
    let mut defined: FxHashSet<ValueId> = block.ops.iter().copied().collect();
    defined.extend(block.params.iter().copied());
    Ok(defined)
}

#[cfg(test)]
pub(in crate::hir) mod tests {
    use super::*;
    use crate::hir::{Block, HirType, Op, OpKind, Param, Terminator};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    pub(super) fn origin() -> Origin {
        Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    fn op(kind: OpKind) -> Op {
        Op {
            kind,
            ty: HirType::Float { bits: 64 },
            origin: origin(),
        }
    }

    /// `f(a) { %1 = a + a; if (..) { use %1 } ; return }`
    ///
    /// `%1` is defined in the entry and read only in one arm, so it is live
    /// out of the entry and dies in that arm.
    fn branching() -> Func {
        let values = vec![
            op(OpKind::Param(0)), // %0
            op(OpKind::Binary {
                // %1
                op: crate::hir::BinOp::Add,
                lhs: ValueId(0),
                rhs: ValueId(0),
            }),
            op(OpKind::Binary {
                // %2  the test
                op: crate::hir::BinOp::Lt,
                lhs: ValueId(0),
                rhs: ValueId(0),
            }),
            op(OpKind::Binary {
                // %3  reads %1
                op: crate::hir::BinOp::Mul,
                lhs: ValueId(1),
                rhs: ValueId(1),
            }),
        ];
        Func {
            name: "f".to_owned(),
            params: vec![Param {
                name: "a".to_owned(),
                ty: HirType::Float { bits: 64 },
                origin: origin(),
                known: crate::hir::facts::Facts::TOP,
                written: None,
                shape: crate::hir::ParamShape::Ordinary,
            }],
            return_type: HirType::Float { bits: 64 },
            values,
            blocks: vec![
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(0), ValueId(1), ValueId(2)],
                    terminator: Terminator::Branch {
                        cond: ValueId(2),
                        then_target: BlockId(1),
                        then_args: Vec::new(),
                        else_target: BlockId(2),
                        else_args: Vec::new(),
                    },
                },
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(3)],
                    terminator: Terminator::Return(Some(ValueId(3))),
                },
                Block {
                    params: Vec::new(),
                    ops: Vec::new(),
                    terminator: Terminator::Return(Some(ValueId(0))),
                },
            ],
            origin: origin(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
            written_return: None,
            result_absent: crate::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    fn gobject_handle(tag: &str) -> HirType {
        HirType::NativePointer(crate::hir::native::Pointee::Opaque(
            crate::hir::native::Handle {
                tag: tag.to_owned(),
                ancestors: vec!["GObject".to_owned()],
                family: crate::hir::native::Family::GObject,
                interface: false,
                spelling: crate::hir::native::Spelling::Tag,
            },
        ))
    }

    /// `f(h) { %1 = convert h; ... %n = convert %(n-1); jump b1 } b1 { return %n }`:
    /// the handle reached through `views` conversions, the outermost read in
    /// a later block.
    fn viewed_through(views: u32) -> Func {
        let mut func = branching();
        func.params[0].ty = gobject_handle("GMemoryInputStream");
        func.values = vec![Op {
            kind: OpKind::Param(0),
            ty: gobject_handle("GMemoryInputStream"),
            origin: origin(),
        }];
        for at in 1..=views {
            func.values.push(Op {
                kind: OpKind::Convert(ValueId(at - 1)),
                ty: gobject_handle(if at % 2 == 0 {
                    "GMemoryInputStream"
                } else {
                    "GInputStream"
                }),
                origin: origin(),
            });
        }
        func.return_type = gobject_handle("GInputStream");
        func.blocks = vec![
            Block {
                params: Vec::new(),
                ops: (0..=views).map(ValueId).collect(),
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: Vec::new(),
                terminator: Terminator::Return(Some(ValueId(views))),
            },
        ];
        func
    }

    #[test]
    fn a_view_of_a_view_keeps_its_handle_live() {
        for views in [1, 2, 3] {
            let live = analyze(&viewed_through(views)).expect("complete liveness");
            for at in 0..=views {
                assert!(
                    live.live_in(BlockId(1)).contains(&ValueId(at)),
                    "{views} views: %{at} must be live where the outermost is read"
                );
            }
        }
    }

    #[test]
    fn sparse_blocks_charge_their_visited_work_not_the_square_of_the_arena() {
        let mut rows = Vec::new();
        for n in [16, 32, 64] {
            let mut func = branching();
            func.params.clear();
            func.return_type = HirType::Void;
            func.values = (0..n).map(|_| op(OpKind::ConstFloat(1.0))).collect();
            func.blocks = (0..n)
                .map(|at| Block {
                    params: Vec::new(),
                    ops: vec![ValueId(u32::try_from(at).expect("small control"))],
                    terminator: if at + 1 == n {
                        Terminator::Return(None)
                    } else {
                        Terminator::Jump {
                            target: BlockId(u32::try_from(at + 1).expect("small control")),
                            args: Vec::new(),
                        }
                    },
                })
                .collect();
            let mut work = 0usize;
            let live = analyze_limited(&func, &mut |units| {
                work += units;
                true
            })
            .expect("complete sparse control");
            assert!(
                live.live_in
                    .iter()
                    .chain(&live.live_out)
                    .all(FxHashSet::is_empty)
            );
            println!("liveness-sparse-work\tn={n}\twork={work}");
            rows.push(work);
        }
        assert!(
            rows.windows(2).all(|pair| pair[1] * 2 <= pair[0] * 5),
            "{rows:?}"
        );
    }

    #[test]
    fn orphan_arena_entries_have_linear_inventory_cost() {
        let mut rows = Vec::new();
        for n in [16, 64, 256] {
            let mut func = branching();
            func.values.resize_with(n, || op(OpKind::ConstFloat(7.0)));
            let mut work = 0usize;
            analyze_limited(&func, &mut |units| {
                work += units;
                true
            })
            .expect("complete orphan control");
            println!("liveness-orphan-work\tn={n}\twork={work}");
            rows.push(work);
        }
        assert!(
            rows.windows(2).all(|pair| pair[1] <= pair[0] * 4),
            "{rows:?}"
        );
    }

    #[test]
    fn optional_charges_do_not_change_a_completed_analysis() {
        let func = branching();
        let expected = analyze(&func).expect("complete liveness");
        let mut charged = 0usize;
        let actual = analyze_limited(&func, &mut |units| {
            charged = charged.checked_add(units).expect("small control");
            true
        })
        .expect("complete control");
        assert!(charged > 0);
        assert_eq!(actual.live_in, expected.live_in);
        assert_eq!(actual.live_out, expected.live_out);
        assert_eq!(actual.available, expected.available);
        assert!(
            analyze_limited(&func, &mut |_| false).is_err(),
            "exhaustion must never return a partial answer"
        );
        let mut left = charged - 1;
        assert!(
            analyze_limited(&func, &mut |units| {
                let Some(remaining) = left.checked_sub(units) else {
                    return false;
                };
                left = remaining;
                true
            })
            .is_err()
        );
    }

    #[test]
    fn backward_liveness_crosses_more_than_1024_reverse_numbered_blocks() {
        let mut func = branching();
        func.values.truncate(1);
        func.params.truncate(1);
        let count = 1100;
        func.blocks = (0..count)
            .map(|index| Block {
                params: Vec::new(),
                ops: if index == 0 {
                    vec![ValueId(0)]
                } else {
                    Vec::new()
                },
                terminator: if index == 1 {
                    Terminator::Return(Some(ValueId(0)))
                } else {
                    Terminator::Jump {
                        target: BlockId(
                            u32::try_from(if index == 0 { count - 1 } else { index - 1 })
                                .expect("small graph"),
                        ),
                        args: Vec::new(),
                    }
                },
            })
            .collect();
        let live = analyze(&func).expect("finite lattice completes");
        for block in 2..count {
            assert!(
                live.live_in(BlockId(u32::try_from(block).expect("small graph")))
                    .contains(&ValueId(0))
            );
        }
        assert!(live.live_out(BlockId(0)).contains(&ValueId(0)));
        assert!(live.live_in(BlockId(0)).is_empty());
        let charged = analyze_limited(&func, &mut |_| true).expect("same worklist");
        assert_eq!(live.live_in, charged.live_in);
    }

    #[test]
    fn aliases_cross_more_than_1024_reverse_ordered_conversions_and_a_cycle() {
        let mut func = branching();
        func.params.clear();
        func.values = vec![op(OpKind::ObjectNew {
            frame: true,
            region: None,
        })];
        for at in 1..=1100 {
            func.values.push(op(OpKind::Convert(ValueId(at - 1))));
        }
        let mut ops: Vec<_> = (1..=1100).rev().map(ValueId).collect();
        ops.push(ValueId(0));
        // A real store closes the alias cycle; only the cycle gives the root
        // a reflexive name. Each pair still enters the queue once.
        func.values.push(op(OpKind::FieldSet {
            object: ValueId(0),
            field: 0,
            value: ValueId(1100),
        }));
        ops.push(ValueId(1101));
        func.blocks = vec![Block {
            params: Vec::new(),
            ops,
            terminator: Terminator::Return(Some(ValueId(1100))),
        }];
        let names = object_names_with(&func, &|_| None).expect("finite alias closure");
        assert_eq!(names.len(), 1101);
        for at in 0..=1100 {
            assert_eq!(names.get(&ValueId(at)), Some(&vec![ValueId(0)]));
        }
    }

    #[test]
    fn a_verified_long_phi_chain_keeps_every_alias_of_its_frame_root() {
        use crate::hir::{Layout, ManagedType, Program};
        use nts_semantic_schema::TypeId;
        let mut func = branching();
        let object = HirType::Managed(ManagedType::Object(TypeId(0)));
        func.params.clear();
        func.return_type = object.clone();
        func.values = vec![Op {
            kind: OpKind::ObjectNew {
                frame: true,
                region: None,
            },
            ty: object.clone(),
            origin: origin(),
        }];
        let count = 1100;
        for _ in 1..=count {
            func.values.push(Op {
                kind: OpKind::BlockParam(0),
                ty: object.clone(),
                origin: origin(),
            });
        }
        func.blocks = (0..=count)
            .map(|at| Block {
                params: if at == 0 {
                    Vec::new()
                } else {
                    vec![ValueId(at)]
                },
                ops: if at == 0 {
                    vec![ValueId(0)]
                } else {
                    Vec::new()
                },
                terminator: if at == 1 {
                    Terminator::Return(Some(ValueId(1)))
                } else {
                    Terminator::Jump {
                        target: BlockId(if at == 0 { count } else { at - 1 }),
                        args: vec![ValueId(at)],
                    }
                },
            })
            .collect();
        let program = Program {
            funcs: vec![func],
            layouts: vec![Layout {
                types: vec![TypeId(0)],
                name: "Root".into(),
                fields: Vec::new(),
                methods: std::collections::BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            }],
            ..Program::default()
        };
        super::super::verify::verify(&program).expect("the forcing graph is valid SSA");
        let func = &program.funcs[0];
        let names = object_names_with(func, &|_| None).expect("complete aliases");
        assert_eq!(names.get(&ValueId(1)), Some(&vec![ValueId(0)]));
        let live = analyze(func).expect("complete liveness");
        assert!(
            live.live_in(BlockId(1)).contains(&ValueId(0)),
            "the last phi still reaches its frame root"
        );
    }

    #[test]
    fn an_optional_budget_is_a_normal_decline() {
        assert_eq!(Failure::Budget.for_optional(), Failure::Budget);
    }

    #[test]
    #[should_panic(expected = "compiler bug: liveness alias propagation")]
    fn an_optional_solver_bug_is_loud_in_the_test_matrix() {
        let _ = Failure::StructuralInvariant("alias propagation").for_optional();
    }

    #[test]
    fn a_structural_backstop_is_a_named_compiler_bug() {
        let error = step(&mut 0, "alias propagation").expect_err("forced bug backstop");
        assert_eq!(error, Failure::StructuralInvariant("alias propagation"));
        assert!(
            error
                .to_string()
                .contains("compiler bug: liveness alias propagation")
        );
    }

    /// Two objects thrown from two arms and caught at one handler.
    ///
    /// `f(a) { if (..) { throw %1 } else { throw %4 } }` with the handler as a
    /// block parameter -- the shape `merged` in `tests/programs/code-points` has, and
    /// the one `undominated_names` exists for.
    pub(in crate::hir) fn joining() -> Func {
        let values = vec![
            op(OpKind::Param(0)), // %0
            op(OpKind::ObjectNew {
                frame: true,
                region: None,
            }), // %1  thrown from one arm
            op(OpKind::Erase {
                value: ValueId(1),
                absent: super::super::Absent::Impossible,
                slots: super::super::Absent::Impossible,
            }), // %2
            op(OpKind::Binary {
                op: crate::hir::BinOp::Lt,
                lhs: ValueId(0),
                rhs: ValueId(0),
            }), // %3
            op(OpKind::ObjectNew {
                frame: true,
                region: None,
            }), // %4  thrown from the other
            op(OpKind::Erase {
                value: ValueId(4),
                absent: super::super::Absent::Impossible,
                slots: super::super::Absent::Impossible,
            }), // %5
            op(OpKind::unerase(ValueId(6))), // %7  read in the handler
        ];
        let mut values = values;
        values.insert(6, op(OpKind::BlockParam(0))); // %6  the handler's parameter
        Func {
            name: "f".to_owned(),
            params: vec![Param {
                name: "a".to_owned(),
                ty: HirType::Float { bits: 64 },
                origin: origin(),
                known: crate::hir::facts::Facts::TOP,
                written: None,
                shape: crate::hir::ParamShape::Ordinary,
            }],
            return_type: HirType::Float { bits: 64 },
            values,
            blocks: vec![
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(0), ValueId(3)],
                    terminator: Terminator::Branch {
                        cond: ValueId(3),
                        then_target: BlockId(1),
                        then_args: Vec::new(),
                        else_target: BlockId(2),
                        else_args: Vec::new(),
                    },
                },
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(1), ValueId(2)],
                    terminator: Terminator::Jump {
                        target: BlockId(3),
                        args: vec![ValueId(2)],
                    },
                },
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(4), ValueId(5)],
                    terminator: Terminator::Jump {
                        target: BlockId(3),
                        args: vec![ValueId(5)],
                    },
                },
                Block {
                    params: vec![ValueId(6)],
                    ops: vec![ValueId(7)],
                    terminator: Terminator::Return(Some(ValueId(0))),
                },
            ],
            origin: origin(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
            written_return: None,
            result_absent: crate::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    #[test]
    fn an_erased_value_names_the_object_inside_it() {
        let named = object_names_with(&joining(), &|_| None).expect("complete aliases");
        assert_eq!(
            named.get(&ValueId(2)).map(Vec::as_slice),
            Some(&[ValueId(1)][..])
        );
        assert_eq!(
            named.get(&ValueId(5)).map(Vec::as_slice),
            Some(&[ValueId(4)][..])
        );
    }

    /// The half that ordinary liveness cannot supply: a name arrives at a block
    /// parameter, and the parameter names whatever every edge hands it.
    #[test]
    fn a_block_parameter_names_both_objects_that_reach_it() {
        let named = object_names_with(&joining(), &|_| None).expect("complete aliases");
        let mut roots = named.get(&ValueId(6)).cloned().unwrap_or_default();
        roots.sort_unstable();
        assert_eq!(roots, vec![ValueId(1), ValueId(4)]);
        // And a name of a name is still a name, which is why this is a
        // fixpoint rather than one pass.
        let mut through = named.get(&ValueId(7)).cloned().unwrap_or_default();
        through.sort_unstable();
        assert_eq!(through, vec![ValueId(1), ValueId(4)]);
    }

    /// `const h = new Holder(item); h.value` with both in the frame: the
    /// constructor stores `item` into `h`, so `h`, and what is read out of it,
    /// names `item` -- and `item` is live, its fields kept, until that read is
    /// done. The control differs in one thing: a callee that stores nothing.
    #[test]
    fn a_store_a_callee_makes_names_what_it_stored() {
        let object = HirType::Managed(crate::hir::ManagedType::Object(
            nts_semantic_schema::TypeId(1),
        ));
        let typed = |kind: OpKind, ty: &HirType| Op {
            kind,
            ty: ty.clone(),
            origin: origin(),
        };
        let mut func = joining();
        func.params = Vec::new();
        func.values = vec![
            typed(
                OpKind::ObjectNew {
                    frame: true,
                    region: None,
                },
                &object,
            ), // %0  the holder
            typed(
                OpKind::ObjectNew {
                    frame: true,
                    region: None,
                },
                &object,
            ), // %1  the item
            typed(
                OpKind::Call {
                    callee: crate::hir::Callee::Direct("Holder#constructor".to_owned()),
                    args: vec![ValueId(0), ValueId(1)],
                    frame: None,
                },
                &HirType::Void,
            ), // %2
            typed(
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
                &object,
            ), // %3  `h.value`
        ];
        func.blocks = vec![Block {
            params: Vec::new(),
            ops: vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)],
            terminator: Terminator::Return(Some(ValueId(3))),
        }];
        let names_item = |stores: &CalleeStores<'_>, at: ValueId| {
            object_names_with(&func, stores)
                .expect("complete aliases")
                .get(&at)
                .is_some_and(|roots| roots.contains(&ValueId(1)))
        };
        let into_the_receiver = |_: &crate::hir::Callee| Some(&[(1_u32, 0_u32)][..]);
        assert!(names_item(&into_the_receiver, ValueId(0)), "the holder");
        assert!(names_item(&into_the_receiver, ValueId(3)), "the read");
        let nothing = |_: &crate::hir::Callee| Some(&[][..]);
        assert!(
            !names_item(&nothing, ValueId(3)),
            "a callee that keeps nothing"
        );
    }

    #[test]
    fn stores_propagate_around_a_mutual_recursion_cycle() {
        let function = |name: &str, callee: &str, args: Vec<ValueId>, writes: bool| {
            let mut func = branching();
            func.name = name.to_owned();
            func.return_type = HirType::Void;
            func.params[0].ty = HirType::Erased;
            let mut item = func.params[0].clone();
            item.name = "item".to_owned();
            func.params.push(item);
            func.values = (0..2)
                .map(|slot| Op {
                    kind: OpKind::Param(slot),
                    ty: HirType::Erased,
                    origin: origin(),
                })
                .collect();
            let void = |kind| Op {
                kind,
                ty: HirType::Void,
                origin: origin(),
            };
            func.values.push(void(OpKind::Call {
                callee: Callee::Direct(callee.to_owned()),
                args,
                frame: None,
            }));
            if writes {
                func.values.push(void(OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(1),
                }));
            }
            func.blocks = vec![Block {
                params: Vec::new(),
                ops: if writes {
                    vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)]
                } else {
                    vec![ValueId(0), ValueId(1), ValueId(2)]
                },
                terminator: Terminator::Return(None),
            }];
            func
        };

        // Only write has a store instruction. delegate turns (1, 0) into
        // (0, 1) by swapping its arguments. The swapped pair also has to
        // reach write, and then the original pair has to reach delegate.
        let mut program = crate::hir::Program {
            funcs: vec![
                function("write", "delegate", vec![ValueId(0), ValueId(1)], true),
                function("delegate", "write", vec![ValueId(1), ValueId(0)], false),
            ],
            ..crate::hir::Program::default()
        };
        let writer = Callee::Direct("write".to_owned());
        let delegate = Callee::Direct("delegate".to_owned());
        let stores = StoreRelations::of(&program);
        assert_eq!(stores.get(&writer), Some(&[(0, 1), (1, 0)][..]));
        assert_eq!(stores.get(&delegate), Some(&[(0, 1), (1, 0)][..]));

        // The same cycle with the store removed converges to empty.
        program.funcs[0].blocks[0].ops.pop();
        let stores = StoreRelations::of(&program);
        assert_eq!(stores.get(&writer), Some(&[][..]));
        assert_eq!(stores.get(&delegate), Some(&[][..]));
    }

    /// A frame object stays live for as long as anything names it. Without
    /// this, `%1` dies at the `Erase` in block 1 and `rc::release_value` gives
    /// its fields back before block 3 reads them.
    #[test]
    fn a_frame_object_outlives_the_erase_that_names_it() {
        let live = analyze(&joining()).expect("complete liveness");
        assert!(live.live_out(BlockId(1)).contains(&ValueId(1)));
        assert!(live.live_in(BlockId(3)).contains(&ValueId(1)));
    }

    #[test]
    fn a_value_is_live_along_the_path_that_reads_it() {
        let func = branching();
        let live = analyze(&func).expect("complete liveness");

        // %1 is read only in block 1, so it must survive the branch.
        assert!(live.live_out(BlockId(0)).contains(&ValueId(1)));
        assert!(live.live_in(BlockId(1)).contains(&ValueId(1)));

        // ...and not down the other arm, which never mentions it. This is the
        // asymmetry a release has to respect: freeing `%1` at the end of block 0
        // would free something block 1 goes on to read.
        assert!(!live.live_in(BlockId(2)).contains(&ValueId(1)));
    }

    #[test]
    fn a_live_range_ends_where_the_last_read_is() {
        let func = branching();
        let live = analyze(&func).expect("complete liveness");

        // `%1` arrives live in block 1, is read there, and nothing follows.
        assert!(live.dies_in(BlockId(1), ValueId(1)));
        // It does not die in block 0: block 1 still needs it.
        assert!(!live.dies_in(BlockId(0), ValueId(1)));
        // And it was never available in block 2 at all.
        assert!(!live.dies_in(BlockId(2), ValueId(1)));
    }

    #[test]
    fn a_loop_keeps_its_carried_values_live_around_the_back_edge() {
        // The case a fixpoint is needed for: a value defined in the body and
        // passed back to the header is live *out* of the body, which one
        // backward pass in block order would not see.
        let values = vec![
            op(OpKind::ConstFloat(0.0)), // %0
            op(OpKind::BlockParam(0)),   // %1
            op(OpKind::Binary {
                // %2
                op: crate::hir::BinOp::Lt,
                lhs: ValueId(1),
                rhs: ValueId(0),
            }),
            op(OpKind::Binary {
                // %3  the back edge's argument
                op: crate::hir::BinOp::Add,
                lhs: ValueId(1),
                rhs: ValueId(0),
            }),
        ];
        let func = Func {
            name: "loop".to_owned(),
            params: Vec::new(),
            return_type: HirType::Float { bits: 64 },
            values,
            blocks: vec![
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(0)],
                    terminator: Terminator::Jump {
                        target: BlockId(1),
                        args: vec![ValueId(0)],
                    },
                },
                Block {
                    params: vec![ValueId(1)],
                    ops: vec![ValueId(2)],
                    terminator: Terminator::Branch {
                        cond: ValueId(2),
                        then_target: BlockId(2),
                        then_args: Vec::new(),
                        else_target: BlockId(3),
                        else_args: Vec::new(),
                    },
                },
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(3)],
                    terminator: Terminator::Jump {
                        target: BlockId(1),
                        args: vec![ValueId(3)],
                    },
                },
                Block {
                    params: Vec::new(),
                    ops: Vec::new(),
                    terminator: Terminator::Return(Some(ValueId(1))),
                },
            ],
            origin: origin(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
            written_return: None,
            result_absent: crate::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        };

        let live = analyze(&func).expect("complete liveness");
        // The header parameter is read in the body and in the exit, so it is
        // live across the whole loop.
        assert!(live.live_out(BlockId(1)).contains(&ValueId(1)));
        assert!(live.live_in(BlockId(2)).contains(&ValueId(1)));
        // `%0` is the constant the loop compares against every iteration, so it
        // stays live around the back edge -- which is exactly what one backward
        // pass in block order would miss.
        assert!(live.live_in(BlockId(2)).contains(&ValueId(0)));

        // `%3` is defined in the body and read by the body's own terminator, so
        // it is not live on entry to the body: it does not exist yet. Getting
        // this wrong makes it live in the body, therefore live out of the
        // header, therefore *available* at the header -- a block that cannot
        // name it, because the definition does not dominate. Under reference
        // counting that becomes a release the SSA verifier rejects, which is a
        // long way from the mistake. Every loop that carries an object has this
        // shape.
        assert!(!live.live_in(BlockId(2)).contains(&ValueId(3)));
        assert!(!live.live_in(BlockId(1)).contains(&ValueId(3)));
        assert!(!live.available(BlockId(1)).contains(&ValueId(3)));
        // It is available in the body and dies there. Not "live out": the back
        // edge *reads* it, and a read is where a live range ends, not something
        // that extends it past the terminator. The header's parameter is a
        // different value that the edge supplies. This is what lets reference
        // counting hand the reference on as a move -- the value is transferred
        // and dying at the same point, so it needs neither a retain nor a
        // release.
        assert!(!live.live_out(BlockId(2)).contains(&ValueId(3)));
        assert!(live.available(BlockId(2)).contains(&ValueId(3)));
        assert!(live.dies_in(BlockId(2), ValueId(3)));
    }
}
