//! Removing operations nothing reads.
//!
//! # Why a compiler that emits C still needs this
//!
//! Not for speed — clang deletes dead code perfectly well. For *correctness of
//! the output as a C program*: the emitter declares a local for every value it
//! assigns, and a local that is assigned and never read is
//! `-Wunused-but-set-variable`, which is an error under the flags the generated
//! file is compiled with.
//!
//! Specialization creates these deliberately. When it folds `(int32_t)1.0` into
//! the constant `1`, the original `1.0` is left with no readers. Rather than
//! have that pass track what it orphaned, everything it orphans is collected
//! here.

use rustc_hash::FxHashSet;

use super::{BlockId, Func, Op, OpKind, Terminator, ValueId};

mod blocks;
mod liveness;
mod retain;
pub(super) use blocks::merge_straight_lines;
#[cfg(test)]
mod work;

/// Drop operations whose results nothing reads, and report how many.
///
/// # A store into an object nothing reads
///
/// `field.set` is an effect, and kept for its own sake -- except into an object
/// this function allocated, where it is live exactly when the object is. Such
/// an object is observed only through its uses: a read of a field, a call that
/// takes it, an identity comparison, a store of it somewhere, a return. With
/// none of them live, nothing can ever see what was written, and the
/// allocation goes with its stores.
///
/// `benchmarks/cases/exceptions` is the shape. A `throw new Error("boom")`
/// caught in the same function is a branch, `catch (e)` never reads `e`, and
/// what was left was `object.new` and two `field.set`s of strings, every
/// eighth iteration. On C the object was in the frame and clang dropped it; on
/// Wasm and the JVM it was a heap allocation per throw -- Wasm 53.1 µs against
/// 2.83 µs for C++ compiled to Wasm. `scalarize` does not take it, because its
/// fields hold references.
///
/// A store of the object *into another* such object is likewise live only if
/// that other one is, so two objects that only point at each other go together.
/// Anything not made here -- a parameter, a loaded reference, a global -- is
/// visible elsewhere, and a store into it stays an effect.
pub fn eliminate(func: &mut Func) -> usize {
    let live = liveness::marked(func, liveness::Roots::Parameters);
    retain::operations(func, &live)
}

/// Collect operations and merge parameters from the same effect-rooted closure.
/// Arena indices stay unchanged; only placed operations and corresponding edge
/// arguments are removed. No alternating prune/eliminate rounds are needed.
pub(super) fn collect(func: &mut Func) -> usize {
    let live = liveness::marked(func, liveness::Roots::Effects);
    retain::parameters(func, &live) + retain::operations(func, &live)
}

/// The object a `field.set` writes, when this function allocated it.
fn store_into(op: &Op, fresh: &FxHashSet<ValueId>) -> Option<ValueId> {
    match op.kind {
        OpKind::FieldSet { object, .. } if fresh.contains(&object) => Some(object),
        _ => None,
    }
}

/// Drop block parameters nothing reads, with the arguments that fed them.
///
/// # Why this belongs beside dead operations
///
/// The same reason, and it is the one in this module's header: the emitter
/// declares a local for every value, and one an edge assigns and nothing reads
/// is `-Wunused-but-set-variable`, which the generated file is compiled with as
/// an error.
///
/// A `switch` produces these routinely. Every clause is a merge, so every
/// clause takes a parameter for every name the switch carries — and a clause
/// that returns reads none of them.
///
/// # The index moves with the parameter
///
/// Whether an operation has to run even when nothing reads its result.
///
/// Exhaustive, and inverted on purpose. This was an allow-list of the effectful
/// kinds, which makes *pure* the default for anything new -- and a pure
/// operation with no users is deleted. `Suspend` was added and silently
/// removed, so an `async` function set its state, never subscribed, and left
/// its promise pending forever. The program still ran; it just never finished.
///
/// A list of what has effects has to be added to. A list of what does not has
/// to be *decided* about, which is the difference.
#[allow(clippy::match_same_arms)]
/// Runtime functions whose unused result lets the call be removed.
///
/// A list that has to be *argued* into rather than added to: a name here is a
/// promise that discarding its result has no observable JavaScript effect.
/// Allocation counts as no effect because a dead allocation is unreachable
/// and reclaimed; an unused bigint needs no storage in this runtime.
// Removable when unused is a different claim from pure: the bigint helpers
// may refuse a used value this runtime cannot hold. Do not give them C/LLVM
// pure, readnone or speculatable attributes, which could move a refusal onto
// a path that never evaluates the operation. Their real JavaScript throws
// are lowered as control flow before the call and survive a discarded result.
const PURE_RUNTIME_CALLS: &[&str] = &[
    "nts_tag_name",
    "nts_bigint_as_uintn",
    "nts_bigint_shl",
    "nts_bigint_shr",
    "nts_bigint_pow",
];

/// A helper whose unused result has no observable effect, even when it
/// allocates a fresh result.
pub(super) fn unused_runtime_result_is_inert(name: &str) -> bool {
    PURE_RUNTIME_CALLS.contains(&name)
}

// Several arms answer `false` and each answers it for its own reason. Merged
// they would be a list rather than a set of decisions, and the next operation
// to arrive would join the list instead of being thought about.
#[allow(clippy::match_same_arms)]
pub(super) fn has_effects(op: &Op) -> bool {
    match &op.kind {
        // Its proof is what is being tested. Neither unused results nor a
        // fact claiming success can remove this operation or its operands.
        OpKind::Validation(_) => true,
        OpKind::Optional { .. } | OpKind::OptionalDefined(_) | OpKind::OptionalPayload(_) => false,
        // A checked read may stop the program out of range, which is the whole
        // of what stands for that path once a consumer has been folded away
        // (`super::may_stop`). A bounds proof removes that stop; the separate
        // `hole_reads` set above keeps an initialization check observable.
        OpKind::ArrayGet { .. } => super::may_stop(op),
        // A copy writes memory, which is the whole of what it does: nothing
        // reads its result, so without this it would be dropped as unused.
        OpKind::NativeMalloc { .. } | OpKind::NativeFree { .. } | OpKind::NativeCopy { .. } => true,
        // Taking a bridge's address computes a constant and observes nothing.
        // Whether the *bridged function* survives is a different question, and
        // not this one's to answer: `reachable.rs` keeps the bridged body alive.
        OpKind::NativeBridge { .. } => false,
        // Filling a frame slot no one reads is unobservable: a block is only
        // anything once its address reaches a call.
        OpKind::NativeBlock { .. } => false,
        // A function's address.
        OpKind::DelegateInvoke { .. } => false,
        // A fixed local has no allocator call or observable effect without a
        // use of its address. Dropping it also drops its zero initialization.
        OpKind::NativeLocal { .. } => false,
        // A size is a constant the backend spells.
        OpKind::NativeSizeOf(_) => false,
        // A pointer's bits read the pointer and nothing it points at.
        OpKind::NativePointerBits { .. } => false,
        // A view is the string itself; one nothing reads lends nothing.
        OpKind::NativeStringView { .. } => false,
        // A cached lookup: the first one registers nothing a later one needs,
        // and a class that is not loaded is found by the send that uses it.
        OpKind::ObjcClass { .. } | OpKind::ObjcSelector { .. } => false,
        // Erasing, reading a tag and unerasing are all pure: they read one
        // value and produce another. Dead ones go, like any other computation.
        // A stored claim's test may stop the program, whoever reads the value.
        OpKind::Unerase {
            licence: super::Licence::StoredClaim { .. },
            ..
        } => true,
        OpKind::Erase { .. } | OpKind::TagOf { .. } | OpKind::Unerase { .. } => false,
        // Asking what class a value is reads one word and compares it. A dead
        // `instanceof` is a dead comparison.
        OpKind::InstanceOf { .. } => false,
        // Giving a view its class writes the class into the view, and it
        // answers nothing a use could keep alive, so it stays as a store does.
        OpKind::ViewOfClass { .. } => true,
        // A field read, and a field read has no effects whichever arm it goes
        // through. The per-arm test a backend may emit for it is a comparison,
        // and the trap on the no-match path is unreachable by the op's own
        // precondition -- so a dead one is a dead load and goes like any other.
        OpKind::SharedFieldGet { .. } => false,
        // The same, and for the same reasons: a read through an open slot is a
        // test chain and a load. The abort on the no-match path is unreachable
        // by the op's own precondition, so it is not an effect that keeps a dead
        // read alive -- if it were reachable the program was already wrong.
        //
        // `OpenFieldSet` is a store and is **not** here, so it falls through to
        // the arm that keeps it, beside `FieldSet`.
        OpKind::OpenFieldGet { .. } => false,
        // Named runtime calls whose unused result makes them removable.
        // `nts_tag_name` leaves a dead allocation; bigint helpers need not
        // hold an unread value. Neither is permission to move the call.
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } if unused_runtime_result_is_inert(name) => false,
        // A helper the header marks `NTS_READS_ONLY` reads and stores nothing
        // (`runtime::READS_ONLY`, checked against the header), so a call
        // nothing reads is dead -- and C must not be handed one as a
        // statement: an ignored `__attribute__((pure))` result is
        // `-Wunused-value`, an error under the generated file's flags. A fold
        // orphans such calls: `new ArrayBuffer(8, { maxByteLength: 16 })`
        // compares two `nts_to_index` conversions, and once that comparison
        // folds to a constant nothing reads either of them.
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } if super::runtime::reads_only(name) => false,
        // A call may do anything. A store certainly does. A suspension hands
        // the frame to the runtime, which is both.
        // The guard's whole purpose is to end the program, which is the
        // strongest effect there is.
        OpKind::RecordSlot { checked, grow, .. } => *checked || *grow,
        OpKind::RecordField { stored, .. } => stored.is_some(),
        OpKind::CellReady { .. }
        | OpKind::Call { .. }
        | OpKind::NativeStore { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::ArraySet { .. }
        | OpKind::FieldSet { .. }
        | OpKind::OpenFieldSet { .. }
        | OpKind::GlobalSet { .. }
        | OpKind::Retain(_)
        | OpKind::Release(_)
        | OpKind::Suspend { .. }
        // Subscribing *is* the operation: it produces no value, so nothing can
        // read it and nothing but this list can keep it.
        | OpKind::PromiseSubscribe { .. } => true,
        // Everything else computes a value and does nothing else, so it is
        // worth exactly what reads it. `Await` is here because it does not
        // survive `super::suspend` -- if one reaches this pass the program is
        // already wrong, and deleting it would only hide that.
        OpKind::Await { .. }
        | OpKind::Yield { .. }
        | OpKind::Param(_)
        | OpKind::BlockParam(_)
        | OpKind::Return(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstHandle(_)
        | OpKind::ConstFloat(_)
        | OpKind::DispatchSlot(_)
        | OpKind::OwnFrame
        | OpKind::ConstBool(_)
        | OpKind::ConstString(_)
        | OpKind::RegExpMatcher(_)
        | OpKind::Provided(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::ConstNull
        | OpKind::RefusedString
        | OpKind::ConstUndefined
        | OpKind::ClosureStatic
        | OpKind::Binary { .. }
        | OpKind::StringFragment { .. }
        | OpKind::ConcatParts(_)
        | OpKind::Unary { .. }
        | OpKind::Convert(_)
        | OpKind::FieldView { .. }
        | OpKind::GlobalGet(_)
        | OpKind::ObjectNew { .. }
        | OpKind::FieldGet { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::Length(_)
        | OpKind::IndexPresent { .. }
        | OpKind::KeyIndex { .. }
        | OpKind::NativeLoad { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. }
        | OpKind::StringUnitAt { .. } => false,
    }
}

/// `OpKind::BlockParam(n)` carries its own position, and [`super::loops`] reads
/// it to find the matching argument on each incoming edge. Removing the
/// parameter before it without renumbering would make that read the wrong one,
/// which is a wrong loop bound rather than a crash.
///
/// Every placed operation remains a root for this parameter-only entry point.
/// A live merge parameter reaches its actual incoming arguments, so an unused
/// parameter cycle has no root and is removed without rescanning the function.
pub fn prune_parameters(func: &mut Func) -> usize {
    let live = liveness::marked(func, liveness::Roots::Operations);
    retain::parameters(func, &live)
}

/// [`prune_unreachable`] over every function, which is how the pipeline uses it.
///
/// Called before anything else looks at the program, because everything below
/// reads the block graph and a block nothing can reach is not part of it.
pub fn prune_unreachable_blocks(program: &mut super::Program) -> usize {
    program.funcs.iter_mut().map(prune_unreachable).sum()
}

/// Drop blocks the entry cannot reach, renumbering what is left.
///
/// A loop whose body always leaves — `for (const k of m.keys()) { ...; break; }`
/// — has a latch nothing jumps to. The block is built before the body is
/// lowered, because `continue` needs its id, and by the time the body turns out
/// never to fall through it is already there with a `BlockId` that other
/// terminators are numbered around.
///
/// That is dead code and not a malformed graph, and the difference matters
/// because the verifier reported it as `invalid HIR` and refused the program.
/// A correct source construct was rejected with a message about the compiler's
/// own bookkeeping: the shared DNS cache's eviction loop, and twelve lines
/// reproduce it.
///
/// # Why remove rather than tolerate
///
/// The verifier's check earns its place on the other side: a dead block reaches
/// the C backend as a label nothing jumps to, and the generated file is
/// compiled with `-Werror`, where `-Wunused-label` is fatal. So the block has to
/// go, and the check stays as the assertion that it went.
///
/// Renumbering is the whole cost. A `BlockId` is an index, so removing one
/// shifts every later block, and every terminator naming one has to move with
/// it. Values are left alone: a dropped block's parameters stay in the arena
/// with no readers, which is exactly what [`eliminate`] above is for.
pub fn prune_unreachable(func: &mut Func) -> usize {
    let before = func.blocks.len();
    let _ = prune_unreachable_from(func, vec![BlockId(0)]);
    before - func.blocks.len()
}

/// Retain the supplied roots and return the block remapping if any moved.
pub(super) fn prune_unreachable_from(
    func: &mut Func,
    roots: Vec<BlockId>,
) -> Option<Vec<Option<BlockId>>> {
    let reachable = super::verify::reachable_blocks_from(func, roots);
    if reachable.len() == func.blocks.len() {
        return None;
    }
    // Old index to new, for the ones that survive.
    let mut next = 0u32;
    let moved: Vec<Option<BlockId>> = (0..func.blocks.len())
        .map(|index| {
            let id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
            reachable.contains(&id).then(|| {
                let at = BlockId(next);
                next += 1;
                at
            })
        })
        .collect();
    let mut index = 0;
    func.blocks.retain(|_| {
        let id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        index += 1;
        reachable.contains(&id)
    });
    // `moved` is total over the survivors, so an unwrap here would be a
    // successor of a reachable block that is itself unreachable -- which the
    // walk above cannot produce.
    let to = |old: BlockId| moved[old.0 as usize].unwrap_or(old);
    for block in &mut func.blocks {
        match &mut block.terminator {
            Terminator::Jump { target, .. } => *target = to(*target),
            Terminator::Branch {
                then_target,
                else_target,
                ..
            } => {
                *then_target = to(*then_target);
                *else_target = to(*else_target);
            }
            Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => {}
        }
    }
    // A terminator is not the only thing that names a block. `Await` carries
    // the handler its promise rejects into, because a rejection is the one edge
    // into a handler that no `throw` wrote and the lowering is the only place
    // that knows it exists.
    //
    // Missing it did not produce a wrong answer, which is the part worth
    // recording: `suspend` reads that id as an index into its segment layout,
    // and a stale one was out of bounds rather than merely wrong. The whole
    // shared web-platform tree went from a verifier error to a panic, and the
    // panic is the better outcome -- an id that had shifted by one would have
    // resumed into the wrong handler and said nothing.
    for op in &mut func.values {
        if let OpKind::Await {
            rejects_to: Some(rejection),
            ..
        } = &mut op.kind
        {
            rejection.handler = to(rejection.handler);
        }
    }
    Some(moved)
}

#[cfg(test)]
mod tests;
