//! One function, as a method body.
//!
//! # Storage
//!
//! One local slot per SSA value, assigned once and never reused. That is what
//! the C backend does -- "declared at the top, where SSA guarantees each is
//! assigned before any use" -- and it is what makes the stack map table in
//! `nts_jvm_emitter::frames` a pure function of the slot table rather than an
//! abstract interpretation. Reusing slots by live range is an optimization
//! whose price is per-block frames, and it is not worth paying before a
//! histogram says a real function is near the limit.
//!
//! # A comparison that feeds a branch never becomes a value
//!
//! `x < y` lowers to a `Binary` producing a `Bool` and a `Branch` reading it.
//! Emitted literally that is a compare, a jump, two constants, a store, a load
//! and a second jump -- because the JVM has no instruction that leaves a
//! boolean on the stack. So when the comparison is the last operation in its
//! block and nothing else reads it, the branch consumes it directly. That is
//! the shape almost every conditional has.

use std::{cell::RefCell, collections::BTreeSet};

use crate::program::JvmProgram;
use nts_codegen_common::symbols::jvm_member_name;
use nts_codegen_common::{Copy, block_order, destruct, edge_copies};
use nts_core::hir::{
    BinOp, BlockId, Func, HirType, Licence, ManagedType, OpKind, Terminator, UnOp, ValueId,
};
use nts_diagnostics::Diagnostic;
use nts_jvm_emitter::code::{Code, Label};
use nts_jvm_emitter::{Body, Compare, Kind, Pool, VType};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::types;

/// Where the runtime's helpers live.
pub const RUNTIME: &str = "nts/rt/NtsRuntime";
/// The class every free function becomes a static method on, in the default
/// package.
///
/// **Kept as the default rather than the only answer.** A product naming a
/// `javaPackage` moves its classes, and this one is a class like the others --
/// it was the last name still hardcoded after the layouts moved, which showed
/// up as a jar holding `com/acme/sdk/Counter.class` beside
/// `nts/gen/Program.class`: half the program in each package, and every
/// `invokestatic` between them crossing a boundary that need not exist.
pub const PROGRAM: &str = "nts/gen/Program";

/// The program class in a named package.
#[must_use]
pub fn program_class(package: &str) -> String {
    format!("{package}/Program")
}

/// A refusal, named the way the other backends name theirs.
///
/// `NTS4001` and up: C took 2000, LLVM took 3000.
#[must_use]
pub fn refuse(func: &Func, what: &str) -> Diagnostic {
    Diagnostic::error(
        "NTS4001",
        format!(
            "{what} (in `{}`)",
            nts_core::hir::own::source_name(&func.name)
        ),
        func.origin.location,
    )
}

/// Refuse a signature this slice has no representation for, before any storage
/// is laid out.
///
/// Separate from the body walk because a signature is refusable on its own
/// terms: a parameter type with no descriptor is a refusal whatever the body
/// does, and saying so here keeps the slot allocation below about slots.
fn check_signature(package: &str, program: &JvmProgram<'_>, func: &Func) -> Result<(), Diagnostic> {
    for param in &func.params {
        if crate::optional::parameters(types::Shape::packaged(program, package), &param.ty)
            .is_none()
        {
            return Err(refuse(
                func,
                &format!(
                    "a parameter of unrepresentable type: {}",
                    types::describe(&param.ty)
                ),
            ));
        }
    }
    if types::return_descriptor(types::Shape::packaged(program, package), &func.return_type)
        .is_none()
    {
        return Err(refuse(
            func,
            &format!(
                "a return type with no representation: {}",
                types::describe(&func.return_type)
            ),
        ));
    }
    Ok(())
}

/// Whether emitting this op puts a label inside its block: a comparison or a
/// truthiness test turned into a 0 or a 1, or an `instanceof` chain.
///
/// **One answer for two questions**, which had two derivations and so
/// disagreed. `materializes` asks it to decide whether a scratch slot and a
/// prologue exist; `crossing_values` asks it to decide which slots a frame
/// must type. The second list lacked `convert <number> : bool`, so in
/// `runtime/node/url`'s `module$init` an options object built one op before
/// `colors: 80` became a bool, and written one op after, was `top` at the
/// label's frame -- "Bad local variable type ... locals[242] is top" -- and the
/// module did not load.
fn puts_label(program: &JvmProgram<'_>, func: &Func, value: ValueId) -> bool {
    if mixed_array_operation(program, func, value) {
        return true;
    }
    match &func.values[value.0 as usize].kind {
        OpKind::Call { .. }
            if matches!(
                func.values[value.0 as usize].ty,
                HirType::PossiblyUndefined(_)
            ) =>
        {
            true
        }
        OpKind::Binary { op, .. } => comparison(*op).is_some(),
        OpKind::ConcatParts(_) => {
            nts_core::hir::string_limit::may_refuse(program.string_limit, func, value)
        }
        OpKind::Unary {
            op: UnOp::Truthy,
            operand,
        } => !matches!(&func.values[operand.0 as usize].ty, HirType::Bool),
        // Anything converted to a boolean is truthiness, which
        // branches and rejoins and so needs the slot -- `Code`
        // counts one linear depth, and an arm that pushes on both
        // sides of a join is counted twice.
        //
        // **The same condition `ops::convert` uses, and it has to
        // be.** This asked whether the operand was `Managed` and
        // not `String`; the emitter asks `to == Bool && from !=
        // Bool` and calls `materialize_truth` for every one of
        // them. Two derivations of "does this function need a
        // scratch slot", and the gap was a `f64`:
        //
        //     async function g(): Promise<boolean> { return true; }
        //     export async function f(): Promise<boolean> {
        //       return await g();
        //     }
        //
        // `f__resume` reads the payload as an `f64` and emits
        // `convert %13 : bool`, which this did not count, so no
        // slot was reserved and the whole function declined with
        // *a truthiness test with no scratch slot*.
        //
        // `Promise.resolve(b)` is clean because it reaches the
        // payload another way and the lowering emits `truthy`
        // there, which the arm above already counts -- the same
        // job, two ops, and only one of them was known here.
        //
        // Over-reserving costs one `int` local in a function that
        // does not use it. Under-reserving refuses the function.
        OpKind::Convert(operand) => {
            matches!(func.values[value.0 as usize].ty, HirType::Bool)
                && !matches!(&func.values[operand.0 as usize].ty, HirType::Bool)
        }
        // An `instanceof` chain with a join; see `crossing_values`.
        // It needs no scratch slot -- the result goes to the value's
        // own -- but it does put labels in a block, and this is the
        // question that decides whether the prologue runs at all.
        //
        // A label per arm and a join at the end, so a slot left `Top`
        // is `Top` at the join and the verifier says "Type top (current
        // frame, locals[1]) is not assignable to reference type" -- the
        // sentence `tests/programs/async-catch` produced, from a different op,
        // for the same reason. The open pair is the same chain with
        // per-arm indices, and `OpenFieldSet` puts labels too although it
        // produces nothing, because the labels are the chain and not the
        // result.
        OpKind::Optional { .. }
        | OpKind::OptionalDefined(_)
        | OpKind::SharedFieldGet { .. }
        | OpKind::OpenFieldGet { .. }
        | OpKind::OpenFieldSet { .. } => true,
        // A cast to a face some class holds without extending is tested first
        // (`ops::test_held_cast`), and the test joins at a label before the
        // cast. `undestroy` read `_readableState` into a slot one op before
        // the unerase and the cast reloaded it after the label, where this
        // walk had left it `Top`: "Type top (current frame, locals[1])", and
        // eight runtime modules did not verify.
        OpKind::Unerase { failure, .. } => {
            failure.is_some()
                || crate::hierarchy::held_cast(program, &func.values[value.0 as usize].ty).is_some()
        }
        // FieldView is a reference identity with no labels or scratch slot;
        // its emitter stops at the transfer before any downstream assignment.
        _ => false,
    }
}

fn mixed_array_operation(program: &JvmProgram<'_>, func: &Func, value: ValueId) -> bool {
    let mixed = |subject| {
        types::Shape::of(program).value(func, subject).array_growth == types::ArrayGrowth::Mixed
    };
    match &func.value(value).kind {
        OpKind::Call {
            callee: nts_core::hir::Callee::External(_),
            args,
            ..
        } => args.iter().copied().any(mixed),
        _ => crate::ops::array_subject(func, value).is_some_and(mixed),
    }
}

/// The rows a claim is checked on (`hir::erased_arrays`), by the read that
/// gives each, with the slots it must have. A read here casts the row to the
/// class its type names, which a row of other slots fails before the check
/// that follows it could stop by name, so the check goes before the cast too.
/// One before a write or a copy says nothing of the read that gave the row.
fn checked_rows(
    func: &Func,
) -> rustc_hash::FxHashMap<ValueId, nts_codegen_common::counting::Slots> {
    let live = func.blocks.iter().flat_map(|block| &block.ops);
    live.filter_map(|&id| {
        let op = func.value(id);
        let slots = nts_codegen_common::counting::checked_class(&op.kind, &op.ty)?;
        let OpKind::Unerase {
            value,
            licence: Licence::Slots | Licence::FamilySlots | Licence::Class,
            ..
        } = op.kind
        else {
            return None;
        };
        match func.value(value).kind {
            OpKind::Erase { value: row, .. } => Some((row, slots)),
            _ => None,
        }
    })
    .collect()
}

/// The values whose slots need a declared verification type.
///
/// A slot needs a declared verification type only where a frame can see
/// it undefined; everywhere else it is `Top` and costs no
/// definite-assignment store in the prologue. Frames sit at block heads
/// -- and, the part that cost two attempts, *inside* a block too:
/// `materializes` says out loud that turning a comparison into a 0 or a
/// 1 is "the only thing that puts a label inside a block". A value
/// defined and read within one block still crosses a frame if a
/// comparison materializes between the two.
///
/// So the question is asked per op index rather than per block: a value
/// is `Top` only if every read of it is in its own block with no label
/// in between. Fusion is ignored -- a fused comparison emits no label,
/// so counting it costs a slot its `Top` and never soundness.
fn crossing_values(
    program: &JvmProgram<'_>,
    func: &Func,
    unboxed_operands: &rustc_hash::FxHashMap<ValueId, (ValueId, crate::fuse::Unboxed)>,
) -> rustc_hash::FxHashSet<ValueId> {
    let mut defined_at: Vec<Option<(usize, usize)>> = vec![None; func.values.len()];
    for (block_at, block) in func.blocks.iter().enumerate() {
        for (index, value) in block.ops.iter().enumerate() {
            defined_at[value.0 as usize] = Some((block_at, index));
        }
    }
    let mut crosses: rustc_hash::FxHashSet<ValueId> = rustc_hash::FxHashSet::default();
    for (block_at, block) in func.blocks.iter().enumerate() {
        // A block parameter is written by predecessors, so its slot is
        // always live across this block's own frame.
        crosses.extend(block.params.iter().copied());
        // **A value written *inside* its own labels crosses them.** The walk
        // below asks whether a label sits between a definition and a read, and
        // a definition is never between its own -- which is right for a
        // comparison, whose result is pushed after its labels, and wrong for a
        // `SharedFieldGet`, which stores into the slot in each arm and joins
        // afterwards. So the slot is live at the join and the read after it is
        // `aload` of a `Top`:
        //
        //     Type top (current frame, locals[1]) is not assignable to
        //     reference type
        //
        // Teaching `puts_label` about the op was necessary and not sufficient,
        // and the second half is this: the op is the label *and* the write.
        //
        // **And its operand too**, which took a second reading of a second
        // offset. The walk below asks whether a label sits between a definition
        // and a read; a value read *by* the label-putting op is read at that
        // op's own index, so no label is strictly between them. That is right
        // for every other op, which reads its operands once and before its
        // labels. This one reads the receiver **once per arm**, after each
        // `next` -- so the receiver is live across the labels too and its slot
        // was `Top` at the second arm's `aload`.
        for &value in &block.ops {
            if mixed_array_operation(program, func, value)
                || matches!(
                    func.values[value.0 as usize].kind,
                    OpKind::SharedFieldGet { .. }
                        | OpKind::OpenFieldGet { .. }
                        | OpKind::OpenFieldSet { .. }
                )
                || matches!(func.value(value).kind, OpKind::ConcatParts(_))
                    && puts_label(program, func, value)
            {
                crosses.insert(value);
                crosses.extend(nts_core::hir::operands_of(
                    &func.values[value.0 as usize].kind,
                ));
            }
            // **The tested unerase reads its operand on both sides of its own
            // label** -- twice for the test, once for the cast after `fits` --
            // and is written only after it, so the operand crosses and the
            // result, like a comparison's, does not.
            if let OpKind::Unerase { value: operand, .. } = func.values[value.0 as usize].kind
                && puts_label(program, func, value)
            {
                crosses.insert(operand);
            }
        }
        // A branch that carries block arguments emits a label of its own --
        // the true arm gets one so its copies have somewhere to live -- and
        // the copies read their operands *after* it. Those reads need a frame,
        // and a slot this walk left as `Top` fails to verify there.
        //
        // `tests/programs/async-catch` is the first program to produce the shape:
        // `br is_rejected, handler(reason), fulfil`, where `reason` is
        // computed one operation earlier and read nowhere else, so nothing
        // else made it cross. The verifier named it exactly -- "Type top
        // (current frame, locals[8]) is not assignable to reference type" --
        // which is the one place this backend is a better instrument than the
        // other two: on C the same slot is an uninitialised local and compiles.
        //
        // Every operand rather than only the true arm's: the arms are chosen
        // by which one falls through, the cost is a declared slot, and a rule
        // that depends on emission order is a rule that breaks when the order
        // does.
        if let Terminator::Branch {
            then_args,
            else_args,
            ..
        } = &block.terminator
            && !(then_args.is_empty() && else_args.is_empty())
        {
            crosses.extend(nts_core::hir::operands_of_terminator(&block.terminator));
        }
        let labels: Vec<usize> = block
            .ops
            .iter()
            .enumerate()
            .filter(|&(_, &value)| puts_label(program, func, value))
            .map(|(index, _)| index)
            .collect();
        // **A key passed unboxed is its erasure's source, read where the
        // call is** (`fuse::unboxed_operands`). The `Erase` is never emitted, so
        // the call loads the source's slot -- and when the call is past a
        // join from the erasure, as `counts[w] = (counts[w] || 0) + 1` puts
        // the store, the source was read nowhere else after its own block
        // and its slot was `Top` at the join: "Type top (current frame,
        // locals[19]) is not assignable to reference type".
        let reads = block
            .ops
            .iter()
            .enumerate()
            .flat_map(|(index, value)| {
                nts_core::hir::operands_of(&func.values[value.0 as usize].kind)
                    .into_iter()
                    .map(move |operand| {
                        let read = unboxed_operands
                            .get(&operand)
                            .map_or(operand, |&(source, _)| source);
                        (read, index)
                    })
            })
            .chain(
                nts_core::hir::operands_of_terminator(&block.terminator)
                    .into_iter()
                    .map(|operand| (operand, block.ops.len())),
            );
        for (operand, read_at) in reads {
            match defined_at[operand.0 as usize] {
                Some((defined_block, defined_index)) if defined_block == block_at => {
                    if labels
                        .iter()
                        .any(|&label| label > defined_index && label < read_at)
                    {
                        crosses.insert(operand);
                    }
                }
                // Defined in another block, or nowhere this walk can see.
                _ => {
                    crosses.insert(operand);
                }
            }
        }
    }
    crosses
}

/// A constant this backend re-emits at each use rather than storing once.
///
/// The JVM is a stack machine and a constant is one instruction that cannot
/// fail: `iconst_1` is a byte, where `istore` plus a later `iload` is four
/// bytes, a local slot, and a dependency the JIT has to see through. Every
/// constant was going to a slot, and `upTo__resume` opened `iconst_1; istore
/// 40; iload 39; iload 40; iadd` where `iload 39; iconst_1; iadd` is the same
/// program.
///
/// A 128-bit literal is excluded because it is not a push: it is
/// `NtsBigInt.of(J J)`, which allocates, and re-emitting that per use would
/// trade four bytes for an object.
pub(crate) fn rematerialised(func: &Func, value: ValueId) -> bool {
    let op = &func.values[value.0 as usize];
    match op.kind {
        OpKind::ConstBool(_)
        | OpKind::ConstFloat(_)
        | OpKind::DispatchSlot(_)
        | OpKind::RegExpMatcher(_) => true,
        OpKind::ConstInt(_) => !matches!(op.ty, HirType::BigInt),
        _ => false,
    }
}

/// Whether an operation produced its value on the stack or wrote it away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placed {
    OnStack,
    Stored,
}

/// The values an emission holds as something other than their declared
/// representation.
///
/// Decided together and **before any slot is assigned**, because each of these
/// is read twice -- once by the pass that decides it and once by the slot type
/// that has to agree with it. Two answers to one of them is a disagreement the
/// verifier finds, at load, on whichever program happened to exercise it.
struct Held {
    /// Erased values a bare `java/lang/Object` can carry; see `unbox`.
    unboxed: rustc_hash::FxHashSet<ValueId>,
    /// Erased answers read only as a float; see `fuse`.
    fused: rustc_hash::FxHashSet<ValueId>,
    /// Erased map keys and values a helper takes unboxed; see `fuse::unboxed_operands`.
    unboxed_operands: rustc_hash::FxHashMap<ValueId, (ValueId, crate::fuse::Unboxed)>,
    /// Rows whose slots are checked as they are read; see `checked_rows`.
    rows: rustc_hash::FxHashMap<ValueId, nts_codegen_common::counting::Slots>,
    /// String accumulators held as a `StringBuilder`; see `builder`.
    accumulated: rustc_hash::FxHashSet<ValueId>,
    /// Index helpers whose answer every use converts to an integer; see `intcall`.
    narrowed: rustc_hash::FxHashSet<ValueId>,
    /// Block parameters merging closures of differing classes; see `closures`.
    joined: FxHashMap<ValueId, String>,
    /// `i32` values held in a `double` slot on this target; see `widen`.
    widened: rustc_hash::FxHashSet<ValueId>,
    widened_fields: rustc_hash::FxHashSet<(String, String)>,
}

/// How a value is held, when this backend holds it as something other than its
/// declared type says.
///
/// Six passes answer this and they are asked in one place, because a value
/// loaded as one representation and stored as another is not a wrong number --
/// it is a frame the verifier rejects, and it took five separate sites tonight
/// to learn that once.
fn held_differently(
    plans: &Held,
    destinations: Option<&FxHashSet<ValueId>>,
    value: ValueId,
) -> Option<nts_jvm_emitter::VType> {
    // `fuse` first: its values are declared `Erased` and held as a `double`,
    // and `unbox` would otherwise claim the same declaration for a reference.
    plans
        .fused
        .contains(&value)
        .then_some(nts_jvm_emitter::VType::Double)
        .or_else(|| crate::unbox::held_as(&plans.unboxed, value))
        .or_else(|| crate::intcall::held_as(&plans.narrowed, value))
        .or_else(|| crate::builder::held_as(&plans.accumulated, destinations, value))
        .or_else(|| crate::closures::held_as(&plans.joined, value))
        .or_else(|| {
            plans
                .widened
                .contains(&value)
                .then_some(nts_jvm_emitter::VType::Double)
        })
}

fn held_values(
    package: &str,
    program: &JvmProgram<'_>,
    func: &Func,
    plan: &crate::widen::Plan,
) -> Result<Held, Diagnostic> {
    Ok(Held {
        unboxed: crate::unbox::unboxable(func),
        fused: crate::fuse::fused(func),
        unboxed_operands: crate::fuse::unboxed_operands(func),
        rows: checked_rows(func),
        accumulated: program.strings.values(func)?,
        narrowed: crate::intcall::narrowed(func),
        joined: crate::closures::joined(package, program, func),
        widened: plan.values_in(func),
        widened_fields: plan.fields().clone(),
    })
}

#[derive(Debug)]
pub struct Emitter<'a> {
    pub(crate) program: &'a JvmProgram<'a>,
    pub(crate) templates: bool,
    /// The program plus the one whole-program fact that changes a type's
    /// spelling; see [`types::Shape`].
    pub(crate) shape: types::Shape<'a>,
    pub(crate) func: &'a Func,
    pub(crate) literal_data: nts_core::hir::literal_data::Plans,
    /// Slot per value. `None` for a value nothing reads.
    pub(crate) slots: Vec<Option<u16>>,
    pub(crate) locals: Vec<VType>,
    array_parameter_casts: Vec<(u16, String)>,
    pub(crate) optional: crate::optional::Storage,
    pub(crate) max_locals: u16,
    /// One `int` slot for a materialized comparison, allocated only if used.
    pub(crate) scratch: Option<u16>,
    /// Erased values held as a bare reference rather than an `NtsValue`.
    pub(crate) unboxed: rustc_hash::FxHashSet<ValueId>,
    /// Erased answers read only as a float; see `fuse`.
    pub(crate) fused: rustc_hash::FxHashSet<ValueId>,
    /// Erased map keys and values a helper takes unboxed; see `fuse::unboxed_operands`.
    pub(crate) unboxed_operands: rustc_hash::FxHashMap<ValueId, (ValueId, crate::fuse::Unboxed)>,
    /// Rows whose slots are checked as they are read; see `checked_rows`.
    pub(crate) rows: rustc_hash::FxHashMap<ValueId, nts_codegen_common::counting::Slots>,
    /// What the row this operation reads is checked to be, until it is.
    pub(crate) row: Option<nts_codegen_common::counting::Slots>,
    /// String accumulators held as a `StringBuilder`; see `builder`.
    pub(crate) accumulated: rustc_hash::FxHashSet<ValueId>,
    /// Helper results declared `f64` and held as an `int`; see `intcall`.
    pub(crate) narrowed: rustc_hash::FxHashSet<ValueId>,
    /// `i32` values held in a `double` slot on this target; see `widen`.
    pub(crate) widened: rustc_hash::FxHashSet<ValueId>,
    /// Block parameters merging closures of differing classes, and the
    /// interface each is declared as; see `closures`.
    pub(crate) joined: FxHashMap<ValueId, String>,
    /// `(declaring class, field name)` for fields held as a `double`.
    pub(crate) widened_fields: rustc_hash::FxHashSet<(String, String)>,
    /// Scratch for a parallel-copy cycle, one per `(temp, kind)` actually used.
    pub(crate) temps: FxHashMap<(u32, u8), u16>,
    pub(crate) labels: FxHashMap<BlockId, Label>,
    /// View creation results and the semantic class allocated there. The HIR
    /// verifier guarantees that class publication precedes every use.
    pub(crate) view_makers: FxHashMap<ValueId, nts_core::hir::ClassId>,
    pub(crate) uses: Vec<u32>,
    pub(crate) char_codes: rustc_hash::FxHashSet<ValueId>,
    pub(crate) order: Vec<BlockId>,
    /// Descriptors actually loaded by this body, including rematerialized reads.
    pub(crate) regexp_matchers: RefCell<BTreeSet<usize>>,
}

impl<'a> Emitter<'a> {
    /// Lay out storage, or refuse a type this slice has no representation for.
    #[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
    pub fn new(
        package: &'a str,
        program: &'a JvmProgram<'a>,
        func: &'a Func,
        plan: &crate::widen::Plan,
        templates: bool,
    ) -> Result<Self, Diagnostic> {
        check_signature(package, program, func)?;

        let order = block_order(func);

        let plans = held_values(package, program, func, plan)?;
        let slot_strings = program.slot_strings.body(func);
        let crosses = crossing_values(program, func, &plans.unboxed_operands);
        let mut slots = vec![None; func.values.len()];
        let mut locals = Vec::new();
        let mut next = 0u32;
        let mut optional = crate::optional::Storage::new(func.values.len());
        let mut param_flags = Vec::new();
        let mut array_parameter_casts = Vec::new();
        let shape = types::Shape::packaged(program, package);
        let literal_data = nts_core::hir::literal_data::Plans::select(program, func, |plan| {
            crate::literal_data::fits(shape, func, plan)
        });

        // Parameters occupy the first slots, in order, whether or not the body
        // reads them: the JVM places arguments there and a gap would shift
        // every later one.
        let mut param_slot = Vec::with_capacity(func.params.len());
        for (index, param) in func.params.iter().enumerate() {
            let Some(vtype) = crate::builder::parameter_type(
                types::Shape::packaged(program, package).parameter(func, index),
                func,
                index,
            ) else {
                return Err(refuse(func, "a parameter with no verification type"));
            };
            param_slot.push((u16::try_from(next).unwrap_or(u16::MAX), locals.len()));
            next += u32::from(vtype.slots());
            locals.push(vtype);
            let flag = if crate::optional::split(&param.ty) {
                let slot = u16::try_from(next).unwrap_or(u16::MAX);
                next += 1;
                locals.push(VType::Integer);
                Some(slot)
            } else {
                None
            };
            param_flags.push(flag);
        }
        if let Some(element) = crate::optional::scratch_element(&func.return_type) {
            optional.out = Some(u16::try_from(next).unwrap_or(u16::MAX));
            next += 1;
            locals.push(VType::Object(format!("[{element}")));
        }
        optional.first_free = u16::try_from(next).unwrap_or(u16::MAX);
        for (at, op) in func.values.iter().enumerate() {
            if let OpKind::Param(index) = op.kind
                && let Some(&(slot, local)) = param_slot.get(index as usize)
            {
                slots[at] = Some(slot);
                optional.flags[at] = param_flags[index as usize];
                let value_shape =
                    shape.value(func, ValueId(u32::try_from(at).expect("HIR value index")));
                // The slot ABI can admit both array representations, while
                // this implementation receives only one. Narrow before the
                // first block so every consumer and frame uses the body fact.
                if matches!(op.ty, HirType::Managed(ManagedType::Array(_)))
                    && shape.parameter(func, index as usize).array_growth
                        == types::ArrayGrowth::Mixed
                    && value_shape.array_growth != types::ArrayGrowth::Mixed
                    && let Some(VType::Object(class)) = types::vtype(value_shape, &op.ty)
                    && locals[local] != VType::Object(class.clone())
                {
                    locals[local] = VType::Object(class.clone());
                    array_parameter_casts.push((slot, class));
                }
            }
        }

        // Everything a reachable block defines or receives. Values the DCE left
        // behind get no slot: they cost 65,535-slot headroom for code that
        // cannot run.
        let mut wanted: Vec<ValueId> = Vec::new();
        for &block in &order {
            let block = &func.blocks[block.0 as usize];
            wanted.extend(block.params.iter().copied());
            wanted.extend(
                block
                    .ops
                    .iter()
                    .copied()
                    .filter(|&value| !literal_data.omitted(value)),
            );
        }
        for value in wanted {
            let at = value.0 as usize;
            if slots.get(at).copied().flatten().is_some() {
                continue;
            }
            let ty = &func.values[at].ty;
            // **`Never` beside `Void`, because neither is a value to store.** The
            // result of a call to a function that never returns is read by nothing
            // -- there is no path on which it exists -- so it needs no slot and no
            // verification type. Without this the slot allocator refused the whole
            // function as "a value of unrepresentable type", which is true of a
            // `never` *field* and not of this.
            if matches!(ty, HirType::Void | HirType::Never) {
                continue;
            }
            // A constant is pushed where it is read, so it needs no storage --
            // which also buys back slot headroom against the 65,535 limit.
            if rematerialised(func, value) {
                continue;
            }
            let held = slot_strings
                .and_then(|body| body.held(value))
                .or_else(|| held_differently(&plans, program.strings.destinations(func), value));
            let Some(vtype) = held.or_else(|| {
                types::vtype(
                    types::Shape::packaged(program, package).value(func, value),
                    ty,
                )
            }) else {
                return Err(refuse(
                    func,
                    &format!("a value of unrepresentable type: {}", types::describe(ty)),
                ));
            };
            let Ok(slot) = u16::try_from(next) else {
                return Err(refuse(
                    func,
                    "more local slots than the 65,535 a method allows",
                ));
            };
            slots[at] = Some(slot);
            next += u32::from(vtype.slots());
            if crate::optional::split(ty) {
                optional.flags[at] = Some(u16::try_from(next).unwrap_or(u16::MAX));
                next += 1;
                locals.push(vtype.clone());
                locals.push(VType::Integer);
                continue;
            }
            locals.push(
                if crosses.contains(&value)
                    || vtype.slots() == 2
                    || matches!(ty, HirType::PossiblyUndefined(_))
                {
                    vtype
                } else {
                    VType::Top
                },
            );
        }

        // Whose answer this is matters. `hir::operands_of` says out loud that
        // it is exposed because "two implementations of what does this
        // operation read would eventually disagree about a newly added
        // operation -- in whichever direction was not tested", and this file
        // had the second implementation. It listed `Binary`, `Unary`,
        // `Convert`, `Call`, `GlobalSet` and `Return`, and so counted zero
        // operands for every array, field, string and erasure op -- every
        // category added after it was written, exactly as predicted.
        //
        // Undercounting only ever *lowers* a use count, and the one reader
        // wants a count of exactly one, so the bug is a comparison fused into a
        // branch while something else still needed its value. That is a wrong
        // answer rather than a refusal, which is the kind worth deleting the
        // duplicate for rather than extending it.
        let mut uses = vec![0u32; func.values.len()];
        for &block in &order {
            let block = &func.blocks[block.0 as usize];
            let mut read: Vec<ValueId> = block
                .ops
                .iter()
                .filter(|&&value| {
                    !literal_data.omitted(value) && literal_data.root(value).is_none()
                })
                .flat_map(|&value| nts_core::hir::operands_of(&func.values[value.0 as usize].kind))
                .collect();
            read.extend(nts_core::hir::operands_of_terminator(&block.terminator));
            for operand in read {
                if let Some(count) = uses.get_mut(operand.0 as usize) {
                    *count += 1;
                }
            }
        }

        // Asked once, so `ops` and `block` cannot disagree about it; see
        // `builder::char_code_appends` for what happened when they did.
        let char_codes = crate::builder::char_code_appends(func, &uses, |value| {
            (plans.accumulated.contains(&value)
                && !program
                    .strings
                    .destinations(func)
                    .is_some_and(|held| held.contains(&value)))
                || slot_strings.is_some_and(|body| body.loads.contains(&value))
        });

        Ok(Self {
            program,
            shape,
            func,
            literal_data,
            slots,
            locals,
            array_parameter_casts,
            optional,
            max_locals: u16::try_from(next).unwrap_or(u16::MAX),
            templates,
            scratch: None,
            unboxed: plans.unboxed,
            fused: plans.fused,
            unboxed_operands: plans.unboxed_operands,
            rows: plans.rows,
            row: None,
            accumulated: plans.accumulated,
            char_codes,
            narrowed: plans.narrowed,
            joined: plans.joined,
            widened: plans.widened,
            widened_fields: plans.widened_fields,
            temps: FxHashMap::default(),
            labels: FxHashMap::default(),
            view_makers: func
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .filter_map(|at| match func.values[at.0 as usize].kind {
                    OpKind::ViewOfClass { view, class } => Some((view, class)),
                    _ => None,
                })
                .collect(),
            uses,
            order,
            regexp_matchers: RefCell::default(),
        })
    }

    /// Allocate the extra slots the emission itself needs, then write the body.
    pub fn emit(mut self, pool: &mut Pool) -> Result<(Body, BTreeSet<usize>), Declined> {
        let materializes = self.materializes();
        // Two frames' worth of question, answered before emitting rather than
        // after, because the prologue has to come first in the byte stream.
        let framed = self.order.len() > 1 || materializes || !self.array_parameter_casts.is_empty();
        self.reserve_scratch(materializes)?;
        self.reserve_optional_storage()?;
        let locals = self.locals.clone();
        let max_locals = self.max_locals;
        let mut code = Code::new(locals, max_locals);
        for (slot, class) in &self.array_parameter_casts {
            let origin = &self.func.origin;
            code.load(origin, Kind::Ref, *slot);
            code.check_cast(origin, pool, class);
            code.store(origin, Kind::Ref, *slot);
        }

        // Every non-parameter slot gets a default, which is what lets a frame
        // name a type for all of them (see `nts_jvm_emitter::frames`) -- and is
        // pure waste in a method that has no frames at all. A straight-line
        // function is most of an arithmetic module, and `javap` showed four
        // bytes of prologue in every one of `tests/programs/arith` before this test
        // existed.
        if framed {
            let first_free = self.optional.first_free;
            let origin = self.func.origin.clone();
            code.initialize_locals(&origin, first_free);
        }

        self.initialize_optional_scratch(&mut code, pool);
        for &block in &self.order {
            let label = code.label();
            self.labels.insert(block, label);
        }
        for at in 0..self.order.len() {
            let block = self.order[at];
            let label = self.labels[&block];
            code.bind(label);
            self.block(&mut code, pool, block, self.order.get(at + 1).copied())?;
        }
        let body = code.finish(pool).map_err(|error| Declined {
            too_long: matches!(error, nts_jvm_emitter::code::Error::CodeTooLong(_)),
            diagnostic: refuse(self.func, &format!("{error}")),
        })?;
        Ok((body, self.regexp_matchers.into_inner()))
    }

    /// Whether anything in this function has to turn a comparison into a 0 or
    /// a 1, which is the only thing that needs a scratch slot and the only
    /// thing that puts a label inside a block.
    fn materializes(&self) -> bool {
        if crate::optional::scratch_element(&self.func.return_type).is_some() {
            return true;
        }
        self.order.iter().any(|&block| {
            let block = &self.func.blocks[block.0 as usize];
            let fused = self.fusable(&block.ops, &block.terminator);
            block.ops.iter().any(|&value| {
                if Some(value) == fused {
                    return false;
                }
                puts_label(self.program, self.func, value)
            })
        })
    }

    /// The scratch slots: one `int` for a materialized comparison, and one per
    /// `(temp, kind)` a parallel copy actually breaks a cycle with.
    fn reserve_scratch(&mut self, materializes: bool) -> Result<(), Diagnostic> {
        let mut needed: Vec<(u32, u8)> = Vec::new();
        for &block in &self.order {
            for (target, args) in destruct::outgoing(&self.func.blocks[block.0 as usize].terminator)
            {
                let params = &self.func.blocks[target.0 as usize].params;
                for copy in edge_copies(params, &args) {
                    if let Copy::Save { temp, from } = copy {
                        let ty = &self.func.values[from.0 as usize].ty;
                        let Some(kind) = types::kind(ty) else {
                            return Err(refuse(self.func, "a block argument with no kind"));
                        };
                        let key = (temp, kind as u8);
                        if !needed.contains(&key) {
                            needed.push(key);
                        }
                    }
                }
            }
        }
        if materializes {
            self.scratch = Some(self.max_locals);
            self.locals.push(VType::Integer);
            self.max_locals = self.max_locals.saturating_add(1);
        }
        for (temp, kind) in needed {
            let vtype = if kind == Kind::Long as u8 {
                VType::Long
            } else if kind == Kind::Float as u8 {
                VType::Float
            } else if kind == Kind::Double as u8 {
                VType::Double
            } else if kind == Kind::Ref as u8 {
                // A reference, which the frames must not call an `int`: a swap
                // of two arrays saved one here and every frame after it said
                // `Integer` -- "Inconsistent stackmap frames". `Top`, as a local
                // that crosses no block is: a scratch is saved and restored
                // within one edge's copies.
                VType::Top
            } else {
                VType::Integer
            };
            self.temps.insert((temp, kind), self.max_locals);
            self.max_locals = self.max_locals.saturating_add(vtype.slots());
            self.locals.push(vtype);
        }
        Ok(())
    }

    pub(crate) fn slot(&self, value: ValueId) -> Option<u16> {
        self.slots.get(value.0 as usize).copied().flatten()
    }

    pub(crate) fn ty(&self, value: ValueId) -> &HirType {
        &self.func.values[value.0 as usize].ty
    }

    pub(crate) fn kind_of(&self, value: ValueId) -> Result<Kind, Diagnostic> {
        // One place, so a widened value cannot be loaded as a double and stored
        // as an int. Everything that moves or operates on a value asks here.
        if self.widened.contains(&value) {
            return Ok(Kind::Double);
        }
        if self.fused.contains(&value) {
            return Ok(Kind::Double);
        }
        // A helper answer held as an `int`; see `intcall`. Here rather than at
        // each mover, for the reason the widened case is here: one answer, so a
        // value cannot be stored as an int and loaded as a double.
        if self.narrowed.contains(&value) {
            return Ok(Kind::Int);
        }
        types::kind(self.ty(value))
            .ok_or_else(|| refuse(self.func, &format!("a value of type {:?}", self.ty(value))))
    }

    /// A value as the program means it.
    ///
    /// A string accumulator is held as a `StringBuilder` (`builder`), and every
    /// read that is not the builder's own -- an append, an edge, length or a unit,
    /// which call [`Self::load_held`] -- sees the `String` it stands for, made
    /// here. So a builder never escapes its function, whatever reads it, and a
    /// new kind of read cannot forget to materialise one.
    pub(crate) fn load(
        &self,
        code: &mut Code,
        pool: &mut Pool,
        value: ValueId,
    ) -> Result<(), Diagnostic> {
        self.load_held(code, pool, value)?;
        if let Some(carrier) = self.carrier(value) {
            let origin = self.func.values[value.0 as usize].origin.clone();
            code.invoke_virtual(
                &origin,
                pool,
                carrier.class(),
                "toString",
                "()Ljava/lang/String;",
            );
        } else if self.holds_slot_string(value) {
            crate::builder::slots::snapshot(code, pool, &self.func.value(value).origin);
        }
        Ok(())
    }

    /// A value in the representation it is held in: an accumulator's builder
    /// itself.
    pub(crate) fn load_held(
        &self,
        code: &mut Code,
        pool: &mut Pool,
        value: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.func.values[value.0 as usize].origin.clone();
        if rematerialised(self.func, value) {
            let op = &self.func.values[value.0 as usize];
            // A widened `i32` literal is a double literal here.
            if self.widened.contains(&value)
                && let OpKind::ConstInt(number) = op.kind
            {
                #[allow(
                    clippy::cast_precision_loss,
                    reason = "a widened value is an i32 by `widen`, and every i32 is exact in an f64"
                )]
                code.const_double(&origin, pool, number as f64);
                return Ok(());
            }
            self.constant(code, pool, &op.kind, &op.ty, &origin)?;
            return Ok(());
        }
        let kind = self.kind_of(value)?;
        let Some(slot) = self.slot(value) else {
            return Err(refuse(
                self.func,
                "a value read before it was given storage",
            ));
        };
        code.load(&origin, kind, slot);
        Ok(())
    }
}

/// The comparison a `BinOp` is, where it is one.
pub(crate) const fn comparison(op: BinOp) -> Option<Compare> {
    Some(match op {
        BinOp::Lt => Compare::Lt,
        BinOp::Le => Compare::Le,
        BinOp::Gt => Compare::Gt,
        BinOp::Ge => Compare::Ge,
        BinOp::Eq => Compare::Eq,
        BinOp::Ne => Compare::Ne,
        _ => return None,
    })
}

/// Why a function was not rendered: its refusal, and whether that refusal is
/// only that the body came out past the class file's method-size limit --
/// the one a split into helpers can answer (`crate::split`). Typed rather than
/// read off the message, so no rewording can make a split stop being asked.
#[derive(Debug)]
pub struct Declined {
    pub diagnostic: Diagnostic,
    pub too_long: bool,
}

impl From<Diagnostic> for Declined {
    fn from(diagnostic: Diagnostic) -> Self {
        Self {
            diagnostic,
            too_long: false,
        }
    }
}

/// The static method a free function becomes.
#[must_use]
pub fn method_name(raw: &str) -> String {
    jvm_member_name(raw)
}

/// The descriptor of a function, from its own signature.
#[must_use]
pub fn signature(package: &str, program: &JvmProgram<'_>, func: &Func) -> Option<String> {
    let shape = types::Shape::packaged(program, package);
    let mut params = Vec::new();
    for (index, param) in func.params.iter().enumerate() {
        if program.strings.parameter(func) == Some(index) {
            params.push(
                program
                    .strings
                    .parameter_carrier(func)?
                    .descriptor()
                    .to_owned(),
            );
        } else {
            params.extend(crate::optional::parameters(
                shape.parameter(func, index),
                &param.ty,
            )?);
        }
    }
    if let Some(element) = crate::optional::scratch_element(&func.return_type) {
        params.push(format!("[{element}"));
    }
    let borrowed: Vec<&str> = params.iter().map(String::as_str).collect();
    Some(nts_jvm_emitter::descriptor::method(
        &borrowed,
        &if let Some(carrier) = program.strings.parameter_carrier(func) {
            carrier.descriptor().to_owned()
        } else {
            types::return_descriptor(shape.returned(func), &func.return_type)?
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nts_core::hir::Program;
    use nts_core::hir::{Block, ManagedType, Op};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    fn op(kind: OpKind, ty: HirType) -> Op {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        Op { kind, ty, origin }
    }

    /// `o = new; b = <kind of %1> : bool; o.0 = b` in one block, and whether
    /// the frame at a label between `o`'s definition and its read types it.
    fn object_crosses(to_bool: OpKind) -> bool {
        let object = HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(0)));
        let values = vec![
            op(
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                object.clone(),
            ),
            op(OpKind::ConstFloat(80.0), HirType::Float { bits: 64 }),
            op(to_bool, HirType::Bool),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(2),
                },
                HirType::Void,
            ),
        ];
        let func = one_block(values, Terminator::Return(None));
        crossing_values(
            &JvmProgram::new(&Program::default()),
            &func,
            &crate::fuse::unboxed_operands(&func),
        )
        .contains(&ValueId(0))
    }

    /// A function of one block holding every value, in order.
    fn one_block(values: Vec<Op>, terminator: Terminator) -> Func {
        let origin = values[0].origin.clone();
        let count = u32::try_from(values.len()).unwrap_or(u32::MAX);
        Func {
            name: "f".to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            values,
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..count).map(ValueId).collect(),
                terminator,
            }],
            origin,
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: nts_core::hir::ExactArithmetic::default(),
            written_return: None,
            result_absent: nts_core::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    #[test]
    fn sort_writeback_uses_the_order_tapes_layout() {
        use nts_core::hir::{ArrayFill, Callee};

        let integer = HirType::Int {
            bits: 32,
            signed: true,
        };
        let array = |element| {
            op(
                OpKind::ArrayNew {
                    length: ValueId(0),
                    fill: ArrayFill::Holes,
                    region: None,
                },
                HirType::Managed(ManagedType::Array(Box::new(element))),
            )
        };
        let string = HirType::Managed(ManagedType::String);
        for (snapshot, growing, expected) in [
            (1, false, "([Ljava/lang/Object;[Ljava/lang/Object;[I)V"),
            (2, false, "(Lnts/rt/NtsArrayL;[Ljava/lang/Object;[I)V"),
            (
                2,
                true,
                "(Lnts/rt/NtsArrayL;Lnts/rt/NtsArrayL;Lnts/rt/NtsArrayD;)V",
            ),
        ] {
            let mut values = vec![
                op(OpKind::ConstInt(1), integer.clone()),
                array(string.clone()),
                array(string.clone()),
                array(integer.clone()),
            ];
            if growing {
                values.push(op(OpKind::ConstInt(0), integer.clone()));
                values.push(op(
                    OpKind::ArraySet {
                        array: ValueId(3),
                        index: ValueId(0),
                        value: ValueId(4),
                        checked: true,
                    },
                    HirType::Void,
                ));
            }
            values.push(op(
                OpKind::Call {
                    callee: Callee::External("nts_array_sort_writeback_ref".to_owned()),
                    args: vec![ValueId(1), ValueId(snapshot), ValueId(3)],
                    frame: None,
                },
                HirType::Void,
            ));
            let program = Program {
                funcs: vec![one_block(values, Terminator::Return(None))],
                ..Program::default()
            };
            let emitted = crate::emit(&program);
            assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
            assert!(
                emitted.classes.iter().any(|class| class
                    .bytes
                    .windows(expected.len())
                    .any(|bytes| bytes == expected.as_bytes())),
                "the order tape must select {expected}"
            );
        }
    }

    /// `runtime/node/url`'s `module$init`: "Bad local variable type ...
    /// locals[242] is top". A number converted to a bool materializes with a
    /// label, so an object written on both sides of it is live at that frame.
    /// The control is the same block with the bool a constant: no label, and
    /// the slot may stay `Top`.
    #[test]
    fn a_number_converted_to_a_bool_puts_a_label_between_a_definition_and_its_read() {
        assert!(object_crosses(OpKind::Convert(ValueId(1))));
        assert!(!object_crosses(OpKind::ConstBool(true)));
    }

    /// `undestroy`, in eight runtime modules: "Type top (current frame,
    /// locals[1])". `s = new; c = unerase s : Circle; return c` in one block,
    /// where `Both` holds `Circle` by shape without extending it, so the
    /// unerase is tested before its cast and the cast reloads `s` after the
    /// test's label. The control is the same program with no owner in
    /// `Circle`'s family: no test, no label, and `s` may stay `Top`.
    #[test]
    fn a_tested_unerase_reads_its_operand_after_its_own_label() {
        use nts_core::hir::interface_access::{Entry, Family};
        use nts_core::hir::{Field, Layout};
        use nts_semantic_schema::TypeId;
        let crosses = |owners: Vec<TypeId>| {
            let number = |name: &str| Field {
                name: name.to_owned().into(),
                ty: HirType::Float { bits: 64 },
                written: None,
                declared_by: None,
                readonly: false,
            };
            let layout = |id, name: &str, fields: &[&str]| Layout {
                types: vec![TypeId(id)],
                name: name.to_owned(),
                fields: fields.iter().map(|field| number(field)).collect(),
                methods: std::collections::BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            };
            let mut program = Program {
                layouts: vec![
                    layout(0, "Circle", &["kind", "radius"]),
                    layout(1, "Both", &["kind", "side", "radius"]),
                ],
                ..Program::default()
            };
            program.interface_access.families.push(Family {
                face: TypeId(0),
                member: "radius".to_owned().into(),
                field: Some(1),
                getter: Entry {
                    slot: 0,
                    declared: "Circle".to_owned(),
                },
                setter: None,
                raising: Vec::new(),
                owners,
                eager: false,
                pending: false,
                stored_dispatch: false,
            });
            let func = one_block(
                vec![
                    op(
                        OpKind::ObjectNew {
                            frame: false,
                            region: None,
                        },
                        HirType::Managed(ManagedType::Object(TypeId(1))),
                    ),
                    op(
                        OpKind::unerase(ValueId(0)),
                        HirType::Managed(ManagedType::Object(TypeId(0))),
                    ),
                ],
                Terminator::Return(Some(ValueId(1))),
            );
            let crossing = crossing_values(
                &JvmProgram::new(&program),
                &func,
                &crate::fuse::unboxed_operands(&func),
            );
            // Written after the label, like a comparison's result.
            assert!(!crossing.contains(&ValueId(1)));
            crossing.contains(&ValueId(0))
        };
        assert!(crosses(vec![TypeId(1)]));
        assert!(!crosses(Vec::new()));
    }

    /// `tests/programs/a-record-keyed-by-strings-built-at-run-time`'s
    /// `countBuilt`: "Type top (current frame, locals[19])". A string key is
    /// erased in one block and stored through in the next, as the join an
    /// `||` makes puts the store; `fuse::unboxed_operands` skips the `Erase`, so
    /// the store loads the string, and the string is what crosses. The
    /// control's key may be undefined, so it keeps its box, and the erasure
    /// crosses instead.
    #[test]
    fn a_key_passed_unboxed_is_read_where_its_call_is() {
        let crossing = |absent| {
            let string = HirType::Managed(ManagedType::String);
            let number = HirType::Float { bits: 64 };
            let values = vec![
                op(OpKind::ConstFloat(1.0), number.clone()),
                op(
                    OpKind::Call {
                        callee: nts_core::hir::Callee::External("nts_table_new".to_owned()),
                        args: vec![ValueId(0)],
                        frame: None,
                    },
                    HirType::Managed(ManagedType::Table(
                        Box::new(string.clone()),
                        Box::new(number.clone()),
                    )),
                ),
                op(OpKind::ConstString("w".into()), string),
                op(
                    OpKind::Erase {
                        value: ValueId(2),
                        absent,
                        slots: nts_core::hir::Absent::Impossible,
                    },
                    HirType::Erased,
                ),
                op(
                    OpKind::Erase {
                        value: ValueId(0),
                        absent: nts_core::hir::Absent::Impossible,
                        slots: nts_core::hir::Absent::Impossible,
                    },
                    HirType::Erased,
                ),
                op(
                    OpKind::Call {
                        callee: nts_core::hir::Callee::External("nts_map_set".to_owned()),
                        args: vec![ValueId(1), ValueId(3), ValueId(4)],
                        frame: None,
                    },
                    HirType::Void,
                ),
            ];
            let mut func = one_block(
                values,
                Terminator::Jump {
                    target: BlockId(1),
                    args: Vec::new(),
                },
            );
            func.blocks[0].ops.truncate(4);
            func.blocks.push(Block {
                params: Vec::new(),
                ops: vec![ValueId(4), ValueId(5)],
                terminator: Terminator::Return(None),
            });
            let keys = crate::fuse::unboxed_operands(&func);
            crossing_values(&JvmProgram::new(&Program::default()), &func, &keys)
        };
        let unboxed = crossing(nts_core::hir::Absent::Impossible);
        assert!(unboxed.contains(&ValueId(2)), "{unboxed:?}");
        let boxed = crossing(nts_core::hir::Absent::Undefined);
        assert!(
            boxed.contains(&ValueId(3)) && !boxed.contains(&ValueId(2)),
            "{boxed:?}"
        );
    }
}
