//! Throw-only code, moved out of the function that reaches it.
//!
//! # Why
//!
//! A native function's machine code is decided for the whole function: the
//! register allocator and the loop alignment see every block of it, and after
//! clang inlines, every block of what it inlined. So the code that builds a
//! `TypeError`'s message and throws it shares one allocation with the loop it
//! guards, and editing that message moves the loop's registers and padding.
//!
//! Measured on `json-parse-typed` (#1481): `typedBatch`'s emitted body was the
//! same in two compilers, and its machine code was not -- `TypedReader#finish`
//! is inlined into it, and only the blocks of `finish` that end in
//! `nts_uncaught` had changed. The hot loop ran 15,988 more instructions. A
//! `cold` attribute on the raise helpers changed nothing (clang already weighs
//! a block that ends in `unreachable` at zero), and LLVM's hot/cold splitting
//! takes only a block one throw post-dominates, which leaves message building
//! that feeds two throws inline. Moving those blocks into one `cold`,
//! never-inlined function made `typedBatch` byte-identical on both compilers.
//!
//! # What moves
//!
//! A block is **doomed** when no path from it reaches a normal return through
//! any edge: it ends in [`Terminator::Unreachable`] (after a `throw` that
//! leaves the program, or an arm control cannot arrive at), it raises through
//! the pending-raise convention (`nts_raise`, then a `Return` its caller tests),
//! or every block it can go to is doomed. A `throw` a handler in the same
//! function catches is a jump to that handler, which goes on to return, so it
//! is not doomed. [`doomed_blocks`] is that fact, for every reader.
//!
//! A **head** is a doomed block whose immediate dominator is not doomed: where
//! control enters throw-only code. Everything a head reaches is doomed, and a
//! head's dominator subtree holds every doomed block it owns, so heads
//! partition the doomed code with no copy. An edge from one head's blocks to
//! code it does not own goes to another head. Heads are taken successors
//! first, and a head already moved is by then one block that calls its
//! function, so the next head's blocks include that call and not the code.
//!
//! A head's blocks become one function of the values they read and do not
//! define (its live-ins), then the head's own block parameters. The function
//! returns what the caller returns if it raises through a `Return`, and
//! nothing otherwise. In the caller, the head keeps its parameters and becomes
//! that call, then the same ending. A doomed region has no live-outs: nothing
//! after it runs.
//! A string fragment lives with the concat that consumes it. When its
//! producer is outside the region, pass its primitive input and format it
//! in the outlined function.
//!
//! # What stays
//!
//! Each rule here is structural, not a cost estimate:
//!
//! - A function whose entry is doomed: all of it is throw-only, and there is
//!   no hot code to separate it from.
//! - A region that is only its throw: a call replacing one call removes
//!   nothing.
//! - A region holding a suspension (`await`, `yield`): a resumption re-enters
//!   its function, not a callee.
//! - Frame storage the caller placed. A region that reads a value that is or
//!   holds storage in the caller's frame stays, whether it reads it as a
//!   live-in or receives it into its head's parameter along an edge: the
//!   callee would reach storage its caller owns. Storage the region places
//!   itself can move to the new function's frame if that function keeps it
//!   within its frame. The caller's placement proof alone does not establish
//!   this: an array can hold a frame-placed record past the new boundary.
//!   [`verify`] checks the boundary from both sides ([`frame_leaks`]).
//! - Native stack storage (`NativeLocal`, a native block): its pointers have
//!   their own lifetime checks, written for the function that declared them.
//! - An allocation or append that names a cohort's region: its home is an
//!   operand the verifier holds to the handle its function made
//!   (`regions::place_cohorts`).
//! - A live-in array allocated by the caller: a call taking it would end the
//!   caller's proof that the array keeps its allocated length
//!   ([`super::allocated_length_is_exact`]), which the hot code reads. An
//!   array an edge carries into the head's parameter has no such proof to
//!   lose: carrying it already ends it.
//! - A live-in or head parameter that may be `undefined`: its definedness
//!   proof is the caller's.
//!
//! # Where
//!
//! Last in native preparation: after counting, so every retain and release is
//! an operation that moves with its block, and after every pass that reads or
//! rewrites a function as a whole. The C and LLVM backends render a function
//! from [`Program::outlined`] as `cold` and never inlined. The JVM's is not
//! taken: its compiler decides its own inlining from execution counts.
//!
//! An outlined function never appears where a program can see a name. It is
//! never a value, so `Function.prototype.name` and a function's text cannot
//! reach it, `Error.prototype.stack` is refused (a compiled binary keeps no
//! frames), and its origin and every operation's are the caller's, so a
//! diagnostic or a `#line` points at the source that wrote the throw.
//! [`Program::outlined`] names the function each one came from.
//!
//! [`verify`]: super::verify

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Block, BlockId, Callee, Func, HirType, Op, OpKind, Param, ParamShape, Program, Terminator,
    ValueId, facts::Facts, operands_of, operands_of_terminator,
};

/// Keeps an outlined function's name outside every published class's
/// `Owner#member` space, as `own::entries` keeps its implementations'.
const PREFIX: &str = "@cold:";

/// One function taken from another, with where each value went: a reader
/// keyed by the caller's values follows its operations here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outlining {
    /// The function the blocks came from.
    pub from: String,
    /// The function they are now.
    pub into: String,
    /// Each moved or received value: the caller's id, then the new one.
    pub values: Vec<(ValueId, ValueId)>,
}

/// The borrowed-entry rewrite's record for an outlined function, which it
/// never saw: made after counting, it receives each reference as its caller
/// held it, and its own operations do every retain and release.
#[must_use]
pub fn entry_decision(outlining: &Outlining) -> super::own::EntryDecision {
    super::own::EntryDecision {
        function: outlining.into.clone(),
        kind: super::own::EntryDecisionKind::Excluded,
        reason: "cold region outlined after counting; references arrive as the caller held them",
    }
}

/// Which blocks of `func` cannot reach a normal return.
///
/// Seeds are blocks that end in [`Terminator::Unreachable`] or call
/// `nts_raise` and return; a block is doomed when every block it can go to is, by a
/// backward walk from the seeds, so a cycle with any way out stays live. An
/// `await`'s rejection handler is an edge like a jump's.
#[must_use]
pub fn doomed_blocks(func: &Func) -> Vec<bool> {
    let count = func.blocks.len();
    let mut doomed = vec![false; count];
    let mut predecessors = vec![Vec::new(); count];
    let mut remaining = vec![0usize; count];
    let mut work = Vec::new();
    for (index, block) in func.blocks.iter().enumerate() {
        if throws(func, block) {
            doomed[index] = true;
            work.push(index);
            continue;
        }
        for target in successors(func, block) {
            remaining[index] += 1;
            predecessors[target.0 as usize].push(index);
        }
    }
    while let Some(index) = work.pop() {
        for &pred in &predecessors[index] {
            remaining[pred] -= 1;
            if remaining[pred] == 0 && !doomed[pred] {
                doomed[pred] = true;
                work.push(pred);
            }
        }
    }
    doomed
}

/// A block that leaves its function abnormally: `unreachable`, or a raise
/// and the `Return` its caller tests, in the one block. A raise whose return
/// is elsewhere is not a seed; its block is doomed only if all it reaches is.
fn throws(func: &Func, block: &Block) -> bool {
    match block.terminator {
        Terminator::Unreachable => true,
        Terminator::Return(_) => block.ops.iter().any(|&value| {
            matches!(
                &func.value(value).kind,
                OpKind::Call { callee: Callee::External(name), .. } if name == "nts_raise"
            )
        }),
        _ => false,
    }
}

/// A block's successors, the terminator's and an `await`'s rejection handler.
fn successors(func: &Func, block: &Block) -> Vec<BlockId> {
    let mut targets = block.terminator.successors();
    for &value in &block.ops {
        if let OpKind::Await {
            rejects_to: Some(rejection),
            ..
        } = &func.value(value).kind
        {
            targets.push(rejection.handler);
        }
    }
    targets
}

/// The values of `func` that are, or may hold, storage in its frame: what a
/// frame placement made, and every reference or pointer computed from one.
///
/// Wider than it has to be -- a reference read out of a frame object's field is
/// the heap's -- and that is the side to err on: an answer here only ever keeps
/// a region in its function.
#[must_use]
pub fn frame_storage(func: &Func) -> FxHashSet<ValueId> {
    let mut held: FxHashSet<ValueId> = FxHashSet::default();
    loop {
        let before = held.len();
        for (index, op) in func.values.iter().enumerate() {
            let id = ValueId(u32::try_from(index).unwrap_or(u32::MAX));
            if held.contains(&id) {
                continue;
            }
            let reference = !matches!(
                op.ty,
                HirType::Bool | HirType::Int { .. } | HirType::Float { .. } | HirType::Void
            );
            if places_in_frame(&op.kind)
                || (reference && operands_of(&op.kind).iter().any(|v| held.contains(v)))
            {
                held.insert(id);
            }
        }
        // A block parameter holds frame storage when an edge passes it some.
        for block in &func.blocks {
            for (target, args) in edges(&block.terminator) {
                for (&param, arg) in func.blocks[target.0 as usize].params.iter().zip(args) {
                    if held.contains(arg) {
                        held.insert(param);
                    }
                }
            }
        }
        if held.len() == before {
            return held;
        }
    }
}

/// What `func` hands out of its frame that holds storage placed in it: a
/// returned or thrown value, or one stored into a container its frame does
/// not own, whose reference is a frame placement's (the reference identity
/// that `carried_values` follows through erasure, conversion and joins).
///
/// Empty for every function this pass makes, which [`verify`] checks: an
/// outlined function's placements were frame-local in its caller, and the
/// boundary must not have made them reachable from outside.
///
/// [`verify`]: super::verify
#[must_use]
pub(super) fn frame_leaks(func: &Func, exit: super::memory::outcomes::Exit) -> Vec<ValueId> {
    let placed = |value: ValueId| {
        super::carried_values(func, value).any(|at| {
            func.values
                .get(at.0 as usize)
                .is_some_and(|op| places_in_frame(&op.kind))
        })
    };
    let mut handed = Vec::new();
    for block in &func.blocks {
        for &value in &block.ops {
            let kind = &func.value(value).kind;
            match kind {
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } if (name == "nts_uncaught" || name == "nts_raise") && !exit.terminates(kind) => {
                    handed.extend(args.iter().copied());
                }
                OpKind::FieldSet { object, value, .. }
                | OpKind::ArraySet {
                    array: object,
                    value,
                    ..
                } if !placed(*object) => handed.push(*value),
                OpKind::GlobalSet { value, .. } => handed.push(*value),
                _ => {}
            }
        }
        if let Terminator::Return(Some(value)) = block.terminator {
            handed.push(value);
        }
    }
    handed.retain(|value| placed(*value));
    handed.sort_unstable_by_key(|v| v.0);
    handed.dedup();
    handed
}

/// Storage with a pointer whose lifetime is checked for the function that
/// declared it.
#[must_use]
pub fn bound_to_its_frame(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::NativeLocal { .. } | OpKind::NativeBlock { .. }
    )
}

/// An operation that allocates in its function's frame.
#[must_use]
pub fn places_in_frame(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::ObjectNew { frame: true, .. }
            | OpKind::Call { frame: Some(_), .. }
            | OpKind::NativeLocal { .. }
            | OpKind::NativeBlock { .. }
    )
}

fn edges(terminator: &Terminator) -> Vec<(BlockId, &[ValueId])> {
    match terminator {
        Terminator::Jump { target, args } => vec![(*target, args.as_slice())],
        Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => vec![
            (*then_target, then_args.as_slice()),
            (*else_target, else_args.as_slice()),
        ],
        Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => Vec::new(),
    }
}

/// Move every eligible doomed region of every function into a function of its
/// own, recorded in [`Program::outlined`]. Returns what moved where.
pub fn outline(program: &mut Program) -> Vec<Outlining> {
    let exit = super::memory::outcomes::Exit::of(program);
    let mut taken: FxHashSet<String> = program.funcs.iter().map(|f| f.name.clone()).collect();
    // Only a body a native backend emits: one native dispatch omits or
    // aliases has no caller left to call its regions.
    let emitted: FxHashSet<String> = program.native_funcs().map(|f| f.name.clone()).collect();
    let mut made = Vec::new();
    let mut outlinings = Vec::new();
    for func in &mut program.funcs {
        if func.abstract_declaration || func.blocks.is_empty() || !emitted.contains(&func.name) {
            continue;
        }
        for (into, outlining) in outline_func(func, &mut taken, exit) {
            program
                .outlined
                .insert(into.name.clone(), outlining.from.clone());
            made.push(into);
            outlinings.push(outlining);
        }
    }
    program.funcs.extend(made);
    outlinings
}

fn outline_func(
    func: &mut Func,
    taken: &mut FxHashSet<String>,
    exit: super::memory::outcomes::Exit,
) -> Vec<(Func, Outlining)> {
    let doomed = doomed_blocks(func);
    if !doomed.iter().any(|&d| d) || doomed[0] {
        return Vec::new();
    }
    let reachable = super::verify::reachable_blocks(func);
    let idom = super::verify::dominators(func, &reachable);
    let heads: Vec<BlockId> = postorder(func)
        .into_iter()
        .filter(|block| {
            let at = block.0 as usize;
            doomed[at] && idom[at].is_some_and(|over| over != *block && !doomed[over.0 as usize])
        })
        .collect();
    if heads.is_empty() {
        return Vec::new();
    }
    let frame = frame_storage(func);
    let terminal_tags = super::cycles::raised_only(func);
    let mut made = Vec::new();
    let mut rematerialized = FxHashSet::default();
    for head in heads {
        let content = reached(func, head);
        let Some(inputs) = eligible(func, &content, &frame, &terminal_tags) else {
            continue;
        };
        let name = super::unclaimed_name(taken, format!("{PREFIX}{}", func.name));
        let (into, values) = build(func, head, &content, &inputs, name);
        if !frame_leaks(&into, exit).is_empty() {
            continue;
        }
        taken.insert(into.name.clone());
        stub(func, head, &into, &inputs.live);
        rematerialized.extend(inputs.rematerialized);
        made.push((
            Outlining {
                from: func.name.clone(),
                into: into.name.clone(),
                values,
            },
            into,
        ));
    }
    if !made.is_empty() {
        super::dce::prune_unreachable(func);
    }
    if !rematerialized.is_empty() {
        // A shared block can still use the original producer in the caller.
        // This includes any ownership operation that was outside the region.
        for block in &func.blocks {
            for value in block
                .ops
                .iter()
                .flat_map(|&id| operands_of(&func.value(id).kind))
                .chain(operands_of_terminator(&block.terminator))
            {
                rematerialized.remove(&value);
            }
        }
        for block in &mut func.blocks {
            block.ops.retain(|id| !rematerialized.contains(id));
        }
    }
    made.into_iter()
        .map(|(outlining, into)| (into, outlining))
        .collect()
}

/// Blocks in depth-first postorder from the entry: each after the blocks it
/// reaches, but across a back edge.
fn postorder(func: &Func) -> Vec<BlockId> {
    let count = func.blocks.len();
    let mut seen = vec![false; count];
    let mut order = Vec::with_capacity(count);
    let mut stack: Vec<(BlockId, Vec<BlockId>)> = Vec::new();
    seen[0] = true;
    stack.push((BlockId(0), func.blocks[0].terminator.successors()));
    while let Some((block, rest)) = stack.last_mut() {
        if let Some(next) = rest.pop() {
            if !seen[next.0 as usize] {
                seen[next.0 as usize] = true;
                let succ = func.blocks[next.0 as usize].terminator.successors();
                stack.push((next, succ));
            }
        } else {
            order.push(*block);
            stack.pop();
        }
    }
    order
}

/// The blocks `head` reaches, itself first, then in the function's order.
fn reached(func: &Func, head: BlockId) -> Vec<BlockId> {
    let mut seen = FxHashSet::default();
    let mut work = vec![head];
    while let Some(block) = work.pop() {
        if seen.insert(block) {
            work.extend(successors(func, &func.blocks[block.0 as usize]));
        }
    }
    let mut blocks: Vec<BlockId> = seen.into_iter().filter(|b| *b != head).collect();
    blocks.sort_unstable_by_key(|b| b.0);
    blocks.insert(0, head);
    blocks
}

#[derive(Default)]
struct Inputs {
    live: Vec<ValueId>,
    rematerialized: Vec<ValueId>,
}

/// What a region needs from its caller, in value order. The stub passes the
/// live-ins and then the head's parameters. Both obey the same boundary rules.
fn eligible(
    func: &Func,
    content: &[BlockId],
    frame: &FxHashSet<ValueId>,
    terminal_tags: &FxHashSet<ValueId>,
) -> Option<Inputs> {
    let mut defined: FxHashSet<ValueId> = FxHashSet::default();
    let mut used: Vec<ValueId> = Vec::new();
    let mut work = 0usize;
    for &at in content {
        let block = &func.blocks[at.0 as usize];
        defined.extend(block.params.iter().copied());
        for &value in &block.ops {
            defined.insert(value);
            let op = func.value(value);
            let kind = &op.kind;
            if stays_in_its_function(kind) {
                return None;
            }
            if !free(op) {
                work += 1;
            }
            used.extend(operands_of(kind));
        }
        used.extend(operands_of_terminator(&block.terminator));
    }
    if work < 2 {
        return None;
    }
    let mut inputs = Inputs::default();
    for value in used.into_iter().filter(|v| !defined.contains(v)) {
        let payload = match func.value(value).kind {
            OpKind::StringFragment { input, .. } => Some(input),
            // Passing the tag through the synthetic call would turn it into
            // an erased source outside the terminal raise (see Cycles).
            OpKind::Erase { value: payload, .. } if terminal_tags.contains(&value) => Some(payload),
            _ => None,
        };
        if let Some(payload) = payload {
            inputs.rematerialized.push(value);
            inputs.live.push(payload);
        } else {
            inputs.live.push(value);
        }
    }
    inputs.live.sort_unstable_by_key(|v| v.0);
    inputs.live.dedup();
    inputs.rematerialized.sort_unstable_by_key(|v| v.0);
    inputs.rematerialized.dedup();
    let head = &func.blocks[content[0].0 as usize];
    // A terminal payload that cannot be rematerialized must stay in the
    // caller. Passing it to an outlined function would expose its erased
    // reference to a call and widen the sealed collector descriptors.
    if inputs
        .live
        .iter()
        .chain(&head.params)
        .any(|value| terminal_tags.contains(value) || stays_in_the_caller(func, *value, frame))
    {
        return None;
    }
    Some(inputs)
}

/// A value the new function may not receive as an argument: storage in the
/// caller's frame (directly, or through an edge into a block parameter), an
/// array the caller still builds, or a type no argument can carry.
fn stays_in_the_caller(func: &Func, value: ValueId, frame: &FxHashSet<ValueId>) -> bool {
    let op = func.value(value);
    frame.contains(&value)
        || matches!(op.kind, OpKind::ArrayNew { .. })
        || matches!(op.ty, HirType::PossiblyUndefined(_) | HirType::Void)
}

/// An operation a region holding it cannot leave its function with.
fn stays_in_its_function(kind: &OpKind) -> bool {
    bound_to_its_frame(kind)
        || super::regions::named_region(kind).is_some()
        || matches!(
            kind,
            OpKind::Await { .. }
                | OpKind::Yield { .. }
                | OpKind::Suspend { .. }
                | OpKind::PromiseSubscribe { .. }
                | OpKind::Return(_)
                | OpKind::Param(_)
        )
}

/// An operation that is no work of its own: a constant, or a value
/// repackaged. A region of these and one call is only its throw.
fn free(op: &super::Op) -> bool {
    matches!(
        op.kind,
        OpKind::ConstInt(_)
            | OpKind::ConstFloat(_)
            | OpKind::ConstBool(_)
            | OpKind::ConstString(_)
            | OpKind::ConstNull
            | OpKind::RefusedString
            | OpKind::ConstUndefined
            | OpKind::ConstTemplate { .. }
            | OpKind::ConstHandle { .. }
            | OpKind::Erase { .. }
            | OpKind::Unerase { .. }
            | OpKind::Convert(_)
    ) || matches!(
        // A number in range read as an integer is the same repackaging,
        // whether or not it had a fraction to drop.
        (&op.kind, &op.ty),
        (
            OpKind::Unary {
                op: super::UnOp::Trunc,
                ..
            },
            HirType::Int { .. }
        )
    )
}

/// How a region leaves its function, which is how its stub ends in the
/// caller. A raise returns as its function's own returns do: with the
/// function's placeholder value, or bare where the function has none (`void`,
/// `never`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ending {
    /// Every path ends `unreachable`.
    Unreachable,
    /// A raise returns with no value.
    Bare,
    /// A raise returns the function's placeholder value.
    Valued,
}

fn ending<'a>(terminators: impl IntoIterator<Item = &'a Terminator>) -> Ending {
    terminators
        .into_iter()
        .fold(Ending::Unreachable, |ending, terminator| match terminator {
            Terminator::Return(Some(_)) => Ending::Valued,
            Terminator::Return(None) if ending == Ending::Unreachable => Ending::Bare,
            _ => ending,
        })
}

/// The parameter a live-in or head parameter arrives as: under the caller's
/// parameter name where it is one.
fn received(func: &Func, value: ValueId, position: usize) -> Param {
    let op = func.value(value);
    let name = match op.kind {
        OpKind::Param(at) => func
            .params
            .get(at as usize)
            .map_or_else(|| format!("cold{position}"), |p| p.name.clone()),
        _ => format!("cold{position}"),
    };
    Param {
        name,
        ty: op.ty.clone(),
        origin: op.origin.clone(),
        shape: ParamShape::Ordinary,
        known: Facts::TOP,
        written: None,
    }
}

/// The outlined function's blocks: a new entry holding `entry_ops` that jumps
/// to the head with `entry_args`, then each region block renumbered by `of`.
/// The entry is block 0; region block `content[i]` is `i + 1`.
fn region_blocks(
    func: &Func,
    content: &[BlockId],
    entry_ops: Vec<ValueId>,
    entry_args: Vec<ValueId>,
    of: impl Fn(ValueId) -> ValueId + Copy,
) -> Vec<Block> {
    let position: FxHashMap<BlockId, BlockId> = content
        .iter()
        .enumerate()
        .map(|(i, b)| (*b, BlockId(u32::try_from(i + 1).unwrap_or(u32::MAX))))
        .collect();
    let mut blocks = vec![Block {
        params: Vec::new(),
        ops: entry_ops,
        terminator: Terminator::Jump {
            target: BlockId(1),
            args: entry_args,
        },
    }];
    for &at in content {
        let block = &func.blocks[at.0 as usize];
        let mut terminator = retarget(&block.terminator, &position);
        super::simplify::substitute_terminator(&mut terminator, of);
        blocks.push(Block {
            params: block.params.iter().map(|v| of(*v)).collect(),
            ops: block.ops.iter().map(|v| of(*v)).collect(),
            terminator,
        });
    }
    blocks
}

/// The outlined function: a new entry receiving the live-ins and the head's
/// parameters, then the region's blocks, each value renumbered.
fn build(
    func: &Func,
    head: BlockId,
    content: &[BlockId],
    inputs: &Inputs,
    name: String,
) -> (Func, Vec<(ValueId, ValueId)>) {
    let mut values: Vec<Op> = Vec::new();
    let mut params: Vec<Param> = Vec::new();
    let mut map: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    let mut order: Vec<(ValueId, ValueId)> = Vec::new();
    let next = |values: &Vec<Op>| ValueId(u32::try_from(values.len()).unwrap_or(u32::MAX));

    let live_in = &inputs.live;
    let head_params = &func.blocks[head.0 as usize].params;
    let mut entry_ops = Vec::new();
    let mut entry_args = Vec::new();
    for (position, &value) in live_in.iter().chain(head_params).enumerate() {
        let op = func.value(value);
        let id = next(&values);
        values.push(Op {
            kind: OpKind::Param(u32::try_from(position).unwrap_or(u32::MAX)),
            ty: op.ty.clone(),
            origin: op.origin.clone(),
        });
        params.push(received(func, value, position));
        entry_ops.push(id);
        if position < live_in.len() {
            map.insert(value, id);
            order.push((value, id));
        } else {
            entry_args.push(id);
        }
    }

    for &producer in &inputs.rematerialized {
        let id = next(&values);
        values.push(func.value(producer).clone());
        map.insert(producer, id);
        order.push((producer, id));
        entry_ops.push(id);
    }

    // Every value the region defines gets its id before any operand is read.
    for &at in content {
        let block = &func.blocks[at.0 as usize];
        for &value in block.params.iter().chain(&block.ops) {
            let id = ValueId(u32::try_from(values.len()).unwrap_or(u32::MAX));
            values.push(func.value(value).clone());
            map.insert(value, id);
            order.push((value, id));
        }
    }
    let of = |value: ValueId| map.get(&value).copied().unwrap_or(value);
    for &(_, id) in order.iter().skip(live_in.len()) {
        super::simplify::substitute(&mut values[id.0 as usize].kind, of);
    }

    let blocks = region_blocks(func, content, entry_ops, entry_args, of);

    // Exactness belongs to the operation that was proved; a live-in arrives
    // as a parameter, which carries none.
    let exact = order[live_in.len()..]
        .iter()
        .filter_map(|(value, id)| func.exact.get(value).map(|ty| (*id, ty.clone())))
        .collect();
    let leaves = ending(
        content
            .iter()
            .map(|b| &func.blocks[b.0 as usize].terminator),
    );
    let return_type = if leaves == Ending::Valued {
        func.return_type.clone()
    } else {
        HirType::Void
    };
    let into = Func {
        name,
        params,
        return_type,
        written_return: None,
        written_return_elements: Vec::new(),
        validation: None,
        result_absent: func.result_absent,
        values,
        blocks,
        origin: func.origin.clone(),
        exported: false,
        initializes_receiver: false,
        // Its own throws leave by the caller's convention.
        raises: func.raises,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact,
    };
    (into, order)
}

/// A terminator with each target moved to its new block.
fn retarget(terminator: &Terminator, position: &FxHashMap<BlockId, BlockId>) -> Terminator {
    let at = |b: &BlockId| position.get(b).copied().unwrap_or(*b);
    match terminator {
        Terminator::Jump { target, args } => Terminator::Jump {
            target: at(target),
            args: args.clone(),
        },
        Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => Terminator::Branch {
            cond: *cond,
            then_target: at(then_target),
            then_args: then_args.clone(),
            else_target: at(else_target),
            else_args: else_args.clone(),
        },
        other => other.clone(),
    }
}

/// The head, in its caller, as the call to its function: same parameters, so
/// every edge into it is unchanged, then the region's ending.
fn stub(func: &mut Func, head: BlockId, into: &Func, live_in: &[ValueId]) {
    let block = &func.blocks[head.0 as usize];
    let origin = block
        .ops
        .first()
        .map_or_else(|| func.origin.clone(), |v| func.value(*v).origin.clone());
    let args: Vec<ValueId> = live_in.iter().chain(&block.params).copied().collect();
    let call = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind: OpKind::Call {
            callee: Callee::Direct(into.name.clone()),
            args,
            frame: None,
        },
        ty: into.return_type.clone(),
        origin,
    });
    let terminator = match ending(into.blocks.iter().map(|b| &b.terminator)) {
        Ending::Unreachable => Terminator::Unreachable,
        Ending::Bare => Terminator::Return(None),
        Ending::Valued => Terminator::Return(Some(call)),
    };
    let block = &mut func.blocks[head.0 as usize];
    block.ops = vec![call];
    block.terminator = terminator;
}

#[cfg(test)]
mod tests;
