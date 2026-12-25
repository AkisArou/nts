//! A pure read made once, wherever it is made.
//!
//! **A guard reads one value and the use another, unless something says they
//! are one.** `const x: any = n; if (typeof x === "number" && x >= 0 && x <=
//! 255) take(x)` reads `x` four times, and the lowering unerases it four times,
//! each read its own value. The guard narrowed three of them and the call
//! passed the fourth, so the strict check found nothing proven about it ("it
//! could be any number"), and no guard the program could write would have
//! helped (`docs/records/notebooks/scalar-numbers.md`, Q1: an `any` into a written kind is a store
//! like any other, so it has to be provable like any other).
//!
//! An `unerase` of one erased value is that value read as its representation:
//! it has no effect, and every one of them answers the same. So an `unerase`
//! whose identical twin dominates it is replaced by the twin, and what was
//! proven about the twin is about every use. The emitted program reads the
//! value once instead of once per mention, which every pass after this one
//! and every backend also pays less for.
//! A checked view's stop reason is part of its identity: two payload reads
//! with different failure messages must retain their separate projections.
//!
//! **A string is read the same way.** A scanner tests one character several
//! ways -- `s.charCodeAt(at) === ZERO`, then `isDigit(s.charCodeAt(at))` -- and
//! each mention is a code-unit read, which on Wasm is a host call. Strings are
//! immutable, so two reads of one string at one index answer the same, and a
//! checked read's `NaN` out of range is a function of the same two values; a
//! string's length is fixed for its lifetime. An array's length is not: a
//! `push` between two reads moves it, so only a string's is a read here.
//!
//! **As the lowering's last step**, so the program every reader gets -- the
//! strict check, `prepare`, `nts facts` -- is this one, and the obligations the
//! lowering recorded are renamed with the values they name. The replaced
//! operations are left in place with no reader, as [`super::simplify`] leaves
//! an identity, for the passes that remove what nothing reads.

use std::cell::OnceCell;

use rustc_hash::{FxHashMap, FxHashSet};

use super::reachable::Roots;
use super::simplify::{substitute, substitute_terminator};
use super::{BlockId, Func, HirType, ManagedType, OpKind, Program, ValueId};

/// What makes two reads one: the operation, its operands, and the type it
/// answers in.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Read {
    /// An erased value read as one representation.
    Unerase(ValueId, HirType, Option<String>),
    /// One code unit of a string. Checked and unchecked reads stay apart, so a
    /// read proven in range never takes the answer of one that may be `NaN`.
    Unit {
        string: ValueId,
        index: ValueId,
        checked: bool,
        ty: HirType,
    },
    /// A string's length.
    Length(ValueId, HirType),
}

/// The read `op` makes, with its operands as the replacements so far name
/// them, or nothing when it is not a pure read.
///
/// Through `of`, because the walk meets a definition before its uses: a read
/// of a replaced value is a read of its twin, so a chain folds in one walk.
fn read_of(func: &Func, op: ValueId, of: impl Fn(ValueId) -> ValueId) -> Option<Read> {
    let value = &func.values[op.0 as usize];
    match value.kind {
        OpKind::Unerase {
            value: erased,
            ref failure,
        } => Some(Read::Unerase(of(erased), value.ty.clone(), failure.clone())),
        OpKind::StringUnitAt {
            string,
            index,
            checked,
        } => Some(Read::Unit {
            string: of(string),
            index: of(index),
            checked,
            ty: value.ty.clone(),
        }),
        OpKind::Length(string)
            if matches!(
                func.values[string.0 as usize].ty,
                HirType::Managed(ManagedType::String)
            ) =>
        {
            Some(Read::Length(of(string), value.ty.clone()))
        }
        _ => None,
    }
}

/// The dominator-tree walk, one block at a time: entering a block, and leaving
/// it with the reads it made, which then stop dominating.
enum Step<K, V> {
    Enter(BlockId),
    Leave(Vec<K>),
    /// Entering a handler an `await` in its dominator rejects into: the reads
    /// that dominator made after that `await` did not happen on the way in.
    Hide(Vec<K>),
    /// Leaving that handler's subtree: those reads dominate again.
    Restore(Vec<(K, V)>),
}

/// Where each `await` in `block` that rejects into a handler stands, as the
/// number of reads `made` before it: the reads from there on do not dominate
/// that handler, since the rejection leaves the block at the `await`.
fn rejections(func: &Func, op: ValueId, made: usize, into: &mut Vec<(BlockId, usize)>) {
    if let OpKind::Await {
        rejects_to: Some(rejection),
        ..
    } = &func.values[op.0 as usize].kind
    {
        into.push((rejection.handler, made));
    }
}

/// Push `child`'s visit, hiding for its subtree the reads `made` after the
/// first `await` that rejects into it, and restoring them after.
fn visit<K: Clone + Eq + std::hash::Hash, V: Copy>(
    walk: &mut Vec<Step<K, V>>,
    first: &FxHashMap<K, V>,
    child: BlockId,
    made: &[K],
    rejections: &[(BlockId, usize)],
) {
    let after = rejections
        .iter()
        .filter(|(handler, _)| *handler == child)
        .map(|(_, at)| *at)
        .min();
    let hidden: Vec<K> = after.map_or_else(Vec::new, |at| made[at..].to_vec());
    if !hidden.is_empty() {
        let restored = hidden
            .iter()
            .filter_map(|key| Some((key.clone(), *first.get(key)?)))
            .collect();
        walk.push(Step::Restore(restored));
    }
    walk.push(Step::Enter(child));
    if !hidden.is_empty() {
        walk.push(Step::Hide(hidden));
    }
}

/// Replace each pure read dominated by an identical one, returning how many.
pub fn reads_once(func: &mut Func) -> usize {
    let reads_anything = func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .any(|&op| read_of(func, op, |value| value).is_some());
    if !reads_anything {
        return 0;
    }
    let reachable = super::verify::reachable_blocks(func);
    let idom = super::verify::dominators_with_rejections(func, &reachable);
    // The dominator tree, walked from the entry with one scope per block: a
    // twin found in an enclosing scope dominates the operation.
    let mut children: Vec<Vec<BlockId>> = vec![Vec::new(); func.blocks.len()];
    for (index, parent) in idom.iter().enumerate().skip(1) {
        if let (Some(parent), Ok(index)) = (parent, u32::try_from(index)) {
            children[parent.0 as usize].push(BlockId(index));
        }
    }
    let mut first: FxHashMap<Read, ValueId> = FxHashMap::default();
    let mut replaced: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    let mut walk = vec![Step::Enter(BlockId(0))];
    let mut visited: FxHashSet<BlockId> = FxHashSet::default();
    while let Some(step) = walk.pop() {
        let block = match step {
            // Leaving a block: what it read no longer dominates.
            Step::Leave(made) | Step::Hide(made) => {
                for read in made {
                    first.remove(&read);
                }
                continue;
            }
            Step::Restore(hidden) => {
                first.extend(hidden);
                continue;
            }
            Step::Enter(block) => block,
        };
        if !reachable.contains(&block) || !visited.insert(block) {
            continue;
        }
        let mut made = Vec::new();
        let mut rejected: Vec<(BlockId, usize)> = Vec::new();
        for &op in &func.blocks[block.0 as usize].ops {
            rejections(func, op, made.len(), &mut rejected);
            let twin_of = |value: ValueId| replaced.get(&value).copied().unwrap_or(value);
            let Some(read) = read_of(func, op, twin_of) else {
                continue;
            };
            if let Some(&twin) = first.get(&read) {
                replaced.insert(op, twin);
            } else {
                first.insert(read.clone(), op);
                made.push(read);
            }
        }
        walk.push(Step::Leave(made.clone()));
        for &child in children[block.0 as usize].iter().rev() {
            visit(&mut walk, &first, child, &made, &rejected);
        }
    }
    rename(func, &replaced)
}

/// A string field no code writes once its object is built.
///
/// **Settled is computed, not declared.** The checker's `readonly` does not
/// bind a mutable alias -- `const m: { source: string } = scanner; m.source
/// = x` is legal TypeScript -- so a slot is settled here only when every
/// store the program makes into its storage is an initializing store: a
/// `FieldSet` on a constructor's own receiver ([`Func::initializes_receiver`]
/// says that object arrived freshly allocated). Every other `FieldSet`, every
/// `OpenFieldSet` arm and every slot a caller outside the program can reach
/// ([`super::exposure`]) leaves its storage unsettled. Storage, not the
/// layout: a store through a base layout lands in every layout sharing that
/// prefix ([`super::fields::StorageGroups`]).
struct Settled<'p> {
    storage: super::fields::StorageGroups<'p>,
    unsettled: FxHashSet<usize>,
}

impl<'p> Settled<'p> {
    fn of(program: &'p Program, roots: Roots<'_>) -> Self {
        let outward = super::reachable::root_names(program, roots)
            .into_iter()
            .chain(super::reachable::callback_names(program))
            .collect();
        let storage = super::fields::StorageGroups::build(program);
        let exposure = super::exposure::analyze(&storage, &outward);
        let mut unsettled: FxHashSet<usize> = exposure
            .fields
            .iter()
            .filter_map(|&(layout, field)| storage.of(layout, field))
            .collect();
        for func in &program.funcs {
            let receiver = func
                .initializes_receiver
                .then(|| parameter(func, 0))
                .flatten();
            for &op in func.blocks.iter().flat_map(|block| &block.ops) {
                match &func.values[op.0 as usize].kind {
                    OpKind::FieldSet { object, field, .. } if Some(*object) != receiver => {
                        unsettled.extend(group(
                            &storage,
                            &func.values[object.0 as usize].ty,
                            *field,
                        ));
                    }
                    OpKind::OpenFieldSet { arms, .. } => {
                        for arm in arms {
                            let ty = HirType::Managed(ManagedType::Object(arm.ty));
                            unsettled.extend(group(&storage, &ty, arm.field));
                        }
                    }
                    _ => {}
                }
            }
        }
        Self { storage, unsettled }
    }
}

fn group(storage: &super::fields::StorageGroups<'_>, ty: &HirType, field: u32) -> Option<usize> {
    storage.of(storage.layouts.of(ty)?, field)
}

/// The value `Param(index)` defines, where one is placed.
fn parameter(func: &Func, index: u32) -> Option<ValueId> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .copied()
        .find(|op| matches!(func.values[op.0 as usize].kind, OpKind::Param(at) if at == index))
}

/// A settled string field read once per object, wherever it is made: out of
/// every loop its object outlives, and once along a dominating chain.
///
/// **Why only strings.** These reads are what [`super::cse`]'s unit and length
/// reads stand on: `this.source.charCodeAt(at)` in a scanner's loop reads the
/// field on every iteration, and each read is a new value, so nothing after
/// this can tell the string is the one it read last time. A string is
/// immutable, so the field's one value is also one string's units.
///
/// **Where a read moves to.** The end of the block entering the loop
/// ([`super::loops::NaturalLoop::entry`]), so it runs once per entry and
/// even when the loop runs no iteration. That is a load the program did not
/// make, which is sound only where it cannot fault and cannot read a value
/// the loop would not:
///
/// - the object is dereferenced already, by a field access in a block that
///   dominates the entering block. A null object would have stopped there,
///   so the moved load reads a real object. The field's *value* may be null
///   (a read before its constructor stored it); loading a null pointer is no
///   fault, and nothing here dereferences it;
/// - the slot is [`Settled`] and does not share storage with the receiver
///   the current function initializes. Its own stores and an initializer
///   it calls on that receiver can change what any alias reads. A constructor
///   invoked on a newly allocated object writes only that fresh object;
/// - the function suspends nowhere: an `await` or `yield` lets other code
///   run between iterations;
/// - no runtime helper in the loop that may store is handed an object or an
///   erased value, which a helper could write through ([`writes_through`]).
///
/// A read dominated by a twin of the same object and field becomes the twin,
/// under the same conditions without the loop, and in a function that places
/// no such helper anywhere. The replaced reads are left
/// in place with nothing reading them, as [`reads_once`] leaves its own.
///
/// Before ownership, so the counts are placed on the program this leaves.
pub(super) fn settled_reads_once(program: &mut Program, roots: Roots<'_>) -> usize {
    // Which slots are settled is a question about the whole program, asked
    // only once some function reads a string field: a program that reads
    // none does not pay for the answer.
    let plans: Vec<Vec<Plan>> = {
        let settled = OnceCell::new();
        let around = Around::of(program);
        program
            .funcs
            .iter()
            .map(|func| {
                if reads_a_string_field(func) {
                    plan(
                        func,
                        settled.get_or_init(|| Settled::of(program, roots)),
                        around,
                    )
                } else {
                    Vec::new()
                }
            })
            .collect()
    };
    plans
        .into_iter()
        .zip(&mut program.funcs)
        .map(|(plans, func)| apply(func, plans))
        .sum()
}

/// One read made once: where the kept read is (a new one at the end of a
/// block, or an existing one), and the reads it answers for.
struct Plan {
    at: Kept,
    replaces: Vec<ValueId>,
}

enum Kept {
    /// A new read, appended to this block: `(object, field)` read as `ty`.
    Hoisted {
        block: BlockId,
        object: ValueId,
        field: u32,
        ty: HirType,
        origin: nts_semantic_schema::Origin,
    },
    /// An existing read that dominates the ones it replaces.
    Existing(ValueId),
}

/// What the program around a function says about its calls: whether its
/// entry ends the process on an uncaught throw, and whether giving up a value
/// can run foreign code. The same two facts ownership asks
/// ([`super::own::mutating`]).
#[derive(Clone, Copy)]
struct Around {
    exit: super::memory::outcomes::Exit,
    foreign_counts: bool,
}

impl Around {
    fn of(program: &Program) -> Self {
        Self {
            exit: super::memory::outcomes::Exit::of(program),
            foreign_counts: super::own::holds_foreign_counts(program),
        }
    }
}

/// What an operation may do to a slot a read made before it loaded.
///
/// One vocabulary for every read this file makes once: a settled field read
/// ([`settled_reads_once`]) asks only whether a helper may store through what
/// it is handed and whether the function suspends, since nothing but an
/// initializer stores a settled slot; a module binding or field read
/// ([`same_slot_reads`]) asks all of it.
enum Effect<'f> {
    /// Writes no slot: a read across it still answers.
    Nothing,
    /// Stores this module binding, and nothing else.
    Global(u32),
    /// Stores these fields, each through an object of the type given.
    Fields(Vec<(HirType, u32)>),
    /// Calls a function of this program, which writes what its body and its
    /// callees store ([`super::own::mutating`] says whether any of them does).
    Calls(&'f str),
    /// A runtime helper that may store, handed an object or an erased value:
    /// it could write a field through it, which no `FieldSet` in the program
    /// shows, or run the program's code (an implicit `toString`, a getter, a
    /// comparator).
    Through,
    /// Code nothing here can see runs: a dispatch or a closure call, whose
    /// callee is not one function; a native function; a helper that may store
    /// and is handed nothing to store through, which may still call back into
    /// the program (a job queue, a timer); a store through a native pointer;
    /// a release; a validation that stays effectful.
    Runs,
    /// Other code runs before the function goes on: an `await`, a `yield`, a
    /// suspension.
    Suspends,
}

fn effect(func: &Func, op: ValueId, around: Around) -> Effect<'_> {
    let kind = &func.values[op.0 as usize].kind;
    match kind {
        OpKind::GlobalSet { global, .. } => Effect::Global(*global),
        OpKind::FieldSet { object, field, .. } => {
            Effect::Fields(vec![(func.values[object.0 as usize].ty.clone(), *field)])
        }
        OpKind::OpenFieldSet { arms, .. } => Effect::Fields(
            arms.iter()
                .map(|arm| (HirType::Managed(ManagedType::Object(arm.ty)), arm.field))
                .collect(),
        ),
        OpKind::Call { callee, args, .. } => match callee {
            super::Callee::Direct(name) => Effect::Calls(name),
            super::Callee::External(name) => {
                if around.exit.terminates(kind)
                    || super::runtime::leaves_slots_untouched(name, around.foreign_counts)
                {
                    Effect::Nothing
                } else if args.iter().any(|arg| {
                    matches!(
                        func.values[arg.0 as usize].ty,
                        HirType::Erased | HirType::Managed(ManagedType::Object(_))
                    )
                }) {
                    Effect::Through
                } else {
                    Effect::Runs
                }
            }
            super::Callee::Native(_)
            | super::Callee::Virtual { .. }
            | super::Callee::Closure { .. } => Effect::Runs,
        },
        OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. } => Effect::Suspends,
        OpKind::NativeStore { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. }
        | OpKind::NativeFree { .. }
        | OpKind::Release { .. }
        | OpKind::Validation { .. }
        | OpKind::PromiseSubscribe { .. } => Effect::Runs,
        // Every other operation stores no slot and runs no code. Listed, so a
        // new operation has to be placed here before it compiles. An element
        // store writes an element, which no read here loads.
        OpKind::StringFragment { .. }
        | OpKind::ConcatParts { .. }
        | OpKind::Optional { .. }
        | OpKind::OptionalDefined { .. }
        | OpKind::OptionalPayload { .. }
        | OpKind::ConstHandle { .. }
        | OpKind::NativeLoad { .. }
        | OpKind::NativeLocal { .. }
        | OpKind::ObjcClass { .. }
        | OpKind::ObjcSelector { .. }
        | OpKind::NativeSizeOf { .. }
        | OpKind::NativeMalloc { .. }
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeStringView { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. }
        | OpKind::NativeBridge { .. }
        | OpKind::NativeBlock { .. }
        | OpKind::DelegateInvoke { .. }
        | OpKind::Param { .. }
        | OpKind::BlockParam { .. }
        | OpKind::ConstInt { .. }
        | OpKind::ConstFloat { .. }
        | OpKind::DispatchSlot { .. }
        | OpKind::ConstBool { .. }
        | OpKind::ConstString { .. }
        | OpKind::RegExpMatcher { .. }
        | OpKind::Provided { .. }
        | OpKind::ConstTemplate { .. }
        | OpKind::Erase { .. }
        | OpKind::TagOf { .. }
        | OpKind::Unerase { .. }
        | OpKind::Binary { .. }
        | OpKind::Unary { .. }
        | OpKind::Convert { .. }
        | OpKind::FieldView { .. }
        | OpKind::Return { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::Length { .. }
        | OpKind::ArrayGet { .. }
        | OpKind::Retain { .. }
        | OpKind::StringUnitAt { .. }
        | OpKind::GlobalGet { .. }
        | OpKind::ConstNull
        | OpKind::ConstUndefined
        | OpKind::RefusedString
        | OpKind::ObjectNew { .. }
        | OpKind::CellReady { .. }
        | OpKind::ClosureStatic
        | OpKind::InstanceOf { .. }
        | OpKind::ViewOfClass { .. }
        | OpKind::FieldGet { .. }
        | OpKind::SharedFieldGet { .. }
        | OpKind::OpenFieldGet { .. }
        | OpKind::ArraySet { .. } => Effect::Nothing,
    }
}

/// Whether `op` calls a runtime helper that may store and is handed an
/// object or an erased value: it could write a field through it, which no
/// `FieldSet` in the program shows.
fn writes_through(func: &Func, op: ValueId, around: Around) -> bool {
    matches!(effect(func, op, around), Effect::Through)
}

/// Ops that dereference their object operand.
fn dereferences(kind: &OpKind) -> Option<ValueId> {
    match kind {
        OpKind::FieldGet { object, .. }
        | OpKind::FieldSet { object, .. }
        | OpKind::OpenFieldGet { object, .. }
        | OpKind::OpenFieldSet { object, .. } => Some(*object),
        OpKind::SharedFieldGet { value, .. } => Some(*value),
        _ => None,
    }
}

/// Whether `func` reads a string field off an object other than the receiver
/// it initializes: the shape of every read [`Planner::candidate`] can accept,
/// asked before the slots are.
fn reads_a_string_field(func: &Func) -> bool {
    let receiver = func
        .initializes_receiver
        .then(|| parameter(func, 0))
        .flatten();
    placed(func).any(|op| {
        let value = &func.values[op.0 as usize];
        matches!(value.kind, OpKind::FieldGet { object, .. } if Some(object) != receiver)
            && value.ty == HirType::Managed(ManagedType::String)
    })
}

/// A settled read's identity: its object, its field and the type it reads.
type Key = (ValueId, u32, HirType);

fn plan(func: &Func, settled: &Settled<'_>, around: Around) -> Vec<Plan> {
    let receiver_layout = if func.initializes_receiver {
        let Some(layout) = parameter(func, 0).and_then(|receiver| {
            settled
                .storage
                .layouts
                .of(&func.values[receiver.0 as usize].ty)
        }) else {
            return Vec::new();
        };
        Some(layout)
    } else {
        None
    };
    let suspends = placed(func).any(|op| matches!(effect(func, op, around), Effect::Suspends));
    if suspends {
        return Vec::new();
    }
    let planner = Planner::new(func, settled, receiver_layout, around);
    if !placed(func).any(|op| planner.candidate(op).is_some()) {
        return Vec::new();
    }
    let mut taken: FxHashSet<ValueId> = FxHashSet::default();
    let mut plans = planner.hoists(&mut taken);
    // A read dominated by an identical one, along the dominator tree. Not
    // past a helper that could store through what it is handed: where one is
    // placed at all, the chain is left alone.
    if !placed(func).any(|op| writes_through(func, op, around)) {
        plans.extend(planner.twins(&taken));
    }
    plans
}

fn placed(func: &Func) -> impl Iterator<Item = ValueId> + '_ {
    func.blocks.iter().flat_map(|block| &block.ops).copied()
}

/// What planning one function reads: its dominators, where each value is
/// defined, and which reads are settled.
struct Planner<'f> {
    func: &'f Func,
    settled: &'f Settled<'f>,
    receiver_layout: Option<usize>,
    around: Around,
    reachable: FxHashSet<BlockId>,
    idom: Vec<Option<BlockId>>,
    defined: FxHashMap<ValueId, BlockId>,
}

impl<'f> Planner<'f> {
    fn new(
        func: &'f Func,
        settled: &'f Settled<'f>,
        receiver_layout: Option<usize>,
        around: Around,
    ) -> Self {
        let reachable = super::verify::reachable_blocks(func);
        let idom = super::verify::dominators_with_rejections(func, &reachable);
        let mut defined: FxHashMap<ValueId, BlockId> = FxHashMap::default();
        for (index, block) in func.blocks.iter().enumerate() {
            let id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
            for &value in block.params.iter().chain(&block.ops) {
                defined.insert(value, id);
            }
        }
        Self {
            func,
            settled,
            receiver_layout,
            around,
            reachable,
            idom,
            defined,
        }
    }

    /// The settled string read `op` makes, excluding storage the current
    /// function could still initialize through its receiver.
    fn candidate(&self, op: ValueId) -> Option<Key> {
        let value = &self.func.values[op.0 as usize];
        let OpKind::FieldGet { object, field } = value.kind else {
            return None;
        };
        if value.ty != HirType::Managed(ManagedType::String) {
            return None;
        }
        let storage = &self.settled.storage;
        let slot = group(storage, &self.func.values[object.0 as usize].ty, field)?;
        // A storage group shares a field's entire layout prefix, so its
        // members have the same field index.
        let receiver_slot = self
            .receiver_layout
            .and_then(|layout| storage.of(layout, field));
        (!self.settled.unsettled.contains(&slot) && receiver_slot != Some(slot))
            .then(|| (object, field, value.ty.clone()))
    }

    fn dominates(&self, over: BlockId, under: BlockId) -> bool {
        let mut at = Some(under);
        while let Some(block) = at {
            if block == over {
                return true;
            }
            at = self.idom[block.0 as usize];
        }
        false
    }

    /// Whether an access to `object` in a block dominating `block` would
    /// already have stopped on a null.
    fn dereferenced_before(&self, object: ValueId, block: BlockId) -> bool {
        placed(self.func).any(|op| {
            dereferences(&self.func.values[op.0 as usize].kind) == Some(object)
                && self
                    .defined
                    .get(&op)
                    .is_some_and(|&at| self.dominates(at, block))
        })
    }

    /// Each loop's reads of objects made outside it, moved to the block
    /// entering it, outermost loop first; the reads moved join `taken`.
    fn hoists(&self, taken: &mut FxHashSet<ValueId>) -> Vec<Plan> {
        let func = self.func;
        let mut plans = Vec::new();
        for found in super::loops::natural_loops(func) {
            if !self.reachable.contains(&found.header) {
                continue;
            }
            let ops = || {
                found
                    .members
                    .iter()
                    .flat_map(|block| &func.blocks[block.0 as usize].ops)
                    .copied()
            };
            if ops().any(|op| writes_through(func, op, self.around)) {
                continue;
            }
            let mut reads: FxHashMap<Key, Vec<ValueId>> = FxHashMap::default();
            let mut order = Vec::new();
            for op in ops().filter(|op| !taken.contains(op)) {
                let Some(key) = self.candidate(op) else {
                    continue;
                };
                let outside = self
                    .defined
                    .get(&key.0)
                    .is_some_and(|block| !found.members.contains(block));
                if !outside {
                    continue;
                }
                let entry = reads.entry(key.clone()).or_default();
                if entry.is_empty() {
                    order.push(key);
                }
                entry.push(op);
            }
            for key in order {
                if !self.dereferenced_before(key.0, found.entry) {
                    continue;
                }
                let replaces = reads.remove(&key).unwrap_or_default();
                let origin = func.values[replaces[0].0 as usize].origin.clone();
                taken.extend(replaces.iter().copied());
                let (object, field, ty) = key;
                plans.push(Plan {
                    at: Kept::Hoisted {
                        block: found.entry,
                        object,
                        field,
                        ty,
                        origin,
                    },
                    replaces,
                });
            }
        }
        plans
    }

    /// Each read not in `taken` that an identical one dominates, answered by
    /// that one.
    fn twins(&self, taken: &FxHashSet<ValueId>) -> Vec<Plan> {
        let mut children: Vec<Vec<BlockId>> = vec![Vec::new(); self.func.blocks.len()];
        for (index, parent) in self.idom.iter().enumerate().skip(1) {
            if let (Some(parent), Ok(index)) = (parent, u32::try_from(index)) {
                children[parent.0 as usize].push(BlockId(index));
            }
        }
        let mut first: FxHashMap<Key, usize> = FxHashMap::default();
        let mut twins: Vec<Plan> = Vec::new();
        let mut walk: Vec<Step<Key, usize>> = vec![Step::Enter(BlockId(0))];
        while let Some(step) = walk.pop() {
            let block = match step {
                Step::Leave(made) | Step::Hide(made) => {
                    for key in made {
                        first.remove(&key);
                    }
                    continue;
                }
                Step::Restore(hidden) => {
                    first.extend(hidden);
                    continue;
                }
                Step::Enter(block) => block,
            };
            if !self.reachable.contains(&block) {
                continue;
            }
            let mut made = Vec::new();
            let mut rejected: Vec<(BlockId, usize)> = Vec::new();
            for &op in &self.func.blocks[block.0 as usize].ops {
                rejections(self.func, op, made.len(), &mut rejected);
                if taken.contains(&op) {
                    continue;
                }
                let Some(key) = self.candidate(op) else {
                    continue;
                };
                if let Some(&at) = first.get(&key) {
                    twins[at].replaces.push(op);
                } else {
                    first.insert(key.clone(), twins.len());
                    twins.push(Plan {
                        at: Kept::Existing(op),
                        replaces: Vec::new(),
                    });
                    made.push(key);
                }
            }
            walk.push(Step::Leave(made.clone()));
            for &child in children[block.0 as usize].iter().rev() {
                visit(&mut walk, &first, child, &made, &rejected);
            }
        }
        twins.retain(|plan| !plan.replaces.is_empty());
        twins
    }
}

fn apply(func: &mut Func, plans: Vec<Plan>) -> usize {
    if plans.is_empty() {
        return 0;
    }
    let mut replaced: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for plan in plans {
        let kept = match plan.at {
            Kept::Existing(op) => op,
            Kept::Hoisted {
                block,
                object,
                field,
                ty,
                origin,
            } => {
                let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
                func.values.push(super::Op {
                    kind: OpKind::FieldGet { object, field },
                    ty,
                    origin,
                });
                func.blocks[block.0 as usize].ops.push(id);
                id
            }
        };
        for op in plan.replaces {
            replaced.insert(op, kept);
        }
    }
    rename(func, &replaced)
}

/// Whether a field store through the first `(type, field)` may store the
/// field read through the second.
pub(super) type MayStore<'s> = dyn Fn((&HirType, u32), (&HirType, u32)) -> bool + 's;

/// Which reads of a module binding or a field load what an earlier one did.
///
/// **Two reads of one slot are two values.** `for (let k = 0; k <
/// out.length; k++) h += out.charCodeAt(k)` over a module-scope `out` reads
/// the binding for the bound and again for the unit, and a bound proved of
/// the first says nothing about the second unless something says the two are
/// one string. A field read twice off one object is the same question
/// (`this.bodies.length`, then `this.bodies[i]`). [`super::bounds`] asks it,
/// and this answers.
///
/// A read is answered by an identical one made before it on every path, with
/// nothing between that may write the slot ([`Effect`]):
///
/// - a store to that binding, or to a field whose storage the read's may
///   share (the caller's `may_store`: a store through a base layout lands in
///   every layout sharing its prefix);
/// - a call into the program whose callee, or a callee of its, stores
///   anything at all ([`super::own::mutating`], the summary ownership asks);
/// - a dispatch, a closure call, a native function, or a runtime helper that
///   may store, which may run code that stores (an implicit `toString`, a
///   getter, a comparator);
/// - an `await`, a `yield` or a suspension, after which other code has run;
///   and a handler an `await` rejects into starts with nothing read.
///
/// **A dataflow, not the dominator tree.** A read in a block that dominates
/// another is not enough: a write on a branch that rejoins, or on a loop's
/// back edge, lies on a path between the two without lying on the tree. Each
/// block starts from what every predecessor leaves read, by the same value;
/// a predecessor not yet seen in the iteration is assumed to agree, so a read
/// before a loop answers the reads inside it when nothing in the loop writes.
/// The state is the slots the function reads more than once, each held by the
/// read that answers it: a set per block over those slots, not the module's
/// globals.
///
/// **An answer, not a rewrite.** The reads stay where the program made them.
/// Replacing the later read by the earlier one makes one counted value live
/// across every block between them, where each read was a borrow good for
/// its own block; ownership then counts the one value on every path, and a
/// call anywhere in its reach makes it a retain and a release on each round
/// of a loop (`awfy-richards`' `this.currentTask`, `json-stringify-doc`'s
/// `value.kind`). What a later pass needs is to know the two are one, and
/// that is what this says.
pub(super) fn same_slot_reads(
    func: &Func,
    writes: &SlotWrites,
    may_store: &MayStore<'_>,
) -> FxHashMap<ValueId, ValueId> {
    Slots::of(func).map_or_else(FxHashMap::default, |slots| {
        slots.answered(func, &Writers { writes, may_store })
    })
}

/// What may write a slot, across the whole program: the effect vocabulary's
/// facts about the program, and which of its functions may store.
pub(super) struct SlotWrites {
    around: Around,
    /// The functions whose call may store ([`super::own::mutating`]); `None`
    /// where nobody asked, and then every call into the program may.
    mutates: Option<FxHashSet<String>>,
}

impl SlotWrites {
    pub(super) fn of(program: &Program) -> Self {
        let around = Around::of(program);
        Self {
            around,
            mutates: Some(super::own::mutating(program, around.exit, around.foreign_counts).0),
        }
    }

    fn calls_may_store(&self, name: &str) -> bool {
        self.mutates
            .as_ref()
            .is_none_or(|mutates| mutates.contains(name))
    }
}

/// Without a program, every call may store and an uncaught throw may resume.
impl Default for SlotWrites {
    fn default() -> Self {
        Self {
            around: Around {
                exit: super::memory::outcomes::Exit::Unknown,
                foreign_counts: true,
            },
            mutates: None,
        }
    }
}

impl std::fmt::Debug for SlotWrites {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlotWrites")
            .field("mutates", &self.mutates.as_ref().map(FxHashSet::len))
            .finish_non_exhaustive()
    }
}

/// A slot a read loads: a module binding, or a field of one object, with the
/// type the read answers in.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Slot {
    Global(u32, HirType),
    Field(ValueId, u32, HirType),
}

fn slot_of(func: &Func, op: ValueId) -> Option<Slot> {
    let value = &func.values[op.0 as usize];
    match value.kind {
        OpKind::GlobalGet(global) => Some(Slot::Global(global, value.ty.clone())),
        OpKind::FieldGet { object, field } => Some(Slot::Field(object, field, value.ty.clone())),
        _ => None,
    }
}

/// What decides whether an operation writes a slot: the program's facts, and
/// whether a field store through one type may store a field read through
/// another.
struct Writers<'w> {
    writes: &'w SlotWrites,
    may_store: &'w MayStore<'w>,
}

/// The slots one function reads more than once, numbered, and its control
/// flow: what the dataflow runs over.
struct Slots {
    index: FxHashMap<Slot, u32>,
    /// Each tracked slot, by its number.
    tracked: Vec<Slot>,
    reachable: FxHashSet<BlockId>,
}

/// What is read on entry to a point: each tracked slot's number with the
/// read that answers it, in number order. `None` in a block's place is a
/// block the iteration has not reached, which agrees with anything.
type Held = Vec<(u32, ValueId)>;

impl Slots {
    fn of(func: &Func) -> Option<Self> {
        let reachable = super::verify::reachable_blocks(func);
        let mut seen: FxHashMap<Slot, u32> = FxHashMap::default();
        for block in &reachable {
            for &op in &func.blocks[block.0 as usize].ops {
                if let Some(slot) = slot_of(func, op) {
                    *seen.entry(slot).or_default() += 1;
                }
            }
        }
        let mut slots: Vec<Slot> = seen
            .into_iter()
            .filter(|(_, reads)| *reads > 1)
            .map(|(slot, _)| slot)
            .collect();
        if slots.is_empty() {
            return None;
        }
        // In a fixed order, so the numbering does not depend on a hash.
        slots.sort_by_key(|slot| match slot {
            Slot::Global(global, _) => (0, *global, 0),
            Slot::Field(object, field, _) => (1, object.0, *field),
        });
        let index = slots
            .iter()
            .enumerate()
            .filter_map(|(at, slot)| Some((slot.clone(), u32::try_from(at).ok()?)))
            .collect();
        Some(Self {
            index,
            tracked: slots,
            reachable,
        })
    }

    /// Each read an identical one answers, by the read that answers it.
    fn answered(&self, func: &Func, writers: &Writers<'_>) -> FxHashMap<ValueId, ValueId> {
        let blocks = func.blocks.len();
        let mut predecessors: Vec<Vec<BlockId>> = vec![Vec::new(); blocks];
        // A handler an `await` rejects into is entered from the middle of a
        // block, after the `await` gave every read up.
        let mut fresh: FxHashSet<BlockId> = std::iter::once(BlockId(0)).collect();
        for &block in &self.reachable {
            for target in func.blocks[block.0 as usize].terminator.successors() {
                predecessors[target.0 as usize].push(block);
            }
            for &op in &func.blocks[block.0 as usize].ops {
                if let OpKind::Await {
                    rejects_to: Some(rejection),
                    ..
                } = &func.values[op.0 as usize].kind
                {
                    fresh.insert(rejection.handler);
                }
            }
        }
        let order: Vec<BlockId> = super::flow::reverse_postorder(func)
            .into_iter()
            .filter(|block| self.reachable.contains(block))
            .collect();
        let mut leaves: Vec<Option<Held>> = vec![None; blocks];
        let mut changed = true;
        while changed {
            changed = false;
            for &block in &order {
                let Some(held) = entering(block, &fresh, &predecessors, &leaves) else {
                    continue;
                };
                let left = self.through(func, block, held, writers, &mut |_, _| {});
                if leaves[block.0 as usize].as_ref() != Some(&left) {
                    leaves[block.0 as usize] = Some(left);
                    changed = true;
                }
            }
        }
        let mut answered = FxHashMap::default();
        for &block in &order {
            if let Some(held) = entering(block, &fresh, &predecessors, &leaves) {
                self.through(func, block, held, writers, &mut |read, by| {
                    answered.insert(read, by);
                });
            }
        }
        answered
    }

    /// What `block` leaves read, given what is read on entry, telling
    /// `answer` each read an earlier one answers.
    fn through(
        &self,
        func: &Func,
        block: BlockId,
        mut held: Held,
        writers: &Writers<'_>,
        answer: &mut dyn FnMut(ValueId, ValueId),
    ) -> Held {
        for &op in &func.blocks[block.0 as usize].ops {
            if let Some(&at) = slot_of(func, op).and_then(|slot| self.index.get(&slot)) {
                match held.binary_search_by_key(&at, |&(slot, _)| slot) {
                    Ok(found) => answer(op, held[found].1),
                    Err(place) => held.insert(place, (at, op)),
                }
                continue;
            }
            match effect(func, op, writers.writes.around) {
                Effect::Nothing => {}
                Effect::Global(global) => held.retain(|&(at, _)| {
                    !matches!(self.tracked[at as usize], Slot::Global(read, _) if read == global)
                }),
                Effect::Fields(stores) => held.retain(|&(at, _)| {
                    let Slot::Field(object, field, _) = &self.tracked[at as usize] else {
                        return true;
                    };
                    let read = (&func.values[object.0 as usize].ty, *field);
                    !stores
                        .iter()
                        .any(|(ty, stored)| (writers.may_store)((ty, *stored), read))
                }),
                Effect::Calls(name) => {
                    if writers.writes.calls_may_store(name) {
                        held.clear();
                    }
                }
                Effect::Through | Effect::Runs | Effect::Suspends => held.clear(),
            }
        }
        held
    }
}

/// What is read on entry to `block`: what every predecessor the
/// iteration has reached leaves read, by the same value.
fn entering(
    block: BlockId,
    fresh: &FxHashSet<BlockId>,
    predecessors: &[Vec<BlockId>],
    leaves: &[Option<Held>],
) -> Option<Held> {
    if fresh.contains(&block) {
        return Some(Held::new());
    }
    let mut reached = predecessors[block.0 as usize]
        .iter()
        .filter_map(|pred| leaves[pred.0 as usize].as_ref());
    let mut held = reached.next()?.clone();
    for other in reached {
        held.retain(|entry| other.binary_search(entry).is_ok());
    }
    Some(held)
}

/// Replace each read by the one that answers it, returning how many.
fn rename(func: &mut Func, replaced: &FxHashMap<ValueId, ValueId>) -> usize {
    if replaced.is_empty() {
        return 0;
    }
    let of = |value: ValueId| replaced.get(&value).copied().unwrap_or(value);
    for index in 0..func.values.len() {
        let mut kind = func.values[index].kind.clone();
        substitute(&mut kind, of);
        func.values[index].kind = kind;
    }
    for block in &mut func.blocks {
        substitute_terminator(&mut block.terminator, of);
    }
    for obligation in &mut func.obligations {
        obligation.value = of(obligation.value);
    }
    replaced.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{Absent, BinOp, Block, Op, Param, ParamShape, Terminator};

    #[test]
    fn checked_views_share_only_an_identical_failure_contract() {
        let origin = nts_semantic_schema::Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span { start: 0, end: 0 },
        });
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin.clone(),
        };
        let view = |failure: Option<&str>| {
            op(
                OpKind::Unerase {
                    value: ValueId(0),
                    failure: failure.map(str::to_owned),
                },
                HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(1))),
            )
        };
        for other in [None, Some("the second field")] {
            let mut func = Func {
                name: "checked_views".to_owned(),
                params: vec![Param {
                    name: "raw".to_owned(),
                    ty: HirType::Erased,
                    origin: origin.clone(),
                    shape: ParamShape::Ordinary,
                    known: crate::hir::facts::Facts::TOP,
                    written: None,
                }],
                return_type: HirType::Bool,
                written_return: None,
                validation: None,
                written_return_elements: Vec::new(),
                result_absent: Absent::Impossible,
                values: vec![
                    op(OpKind::Param(0), HirType::Erased),
                    view(Some("the first field")),
                    view(Some("the first field")),
                    view(other),
                    op(
                        OpKind::Binary {
                            op: BinOp::Eq,
                            lhs: ValueId(2),
                            rhs: ValueId(3),
                        },
                        HirType::Bool,
                    ),
                ],
                blocks: vec![Block {
                    params: Vec::new(),
                    ops: (0..5).map(ValueId).collect(),
                    terminator: Terminator::Return(Some(ValueId(4))),
                }],
                origin: origin.clone(),
                exported: false,
                raises: false,
                initializes_receiver: false,
                abstract_declaration: false,
                async_result: None,
                frame: None,
                obligations: Vec::new(),
                exact: crate::hir::ExactArithmetic::default(),
            };
            assert_eq!(reads_once(&mut func), 1);
            let OpKind::Binary { lhs, rhs, .. } = func.values[4].kind else {
                panic!("fixture comparison")
            };
            assert_eq!((lhs, rhs), (ValueId(1), ValueId(3)));
        }
    }

    /// A function of `values` and `blocks` with no parameters, named `name`.
    fn bare(name: &str, values: Vec<Op>, blocks: Vec<Block>) -> Func {
        Func {
            name: name.to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            written_return: None,
            validation: None,
            written_return_elements: Vec::new(),
            result_absent: Absent::Impossible,
            values,
            blocks,
            origin: origin(),
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: crate::hir::ExactArithmetic::default(),
        }
    }

    fn origin() -> nts_semantic_schema::Origin {
        nts_semantic_schema::Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span { start: 0, end: 1 },
        })
    }

    fn op(kind: OpKind, ty: HirType) -> Op {
        Op {
            kind,
            ty,
            origin: origin(),
        }
    }

    fn jump(target: u32) -> Terminator {
        Terminator::Jump {
            target: BlockId(target),
            args: Vec::new(),
        }
    }

    fn branch(cond: u32, then_target: u32, else_target: u32) -> Terminator {
        Terminator::Branch {
            cond: ValueId(cond),
            then_target: BlockId(then_target),
            then_args: Vec::new(),
            else_target: BlockId(else_target),
            else_args: Vec::new(),
        }
    }

    fn block(ops: &[u32], terminator: Terminator) -> Block {
        Block {
            params: Vec::new(),
            ops: ops.iter().copied().map(ValueId).collect(),
            terminator,
        }
    }

    /// A program of `scan`, built from `blocks` over the same values, and
    /// `writer`, which stores module binding 0.
    fn scanning(blocks: Vec<Block>) -> Program {
        let string = HirType::Managed(ManagedType::String);
        let read = || op(OpKind::GlobalGet(0), string.clone());
        let values = vec![
            op(OpKind::ConstBool(true), HirType::Bool),
            read(),
            read(),
            read(),
            op(
                OpKind::Call {
                    callee: crate::hir::Callee::Direct("writer".to_owned()),
                    args: Vec::new(),
                    frame: None,
                },
                HirType::Void,
            ),
        ];
        let writer = bare(
            "writer",
            vec![
                op(OpKind::ConstString("w".into()), string.clone()),
                op(
                    OpKind::GlobalSet {
                        global: 0,
                        value: ValueId(0),
                    },
                    HirType::Void,
                ),
            ],
            vec![block(&[0, 1], Terminator::Return(None))],
        );
        Program {
            funcs: vec![bare("scan", values, blocks), writer],
            ..Program::default()
        }
    }

    /// The two reads the last value of `scan` joins, each named by the read
    /// that answers it, or by itself.
    fn joined(program: &Program) -> (u32, u32) {
        let func = &program.funcs[0];
        let answered = same_slot_reads(func, &SlotWrites::of(program), &|_, _| true);
        let Some(OpKind::Binary { lhs, rhs, .. }) = func.values.last().map(|value| &value.kind)
        else {
            panic!("fixture join")
        };
        let of = |value: &ValueId| answered.get(value).unwrap_or(value).0;
        (of(lhs), of(rhs))
    }

    /// The bound read in a loop's header answers the unit read in its body,
    /// and a read before the loop answers both, while nothing in the loop
    /// writes the binding. A call that writes it on the back edge leaves the
    /// header's read its own, and the body's read is answered by the header's.
    #[test]
    fn a_write_on_the_back_edge_ends_a_read_before_the_loop() {
        let string = HirType::Managed(ManagedType::String);
        for writes in [false, true] {
            let body: &[u32] = if writes { &[3, 4, 5] } else { &[3, 5] };
            let mut program = scanning(vec![
                block(&[0, 1], jump(1)),
                block(&[2], branch(0, 2, 3)),
                block(body, jump(1)),
                block(&[], Terminator::Return(None)),
            ]);
            // v5 reads the header's and the body's reads together.
            program.funcs[0].values.push(op(
                OpKind::Binary {
                    op: BinOp::Concat,
                    lhs: ValueId(2),
                    rhs: ValueId(3),
                },
                string.clone(),
            ));
            let (header, body) = joined(&program);
            if writes {
                assert_eq!((header, body), (2, 2), "the back edge writes");
            } else {
                assert_eq!((header, body), (1, 1), "nothing in the loop writes");
            }
        }
    }

    /// A read after two branches rejoin is answered by one before them only
    /// when neither branch writes: the write lies on a path between the two
    /// reads and not on the dominator tree.
    #[test]
    fn a_write_on_one_branch_ends_a_read_before_the_branches() {
        let string = HirType::Managed(ManagedType::String);
        for writes in [false, true] {
            let left: &[u32] = if writes { &[4] } else { &[] };
            let mut program = scanning(vec![
                block(&[0, 1], branch(0, 1, 2)),
                block(left, jump(3)),
                block(&[], jump(3)),
                block(&[2, 5], Terminator::Return(None)),
            ]);
            program.funcs[0].values.push(op(
                OpKind::Binary {
                    op: BinOp::Concat,
                    lhs: ValueId(1),
                    rhs: ValueId(2),
                },
                string.clone(),
            ));
            let (first, after) = joined(&program);
            assert_eq!(first, 1);
            assert_eq!(
                after,
                if writes { 2 } else { 1 },
                "one branch writes: {writes}"
            );
        }
    }

    /// A length read after an `await` does not reach the handler the `await`
    /// rejects into: that edge leaves the block before the read. One read
    /// before the `await` does.
    #[test]
    fn a_read_after_an_await_does_not_stand_for_one_in_its_handler() {
        let origin = nts_semantic_schema::Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span { start: 0, end: 1 },
        });
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin.clone(),
        };
        let string = HirType::Managed(ManagedType::String);
        let length = HirType::Int {
            bits: 64,
            signed: true,
        };
        for before in [false, true] {
            let read = |at| op(OpKind::Length(ValueId(at)), length.clone());
            let mut values = vec![
                op(OpKind::Param(0), string.clone()),
                op(OpKind::Param(1), HirType::Erased),
                op(
                    OpKind::Await {
                        promise: ValueId(1),
                        rejects_to: Some(crate::hir::Rejection {
                            handler: BlockId(1),
                            args: vec![ValueId(1)],
                            reason_at: 0,
                        }),
                    },
                    HirType::Erased,
                ),
                read(0),
                read(0),
            ];
            let mut entry: Vec<ValueId> = (0..4).map(ValueId).collect();
            if before {
                values.push(read(0));
                entry.insert(2, ValueId(5));
            }
            let mut func = Func {
                name: "awaits".to_owned(),
                params: vec![
                    Param {
                        name: "text".to_owned(),
                        ty: string.clone(),
                        origin: origin.clone(),
                        shape: ParamShape::Ordinary,
                        known: crate::hir::facts::Facts::TOP,
                        written: None,
                    },
                    Param {
                        name: "promise".to_owned(),
                        ty: HirType::Erased,
                        origin: origin.clone(),
                        shape: ParamShape::Ordinary,
                        known: crate::hir::facts::Facts::TOP,
                        written: None,
                    },
                ],
                return_type: length.clone(),
                written_return: None,
                validation: None,
                written_return_elements: Vec::new(),
                result_absent: Absent::Impossible,
                values,
                blocks: vec![
                    // The handler is also the normal successor, so it is a
                    // child of the entry in the dominator tree.
                    Block {
                        params: Vec::new(),
                        ops: entry,
                        terminator: Terminator::Jump {
                            target: BlockId(1),
                            args: Vec::new(),
                        },
                    },
                    Block {
                        params: Vec::new(),
                        ops: vec![ValueId(4)],
                        terminator: Terminator::Return(Some(ValueId(4))),
                    },
                ],
                origin: origin.clone(),
                exported: false,
                raises: false,
                initializes_receiver: false,
                abstract_declaration: false,
                async_result: None,
                frame: None,
                obligations: Vec::new(),
                exact: crate::hir::ExactArithmetic::default(),
            };
            reads_once(&mut func);
            let Terminator::Return(Some(handled)) = func.blocks[1].terminator else {
                panic!("fixture handler")
            };
            let expected = if before { ValueId(5) } else { ValueId(4) };
            assert_eq!(handled, expected, "a read before the await: {before}");
        }
    }
}
