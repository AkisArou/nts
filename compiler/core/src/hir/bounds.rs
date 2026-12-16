//! Removing bounds checks that cannot fail.
//!
//! # Why this belongs next to the range analysis
//!
//! A bounds check asks whether `0 <= index < length`. That is a question about
//! intervals, and proving it is what an interval domain is *for* — so the
//! analysis that made loop counters into integers answers this one too, at no
//! extra cost.
//!
//! # What the check costs, and why it stays where it is not proven
//!
//! An unproven access keeps its test. Reading past the end would not fail on
//! its own: the allocator hands out large chunks, so the memory is mapped and
//! the read would quietly return whatever happened to be next. A missing check
//! is not a crash, it is a wrong answer — which is the failure this compiler
//! exists to avoid.
//!
//! # What is provable
//!
//! Two shapes, and between them most real indexing:
//!
//! - **A known length.** `[1, 2, 3][0]` and a loop over an array allocated in
//!   the same function: the length is a constant, so the guard `i < xs.length`
//!   refines `i` to a constant range and the interval settles it.
//! - **A guarded index.** `for (i = 0; i < xs.length; i++)` over an array that
//!   arrived from outside. The length is unknown, so no interval bounds it —
//!   what proves this is that the *same value* guards the loop, which is a
//!   relation rather than a range. See [`super::flow::Analysis::guarded_by`].

use super::facts::Facts;
use super::flow::Analysis;
use super::{BlockId, Callee, Func, HirType, OpKind, Program, TypeId, ValueId};

/// What the whole program says about lengths that one function cannot see for
/// itself: how long the arrays its fields point at are, and whether a typed
/// array keeps the length it was made with.
#[derive(Debug, Default)]
pub struct ProgramLengths {
    pub fields: super::fields::FieldFacts,
    /// No function can detach or resize a buffer, so a view made with a length
    /// of its own has that length for its whole life. `Default` says it may
    /// not, which proves nothing.
    pub views_hold: bool,
    /// Which storage each object type's fields name, so a field write through
    /// one type is known to miss a field read through another. `Default`
    /// knows none, and then every field write may store every field.
    pub storage: FieldStorage,
}

impl ProgramLengths {
    #[must_use]
    pub fn of(program: &Program, analyses: &[Analysis]) -> Self {
        Self {
            fields: super::fields::lengths(program, analyses),
            views_hold: !buffers_can_move(program),
            storage: FieldStorage::of(program),
        }
    }
}

/// The storage a field of an object type names, numbered: one number for
/// every `(type, field)` that names the same slot of an object
/// ([`super::memory::field_storage`]). A class's field and the same field
/// read through a subclass, an interface view or an anonymous object type
/// share a number, so a write through any of them may replace what a read
/// through another returned.
#[derive(Debug, Default)]
pub struct FieldStorage {
    keys: rustc_hash::FxHashMap<(TypeId, u32), usize>,
}

impl FieldStorage {
    fn of(program: &Program) -> Self {
        let mut named = std::collections::BTreeMap::new();
        let mut keys = rustc_hash::FxHashMap::default();
        for layout in &program.layouts {
            for (index, field) in layout.fields.iter().enumerate() {
                let next = named.len();
                let key = *named
                    .entry(super::memory::field_storage(field))
                    .or_insert(next);
                for &ty in &layout.types {
                    keys.insert((ty, u32::try_from(index).unwrap_or(u32::MAX)), key);
                }
            }
        }
        Self { keys }
    }

    /// Whether a write of `field` of a `written` object may store the slot a
    /// read of `field` of a `read` object loads. Yes unless both name a known
    /// storage and the two differ: a type this table does not lay out may be
    /// anything.
    fn may_store(&self, written: (&HirType, u32), read: (&HirType, u32)) -> bool {
        let key = |(ty, field): (&HirType, u32)| match ty {
            HirType::Managed(super::ManagedType::Object(id)) => self.keys.get(&(*id, field)),
            _ => None,
        };
        match (key(written), key(read)) {
            (Some(one), Some(two)) => one == two,
            _ => true,
        }
    }
}

/// The runtime's two ways to take a buffer's bytes from a view that holds it:
/// `transfer`, which detaches the source, and `resize`, which can leave a
/// view of a fixed length past the end. A view over a moved buffer reads as
/// empty (`nts_view_length`), which is a length its construction does not say.
const MOVES_A_BUFFER: &[&str] = &["nts_buffer_transfer", "nts_buffer_resize"];

/// Whether any function in the program can detach or resize a buffer.
///
/// A whole-program answer for the reason [`super::arrays_can_grow`] is one:
/// whatever holds a buffer can pass it anywhere, so a call in one function
/// moves the bytes a view in another reads. Nothing else does it -- the
/// runtimes free a buffer's bytes only when the buffer itself is gone -- so a
/// program without either call has views whose lengths never change.
fn buffers_can_move(program: &Program) -> bool {
    program.funcs.iter().flat_map(|func| &func.values).any(|op| {
        matches!(
            &op.kind,
            OpKind::Call { callee: Callee::External(name), .. } if MOVES_A_BUFFER.contains(&name.as_str())
        )
    })
}

/// Turn off the checks that cannot fail, and report how many.
pub fn eliminate_checks(func: &mut Func, analysis: &Analysis, lengths: &ProgramLengths) -> usize {
    let mut removed = 0;
    let least = super::loops::least_lengths(func, analysis);
    // Read once. Clearing a `checked` flag below changes no value's operands,
    // and each question reads the readers' kinds as they are then.
    let readers = super::ArrayReaders::new();
    for access in checked_accesses(func, analysis.growable(), &lengths.storage) {
        let Access {
            at,
            value,
            array,
            index,
            guards_hold,
            read_before,
        } = access;
        if !read_before
            && !provably_in_bounds(
                func,
                analysis,
                lengths,
                &least,
                &readers,
                at,
                array,
                index,
                guards_hold,
            )
        {
            continue;
        }
        match &mut func.values[value.0 as usize].kind {
            OpKind::ArrayGet { checked, .. } | OpKind::ArraySet { checked, .. } => {
                *checked = false;
                removed += 1;
            }
            // A code unit is retyped where it stops being able to be NaN.
            //
            // `charCodeAt` is `f64` because out of range it answers NaN, and
            // that is the whole of why: in range it is a `uint16`, and
            // `nts_unit` returns one. This is the line that proves the index
            // is in range, so it is the line where the double stops being
            // the honest type.
            //
            // `specialize` already believes this -- its `usable` arm says a
            // `checked: false` read "is a `uint16`: integral, in range, and
            // not NaN" -- but it can only act through a class that *pays*,
            // and a comparison does not pay. `quoteJSONString` classifies
            // every unit against `92`, `32`, `34` and `55296` and does no
            // arithmetic at all, so the class was declined and every
            // comparison stayed floating point. The fact does not depend on
            // what the value is later used for.
            OpKind::StringUnitAt { checked, .. } => {
                *checked = false;
                func.values[value.0 as usize].ty = HirType::Int {
                    bits: 32,
                    signed: true,
                };
                removed += 1;
            }
            _ => {}
        }
    }
    removed
}

/// A checked array or string access, where it is, whether the guards
/// that let control into its block still hold there, and whether a read of
/// the same slot has already proven it on every path ([`read_slots`]).
struct Access {
    at: BlockId,
    value: ValueId,
    array: ValueId,
    index: ValueId,
    guards_hold: bool,
    read_before: bool,
}

/// Every checked access in `func`, in block order.
///
/// Whether anything since the top of a block may have changed an array's
/// length, and with it what the guard that let control in proved, is tracked
/// per block. See [`may_move_a_length`]. An array's length moves only where
/// some array can change length at all; a view's, wherever a call could detach
/// or resize its buffer, which no array-length question asks.
fn checked_accesses(func: &Func, growable: bool, storage: &FieldStorage) -> Vec<Access> {
    let mut accesses = Vec::new();
    let mut read = read_slots(func);
    for (index, block) in func.blocks.iter().enumerate() {
        let at = BlockId(u32::try_from(index).unwrap_or(0));
        let mut moved = false;
        let mut slots = read[index].take().unwrap_or_default();
        for value in &block.ops {
            if may_move_a_length(&func.values[value.0 as usize].kind) {
                moved = true;
                slots.clear();
                continue;
            }
            let (OpKind::ArrayGet {
                array,
                index: index_value,
                checked: true,
            }
            | OpKind::ArraySet {
                array,
                index: index_value,
                checked: true,
                ..
            }
            | OpKind::StringUnitAt {
                string: array,
                index: index_value,
                checked: true,
            }) = func.values[value.0 as usize].kind
            else {
                continue;
            };
            let view = matches!(
                func.values[array.0 as usize].ty,
                HirType::Managed(super::ManagedType::View(_) | super::ManagedType::AnyView)
            );
            accesses.push(Access {
                at,
                value: *value,
                array,
                index: index_value,
                guards_hold: !moved || (!growable && !view),
                read_before: slots
                    .iter()
                    .any(|&(of, at)| at == index_value && same_array(func, storage, of, array)),
            });
            stopping_read(func, *value, &mut slots);
        }
    }
    accesses
}

/// The slots `(array, index)` a checked element read has proven on every path
/// to the top of each block; `None` for a block nothing reaches.
///
/// **A checked read returns only with an element** ([`super::may_stop`]): out
/// of range it stops the program rather than answering `undefined`. So once it
/// has returned, `0 <= index < length` holds, and goes on holding until
/// something can make that array shorter. Only a call can
/// ([`may_move_a_length`]); a store that grows an array only lengthens it. A
/// later access of the same slot needs no check, and a store there cannot
/// grow:
///
/// ```text
/// const top = piles[pile];      // stops out of range
/// if (top === null) throw ...;
/// piles[pile] = top.next;       // the slot exists: no check, no growth
/// ```
///
/// `awfy-towers` is that shape, twice. Unproven, each store kept a growing
/// write, and one growing write puts its array behind the growable
/// representation.
///
/// A forward must-analysis: a block starts from what holds at the end of
/// *every* predecessor, an op that may shorten an array empties the set, and a
/// stopping read adds its slot. Edges:
///
/// - The read's own stop takes no edge: it ends the program, and no handler
///   sees it. A `throw` is a jump the lowering emits, so an edge into a
///   handler is a terminator edge and carries what held where it was taken.
/// - The one edge that leaves mid-block is an `await`'s rejection. It carries
///   nothing, as the resumption after any suspension does: `await`, `yield`
///   and `suspend` all empty the set, on every edge out of them.
/// - A block nothing reaches (a generator's resumption reached only through
///   its dispatch included) starts from nothing proven.
fn read_slots(func: &Func) -> Vec<Option<Vec<(ValueId, ValueId)>>> {
    let mut entry: Vec<Option<Vec<(ValueId, ValueId)>>> = vec![None; func.blocks.len()];
    let Some(first) = entry.first_mut() else {
        return entry;
    };
    *first = Some(Vec::new());
    let mut work = vec![0_usize];
    while let Some(at) = work.pop() {
        let Some(block) = func.blocks.get(at) else {
            continue;
        };
        let mut slots = entry[at].clone().unwrap_or_default();
        let mut edges = Vec::new();
        for value in &block.ops {
            let kind = &func.values[value.0 as usize].kind;
            if let OpKind::Await {
                rejects_to: Some(rejection),
                ..
            } = kind
            {
                edges.push((rejection.handler, Vec::new()));
            }
            if may_move_a_length(kind) {
                slots.clear();
            } else {
                stopping_read(func, *value, &mut slots);
            }
        }
        edges.extend(
            block
                .terminator
                .successors()
                .into_iter()
                .map(|target| (target, slots.clone())),
        );
        for (target, incoming) in edges {
            let Some(held) = entry.get_mut(target.0 as usize) else {
                continue;
            };
            let next = match held {
                None => incoming,
                Some(old) => old
                    .iter()
                    .copied()
                    .filter(|slot| incoming.contains(slot))
                    .collect(),
            };
            if held.as_ref() != Some(&next) {
                *held = Some(next);
                work.push(target.0 as usize);
            }
        }
    }
    entry
}

/// Add the slot a checked element read proves once it has returned.
///
/// Only a read that stops out of range proves one. [`super::may_stop`] says
/// which reads may stop, which is the safe direction for keeping a read; a
/// proof needs the read that *must*, so a checked read of an erased slot,
/// which [`answer_erased_reads`] turns into `undefined` out of range, proves
/// nothing.
fn stopping_read(func: &Func, value: ValueId, slots: &mut Vec<(ValueId, ValueId)>) {
    let op = &func.values[value.0 as usize];
    if let OpKind::ArrayGet { array, index, .. } = op.kind
        && super::may_stop(op)
        && !answers_undefined_out_of_range(func, array)
        && !slots.contains(&(array, index))
    {
        slots.push((array, index));
    }
}

/// Whether a checked read of this array answers `undefined` out of range
/// rather than stopping: an erased slot has room for it. The one condition
/// [`answer_erased_reads`] rewrites under and [`stopping_read`] refuses.
fn answers_undefined_out_of_range(func: &Func, array: ValueId) -> bool {
    matches!(
        &func.value(array).ty,
        HirType::Managed(super::ManagedType::Array(element)) if **element == HirType::Erased
    )
}

/// A checked store behind a capture can use dense storage only when the index
/// has a current slot or is the current length. A larger index creates holes.
pub(super) fn captured_store_may_make_holes(
    func: &Func,
    is_capture: impl Fn(ValueId) -> bool,
) -> bool {
    // No program-wide storage table here: `Default` lets every field write
    // store every field, so two reads are the same array only when nothing
    // writes that field at all.
    let lengths = ProgramLengths::default();
    let mut candidates = checked_accesses(func, true, &lengths.storage)
        .into_iter()
        .filter(|access| {
            matches!(func.value(access.value).kind, OpKind::ArraySet { .. })
                && is_capture(access.array)
        })
        .peekable();
    if candidates.peek().is_none() {
        return false;
    }
    let whole = super::flow::Whole {
        growable: true,
        ..Default::default()
    };
    let analysis = super::flow::analyze_with(
        func,
        &super::flow::Context {
            params: &[],
            caps: &rustc_hash::FxHashMap::default(),
            param_lengths: &[],
            whole: &whole,
            written: &super::flow::Written::default(),
        },
    );
    let least = super::loops::least_lengths(func, &analysis);
    let readers = super::ArrayReaders::new();
    candidates.any(|access| {
        !appends_at_current_length(func, &lengths.storage, &access)
            && !provably_in_bounds(
                func,
                &analysis,
                &lengths,
                &least,
                &readers,
                access.at,
                access.array,
                access.index,
                access.guards_hold,
            )
    })
}

fn appends_at_current_length(func: &Func, storage: &FieldStorage, access: &Access) -> bool {
    if !matches!(func.value(access.index).kind, OpKind::Length(array)
        if same_array(func, storage, array, access.array))
    {
        return false;
    }
    let block = &func.blocks[access.at.0 as usize];
    let Some(index) = block.ops.iter().position(|op| *op == access.index) else {
        return false;
    };
    block.ops[index + 1..]
        .iter()
        .take_while(|op| **op != access.value)
        .all(|op| {
            let kind = &func.value(*op).kind;
            !may_move_a_length(kind) && !matches!(kind, OpKind::ArraySet { .. })
        })
}

/// Prove a program's growing index stores in range, as though none of them
/// grew, and unchecked them all if every one is; how many it unchecked.
///
/// `arrays_can_grow` is whole-program: one store that might append, and no
/// allocated length is trusted anywhere -- not in this function, not through a
/// parameter, not as the JVM's bare array. `new Array(n)` filled and updated by
/// `for (i = 0; i < n; i++) xs[i] = ...` is such a store, because its index is
/// not a constant, and `growth-fixed` paid for it on every element: checked
/// reads, a store that may call out to grow, and a loop clang could neither keep
/// `xs[i - 1]` in a register for nor stop vectorizing into a store-forwarding
/// stall. 4.2x on that loop.
///
/// **The assumption proves itself or is dropped.** Where the stores are the
/// only thing in the program that could change a length, the program is
/// analyzed as though nothing does, and each store asked whether it is in range
/// under that analysis, by the same predicate [`eliminate_checks`] uses. If all
/// of them are, no execution can grow an array: the first store that would grow
/// one runs in a prefix of the execution where nothing has grown yet, every fact
/// the analysis derived holds over that prefix, and those facts put its index
/// in range. So every store is unchecked, `arrays_can_grow` answers no from then
/// on, and every later pass trusts allocated lengths. If any store is not
/// proven, nothing changes. A call that can change a length -- `push`, a native
/// call handed an array -- leaves the program as it was, unanalyzed here.
pub fn prove_stores_cannot_grow(
    program: &mut Program,
    roots: super::reachable::Roots<'_>,
) -> usize {
    let mut stores = false;
    for func in &program.funcs {
        for op in &func.values {
            if super::call_may_grow(&op.kind) {
                return 0;
            }
            stores |= super::store_may_grow(func, &op.kind);
        }
    }
    if !stores {
        return 0;
    }
    let analyses = super::interprocedural::analyze_assuming(program, roots, false);
    let lengths = ProgramLengths::of(program, &analyses);
    let mut proven = Vec::new();
    for (at, (func, analysis)) in program.funcs.iter().zip(&analyses).enumerate() {
        // Once per function, at the first store that asks: each is a walk over
        // it, and nothing here changes it.
        let least = std::cell::OnceCell::new();
        let readers = super::ArrayReaders::new();
        for access in checked_accesses(func, false, &lengths.storage) {
            if !super::store_may_grow(func, &func.values[access.value.0 as usize].kind) {
                continue;
            }
            if !access.read_before
                && !provably_in_bounds(
                    func,
                    analysis,
                    &lengths,
                    least.get_or_init(|| super::loops::least_lengths(func, analysis)),
                    &readers,
                    access.at,
                    access.array,
                    access.index,
                    access.guards_hold,
                )
            {
                return 0;
            }
            proven.push((at, access.value));
        }
    }
    for &(at, value) in &proven {
        if let OpKind::ArraySet { checked, .. } =
            &mut program.funcs[at].values[value.0 as usize].kind
        {
            *checked = false;
        }
    }
    proven.len()
}

/// Whether an index is provably a valid slot of an array.
#[allow(clippy::too_many_arguments)]
fn provably_in_bounds(
    func: &Func,
    analysis: &Analysis,
    lengths: &ProgramLengths,
    least: &super::loops::LeastLengths,
    readers: &super::ArrayReaders,
    at: BlockId,
    array: ValueId,
    index: ValueId,
    guards_hold: bool,
) -> bool {
    // Asked *at this block*, since what proves an index in bounds is usually
    // the guard that let control in rather than anything about its definition.
    let facts = analysis.get_at(at, index);
    // The index has to name a slot at all: a whole number, not NaN, not
    // negative. `-0` would be a valid slot but the flag means "may be", and a
    // may-be is not a proof.
    if facts.is_bottom() || !facts.integral() || facts.maybe_nan || facts.lo < 0.0 {
        return false;
    }

    // Where the length is known, the interval settles it. The *smallest*
    // possible length is what has to exceed the index, since a larger one only
    // helps.
    // Two independent sources, and either alone can settle it: what the
    // container's *shape* says, and what the program proved about a length it
    // read for itself. `BOTTOM` from the first means "nothing structural to
    // say" rather than an empty set, so it is not narrowed into.
    let structural = length_facts(func, analysis, lengths, least, readers, at, array);
    let computed = computed_length(func, analysis, at, array);
    let length = if structural.is_bottom() {
        computed
    } else {
        structural.narrow(computed)
    };
    if !length.is_bottom() && facts.hi < length.lo {
        return true;
    }

    // Otherwise the index must be guarded by this array's own length. The
    // interval domain cannot see that -- both are unknown numbers -- but the
    // comparison that guards the block relates them, while nothing since the
    // block's top has moved a length.
    let growable = analysis.growable();
    guards_hold
        && analysis.guarded_by(at, index, |candidate| {
            names_the_length_of(func, &lengths.storage, readers, growable, array, candidate)
        })
}

/// Whether an op may change an array's length: what a guard at the top of its
/// block compared an index against.
///
/// **A guard proves `i < xs.length` of a length read before it.** The relation
/// holds at the top of the block the guard lets control into (`flow.rs`
/// `relations`) and was trusted for every read in that block, so
///
/// ```text
/// for (let i = 0; i < xs.length; i++) { xs.pop(); s += xs[i]; }
/// ```
///
/// read past the end, unchecked, whenever `i` was the length the pop left: the
/// slot `pop` had just emptied, released under reference counting, where node
/// answers `undefined` (outcomes/a-read-guarded-by-a-length-a-pop-then-shrinks).
///
/// So the relation holds only up to the first op that may move a length: a
/// runtime helper that changes one ([`super::changes_array_length`]), and any
/// call that can run code -- the program's own, a closure's, a method's, the
/// host's, or a runtime helper not known to run none. A helper that stores
/// nothing ([`super::runtime::stores_nothing`]), and an array helper that runs
/// no other code ([`super::keeps_field_borrows`]) and changes no length, leave
/// it. For an array this matters only where some array in the program can
/// change length at all ([`super::arrays_can_grow`]); where none can, a length
/// read anywhere is the length everywhere. A view's length moves with its
/// buffer, detached or resized by a call, whatever arrays do.
///
/// **Exhaustive, and failing closed.** [`read_slots`] keeps a slot proven
/// across every op this answers no for, so a new kind of op has to say here
/// whether it can shorten an array before anything compiles. A kind that
/// suspends, registers a reaction, writes native memory or stays effectful
/// until a later pass gives it meaning answers yes. A store that grows an
/// array answers no: it only lengthens one, and nothing proven here is an
/// upper bound.
fn may_move_a_length(kind: &OpKind) -> bool {
    match kind {
        OpKind::Call {
            callee: super::Callee::External(name),
            args,
            ..
        } => {
            super::changes_array_length(name, args)
                || !(super::runtime::stores_nothing(name) || super::keeps_field_borrows(name))
        }
        OpKind::Call { .. }
        | OpKind::Await { .. }
        | OpKind::Yield { .. }
        | OpKind::Suspend { .. }
        | OpKind::PromiseSubscribe { .. }
        | OpKind::Validation(..)
        | OpKind::NativeStore { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. }
        | OpKind::NativeFree { .. } => true,
        OpKind::Optional { .. }
        | OpKind::OptionalDefined(..)
        | OpKind::OptionalPayload(..)
        | OpKind::ConstHandle(..)
        | OpKind::NativeLoad { .. }
        | OpKind::NativeLocal { .. }
        | OpKind::ObjcClass { .. }
        | OpKind::ObjcSelector { .. }
        | OpKind::NativeSizeOf(..)
        | OpKind::NativeMalloc { .. }
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeStringView { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. }
        | OpKind::NativeBridge { .. }
        | OpKind::NativeBlock { .. }
        | OpKind::DelegateInvoke { .. }
        | OpKind::Param(..)
        | OpKind::BlockParam(..)
        | OpKind::ConstInt(..)
        | OpKind::ConstFloat(..)
        | OpKind::DispatchSlot(..)
        | OpKind::ConstBool(..)
        | OpKind::ConstString(..)
        | OpKind::RegExpMatcher(_)
        | OpKind::Provided(..)
        | OpKind::ConstTemplate { .. }
        | OpKind::Erase { .. }
        | OpKind::TagOf { .. }
        | OpKind::Unerase { .. }
        | OpKind::Binary { .. }
        | OpKind::StringFragment { .. }
        | OpKind::ConcatParts(_)
        | OpKind::Unary { .. }
        | OpKind::Convert(..)
        | OpKind::FieldView { .. }
        | OpKind::Return(..)
        | OpKind::ArrayNew { .. }
        | OpKind::Length(..)
        | OpKind::ArrayGet { .. }
        | OpKind::ArraySet { .. }
        | OpKind::Retain(..)
        | OpKind::Release(..)
        | OpKind::StringUnitAt { .. }
        | OpKind::GlobalGet(..)
        | OpKind::GlobalSet { .. }
        | OpKind::ConstNull
        | OpKind::RefusedString
        | OpKind::ConstUndefined
        | OpKind::ObjectNew { .. }
        | OpKind::CellReady { .. }
        | OpKind::ClosureStatic
        | OpKind::InstanceOf { .. }
        | OpKind::ViewOfClass { .. }
        | OpKind::FieldGet { .. }
        | OpKind::SharedFieldGet { .. }
        | OpKind::OpenFieldGet { .. }
        | OpKind::OpenFieldSet { .. }
        | OpKind::FieldSet { .. } => false,
    }
}

/// Whether a value *is* this array's length, however it is spelled.
///
/// `Length(a)` is the obvious spelling. The other one is the value `a` was
/// allocated with, which is the same number and is the one actually compared
/// against in the shape `xs.map(f)` lowers to:
///
/// ```text
/// n = Length(xs); ys = ArrayNew(n); for (i = 0; i < n; i++) { ys[i] = ... }
/// ```
///
/// The guard names `n`, and `n` is `Length(xs)` rather than `Length(ys)`, so
/// asking only the obvious question left a bounds check on every store into an
/// array that cannot be too small by construction.
///
/// Only where the allocated length is exact: a growable array's length is what
/// `push` has made it, not what it was asked for.
/// Whether two values name the same array.
///
/// Two loads of one global are two SSA values and one array.
/// `for (i = 0; i < A.length; i++) A[i]` reads a module-level `A` twice, once
/// for the length and once for the element, so comparing the ids alone left
/// every bounds check standing -- while the identical loop over a *parameter*
/// had none, because there the array is one value.
///
/// Sound while nothing writes that global. A store between the two reads could
/// leave a shorter array in the slot, and then the length proved of the first
/// does not bound the second. Asked of the whole function rather than of the
/// span between them, which is coarser and needs no order.
fn same_array(func: &Func, storage: &FieldStorage, a: ValueId, b: ValueId) -> bool {
    if a == b {
        return true;
    }
    match (
        &func.values[a.0 as usize].kind,
        &func.values[b.0 as usize].kind,
    ) {
        (OpKind::GlobalGet(one), OpKind::GlobalGet(two)) => {
            one == two
                && !func
                    .values
                    .iter()
                    .any(|op| matches!(op.kind, OpKind::GlobalSet { global, .. } if global == *one))
        }
        // And two reads of one **field**, which is the same sentence the
        // paragraph above writes about a global and which this function
        // implemented for only one of them.
        //
        //     for (let i = 0; i < this.bodies.length; i += 1) {
        //       const b = this.bodies[i];
        //
        // `this.bodies` is read twice -- once for the bound, once for the
        // element -- so the ids differ and every check stood, while the
        // identical loop through `const items = this.bodies` had none. The JVM
        // lane found it in `awfy-nbody`'s AOT code: 982 bytes against the
        // reference's 647 on identical arithmetic, with 3 `invoke-static` to
        // `NtsRuntime.bounds` and 2 `pThrowArrayBounds` in the innermost loop,
        // and the `unchecked` read beside them proving the prover works when it
        // can see.
        (
            OpKind::FieldGet {
                object: one,
                field: first,
            },
            OpKind::FieldGet {
                object: two,
                field: second,
            },
        ) => {
            if one != two || first != second {
                return false;
            }
            let read = (&func.values[one.0 as usize].ty, *first);
            // Sound while nothing writes that field. Asked of the whole
            // function rather than of the span between the reads -- coarser,
            // and needs no order, which is the choice the global arm already
            // made.
            //
            // A write counts when it may store the same *storage*, whatever
            // type it is written through: `s.items = shorter` through a
            // `Sub` replaces the array `b.items` read through a `Box` when
            // `b` is that `Sub`. Asking for the holder's exact type let that
            // write by, and a store proven by the first read then wrote past
            // the shorter array's end. The storage still tells fields apart:
            // `body.vx = ...` writes a `Body`'s field 0 and does not veto a
            // proof about an `NBodySystem`'s field 0, which is every
            // interesting loop.
            let written = func.values.iter().any(|op| match &op.kind {
                OpKind::FieldSet { object, field, .. } => {
                    storage.may_store((&func.values[object.0 as usize].ty, *field), read)
                }
                OpKind::OpenFieldSet { arms, .. } => arms.iter().any(|arm| {
                    storage.may_store(
                        (
                            &HirType::Managed(super::ManagedType::Object(arm.ty)),
                            arm.field,
                        ),
                        read,
                    )
                }),
                _ => false,
            });
            // And while the object does not reach a call, which could write the
            // field from the other side. The global arm does not ask this and
            // is exposed to the same thing through a callee; this one asks
            // because the shape it exists for -- a receiver in a loop -- calls
            // more often than a module global is assigned.
            let escapes = func
                .values
                .iter()
                .any(|op| matches!(&op.kind, OpKind::Call { args, .. } if args.contains(one)));
            !written && !escapes
        }
        _ => false,
    }
}

fn names_the_length_of(
    func: &Func,
    storage: &FieldStorage,
    readers: &super::ArrayReaders,
    growable: bool,
    array: ValueId,
    candidate: ValueId,
) -> bool {
    let candidate = widened_from(func, candidate);
    if let OpKind::Length(of) = func.values[candidate.0 as usize].kind
        && same_array(func, storage, of, array)
    {
        return true;
    }
    // A typed array's `.length`, which lowers to the runtime's read of the
    // view's own count, `nts_view_length`. What may change it between the
    // guard and the read -- a buffer detached or resized -- is a call, which
    // `may_move_a_length` already ends the guard at.
    if let OpKind::Call {
        callee: super::Callee::External(name),
        args,
        ..
    } = &func.values[candidate.0 as usize].kind
        && name == "nts_view_length"
        && let [of] = args[..]
        && same_array(func, storage, of, array)
    {
        return true;
    }
    matches!(
        func.values[array.0 as usize].kind,
        OpKind::ArrayNew { length, .. } if length == candidate
    ) && super::allocated_length_is_exact(func, readers, array, growable)
}

/// The value a length was converted from, where the conversion cannot change
/// it: to a 64-bit integer or a double, either of which holds every length
/// exactly. The guard compares a 64-bit loop counter with the length it
/// widened (`i < data.length` over a view, whose count is a double). A
/// narrowing conversion is not seen through: a typed array may be longer than
/// an `int32` holds, and the wrapped value would bound nothing.
fn widened_from(func: &Func, value: ValueId) -> ValueId {
    match (
        &func.values[value.0 as usize].kind,
        &func.values[value.0 as usize].ty,
    ) {
        (OpKind::Convert(from), HirType::Int { bits: 64, .. } | HirType::Float { bits: 64 }) => {
            *from
        }
        _ => value,
    }
}

/// A length the program computed for itself, refined by whatever guarded this
/// block.
///
/// `if (word.length > 0) { word.charCodeAt(0) }` is the shape, and nothing
/// structural can prove it: a slice's length is `[0, n]` whatever it was cut
/// from, and it is the *branch* that rules out the empty case. The fact is
/// already there — `word.length` is an ordinary value and the comparison
/// narrowed it — so all this does is look.
///
/// # Why only for a string
///
/// A string's length is fixed for its lifetime, so `Length(s)` is the same
/// number wherever it is read and a fact proved about it anywhere holds here.
/// An array's is not: `push` makes a length read from before it a fact about
/// the past, and using one to bound a later index would remove a check that
/// can fail.
fn computed_length(func: &Func, analysis: &Analysis, at: BlockId, array: ValueId) -> Facts {
    if !matches!(
        func.values[array.0 as usize].ty,
        super::HirType::Managed(super::ManagedType::String)
    ) {
        return Facts::TOP;
    }
    let mut known = Facts::TOP;
    for (index, value) in func.values.iter().enumerate() {
        if matches!(value.kind, OpKind::Length(of) if of == array) {
            let length = analysis.get_at(at, ValueId(u32::try_from(index).unwrap_or(0)));
            if !length.is_bottom() {
                known = known.narrow(length);
            }
        }
    }
    known
}

/// What is known about an array's — or a string's — length.
///
/// A literal's is written down in the literal, which is what makes a scan over
/// one provably in bounds without any reasoning about the loop. The count is of
/// UTF-16 code units and not of characters, because that is what `length` means:
/// an emoji is two.
fn length_facts(
    func: &Func,
    analysis: &Analysis,
    lengths: &ProgramLengths,
    least: &super::loops::LeastLengths,
    readers: &super::ArrayReaders,
    at: BlockId,
    array: ValueId,
) -> Facts {
    match &func.values[array.0 as usize].kind {
        // The array a field points at, whose length `hir::fields` works out
        // over the whole program -- the only way to know it, since a method
        // that reads `this.flags` has no allocation in front of it to look at.
        OpKind::FieldGet { object, field } => match &func.values[object.0 as usize].ty {
            super::HirType::Managed(super::ManagedType::Object(ty)) => lengths
                .fields
                .get(&(*ty, *field))
                .copied()
                .unwrap_or(Facts::BOTTOM),
            _ => Facts::BOTTOM,
        },
        OpKind::ArrayNew { length, .. }
            if super::allocated_length_is_exact(func, readers, array, analysis.growable()) =>
        {
            analysis.get_at(at, *length)
        }
        // Not exact, because something here pushes onto it: but if nothing here
        // can shorten it, at least what it was allocated with and what has
        // certainly been pushed since -- a lower bound, which is all a check
        // asks of a length. See `loops::LeastLengths`.
        OpKind::ArrayNew { .. } => least.at_least(array, at).map_or(Facts::BOTTOM, |least| {
            Facts::new(least, super::facts::U32_MAX, true, false, false)
        }),
        // The array a *parameter* points at, whose length the callers say. The
        // only way to know it inside a function handed a buffer to work on.
        OpKind::Param(slot) => analysis.param_length(*slot),
        // A typed array made with a length of its own -- `new Uint8Array(4096)`,
        // `new Uint8Array(buffer, 0, n)` -- has it for its whole life where no
        // function can detach or resize a buffer ([`ProgramLengths::views_hold`]).
        // The lowering has already refused every construction whose offset and
        // length do not fit the buffer, so the count is the view's. A tracking
        // view follows its buffer's length instead, and is not this.
        //
        // Without it a view built in the function that scans it kept a test of
        // its length on every element: `benchmarks/cases/bytes` reads 4096
        // bytes 64 times an op under `i < 4096`, and the Wasm lane priced the
        // tests at 10.5% of the row.
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } if lengths.views_hold && name == "nts_view_new" => match args[..] {
            [_, _, length, _, tracking]
                if matches!(
                    func.values[tracking.0 as usize].kind,
                    OpKind::ConstBool(false)
                ) =>
            {
                analysis.get_at(at, length)
            }
            _ => Facts::BOTTOM,
        },
        OpKind::ConstString(text) => {
            let units = text.encode_utf16().count();
            Facts::constant(f64::from(u32::try_from(units).unwrap_or(u32::MAX)))
        }
        _ => Facts::BOTTOM,
    }
}

/// Give each read of an erased slot that is still checked its JavaScript
/// answer: `undefined` for an index that names no element, rather than a trap.
/// Reports how many.
///
/// A checked read of a `double` slot traps out of range because there is no
/// `undefined` to put in a double. An erased slot has room for one, so the trap
/// is a refusal with nothing behind it: `const v = values[i]` over an
/// `unknown[]`, out of range, answered nothing where node answers `undefined`.
///
/// **After [`eliminate_checks`], and only for what it left checked.** A read
/// this file proved in range keeps its bare load; routing every erased read was
/// measured to put a call in `benchmarks/cases/erasure-stored-unknown`'s inner
/// loop, which is the read this pass must never reach. Before `place_allocations`
/// and `rc::insert`, because `nts_array_element` answers an owned value where
/// an `ArrayGet` borrows, and both passes have to see the call.
pub fn answer_erased_reads(func: &mut Func) -> usize {
    use super::{Absent, Callee, Op};
    let mut answered = 0;
    for block in 0..func.blocks.len() {
        let old = std::mem::take(&mut func.blocks[block].ops);
        let mut ops = Vec::with_capacity(old.len());
        for id in old {
            if let OpKind::ArrayGet {
                array,
                index,
                checked: true,
            } = func.value(id).kind
                && answers_undefined_out_of_range(func, array)
            {
                let origin = func.value(id).origin.clone();
                let push = |func: &mut Func, ops: &mut Vec<ValueId>, kind, ty| {
                    let value = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
                    func.values.push(Op {
                        kind,
                        ty,
                        origin: origin.clone(),
                    });
                    ops.push(value);
                    value
                };
                let erased = push(
                    func,
                    &mut ops,
                    OpKind::Erase {
                        value: array,
                        absent: Absent::Impossible,
                        slots: Absent::Impossible,
                    },
                    HirType::Erased,
                );
                let index = if func.value(index).ty == HirType::NUMBER {
                    index
                } else {
                    push(func, &mut ops, OpKind::Convert(index), HirType::NUMBER)
                };
                // An erased element is its own tag: there is no reference slot
                // whose null says nothing, so the absence it names is moot.
                let null_slot = push(
                    func,
                    &mut ops,
                    OpKind::ConstInt(i128::from(super::tags::UNDEFINED)),
                    HirType::Int {
                        bits: 32,
                        signed: false,
                    },
                );
                func.values[id.0 as usize].kind = OpKind::Call {
                    callee: Callee::External("nts_array_element".to_owned()),
                    args: vec![erased, index, null_slot],
                    frame: None,
                };
                answered += 1;
            }
            ops.push(id);
        }
        func.blocks[block].ops = ops;
    }
    answered
}
