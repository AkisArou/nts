//! Structural verification of HIR.
//!
//! # Why this exists
//!
//! Invalid SSA does not crash. It compiles, runs, and reads whatever happened to
//! be in a register — and the first version of loop lowering in this compiler
//! produced exactly that: after `while (i < n) { total = total + i; }` the
//! `return total` used the value the *body* defined rather than the header
//! parameter, so the exit block used a value it does not dominate. It was caught
//! by reading the printed IR, which is not a method that scales.
//!
//! Every check here is cheap and runs over the whole program. A backend that
//! trusts its input is entitled to; something has to earn that trust first.
//!
//! # Where a value is defined
//!
//! A `Param` value is defined at function entry whether or not a block lists
//! it; every other operand must be defined by a block op or a block parameter.
//! A `Param` read from anywhere must name one of the function's parameters at
//! that parameter's type ([`Invalid::ParameterType`]); a use of anything else
//! no block defines is [`Invalid::Undefined`].

use rustc_hash::FxHashSet;

use super::{
    BinOp, Block, BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, Terminator, UnOp,
    ValueId,
};

/// A way the IR was malformed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invalid {
    /// An allocation descriptor could not be checked on the emission revision.
    CollectorDescriptorUnproved { pass: &'static str },
    /// A collector descriptor grew after the proof that grants frame storage.
    CollectorDescriptorExpanded {
        pass: &'static str,
        layout: String,
        site: Option<String>,
    },
    /// An outlined function ([`Program::outlined`]) whose source is gone, or
    /// that is not in the program.
    OutlinedSource { func: String, source: String },
    /// Frame storage across an outlined function's boundary: handed out of
    /// the one that placed it, native stack storage in one, or the caller's
    /// passed into one. See `cold_regions`.
    OutlinedFrameStorage { func: String, value: ValueId },
    /// A placed definition or executed operand names no operation in its arena.
    ValueDomain {
        func: String,
        block: BlockId,
        value: ValueId,
        role: &'static str,
    },
    /// A function has no entry block for its consumers to read.
    MissingEntry { func: String },
    /// An executed operation names a module slot outside the program table.
    GlobalOperand {
        func: String,
        value: ValueId,
        global: u32,
        available: usize,
    },
    /// An optional value lost definedness or exposed an unproved payload.
    OptionalValue {
        func: String,
        value: ValueId,
        reason: &'static str,
    },
    /// An operation marked [`super::Func::exact`] is no longer the integer
    /// `+`, `-` or `*`, at the type, the mark was made for. A pass after
    /// `exact::mark` rewrote it, and the promise a backend makes on it -- that
    /// it cannot overflow -- is no longer the one that was proved.
    ExactNotProved { func: String, value: u32 },
    /// A value that is not one of a signature's own closures enters a
    /// signature whose calls take its typed entry
    /// ([`Program::typed_signatures`]): an unerase into it, an exported
    /// parameter of it, or a value of another type moved into a position typed
    /// as it. A typed call through the signature would reach that value's
    /// `#call` at the signature's ABI, which need not be its own.
    TypedSignatureEntered { signature: String, func: String },
    /// A call through a typed signature's slot passes or reads other than what
    /// the entry it reaches takes and returns: the signature's ABI, which the
    /// backends call without converting.
    TypedSignatureCall { func: String, entry: String },
    /// Native local storage escaped or could be reused while an alias survives.
    NativeStorage { func: String, reason: &'static str },
    /// A value lowering built that may be the refused string past the string
    /// limit reaches an operation that reads it, untested
    /// ([`super::string_limit::untested`], [`super::Prepared::untested`]).
    UntestedRefusal { func: String, value: ValueId },
    /// A live parameter definition differs from the actual incoming ABI.
    /// C may silently convert such a mismatch; LLVM/JVM must reject it.
    ParameterType {
        func: String,
        value: ValueId,
        position: u32,
        expected: Option<HirType>,
        found: HirType,
    },
    /// A branch names a block that does not exist.
    DanglingSuccessor { func: String, target: BlockId },
    /// A layout's base is not laid out as its prefix.
    ///
    /// Base-first layout is what makes an upcast free: the C backend spells it
    /// as a pointer cast, the LLVM backend as nothing at all, and the JVM
    /// backend as a `super_class` its verifier checks when the class loads. All
    /// three rely on the base's fields sitting at the front of the derived's,
    /// in order, and until this nothing said so -- it was a property everybody
    /// assumed and no pass asserted.
    ///
    /// Only the fields. A dispatch table legitimately differs slot for slot
    /// between a base and a class that overrides one of its methods; that is
    /// what overriding *is*, and equality there would refuse every hierarchy
    /// this compiler exists to compile.
    BrokenBase { layout: String, base: String },
    /// One type was laid out two ways, and the merge kept one of them.
    ///
    /// Recorded by `collect_layouts` and reported here rather than there,
    /// because that merge has no source location to name and this is not a fact
    /// about the program's source: it is the compiler disagreeing with itself,
    /// which is what every other variant of this enum is about.
    ///
    /// **The silent one.** Two layouts for one type with the same field *names*
    /// in a different *order* make a struct of the same size whose
    /// `_Static_assert`ed offsets all hold, so clang says nothing and only a
    /// neighbouring field of a different type turns it into a diagnostic. Half
    /// the accesses index the wrong slot. It has shipped twice: `fetch`'s
    /// `Request`, where `get method` returned `requestHeaders`, and
    /// `runtime/node/url`, whose `inspectDefaultOptions` answered `colors` true
    /// and `maxArrayLength` false on every backend.
    ///
    /// Both causes were one builder lacking an input another had -- the
    /// hierarchy the first time, the written field order the second -- so the
    /// message names both orders, because which one is *right* is decided by
    /// which builder was short of what, and that is what a reader needs.
    DisputedLayout {
        layout: String,
        kept: Vec<String>,
        discarded: Vec<String>,
    },
    /// Two layouts share a name and are not the same shape.
    ///
    /// A layout's name is what every backend names its type after, so two of
    /// them is two definitions of one C struct -- `error: redefinition of
    /// 'NtsObj_IteratorResult'`, from clang, a compilation stage away from the
    /// choice that caused it and naming no source line at all.
    ///
    /// That is how it arrived on 2026-09-20: `IteratorResult<T>` gets a layout
    /// **per instantiation**, and every instantiation was named by one
    /// constant, so `http` and `process` stopped building. The name was also
    /// what three call sites compared against to recognise the provided layout,
    /// which is why it was a constant -- one string doing two jobs that pull in
    /// opposite directions.
    ///
    /// Checked here rather than in an emitter because it is a statement about
    /// the program, and because the JVM backend would answer it differently:
    /// there the descriptor carries the type, so two same-named layouts collide
    /// silently instead of loudly.
    DuplicateLayout {
        name: String,
        /// Where they part: a field name, or the count when even that differs.
        ///
        /// The first version of this reported the two field *counts*, and the
        /// defect it was written for has the same count on both sides --
        /// `IteratorResult` is `{ done, value }` either way and the `value`
        /// slots hold different things. It printed `fields: 2, other: 2`, which
        /// is true and says nothing.
        differs: String,
    },
    /// A direct call passed an argument of an incompatible *representation*.
    ///
    /// Representation and not type, and the distinction is the whole of what
    /// this checks. Passing a `Square` where a `Shape` is expected is an
    /// upcast, which base-first layout makes a no-op pointer cast -- both are
    /// one pointer, and whether the upcast is legal was the typechecker's
    /// question, not this pass's. A first version compared types exactly and
    /// reported five of those in `tests/programs/inheritance` alone.
    ///
    /// What it does catch is a value reaching a parameter that cannot hold it:
    ///
    /// The verifier checked arity and not types, which meant a value could be
    /// passed into a parameter of a different representation and reach the
    /// a `NtsString *` into a `double` is a diagnostic in C, but a
    /// `NtsString *` into a `NtsValue` is a struct initialised from a pointer,
    /// and the compiler that emitted it was never asked. Found while adding
    /// `HirType::Erased`, whose whole purpose is that concrete values must be
    /// *converted* into it.
    CallArgumentType {
        func: String,
        callee: String,
        at: usize,
        expected: HirType,
        found: HirType,
    },
    /// A value was stored into a slot of an incompatible representation.
    ///
    /// The companion to [`Self::CallArgumentType`], and it exists because that
    /// one was not enough. A conversion is needed wherever a value meets a slot
    /// whose type the source states -- an argument, a declaration, a return, a
    /// global, an array element, a field -- and the argument check found the
    /// missing conversion in the *one* place its author had been looking at.
    /// The other four were each found by something else: a `typeof` that
    /// matched neither path, a C compiler, a differential disagreeing with
    /// node. An instrument covers what its author had in mind, so this one
    /// covers the whole class rather than the next case.
    StoreType {
        func: String,
        what: &'static str,
        expected: HirType,
        found: HirType,
    },
    /// The two operands of one operator have different representations.
    ///
    /// C answers this with its usual arithmetic conversions and says nothing,
    /// so the C backend never had to ask -- and the LLVM backend, which must
    /// name one type for the instruction, grew a copy of those rules to
    /// compensate. That is C's semantics living somewhere that should not know
    /// them. The conversion belongs in the IR, where both backends read it.
    OperandsDiffer {
        func: String,
        op: &'static str,
        left: HirType,
        right: HirType,
    },
    /// A direct call's result is not what the function it names returns.
    ///
    /// Unchecked until a closure turned out to be fourteen times slower through
    /// LLVM than through C. `Closure0__call` was defined returning `double` and
    /// called expecting `i32`, because the definition took its type from the
    /// callee and the call site took it from the operation. LLVM verified it --
    /// with opaque pointers a call carries its own signature -- and then could
    /// not inline a call whose signature disagrees with its callee.
    CallResultType {
        func: String,
        callee: String,
        expected: HirType,
        found: HirType,
    },
    /// An operator was applied to an operand it cannot be applied to.
    ///
    /// Arithmetic, ordering and the bitwise operators all read a *machine*
    /// value; an erased one is a tag beside a payload and has to be read out
    /// first. The backend does not check -- it emits `a * b` on whatever it was
    /// given, and for a `NtsValue` that is a struct in a multiplication, which
    /// C rejects with no source location and nothing naming the operator.
    ///
    /// Found by making a narrowing return the erased value where the checker
    /// had narrowed it to `never`: the branch was unreachable, so nothing ran
    /// wrongly, and `nts hir` still reported "all of it verifies" over a
    /// multiplication of a tagged value. `invalid HIR 0` was counting a
    /// question nobody had asked.
    OperandType {
        func: String,
        op: &'static str,
        found: HirType,
    },
    /// Frame-backed formatted text may feed exactly one concatenation copy.
    EscapingStringFragment { func: String, value: ValueId },
    /// An allocation or append that names a cohort region it may not: the
    /// region is not a cohort's handle, the object is also framed, or an
    /// append names a region its array was not made in. See
    /// `regions::place_cohorts` and `regions::name_region_appends`.
    RegionHome {
        func: String,
        value: ValueId,
        reason: &'static str,
    },
    /// A binary operation whose two operands are different types.
    ///
    /// **Nothing checked this**, and the check above deliberately skips `Eq` and
    /// `Ne` because a tag comparison is legitimately erased on one side. Skipping
    /// the *kind* check took the *agreement* check with it, so
    /// `icmp eq i64 %field, i128 %bigint` passed verification: a `c_long` field
    /// loads as `Int { bits: 64 }` and a `bigint` is `BigInt`, which is `i128`.
    ///
    /// C hid it behind an implicit conversion and emitted a working program.
    /// LLVM's own verifier rejected the module — *"'%v1' defined with type 'i128'
    /// but expected 'i64'"* — so the two backends did not agree and neither said
    /// so at this layer. Found by the Windows lane while writing an unrelated
    /// test.
    MixedOperands {
        func: String,
        op: &'static str,
        left: HirType,
        right: HirType,
    },
    /// A jump passed a different number of arguments than the target takes.
    ///
    /// The arguments *are* the edge's contribution to the target's parameters, so
    /// a mismatch means some parameter has no value on that path.
    ArgumentCount {
        func: String,
        from: BlockId,
        edge: &'static str,
        target: BlockId,
        expected: usize,
        found: usize,
    },
    /// An edge names an argument or parameter outside the value arena.
    EdgeValue {
        func: String,
        from: BlockId,
        edge: &'static str,
        target: BlockId,
        at: usize,
        which: &'static str,
        value: ValueId,
    },
    /// An edge requests a value unavailable on that completion.
    OutcomeValue {
        func: String,
        from: BlockId,
        operation: ValueId,
        edge: &'static str,
        at: usize,
        reason: &'static str,
    },
    /// A value was used somewhere its definition does not reach.
    ///
    /// The failure this module exists for. Perfectly plausible-looking IR.
    NotDominated {
        func: String,
        value: ValueId,
        used_in: BlockId,
    },
    /// A value was used that no block of its function defines.
    ///
    /// `used_by` is the operation that reads it, or `None` for `used_in`'s
    /// terminator. A parameter is defined by the function's entry, scheduled
    /// or not; any other value is defined only where a block lists it.
    ///
    /// Cold-region outlining once dropped a string fragment's producer from
    /// the caller while a block both cold entries shared still concatenated
    /// it. The backends format a fragment from its input at the concat, so
    /// the program still answered right, and this check skipped the operand
    /// as having no definer to dominate anything.
    Undefined {
        func: String,
        value: ValueId,
        used_in: BlockId,
        used_by: Option<ValueId>,
    },
    /// The entry block declares parameters.
    ///
    /// Parameters are supplied by predecessors, and the entry has none — a
    /// function's own arguments are `OpKind::Param`, not block parameters.
    EntryHasParams { func: String },
    /// A block cannot be reached from the entry.
    Unreachable { func: String, block: BlockId },
    /// An edge hands a block parameter a value of another representation.
    ///
    /// A block parameter is where two paths agree about what a name holds, so
    /// this is the two paths disagreeing. `n > 0 ? n : undefined` produced one:
    /// the join took an erased value and the first arm passed a bare `double`.
    EdgeType {
        func: String,
        target: BlockId,
        at: usize,
        expected: HirType,
        found: HirType,
    },
    /// A function that owes a value fell out of the end of its body.
    ///
    /// [`super::Terminator::FellThrough`] is sound only where the block is
    /// dead, and no dead block reaches this point: the check above rejects
    /// every block the entry cannot reach, and the loop `while (true) { }` --
    /// the one shape that legally falls out of a body owing a value -- has its
    /// constant condition folded and its exit removed before this runs.
    ///
    /// So one here means the function's *return type* is wrong. The emitter
    /// renders the fall-through as `__builtin_unreachable()`, which is not a
    /// crash: it is a licence for the C compiler to compute anything at all in
    /// the caller. A setter that read its own name as a return annotation did
    /// exactly that -- it compiled, every test passed, and the answer was
    /// wrong by a constant.
    FellThrough { func: String, block: BlockId },
    /// A `return` whose value does not match what the function returns.
    ///
    /// Nothing checked this, and it is not a theoretical shape: `ref(): this`
    /// lowered to a function typed `void` that returned a `Box`, because a
    /// return type with no representation defaulted to void rather than
    /// refusing. The C said `void f(...)` and returned a pointer, which clang
    /// rejects -- so the only thing that noticed was a compiler that never ran,
    /// because nothing in the gate builds an addon.
    ReturnType {
        func: String,
        block: BlockId,
        expected: HirType,
        found: Option<HirType>,
    },
    /// A direct call passed a different number of arguments than the function
    /// it names takes.
    ///
    /// A static call is the one place a callee's shape is known exactly, so a
    /// mismatch is a lowering bug rather than a language feature. Without this
    /// check it reaches the backend as a C call of the wrong arity: caught, but
    /// by the C compiler, a long way from the pass that caused it -- and only
    /// where a C compiler runs at all.
    CallArgumentCount {
        func: String,
        callee: String,
        expected: usize,
        found: usize,
    },
    /// A direct call names a function this program does not contain.
    ///
    /// It reaches the linker as an undefined symbol, which is a failure with no
    /// source location and no explanation. Every one of these has been a
    /// lowering that guessed a name: `e.toString()` on a class extending the
    /// provided `Error` emitted `E#toString` because nothing declared the
    /// method and the receiver's own type was used as a fallback.
    MissingCallee { func: String, callee: String },
    /// An executable reference to a method retained for its virtual ABI.
    SignatureOnlyCallee { callee: String },
    /// A promise reaction subscribed where its object has no `call` entry.
    ///
    /// The runtime calls `methods[slot]` with no check, so a subscription naming a
    /// slot other than the program's closure slot, or one whose table holds
    /// nothing there, links, loads and calls through a null the first time the
    /// promise settles. `nts_closure_call_slot`'s own documentation says why
    /// guessing is silent; this is the guess being checked instead.
    UnfilledReaction {
        func: String,
        slot: u32,
        reaction: HirType,
    },
    /// An [`OpKind::ViewOfClass`] whose view something reads between its
    /// making by `nts_view_new` and the operation, or which names no class
    /// extending a typed array.
    ///
    /// Giving a view its class is sound only where nothing saw the view
    /// before: the JVM makes the class's own object in its place rather than
    /// writing a descriptor, and anything that had read the view between would
    /// hold the other object. Only a reader is ruled out -- the release of the
    /// buffer reference counting puts after the making does not see the view.
    /// This is the guard that keeps the operation where that holds.
    MisplacedViewClass { func: String, reason: &'static str },
    /// Two functions in one program share a name.
    ///
    /// The emitted C would define one of them twice, and a call naming it
    /// reaches whichever the linker picked. A namespace is how this arises: its
    /// members are lowered under their unqualified names, so `Rect.area` and
    /// `Tri.area` both emit `area`. Refused in the lowering, so this should
    /// never fire — it is here because the failure without it was a C
    /// redefinition error with no source location.
    DuplicateFunction { name: String },
    /// An identity-projection proof names a removed function, or a target that
    /// needs more arguments than the adapter has. A stale proof must never
    /// license omission of a JVM bridge.
    InvalidIdentityProjection { adapter: String, target: String },
    /// A field family lost a live row or changed its published slot ABI, or
    /// an own-storage permission no longer names that owner's helper.
    InvalidInterfaceAccess { reason: String },
    /// A native reader was omitted from the column plan.
    MissingNativeColumn { func: String, slot: u32 },
    /// A native map is not an injective, compact projection of logical IDs.
    InvalidNativeDispatch { reason: String },
    /// A collection read's claim reached the prepared program unresolved, so
    /// a backend would read its payload with no licence (`hir::claims`).
    UnresolvedClaim { func: String, value: ValueId },
}

/// Check a whole program.
///
/// # Errors
///
/// Returns every problem found rather than the first, so one run reports the
/// whole picture.
pub fn verify(program: &Program) -> Result<(), Vec<Invalid>> {
    let mut problems = Vec::new();
    // Establish every arena/control-flow domain before any consumer indexes it.
    // A failed domain cannot license dominance or later program-wide checks.
    check_input_domains(program, &mut problems);
    if !problems.is_empty() {
        return Err(problems);
    }
    for func in &program.funcs {
        verify_func(func, &mut problems);
    }
    check_calls(program, &mut problems);
    problems.extend(
        super::reachable::called_signatures(program)
            .into_iter()
            .map(|name| Invalid::SignatureOnlyCallee {
                callee: name.to_owned(),
            }),
    );
    check_interface_access(program, &mut problems);
    check_native_calls(program, &mut problems);
    for (at, _, reason) in super::native_storage::check(program) {
        problems.push(Invalid::NativeStorage {
            func: program.funcs[at].name.clone(),
            reason,
        });
    }
    check_layouts(program, &mut problems);
    check_subscriptions(program, &mut problems);
    check_view_classes(program, &mut problems);
    check_native_dispatch(program, &mut problems);
    check_typed_signatures(program, &mut problems);
    check_exact(program, &mut problems);
    check_outlined(program, &mut problems);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// One structural preflight for every executed ID, before semantic consumers.
/// Arena membership is deliberately distinct from memory's stronger placed/ABI
/// definition facts: this changes no valid-input readiness or typing policy.
fn check_input_domains(program: &Program, problems: &mut Vec<Invalid>) {
    for func in &program.funcs {
        if func.blocks.is_empty() {
            problems.push(Invalid::MissingEntry {
                func: func.name.clone(),
            });
            continue;
        }
        for (index, block) in func.blocks.iter().enumerate() {
            let from = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
            for &value in &block.params {
                let _ = checked_arena_value(func, from, value, "block parameter", problems);
            }
            for &value in &block.ops {
                let Some(op) = checked_arena_value(func, from, value, "placed operation", problems)
                else {
                    continue;
                };
                for operand in operands(&op.kind) {
                    let _ = checked_arena_value(func, from, operand, "operation operand", problems);
                }
                if let Some(problem) = check_program_operand(program, func, value, &op.kind) {
                    problems.push(problem);
                }
                if let OpKind::Await {
                    rejects_to: Some(rejection),
                    ..
                } = &op.kind
                {
                    check_block_domain(func, rejection.handler, problems);
                }
            }
            for value in terminator_operands(&block.terminator) {
                let _ = checked_arena_value(func, from, value, "terminator operand", problems);
            }
            for target in block.terminator.successors() {
                check_block_domain(func, target, problems);
            }
        }
    }
}

fn checked_arena_value<'func>(
    func: &'func Func,
    block: BlockId,
    value: ValueId,
    role: &'static str,
    problems: &mut Vec<Invalid>,
) -> Option<&'func super::Op> {
    let found = func.values.get(value.0 as usize);
    if found.is_none() {
        problems.push(Invalid::ValueDomain {
            func: func.name.clone(),
            block,
            value,
            role,
        });
    }
    found
}

fn check_block_domain(func: &Func, target: BlockId, problems: &mut Vec<Invalid>) {
    if func.blocks.get(target.0 as usize).is_none() {
        problems.push(Invalid::DanglingSuccessor {
            func: func.name.clone(),
            target,
        });
    }
}

/// A program-table operand must name an actual entry before a consumer reads
/// its representation or storage. Function/layout indices are derived from
/// enumerated checked maps; global operands carry raw indices in the HIR.
/// Successful checks allocate nothing. The verifier and memory input domain
/// share this relation rather than imposing separate global-ID preconditions.
pub(super) fn check_program_operand(
    program: &Program,
    func: &Func,
    value: ValueId,
    kind: &OpKind,
) -> Option<Invalid> {
    let global = match kind {
        OpKind::GlobalGet(global) | OpKind::GlobalSet { global, .. } => *global,
        _ => return None,
    };
    program
        .globals
        .get(global as usize)
        .is_none()
        .then(|| Invalid::GlobalOperand {
            func: func.name.clone(),
            value,
            global,
            available: program.globals.len(),
        })
}

/// Frame storage stays on its side of an outlined function's boundary.
///
/// The region it came from ran in its caller's frame; it now runs in its own,
/// which ends at its return. So an outlined function hands nothing out that
/// holds storage it placed ([`super::cold_regions::frame_leaks`]) and holds no
/// native stack storage, and no caller passes it a value that is or holds
/// storage in the caller's frame.
fn check_outlined(program: &Program, problems: &mut Vec<Invalid>) {
    if program.outlined.is_empty() {
        return;
    }
    let names: FxHashSet<&str> = program.funcs.iter().map(|f| f.name.as_str()).collect();
    for (func, source) in &program.outlined {
        if !names.contains(func.as_str()) || !names.contains(source.as_str()) {
            problems.push(Invalid::OutlinedSource {
                func: func.clone(),
                source: source.clone(),
            });
        }
    }
    let leak = |func: &Func, value: ValueId| Invalid::OutlinedFrameStorage {
        func: func.name.clone(),
        value,
    };
    let exit = super::memory::outcomes::Exit::of(program);
    for func in &program.funcs {
        if program.outlined.contains_key(&func.name) {
            for value in super::cold_regions::frame_leaks(func, exit) {
                problems.push(leak(func, value));
            }
        }
        let mut frame = None;
        for &value in func.blocks.iter().flat_map(|block| &block.ops) {
            let kind = &func.values[value.0 as usize].kind;
            if program.outlined.contains_key(&func.name)
                && super::cold_regions::bound_to_its_frame(kind)
            {
                problems.push(leak(func, value));
            }
            let OpKind::Call {
                callee: Callee::Direct(callee),
                args,
                ..
            } = kind
            else {
                continue;
            };
            if !program.outlined.contains_key(callee) {
                continue;
            }
            let frame = frame.get_or_insert_with(|| super::cold_regions::frame_storage(func));
            for arg in args {
                if frame.contains(arg) {
                    problems.push(leak(func, *arg));
                }
            }
        }
    }
}

/// Every operation marked exact is still the arithmetic, at the type, its
/// proof was made for ([`Invalid::ExactNotProved`]).
fn check_exact(program: &Program, problems: &mut Vec<Invalid>) {
    for func in &program.funcs {
        for (id, ty) in &func.exact {
            let proved = func.values.get(id.0 as usize).is_some_and(|op| {
                op.ty == *ty
                    && matches!(ty, HirType::Int { signed: true, .. })
                    && matches!(
                        op.kind,
                        OpKind::Binary {
                            op: BinOp::Add | BinOp::Sub | BinOp::Mul,
                            ..
                        }
                    )
            });
            if !proved {
                problems.push(Invalid::ExactNotProved {
                    func: func.name.clone(),
                    value: id.0,
                });
            }
        }
    }
}

/// Nothing but a signature's own closures enters a signature whose calls take
/// its typed entry ([`Program::typed_signatures`]).
///
/// The lowering decides which signatures those are from this same reading
/// (`hir::typed_signatures`); checking it again here, on every prepared
/// program, is what keeps a later pass from letting another value in -- one
/// whose `#call` is not the signature's, which a typed call would then reach
/// through the wrong ABI, a fault no backend but the JVM's verifier would see.
fn check_typed_signatures(program: &Program, problems: &mut Vec<Invalid>) {
    if program.typed_signatures.is_empty() {
        return;
    }
    for (signature, func) in super::typed_signatures::entries_from_elsewhere(program) {
        let signature = &program.layouts[signature].name;
        if program.typed_signatures.contains(signature) {
            problems.push(Invalid::TypedSignatureEntered {
                signature: signature.clone(),
                func: program.funcs[func].name.clone(),
            });
        }
    }
    check_typed_signature_calls(program, problems);
}

/// Each call through a typed signature's slot passes and reads exactly what
/// the entry it reaches takes and returns.
///
/// A closure call's arguments and result are otherwise unchecked, and through a
/// typed signature they are an ABI: narrowing the signature with every closure
/// under it (`signatures`) and leaving one call at the old types is a double
/// read out of an integer return on C, and a stack-height error on the JVM --
/// a specialized clone whose receiver is the closure's own class did exactly
/// that (tests/programs/a-generic-pinned-only-through-a-callback).
fn check_typed_signature_calls(program: &Program, problems: &mut Vec<Invalid>) {
    let Some(slot) = program.closure_slot else {
        return;
    };
    let mut entry_of: rustc_hash::FxHashMap<nts_semantic_schema::TypeId, &Func> =
        rustc_hash::FxHashMap::default();
    let by_name: rustc_hash::FxHashMap<&str, &Func> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    for signature in &program.typed_signatures {
        for layout in super::typed_signatures::group_layouts(program, signature) {
            let layout = &program.layouts[layout];
            let Some(entry) = layout
                .methods
                .get(&slot)
                .map(String::as_str)
                .and_then(|name| by_name.get(name))
            else {
                continue;
            };
            for ty in &layout.types {
                entry_of.insert(*ty, entry);
            }
        }
    }
    if entry_of.is_empty() {
        return;
    }
    for func in &program.funcs {
        for op in func.blocks.iter().flat_map(|block| &block.ops) {
            let op = &func.values[op.0 as usize];
            let OpKind::Call {
                callee: Callee::Closure { slot: called },
                args,
                ..
            } = &op.kind
            else {
                continue;
            };
            let Some(HirType::Managed(super::ManagedType::Object(receiver))) = args
                .first()
                .map(|receiver| &func.values[receiver.0 as usize].ty)
            else {
                continue;
            };
            let Some(entry) = entry_of.get(receiver).filter(|_| *called == slot) else {
                continue;
            };
            let passes = args.len() == entry.params.len()
                && args
                    .iter()
                    .zip(&entry.params)
                    .skip(1)
                    .all(|(arg, param)| compatible(&func.values[arg.0 as usize].ty, &param.ty));
            if !passes || !compatible(&op.ty, &entry.return_type) {
                problems.push(Invalid::TypedSignatureCall {
                    func: func.name.clone(),
                    entry: entry.name.clone(),
                });
            }
        }
    }
}

fn check_interface_access(program: &Program, problems: &mut Vec<Invalid>) {
    super::interface_access::verify_mode(program, problems);
    check_native_views(program, problems);
    let functions: rustc_hash::FxHashMap<_, _> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    for (name, owner) in &program.interface_access.storage_bodies {
        if functions.get(name.as_str()).is_none_or(|func| {
            func.params.first().is_none_or(|param| {
                param.ty != HirType::Managed(super::ManagedType::Object(*owner))
            })
        }) {
            problems.push(Invalid::InvalidInterfaceAccess {
                reason: format!("own-storage permission `{name}` does not name its owner's helper"),
            });
        }
    }
    for name in program.interface_access.default_bodies.keys() {
        if functions.get(name.as_str()).is_none_or(|func| {
            func.params.len() != 1
                || func.return_type != HirType::Erased
                || !matches!(
                    func.params[0].ty,
                    HirType::Managed(super::ManagedType::Object(_))
                )
        }) {
            problems.push(Invalid::InvalidInterfaceAccess {
                reason: format!("default-getter role `{name}` does not name a live object getter"),
            });
        }
    }
    // A selector's default answers for every class without a row, so it owes
    // the declared accessor ABI exactly as a row does.
    for (slot, body) in program.interface_access.defaults() {
        let declared = program
            .interface_access
            .families
            .iter()
            .flat_map(super::interface_access::Family::entries)
            .find(|entry| entry.slot == slot)
            .and_then(|entry| functions.get(entry.declared.as_str()));
        let target = functions.get(body);
        let fits = target.zip(declared).is_some_and(|(target, declared)| {
            target.return_type == declared.return_type
                && target.params.len() == declared.params.len()
                && target
                    .params
                    .iter()
                    .skip(1)
                    .zip(declared.params.iter().skip(1))
                    .all(|(mine, wanted)| mine.ty == wanted.ty)
        });
        if target.is_none() || (declared.is_some() && !fits) {
            problems.push(Invalid::InvalidInterfaceAccess {
                reason: format!(
                    "the default `{body}` of selector {slot} is not at its accessor ABI"
                ),
            });
        }
    }
    let layouts = super::fields::LayoutIndex::build(program);
    for family in &program.interface_access.families {
        for entry in family.entries() {
            let Some(declared) = functions.get(entry.declared.as_str()) else {
                continue; // Pruned slots grant no permission and have no callers.
            };
            for owner in &family.owners {
                let Some(layout) = layouts.of_class(*owner).map(|at| &program.layouts[at]) else {
                    continue; // A source candidate never materialized in HIR.
                };
                let target = layout
                    .methods
                    .get(&entry.slot)
                    .map(String::as_str)
                    .and_then(|name| functions.get(name));
                if target.is_none_or(|target| {
                    target.return_type != declared.return_type
                        || target.params.len() != declared.params.len()
                        || target
                            .params
                            .iter()
                            .skip(1)
                            .zip(declared.params.iter().skip(1))
                            .any(|(mine, wanted)| mine.ty != wanted.ty)
                }) {
                    problems.push(Invalid::InvalidInterfaceAccess {
                        reason: format!(
                            "`{}` has no `{}` row at the declared accessor ABI",
                            layout.name, family.member
                        ),
                    });
                }
            }
        }
    }
}

/// `FieldView` is the source decision, not a layout inference after narrowing.
/// Check its license, operand and result independently, and reject a Convert
/// that tries to consume that license without retaining the explicit view.
fn check_native_views(program: &Program, problems: &mut Vec<Invalid>) {
    let layouts = super::fields::LayoutIndex::build(program);
    let physical: rustc_hash::FxHashSet<_> = program
        .interface_access
        .native_views
        .iter()
        .filter_map(|(source, face)| Some((layouts.of_class(*source)?, layouts.of_class(*face)?)))
        .collect();
    let mut used = rustc_hash::FxHashSet::default();
    for func in &program.funcs {
        for op in &func.values {
            let reason = match op.kind {
                OpKind::FieldView {
                    value,
                    source,
                    face,
                } => {
                    used.insert((source, face));
                    let licensed = program
                        .interface_access
                        .native_views
                        .contains(&(source, face));
                    let families: Vec<_> = program
                        .interface_access
                        .families
                        .iter()
                        .filter(|family| family.face == face)
                        .collect();
                    let callable: Vec<_> = program
                        .interface_access
                        .callable
                        .iter()
                        .filter(|contract| contract.face == face)
                        .collect();
                    let supplied = (!families.is_empty() || !callable.is_empty())
                        && families
                            .iter()
                            .all(|family| family.owners.contains(&source))
                        && callable.iter().all(|contract| {
                            !contract.owners.is_empty()
                                && contract.owners.contains(&source)
                                && layouts.of_class(face).is_some_and(|at| {
                                    program.layouts[at].index_of_key(&contract.member)
                                        == Some(contract.field)
                                })
                        });
                    let object_layout = |ty: &HirType| match ty {
                        HirType::Managed(super::ManagedType::Object(ty)) => layouts.of_class(*ty),
                        _ => None,
                    };
                    let types = func.values.get(value.0 as usize).is_some_and(|operand| {
                        object_layout(&operand.ty).is_some()
                            && object_layout(&operand.ty) == layouts.of_class(source)
                            && object_layout(&op.ty).is_some()
                            && object_layout(&op.ty) == layouts.of_class(face)
                    });
                    (!licensed || !supplied || !types)
                        .then_some("an unlicensed or mistyped native field view")
                }
                OpKind::Convert(value) => {
                    let pair = func.values.get(value.0 as usize).and_then(|operand| {
                        let (
                            HirType::Managed(super::ManagedType::Object(source)),
                            HirType::Managed(super::ManagedType::Object(face)),
                        ) = (&operand.ty, &op.ty)
                        else {
                            return None;
                        };
                        Some((layouts.of_class(*source)?, layouts.of_class(*face)?))
                    });
                    pair.filter(|pair| physical.contains(pair))
                        .map(|_| "a native field-view license used by an ordinary Convert")
                }
                _ => None,
            };
            if let Some(reason) = reason {
                problems.push(Invalid::InvalidInterfaceAccess {
                    reason: format!("{}: {reason}", func.name),
                });
            }
        }
    }
    for pair in &program.interface_access.native_views {
        if !used.contains(pair) {
            problems.push(Invalid::InvalidInterfaceAccess {
                reason: "a native field-view license has no FieldView operation".to_owned(),
            });
        }
    }
}

/// Independently enumerate what code generation reads. The planner's reader
/// walk is not used here; native emitters also require every column at a load.
fn check_native_dispatch(program: &Program, problems: &mut Vec<Invalid>) {
    let Some(table) = &program.native_dispatch else {
        return;
    };
    if let Err(reason) = table.validate_rows(program) {
        problems.push(Invalid::InvalidNativeDispatch { reason });
    }
    let mut require = |func: &str, slot: u32| {
        if program.native_column(slot).is_none() {
            problems.push(Invalid::MissingNativeColumn {
                func: func.to_owned(),
                slot,
            });
        }
    };
    require("nts_closure_call_slot", super::closure_call_slot(program));
    for func in &program.funcs {
        for op in func
            .blocks
            .iter()
            .flat_map(|b| &b.ops)
            .filter_map(|v| func.values.get(v.0 as usize))
        {
            match &op.kind {
                OpKind::Call {
                    callee: Callee::Virtual { slot, .. } | Callee::Closure { slot },
                    ..
                }
                | OpKind::PromiseSubscribe { slot, .. }
                | OpKind::DispatchSlot(slot) => require(&func.name, *slot),
                OpKind::NativeBridge { closure, .. } => {
                    if let Some(super::Op {
                        ty: HirType::Managed(super::ManagedType::Object(ty)),
                        ..
                    }) = func.values.get(closure.0 as usize)
                        && let Some(layout) = program.layouts.iter().find(|l| l.types.contains(ty))
                        && let Some(slot) = super::bridged_through_table(program, layout)
                    {
                        require(&func.name, slot);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The symbolic selector uses the native helper's numeric ABI on every lane.
fn check_dispatch_slot_types(func: &Func, problems: &mut Vec<Invalid>) {
    for op in func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter_map(|v| func.values.get(v.0 as usize))
    {
        if matches!(op.kind, OpKind::DispatchSlot(_)) && op.ty != HirType::NUMBER {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "a dispatch selector must use the runtime's f64 ABI",
                found: op.ty.clone(),
            });
        }
    }
}

/// Every subscribed reaction names the closure slot, and its table fills it.
fn check_subscriptions(program: &Program, problems: &mut Vec<Invalid>) {
    for func in &program.funcs {
        for op in func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .filter_map(|value| func.values.get(value.0 as usize))
        {
            let OpKind::PromiseSubscribe { reaction, slot, .. } = op.kind else {
                continue;
            };
            let held = &func.values[reaction.0 as usize].ty;
            let filled = program.closure_slot == Some(slot)
                && matches!(held, HirType::Managed(super::ManagedType::Object(ty)) if program
                    .layouts
                    .iter()
                    .find(|layout| layout.types.contains(ty))
                    .and_then(|layout| layout.methods.get(&slot)).is_some());
            if !filled {
                problems.push(Invalid::UnfilledReaction {
                    func: func.name.clone(),
                    slot,
                    reaction: held.clone(),
                });
            }
        }
    }
}

/// Every [`OpKind::ViewOfClass`] after the `nts_view_new` that made its view, in
/// the same block with nothing between reading the view, answering nothing,
/// and naming one of the program's view classes
/// ([`Invalid::MisplacedViewClass`]).
fn check_view_classes(program: &Program, problems: &mut Vec<Invalid>) {
    if !program.view_classes.indexed() {
        problems.push(Invalid::MisplacedViewClass {
            func: "<view classes>".to_owned(),
            reason: "has an inconsistent class index",
        });
    }
    for view in &program.view_classes {
        if view.base.is_some_and(|base| {
            program
                .view_classes
                .get(base)
                .is_none_or(|base| base.element != view.element)
        }) {
            problems.push(Invalid::MisplacedViewClass {
                func: view.name.clone(),
                reason: "has no matching typed-array base class",
            });
        }
    }
    for func in &program.funcs {
        for block in &func.blocks {
            let mut made = rustc_hash::FxHashMap::default();
            let mut last_read = rustc_hash::FxHashMap::default();
            for (position, at) in block.ops.iter().enumerate() {
                let op = func
                    .values
                    .get(at.0 as usize)
                    .expect("placed IDs were validated before semantic checks");
                if let OpKind::ViewOfClass { view, class } = op.kind {
                    let created = func
                        .values
                        .get(view.0 as usize)
                        .expect("operand IDs were validated before semantic checks");
                    let made_by_view_new = matches!(
                        &created.kind,
                        OpKind::Call { callee: super::Callee::External(name), .. }
                            if name == "nts_view_new"
                    );
                    let creation_kind_matches = match (&created.kind, &created.ty) {
                        (
                            OpKind::Call { args, .. },
                            HirType::Managed(ManagedType::View(element)),
                        ) => {
                            let kind = args
                                .get(3)
                                .and_then(|kind| func.values.get(kind.0 as usize));
                            match kind.map(|op| &op.kind) {
                                Some(OpKind::ConstFloat(kind)) => {
                                    super::builtin::element_kind(element).is_some_and(|expected| {
                                        super::builtin::ElementKind::from_runtime_number(*kind)
                                            == Some(expected)
                                    })
                                }
                                _ => false,
                            }
                        }
                        _ => false,
                    };
                    let made_at = made.get(&view);
                    let read_between = made_at
                        .is_some_and(|made| last_read.get(&view).is_some_and(|read| read > made));
                    let known = program.view_classes.get(class);
                    let actual = &created.ty;
                    let reason = if known.is_none() {
                        Some("names no class extending a typed array")
                    } else if !matches!(actual, HirType::Managed(ManagedType::View(_))) {
                        Some("names a value that is not a typed-array view")
                    } else if known.is_some_and(|known| {
                        !matches!(actual,
                        HirType::Managed(ManagedType::View(element)) if **element == known.element)
                    }) {
                        Some("names a class with a different view element")
                    } else if made_at.is_none() {
                        Some("is not in the block that made its view")
                    } else if read_between {
                        Some("follows a read of its view since the view was made")
                    } else if !made_by_view_new {
                        Some("names a view `nts_view_new` did not make")
                    } else if !creation_kind_matches {
                        Some("has a creation kind different from its view element")
                    } else if op.ty != HirType::Void {
                        Some("answers a value")
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        problems.push(Invalid::MisplacedViewClass {
                            func: func.name.clone(),
                            reason,
                        });
                    }
                }
                for operand in operands(&op.kind) {
                    last_read.insert(operand, position);
                }
                made.insert(*at, position);
            }
        }
    }
}

/// Native signatures must agree exactly after reconciliation, including integer
/// width and signedness. C's implicit conversions must not hide a broken HIR
/// contract that a second backend will read literally.
fn check_native_calls(program: &Program, problems: &mut Vec<Invalid>) {
    for func in &program.funcs {
        for op in func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .filter_map(|value| func.values.get(value.0 as usize))
        {
            let OpKind::Call {
                callee: Callee::Native(target),
                args,
                ..
            } = &op.kind
            else {
                continue;
            };
            if target.retention.len() != target.argument_types().count()
                || target
                    .retention
                    .iter()
                    .zip(target.argument_types())
                    .any(|(kept, ty)| {
                        *kept == super::native::Retention::NotRetained
                            && !matches!(
                                ty,
                                super::native::Type::Pointer(_)
                                    | super::native::Type::FnPointer(_)
                                    | super::native::Type::Record(_)
                            )
                    })
            {
                problems.push(Invalid::NativeStorage {
                    func: func.name.clone(),
                    reason: "invalid native no-escape contract",
                });
            }
            let result = target.call_result();
            if op.ty != result {
                problems.push(Invalid::CallResultType {
                    func: func.name.clone(),
                    callee: target.name.clone(),
                    expected: result,
                    found: op.ty.clone(),
                });
            }
            // A variadic prototype takes at least its declared parameters and
            // then anything; a fixed one takes exactly them.
            let carried = target.argument_types().count();
            let miscounted = match target.variadic {
                Some(_) => args.len() < carried,
                None => args.len() != carried,
            };
            if miscounted {
                problems.push(Invalid::CallArgumentCount {
                    func: func.name.clone(),
                    callee: target.name.clone(),
                    expected: carried,
                    found: args.len(),
                });
            }
            for (at, (arg, want)) in args.iter().zip(target.argument_types()).enumerate() {
                let Some(found) = func.values.get(arg.0 as usize) else {
                    continue;
                };
                let expected = want.representation();
                if !want.accepts(&found.ty) {
                    problems.push(Invalid::CallArgumentType {
                        func: func.name.clone(),
                        callee: target.name.clone(),
                        at,
                        expected,
                        found: found.ty.clone(),
                    });
                }
            }
        }
    }
}

/// Each layout's base, against the layout that extends it.
///
/// `Layout.base` was added so that two types differing only in what they extend
/// stop merging -- `class Circle extends Shape {}` had `Shape`'s fields and
/// `Shape`'s dispatch table and became `Shape`. Having introduced the field,
/// this is what keeps it honest: a base named here has to be laid out as the
/// prefix every backend already treats it as.
fn check_layouts(program: &Program, problems: &mut Vec<Invalid>) {
    // What the merge saw and could not report from where it stood.
    for disputed in &program.disputed_layouts {
        problems.push(Invalid::DisputedLayout {
            layout: disputed.name.clone(),
            kept: disputed.kept.clone(),
            discarded: disputed.discarded.clone(),
        });
    }

    // **One name, one shape.** See `Invalid::DuplicateLayout`. Keyed on the
    // name and compared on the fields, because a layout reached twice for the
    // same type is ordinary -- `layout_of` is asked from many places and hands
    // back a clone -- and only a *disagreement* is the defect.
    let mut by_name: rustc_hash::FxHashMap<&str, &super::Layout> = rustc_hash::FxHashMap::default();
    for layout in &program.layouts {
        match by_name.entry(layout.name.as_str()) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(layout);
            }
            std::collections::hash_map::Entry::Occupied(slot) => {
                let first = *slot.get();
                let differs = if first.fields.len() == layout.fields.len() {
                    first
                        .fields
                        .iter()
                        .zip(&layout.fields)
                        .find(|(mine, theirs)| !super::lower::same_slot(mine, theirs))
                        .map(|(mine, theirs)| {
                            format!("`{}`: {:?} against {:?}", mine.name, mine.ty, theirs.ty)
                        })
                } else {
                    Some(format!(
                        "{} field(s) against {}",
                        first.fields.len(),
                        layout.fields.len()
                    ))
                };
                if let Some(differs) = differs {
                    problems.push(Invalid::DuplicateLayout {
                        name: layout.name.clone(),
                        differs,
                    });
                }
            }
        }
    }
    for layout in &program.layouts {
        let Some(at) = program.base_layout(layout) else {
            continue;
        };
        let Some(base) = program.layouts.get(at) else {
            continue;
        };
        // `same_slot` rather than a comparison written out here. A shadowed
        // private field carries its base's name plus `@` and the base's type id,
        // and this check and `laid_out_as_a_prefix` must agree about that --
        // "two places that must agree" is what `Layout::same_shape`'s own
        // comment says has cost this project a week.
        let prefix = base.fields.len() <= layout.fields.len()
            && base
                .fields
                .iter()
                .zip(&layout.fields)
                .all(|(mine, theirs)| super::lower::same_slot(mine, theirs));
        if !prefix {
            problems.push(Invalid::BrokenBase {
                layout: layout.name.clone(),
                base: base.name.clone(),
            });
        }
    }
}

/// Direct calls, against the functions they name.
///
/// Program-wide rather than per-function, because the thing a call has to agree
/// with is another function.
///
/// Dispatched calls are left alone. Which implementation runs is decided by the
/// receiver, and every override of a method has the signature the base declares,
/// so the question this asks is answered by the typechecker rather than here.
fn check_calls(program: &Program, problems: &mut Vec<Invalid>) {
    let mut arity: rustc_hash::FxHashMap<&str, Vec<HirType>> = rustc_hash::FxHashMap::default();
    let mut returns: rustc_hash::FxHashMap<&str, HirType> = rustc_hash::FxHashMap::default();
    for func in &program.funcs {
        returns.insert(func.name.as_str(), func.return_type.clone());
        if arity
            .insert(
                func.name.as_str(),
                func.params.iter().map(|p| p.ty.clone()).collect(),
            )
            .is_some()
        {
            problems.push(Invalid::DuplicateFunction {
                name: func.name.clone(),
            });
        }
    }
    for (adapter, target) in &program.identity_projections {
        if !matches!((arity.get(adapter.as_str()), arity.get(target.as_str())),
            (Some(adapter), Some(target)) if adapter.len() >= target.len())
        {
            problems.push(Invalid::InvalidIdentityProjection {
                adapter: adapter.clone(),
                target: target.clone(),
            });
        }
    }
    for func in &program.funcs {
        check_stores(program, func, problems);
        check_native_memory(func, problems);
        check_erasures(func, problems);
        check_class_tests(func, problems);
        check_lengths(func, problems);
        check_unary_operands(func, problems);
        check_dispatch_slot_types(func, problems);
        // The ops a block still holds, not every value the lowering ever made.
        //
        // This asks whether a call "reaches the linker as an undefined symbol",
        // and only an emitted call does: every backend walks the blocks. A pass
        // that takes an op *out* of the control flow leaves it in `func.values`
        // -- renumbering is not available, because a `ValueId` is an index and
        // so is a field and a block -- so scanning the value list reports a
        // call nothing will emit. `excise_from_initializer` makes exactly that
        // shape, and this refused to emit `os` over a call it had removed.
        for op in func
            .blocks
            .iter()
            .flat_map(|block| block.ops.iter())
            .map(|value| &func.values[value.0 as usize])
        {
            // **A virtual call's arguments are checked; its result is not.**
            //
            // The arguments, because they were the gap that mattered. A virtual
            // call is coerced at lowering to the signature the *checker*
            // resolved and dispatches through the slot the *declaring class*
            // spells; where an interface narrows a parameter those differ, and
            // a backend casts the function pointer without converting the
            // argument. `specialize::insert_conversions` fixes that now, and
            // this is what keeps it fixed -- in the HIR, where `compatible`
            // can see the case clang cannot: two mismatched **pointer** types
            // compile, link and are wrong.
            //
            // The result is left alone, and that is measured rather than
            // conceded. `AsyncWriter.fail?(): unknown` over an implementation
            // returning `void` gives `CallResultType { expected: Void, found:
            // Erased }` in `stream`, `fs`, `http` and `zlib` -- and **no
            // backend ever sees it**: 416 void-returning functions in `stream`'s
            // emitted C, and not one assignment from any of them, because an
            // unused result is dropped before emission. Reporting it would
            // redden the gate over a defect nobody can act on, which is worse
            // than the silence it replaces -- it trains a reader to skip the
            // check. `docs/records/0340` holds it as the remaining question.
            let (name, args, virtual_dispatch) = match &op.kind {
                OpKind::Call {
                    callee: Callee::Direct(name),
                    args,
                    ..
                } => (name, args, false),
                OpKind::Call {
                    callee: Callee::Virtual { declared, .. },
                    args,
                    ..
                } => (declared, args, true),
                _ => continue,
            };
            // `compatible` and not equality: two references are two pointers
            // however their types relate, which is what lets `ref(): this`
            // return the class that implements it.
            // Ordinary virtual result leniency cannot invent or discard the
            // defined component. A coupled ABI always needs exact agreement.
            if let Some(declared) = returns.get(name.as_str())
                && (!virtual_dispatch || coupled_result(&op.ty, declared))
                && !compatible(&op.ty, declared)
            {
                problems.push(Invalid::CallResultType {
                    func: func.name.clone(),
                    callee: name.clone(),
                    expected: declared.clone(),
                    found: op.ty.clone(),
                });
            }
            let Some(expected) = arity.get(name.as_str()) else {
                // A virtual callee is reached through a descriptor rather than
                // by symbol, so a declared name with no emitted function is not
                // the undefined-symbol hazard `MissingCallee` exists for.
                if virtual_dispatch && !coupled_call(func, args, &op.ty) {
                    continue;
                }
                problems.push(Invalid::MissingCallee {
                    func: func.name.clone(),
                    callee: name.clone(),
                });
                continue;
            };
            if args.len() != expected.len() {
                problems.push(Invalid::CallArgumentCount {
                    func: func.name.clone(),
                    callee: name.clone(),
                    expected: expected.len(),
                    found: args.len(),
                });
                continue;
            }
            for (at, (arg, want)) in args.iter().zip(expected).enumerate() {
                let Some(found) = func.values.get(arg.0 as usize).map(|op| &op.ty) else {
                    continue;
                };
                if !compatible(found, want) {
                    problems.push(Invalid::CallArgumentType {
                        func: func.name.clone(),
                        callee: name.clone(),
                        at,
                        expected: want.clone(),
                        found: found.clone(),
                    });
                }
            }
        }
    }
}

fn coupled_result(found: &HirType, declared: &HirType) -> bool {
    matches!(found, HirType::PossiblyUndefined(_))
        || matches!(declared, HirType::PossiblyUndefined(_))
}
fn coupled_call(func: &Func, args: &[ValueId], result: &HirType) -> bool {
    matches!(result, HirType::PossiblyUndefined(_))
        || args
            .iter()
            .any(|value| matches!(func.value(*value).ty, HirType::PossiblyUndefined(_)))
}

/// Whether a value of one type can be passed where another is expected.
///
/// Not assignability -- the typechecker answered that. This asks whether the
/// backend can emit the call at all, so two object pointers are compatible
/// however their classes are related: base-first layout makes an upcast a no-op
/// cast, and a derived pointer in a base parameter is what every `super` call
/// in the program already is.
///
/// Deliberately strict everywhere else, including between arrays of different
/// elements. An array is one pointer too, so that pair could be allowed -- and
/// is not, because nothing has produced one and a rule with no case behind it
/// is a guess about which mismatches are safe.
pub(super) fn compatible(found: &HirType, want: &HirType) -> bool {
    if found == want {
        return true;
    }
    // The pointer niche does not license losing the defined component. This
    // check must precede the ordinary managed-reference compatibility rule.
    if matches!(found, HirType::PossiblyUndefined(_))
        || matches!(want, HirType::PossiblyUndefined(_))
    {
        return false;
    }
    if matches!(found, HirType::Managed(super::ManagedType::Template))
        || matches!(want, HirType::Managed(super::ManagedType::Template))
    {
        return false;
    }
    // An array is the exception to the reference rule below, and the JVM
    // backend is what found it.
    //
    // `Square` where `Shape` is expected is *one object seen through two
    // types*, and base-first layout is what makes the pointer interchangeable.
    // `[i32]` where `[f64]` is expected is not that: an array's element width
    // **is** its storage, so those are two different objects. The coarse
    // answer -- "both are pointers" -- is being asked a question only the
    // element type can answer, and it says yes.
    //
    // Neither native backend can see the difference. C spells every array
    // `NtsArray *` and LLVM spells every reference `ptr`, so the disagreement
    // has nothing to land on. The JVM puts the element type in the descriptor
    // and its verifier rejects the class at load: `Type '[I' is not assignable
    // to '[D'` on `const arr = [1, 2]; export const [a, b] = arr;`, where
    // specialization narrowed the array to `[i32]` and left the global
    // receiving it at `[f64]`.
    if let (
        HirType::Managed(super::ManagedType::Array(found)),
        HirType::Managed(super::ManagedType::Array(want)),
    ) = (found, want)
    {
        return compatible(found, want);
    }
    // **An array where something that is not an array is wanted**, which is the
    // arm above asked one case wider.
    //
    // That arm's own argument is the whole of this one: *"an array's element
    // width **is** its storage, so those are two different objects. The coarse
    // answer -- both are pointers -- is being asked a question only the element
    // type can answer, and it says yes."* An array where a **struct** is wanted
    // is the same sentence with the second object spelled differently. An array
    // is a header and a run of elements; a struct is named fields at fixed
    // offsets; nothing makes one pointer stand for the other.
    //
    // It was not hypothetical. `tuple_representation` sends a tuple of mixed
    // storage widths to a struct and `lower_positional_rest` built an array
    // whatever the type said, so `setImmediate<A>` stored an `Array(Erased)`
    // into an `Object(TypeId(2164))` -- one type id, two representations -- and
    // this function said yes. On C the pointer was taken and the struct's first
    // field read out of an array header; **the JVM's class loader was the only
    // thing in the project that noticed**, as `Type 'nts/rt/NtsArrayL' is not
    // assignable to 'nts/gen/Tuple2164'`, and through `setImmediate` it blocked
    // seven runtime modules.
    //
    // **Its blast radius was measured before it landed, and it is exactly that
    // bug**: `emit-c` over all 28 `runtime/node` modules plus `web-platform`
    // reports this in seven -- cluster, dgram, dns, http, net, perf_hooks,
    // process -- one site each, and in nothing else. A guard whose first run
    // finds only the defect it was written for is the good case; `emit-c` refuses
    // to emit from invalid HIR, so one that lit up a module it could not explain
    // would cost more reach than it caught.
    //
    // **One direction, and the symmetric version was measured and withdrawn.**
    // Rejecting an `Object` where an `Array` is wanted as well turns **16
    // recorded test262 passes into no-verdict**, all of the
    // `ary-ptrn-elision-exhausted` family: `method([,])` handed a generator, where
    // the parameter's pattern makes its declared type `Array(Erased)` and the
    // argument is the generator object. That is the same confusion with the
    // arguments the other way round and it is **latent** -- the pattern is an
    // elision, so nothing is ever read out of it, and a pattern that *binds*
    // refuses one path earlier (`an object type that is not in the snapshot`), so
    // no wrong answer is reachable through it today.
    //
    // A guard that turns sixteen passes into a program that does not emit, for a
    // confusion nothing can currently observe, costs more than it catches -- and
    // the floor those passes sit under is a ratchet. So this rejects the direction
    // there is a fix for, and the sixteen are written down here as the witness for
    // the direction there is not: the day an array pattern over an arbitrary
    // iterable is lowered as an iteration, this arm becomes symmetric and they
    // become the test.
    //
    // Deliberately no wider than the evidence in the other axis either.
    // `Managed(String)` where an `Object` is wanted is arguably the same mistake,
    // and there is no measured instance, so tightening that too would be a rule
    // chosen for its symmetry rather than for a program it fixes.
    if matches!(found, HirType::Managed(super::ManagedType::Array(_)))
        && !matches!(want, HirType::Managed(super::ManagedType::Array(_)))
        && found.may_hold_a_reference()
        && want.may_hold_a_reference()
        && *found != HirType::Erased
        && *want != HirType::Erased
    {
        return false;
    }
    // A RegExp is runtime storage of its own: its operations call through the
    // matcher it holds. No other reference is one, and it is none of them.
    if (*found == HirType::Managed(super::ManagedType::RegExp))
        != (*want == HirType::Managed(super::ManagedType::RegExp))
        && found.may_hold_a_reference()
        && want.may_hold_a_reference()
        && *found != HirType::Erased
        && *want != HirType::Erased
    {
        return false;
    }
    // Two references are two pointers, however their types relate. A `Square`
    // where a `Shape` is expected is a no-op cast under base-first layout, and
    // a `Promise<void>` slot holding a `Promise<number>` is one pointer either
    // way -- the payload is in the type for the compiler's benefit, and C sees
    // `NtsPromise *`.
    if found.may_hold_a_reference()
        && want.may_hold_a_reference()
        && *found != HirType::Erased
        && *want != HirType::Erased
    {
        return true;
    }
    // Nothing else. Two scalars used to be compatible here, on the grounds that
    // "the backend already emits the conversion" -- which was a description of
    // the *C* backend, where an assignment converts silently and the mismatch
    // is invisible. Written into the definition of a valid program, it meant
    // the IR could hand a `double` to an `i32` slot and be within its rights.
    //
    // The second backend had to write those conversions down, and got one
    // wrong: it took an array's element type from the value being stored and
    // emitted `store i64` into an array of doubles. Same width, no crash, and
    // every read of that element afterwards was an integer's bits read as a
    // double.
    //
    // So the conversion is inserted once, by `specialize::reconcile_stores`,
    // and this says what it now means for a program to be valid.
    false
}

/// An [`OpKind::Erase`] records an absence only where the payload can be one.
///
/// [`super::Absent`] is about a **null pointer**: it says which of `null` and
/// `undefined` a null operand meant, because the representation cannot. A
/// `double` and a `bool` have no null -- zero bits are `+0` and `false`, values a
/// program holds -- so an absence recorded against one is a claim the IR cannot
/// mean, and a backend that believes it emits a wrong answer rather than a
/// refusal. The LLVM backend did: it tested the payload for zero instead of
/// testing the operand for being a reference, and `let zero: number | undefined =
/// 0; zero ??= 5` settled on 5 there while C and the JVM answered 0.
///
/// Lowering cannot produce one now ([`super::tags::payload_is_a_reference`] gates
/// it), so this is the guard that keeps it that way -- three emitters read this
/// field and each decided for itself what it applies to, which is one fact with
/// three derivations and exactly how that bug got in.
fn check_erasures(func: &Func, problems: &mut Vec<Invalid>) {
    for op in func
        .blocks
        .iter()
        .flat_map(|b| b.ops.iter().map(|v| func.value(*v)))
    {
        let OpKind::Erase {
            value,
            absent,
            slots,
        } = &op.kind
        else {
            continue;
        };
        let found = &func.value(*value).ty;
        if *absent != super::Absent::Impossible && !super::tags::payload_is_a_reference(found) {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "an erasure recording an absence a payload that is not a reference cannot hold",
                found: found.clone(),
            });
        }
        // The same rule one level down: only an array of references has null
        // slots to say anything about.
        let reference_slots = matches!(found, HirType::Managed(super::ManagedType::Array(element))
            if matches!(**element, HirType::Managed(_)));
        if *slots != super::Absent::Impossible && !reference_slots {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "an erasure recording what null slots mean for a value with no reference slots",
                found: found.clone(),
            });
        }
    }
}

/// A class test asks an erased value, or an object that is there.
///
/// A native backend picks the whole test from this type: a box's tag and null
/// are looked at, an object's descriptor is loaded unasked. So any other type
/// is a test neither form answers -- a string or an array named here would have
/// its header compared by a pass that never proved one was there.
fn check_class_tests(func: &Func, problems: &mut Vec<Invalid>) {
    for op in func
        .blocks
        .iter()
        .flat_map(|b| b.ops.iter().map(|v| func.value(*v)))
    {
        let OpKind::InstanceOf { value, .. } = &op.kind else {
            continue;
        };
        let found = &func.value(*value).ty;
        if !matches!(
            found,
            HirType::Erased | HirType::Managed(super::ManagedType::Object(_))
        ) {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "a class test of neither an erased value nor an object",
                found: found.clone(),
            });
        }
    }
}

/// An [`OpKind::Length`] reads a length only where the type has one.
///
/// **Nothing checked this, and the consequence was C that does not compile from a
/// program nothing refused.** An unannotated `([...x]) => f(x)` gives its
/// parameter the `Iterable` its pattern implies; `rest_tail` pushed a `Length`
/// and a slice against it; and the C backend's `length_expression` answers
/// `x->length` for anything it does not name -- correct for the six types that
/// keep a length in their header and, for a struct, a member it has not got. The
/// conformance lane counted 23 of test262's built-ins `compareArray` files and 14
/// of `test/language`, the second through a *generator* rather than an
/// `Iterable`: two shapes, one rule, which is why it is asked of the type.
///
/// [`super::carries_a_length`] is that rule, and the same function `rest_tail`
/// asks before refusing by name -- one fact, so a backend and a lowering cannot
/// disagree about it the way three emitters disagreed about an erasure's absence
/// (see [`check_erasures`]).
/// A `ToInt32`/`ToUint32` coercion reads a number, so its operand must be one.
///
/// **The one operand check whose absence produced uncompilable C rather than
/// invalid HIR**, which is the wrong way round for a guard to fail. TypeScript
/// types `x >>> 4` as `number` whatever `x` is, so an erased operand is invisible
/// downstream: the result coerces cleanly, nothing here objected, and the first
/// thing to object was **clang** -- `incompatible type for argument 1 of
/// 'nts_to_uint32'`. 80 recorded test262 built-ins files were in that state on the
/// day `any` gained a representation.
///
/// `push_bitwise` coerces both operands now, so nothing should reach this. That is
/// the point: a rule enforced in one place and checked in another is how the next
/// site that forgets is found here instead of by a C compiler. The arm that proves
/// it can fire is removing that coercion, which puts these back.
fn check_unary_operands(func: &Func, problems: &mut Vec<Invalid>) {
    for op in func
        .blocks
        .iter()
        .flat_map(|b| b.ops.iter().map(|v| func.value(*v)))
    {
        let OpKind::Unary { op: unary, operand } = &op.kind else {
            continue;
        };
        let found = &func.value(*operand).ty;
        if *unary == UnOp::Truthy && *found == HirType::Bool {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "a truthiness operation on a boolean",
                found: found.clone(),
            });
        }
        if *unary == UnOp::CountLeadingZeros {
            let word = HirType::Int {
                bits: 32,
                signed: false,
            };
            if *found != word || op.ty != word {
                problems.push(Invalid::OperandType {
                    func: func.name.clone(),
                    op: "counting leading zeros without a uint32 operand and result",
                    found: if *found == word {
                        op.ty.clone()
                    } else {
                        found.clone()
                    },
                });
            }
            continue;
        }
        if !matches!(unary, UnOp::ToInt32 | UnOp::ToUint32) {
            continue;
        }
        // `is_scalar` rather than a list of the number types, deliberately, because
        // **this guard's failure directions are not symmetric**: invalid HIR costs
        // the whole program, so rejecting something legitimate here is worse than
        // the uncompilable C it replaces. A `bool` is admitted for that reason --
        // `true >>> 0` is 0 in the language and nothing here should be the first to
        // decide otherwise -- while `BigInt` is not, and correctly: `push_bitwise`
        // returns before the coercions for one, so a `bigint` arriving here is a
        // real defect rather than a shape this is unsure about.
        if !found.is_scalar() {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "an integer coercion of something that is not a number",
                found: found.clone(),
            });
        }
    }
}

fn check_lengths(func: &Func, problems: &mut Vec<Invalid>) {
    for op in func
        .blocks
        .iter()
        .flat_map(|b| b.ops.iter().map(|v| func.value(*v)))
    {
        let OpKind::Length(of) = &op.kind else {
            continue;
        };
        let found = &func.value(*of).ty;
        if !super::carries_a_length(found)
            && !matches!(func.value(*of).kind, OpKind::StringFragment { .. })
        {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "a length read from a type that keeps none",
                found: found.clone(),
            });
        }
    }
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn check_native_memory(func: &Func, problems: &mut Vec<Invalid>) {
    for op in func
        .blocks
        .iter()
        .flat_map(|b| b.ops.iter().map(|v| func.value(*v)))
    {
        let valid = match &op.kind {
            OpKind::ConstHandle(_) => matches!(
                &op.ty,
                HirType::NativePointer(pointee) if pointee.admits_constant_handle()
            ),
            OpKind::NativeLocal { count } => {
                *count > 0
                    && matches!(&op.ty, HirType::NativePointer(p) if super::layout::native_shape(p, super::native::NativeAbi::BOUND).is_some())
            }
            OpKind::NativeMalloc { bytes } => {
                func.value(*bytes).ty == HirType::NUMBER
                    && matches!(&op.ty, HirType::NativePointer(p) if super::layout::native_shape(p, super::native::NativeAbi::BOUND).is_some())
            }
            OpKind::NativeFree { pointer } => {
                op.ty == HirType::Void
                    && matches!(func.value(*pointer).ty, HirType::NativePointer(_))
            }
            // A layout on the bounding ABI. A backend whose ABI has none
            // (a bit-field record under Win64) refuses it by name.
            OpKind::NativeSizeOf(storage) => {
                op.ty == HirType::NUMBER
                    && super::layout::native_shape(storage, super::native::NativeAbi::BOUND)
                        .is_some()
            }
            _ => true,
        };
        if !valid {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "native storage",
                found: op.ty.clone(),
            });
        }
        // A pointer becomes something else in exactly two places, and nothing
        // else becomes a pointer except the second. `specialize::convert`
        // keeps a scalar-to-scalar cast for a native pointer, which is
        // permissive by construction; this is what makes it a rule instead:
        // the bits of a data pointer are `NativePointerBits`, at `uintptr_t`'s
        // representation; a string lent to C as a view is `NativeStringView`;
        // and a `Convert` with a pointer on one side has one on the other.
        let crossing = match &op.kind {
            OpKind::NativePointerBits { pointer } => {
                let data = matches!(
                    &func.value(*pointer).ty,
                    HirType::NativePointer(pointee)
                        if !matches!(pointee.viewed(), super::native::Pointee::FnPointer(_))
                );
                (!data || op.ty != super::native::Scalar::UIntPtr.representation())
                    .then_some("a pointer's bits, from something other than a data pointer")
            }
            OpKind::NativeStringView { string } => (func.value(*string).ty
                != HirType::Managed(super::ManagedType::String)
                || op.ty != super::native::Encoding::View.c_type().representation())
            .then_some("a string view of something that is not a string"),
            OpKind::Convert(value) => (matches!(func.value(*value).ty, HirType::NativePointer(_))
                != matches!(op.ty, HirType::NativePointer(_)))
            .then_some("a native pointer converted to or from something that is not one"),
            _ => None,
        };
        if let Some(what) = crossing {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: what,
                found: op.ty.clone(),
            });
        }

        let (pointer, index) = match &op.kind {
            OpKind::NativeLoad { pointer, index }
            | OpKind::NativeStore { pointer, index, .. }
            | OpKind::NativeIndexAddress { pointer, index } => (*pointer, Some(*index)),
            OpKind::NativeFieldAddress { pointer, .. } => (*pointer, None),
            _ => continue,
        };
        let found = &func.value(pointer).ty;
        let HirType::NativePointer(element) = found else {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "native memory access",
                found: found.clone(),
            });
            continue;
        };
        let expected = match &op.kind {
            OpKind::NativeLoad { .. } | OpKind::NativeStore { .. } => element.element_type(),
            // An index address normally keeps the pointer's type: `p + i` points
            // at the same kind of thing `p` did. The exception is an array,
            // where it is the *decay* -- `a[i]` is an element, so the result
            // points at the element and not at another array. Same address
            // arithmetic, one fewer level of type.
            OpKind::NativeIndexAddress { .. } => match element.viewed() {
                super::native::Pointee::Opaque(_) => None,
                super::native::Pointee::Array { element, .. }
                | super::native::Pointee::Flexible(element) => {
                    Some(HirType::NativePointer((**element).clone()))
                }
                _ => Some(found.clone()),
            },
            // Through a view as well as a plain pointer, and with the same two
            // reasons to hand back an unaligned one: the record is packed, or
            // it was reached through something that was. And through a `const`
            // view, a `const` one: the member of a `const T *` is only read.
            // Lowering applies all three, so this has to.
            OpKind::NativeFieldAddress { field, .. } => match element.viewed() {
                super::native::Pointee::Record(layout) => {
                    layout.fields.get(*field as usize).map(|f| {
                        let through_packing =
                            matches!(element, super::native::Pointee::Unaligned(_));
                        let slot = if layout.packed || through_packing {
                            super::native::Pointee::Unaligned(Box::new(f.ty.clone()))
                        } else {
                            f.ty.clone()
                        };
                        let slot = if matches!(element, super::native::Pointee::Const(_)) {
                            super::native::Pointee::Const(Box::new(slot))
                        } else {
                            slot
                        };
                        HirType::NativePointer(slot)
                    })
                }
                _ => None,
            },
            _ => None,
        };
        let Some(expected) = expected else {
            problems.push(Invalid::OperandType {
                func: func.name.clone(),
                op: "native memory layout",
                found: found.clone(),
            });
            continue;
        };
        let actual = match op.kind {
            OpKind::NativeStore { value, .. } => &func.value(value).ty,
            _ => &op.ty,
        };
        let mut report = |what, expected, actual: &HirType| {
            if expected != *actual {
                problems.push(Invalid::StoreType {
                    func: func.name.clone(),
                    what,
                    expected,
                    found: actual.clone(),
                });
            }
        };
        report("native memory element", expected, actual);
        if let Some(index) = index {
            report(
                "native memory index",
                HirType::Int {
                    bits: 64,
                    signed: true,
                },
                &func.value(index).ty,
            );
        }
    }
}

/// The values a block actually executes.
///
/// **`Func::values` is every value the function ever defined, not every value
/// it runs.** Dead-code elimination drops a value from its block's `ops` and
/// leaves the definition behind — values are addressed by index, so removing
/// one would renumber the rest — and `emit.rs` says the same thing from the
/// other side: it collects "from the values each block still *executes*, not
/// from every value the function defines".
///
/// So a dead definition is never emitted, and until 2026-09-20 it was still
/// *verified*. Every pass that fixes types walks `block.ops`;
/// `specialize::reconcile_stores` is the one that matters here, and it inserts
/// the conversion a narrowed field needs. A store dropped from its block before
/// that pass ran therefore kept its old type — correctly, nothing runs it —
/// and the verifier reported it:
///
/// ```text
/// invalid HIR: StoreType { func: "module#init", what: "a field",
///   expected: Int { bits: 32, signed: true }, found: Float { bits: 64 } }
/// ```
///
/// **Invalid HIR is the worst outcome available**: `emit-c` writes nothing and
/// exits 0, so seven files of the slice-1 `test/language` population were
/// silently unbuilt over a value no backend would have emitted. Found by
/// tracing `reconcile_stores`, which reported `module#init (0 field sets)`
/// while the dump showed two.
///
/// Narrowing what the verifier looks at is the permissive direction, so it is
/// worth saying exactly how far it goes: an op no block lists is not in the
/// emitted program on any backend. If one ever is, that is a defect in the
/// backend's collection and this is not the check that would find it.
///
/// **Reachability is deliberately not consulted.** An op in an unreachable
/// block is reported as `Unreachable`, which is the finding, and asking
/// `reachable_blocks` here would be a second derivation of it — one that runs
/// *before* the edges have been checked, and therefore indexes a dangling
/// successor. `a_dangling_successor_is_caught` failed with `index out of
/// bounds: the len is 1 but the index is 9` on the first version of this, which
/// is the existing code's own ordering saying so: it calls `reachable_blocks`
/// only after `if !edges_sound { return; }`.
fn executed_values(func: &Func) -> FxHashSet<super::ValueId> {
    func.blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .collect()
}

/// Every arm of an open access, at its own index, against one type.
///
/// Extracted so the arms read as one rule rather than two copies: the read
/// checks against the op's result and the store against the stored value, and
/// that is the only difference between them.
fn check_arms(
    program: &Program,
    arms: &[super::FieldArm],
    what: &'static str,
    against: &HirType,
    report: &mut impl FnMut(&'static str, &HirType, &HirType),
) {
    for arm in arms {
        if let Some(slot) = program
            .layouts
            .iter()
            .find(|layout| layout.types.contains(&arm.ty))
            .and_then(|layout| layout.fields.get(arm.field as usize))
        {
            report(what, &slot.ty, against);
        }
    }
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn check_stores(program: &Program, func: &Func, problems: &mut Vec<Invalid>) {
    let mut report = |what, expected: &HirType, found: &HirType| {
        if !compatible(found, expected) {
            problems.push(Invalid::StoreType {
                func: func.name.clone(),
                what,
                expected: expected.clone(),
                found: found.clone(),
            });
        }
    };
    let executed = executed_values(func);
    for (index, op) in func.values.iter().enumerate() {
        if !executed.contains(&super::ValueId(u32::try_from(index).unwrap_or(u32::MAX))) {
            continue;
        }
        match &op.kind {
            // A read is a slot too. Nothing checked it, and the backend that
            // had to name a type for the load chose the *result's* rather than
            // the element's -- the same confusion that made a write store an
            // `i64` into an array of doubles.
            OpKind::ArrayGet { array, .. } => {
                if let HirType::Managed(super::ManagedType::Array(element)) =
                    &func.values[array.0 as usize].ty
                {
                    report("an array element read", element, &op.ty);
                } else if matches!(
                    func.values[array.0 as usize].ty,
                    HirType::Managed(super::ManagedType::Template)
                ) {
                    report(
                        "a template element read",
                        &HirType::Managed(super::ManagedType::String),
                        &op.ty,
                    );
                }
            }
            OpKind::ArraySet { array, value, .. } => {
                if let HirType::Managed(super::ManagedType::Array(element)) =
                    &func.values[array.0 as usize].ty
                {
                    report(
                        "an array element",
                        element,
                        &func.values[value.0 as usize].ty,
                    );
                } else if matches!(
                    func.values[array.0 as usize].ty,
                    HirType::Managed(super::ManagedType::Template)
                ) {
                    report(
                        "writing an immutable template element",
                        &HirType::Never,
                        &func.values[value.0 as usize].ty,
                    );
                }
            }
            OpKind::GlobalSet { global, value } => {
                if let Some(slot) = program.globals.get(*global as usize) {
                    report("a global", &slot.ty, &func.values[value.0 as usize].ty);
                }
            }
            // **And a field read is a slot too**, for the reason the array
            // read above gives and in the same words -- it was written for
            // arrays and not for fields, so nothing asked whether a load's
            // type is the one the layout holds.
            //
            // What it catches: a value whose type says one class and a layout
            // whose field says another. Generic instantiation produced exactly
            // that on 2026-09-22 -- a copy read `writerState.stream` as
            // `WritableStreamState<Uint8Array>` from a layout whose field is
            // `WritableStreamState<W>` -- and the two structs are
            // prefix-compatible, so `coerce` had nothing to say and the C
            // emitter wrote `v2 = v1->stream` between them. It reached a
            // person as nine lines of `-Wincompatible-pointer-types` from
            // clang, three modules away from the pass that caused it, and
            // would have reached the JVM as a verifier error at class load.
            OpKind::FieldGet { object, field } => {
                if let HirType::Managed(super::ManagedType::Object(ty)) =
                    &func.values[object.0 as usize].ty
                    && let Some(layout) = program
                        .layouts
                        .iter()
                        .find(|layout| layout.types.contains(ty))
                    && let Some(slot) = layout.fields.get(*field as usize)
                {
                    report("a field read", &slot.ty, &op.ty);
                }
            }
            OpKind::FieldSet {
                object,
                field,
                value,
            } => {
                if let HirType::Managed(super::ManagedType::Object(ty)) =
                    &func.values[object.0 as usize].ty
                    && let Some(layout) = program
                        .layouts
                        .iter()
                        .find(|layout| layout.types.contains(ty))
                    && let Some(slot) = layout.fields.get(*field as usize)
                {
                    report("a field", &slot.ty, &func.values[value.0 as usize].ty);
                }
            }
            // **The open ops' contract, and the half of it a machine can hold.**
            //
            // The arms may disagree about *where* the member is -- that is the
            // whole op -- and must agree about *what* it is, or a load reads a
            // `double` out of a slot holding a pointer and nothing refuses. So
            // each arm is checked at its own index against the op's result type
            // (or, for a store, the stored value's), which is `FieldGet`'s rule
            // applied once per arm rather than once per op.
            //
            // The other half -- that the arms *over-approximate* the inhabitants
            // -- is not checkable here: it is a claim about every value that can
            // reach this program point, which is the thing no local rule knows.
            // The no-match abort is what makes a violation of it loud, and the
            // op's doc says so in those words.
            OpKind::OpenFieldGet { arms, .. } => {
                check_arms(program, arms, "an open field read", &op.ty, &mut report);
            }
            OpKind::OpenFieldSet { arms, value, .. } => {
                let stored = func.values[value.0 as usize].ty.clone();
                check_arms(program, arms, "an open field", &stored, &mut report);
            }
            _ => {}
        }
    }
    if let Some(Terminator::Return(Some(value))) = func
        .blocks
        .iter()
        .map(|block| &block.terminator)
        .find(|t| matches!(t, Terminator::Return(Some(_))))
    {
        report(
            "a return",
            &func.return_type,
            &func.values[value.0 as usize].ty,
        );
    }
}

fn verify_func(func: &Func, problems: &mut Vec<Invalid>) {
    check_parameters(func, problems);
    if !func.blocks.is_empty() && !func.entry().params.is_empty() {
        problems.push(Invalid::EntryHasParams {
            func: func.name.clone(),
        });
    }

    // Check every edge before dominance: a dangling target, absent argument or
    // incompatible contribution cannot supply a valid predecessor state.
    let mut edges_sound = true;
    for (at, block) in func.blocks.iter().enumerate() {
        edges_sound &= check_arguments(
            func,
            BlockId(u32::try_from(at).unwrap_or(u32::MAX)),
            block,
            problems,
        );
    }
    if !edges_sound {
        return;
    }

    let reachable = reachable_blocks(func);
    for index in 0..func.blocks.len() {
        let id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        if !reachable.contains(&id) {
            problems.push(Invalid::Unreachable {
                func: func.name.clone(),
                block: id,
            });
            // One report per block. A dead block that also fell through is
            // dead first, and that is the thing to fix.
            continue;
        }
        if matches!(func.blocks[index].terminator, Terminator::FellThrough) {
            problems.push(Invalid::FellThrough {
                func: func.name.clone(),
                block: id,
            });
        }
    }

    check_operands(func, problems);
    check_string_array_writes(func, problems);
    check_string_fragments(func, problems);
    check_region_homes(func, problems);
    check_dominance(func, &reachable, problems);
    super::possibly_undefined::verify(func, &reachable, problems);
}

/// A string-array slot stores a string or its typed null. The generic
/// reference helpers only see a pointer, so their operands must establish
/// what later reads and the array's descriptor assume about that pointer.
fn check_string_array_writes(func: &Func, problems: &mut Vec<Invalid>) {
    let string = HirType::Managed(super::ManagedType::String);
    for op in func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .map(|&value| func.value(value))
    {
        let (array, value, what) = match &op.kind {
            OpKind::ArraySet { array, value, .. } => (*array, *value, "an array element"),
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if matches!(
                name.as_str(),
                "nts_array_push_ref" | "nts_array_unshift_ref"
            ) =>
            {
                let [array, value] = args.as_slice() else {
                    continue;
                };
                (*array, *value, "a reference inserted into an array")
            }
            // The same append, grown in the cohort region it names first.
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if name == "nts_array_push_ref_in" => {
                let [_, array, value] = args.as_slice() else {
                    continue;
                };
                (*array, *value, "a reference inserted into an array")
            }
            _ => continue,
        };
        let found = &func.value(value).ty;
        if matches!(&func.value(array).ty, HirType::Managed(super::ManagedType::Array(element))
            if **element == string)
            && *found != string
        {
            problems.push(Invalid::StoreType {
                func: func.name.clone(),
                what,
                expected: string.clone(),
                found: found.clone(),
            });
        }
    }
}

/// Each allocation that names a region names a cohort's handle, which the
/// dominance check holds to dominate it, and is not framed too; each append
/// that grows in a region grows an array made in that same region. So an
/// allocation's home is its own operand, and nothing allocates in a region
/// that did not name it.
fn check_region_homes(func: &Func, problems: &mut Vec<Invalid>) {
    let handle = |value: ValueId| {
        func.values.get(value.0 as usize).is_some_and(|op| {
            op.ty == HirType::Managed(ManagedType::Region)
                && matches!(&op.kind, OpKind::Call {
                    callee: Callee::External(name), args, ..
                } if name == "nts_region_cohort" && args.is_empty())
        })
    };
    // Across blocks the dominance check holds each named home to dominate
    // its user; within one, it must come first.
    let mut made_in: rustc_hash::FxHashMap<ValueId, usize> = rustc_hash::FxHashMap::default();
    for (at, block) in func.blocks.iter().enumerate() {
        for &value in &block.ops {
            if handle(value) {
                made_in.insert(value, at);
            }
        }
    }
    for (at, block) in func.blocks.iter().enumerate() {
        let mut earlier: FxHashSet<ValueId> = FxHashSet::default();
        for &value in &block.ops {
            let Some(op) = func.values.get(value.0 as usize) else {
                continue;
            };
            let later = super::regions::named_region(&op.kind).is_some_and(|region| {
                made_in.get(&region) == Some(&at) && !earlier.contains(&region)
            });
            let reason = match &op.kind {
                _ if later => Some("the region it names is made after it"),
                OpKind::ObjectNew {
                    frame: true,
                    region: Some(_),
                } => Some("an object is made in its frame or in a region, not both"),
                OpKind::ObjectNew {
                    region: Some(region),
                    ..
                }
                | OpKind::ArrayNew {
                    region: Some(region),
                    ..
                } if !handle(*region) => Some("the region it names is not a cohort's handle"),
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } if super::regions::REGION_APPENDS
                    .iter()
                    .any(|(_, grows_in)| grows_in == name) =>
                {
                    let home =
                        args.get(1)
                            .and_then(|array| match func.values.get(array.0 as usize) {
                                Some(super::Op {
                                    kind:
                                        OpKind::ArrayNew {
                                            region: Some(region),
                                            ..
                                        },
                                    ..
                                }) => Some(*region),
                                _ => None,
                            });
                    match (args.first(), home) {
                        (Some(region), _) if !handle(*region) => {
                            Some("the region it names is not a cohort's handle")
                        }
                        (Some(region), Some(home)) if *region == home => None,
                        _ => Some("it grows an array not made in the region it names"),
                    }
                }
                _ => None,
            };
            if let Some(reason) = reason {
                problems.push(Invalid::RegionHome {
                    func: func.name.clone(),
                    value,
                    reason,
                });
            }
            earlier.insert(value);
        }
    }
}

fn check_string_fragments(func: &Func, problems: &mut Vec<Invalid>) {
    fn reject(func: &Func, value: ValueId, problems: &mut Vec<Invalid>) {
        problems.push(Invalid::EscapingStringFragment {
            func: func.name.clone(),
            value,
        });
    }

    if !func.values.iter().any(|op| {
        matches!(
            op.kind,
            OpKind::StringFragment { .. } | OpKind::ConcatParts(_)
        )
    }) {
        return;
    }
    let mut copies = rustc_hash::FxHashMap::default();
    let mut measured = rustc_hash::FxHashSet::default();
    for &value in func.blocks.iter().flat_map(|block| &block.ops) {
        let Some(op) = func.values.get(value.0 as usize) else {
            continue;
        };
        if let OpKind::StringFragment { input, format } = op.kind {
            copies.entry(value).or_insert(0_u32);
            let valid_input = func
                .values
                .get(input.0 as usize)
                .is_some_and(|input| match format {
                    super::StringFormat::Number => {
                        matches!(input.ty, HirType::Int { .. } | HirType::Float { .. })
                    }
                    super::StringFormat::Int32(digits) => {
                        input.ty
                            == HirType::Int {
                                bits: 32,
                                signed: true,
                            }
                            && (1..=10).contains(&digits.min)
                            && (digits.min..=10).contains(&digits.max)
                    }
                    super::StringFormat::Bool => input.ty == HirType::Bool,
                    super::StringFormat::BigInt => input.ty == HirType::BigInt,
                });
            if op.ty != super::concat::FRAGMENT || !valid_input {
                reject(func, value, problems);
            }
        }
        let string = HirType::Managed(ManagedType::String);
        let copy = matches!(op.kind, OpKind::ConcatParts(_));
        if let OpKind::ConcatParts(parts) = &op.kind
            && (parts.len() < 2 || op.ty != string)
        {
            reject(func, value, problems);
        }
        for operand in operands(&op.kind) {
            let Some(input) = func.values.get(operand.0 as usize) else {
                continue;
            };
            let fragment = matches!(input.kind, OpKind::StringFragment { .. });
            if copy && fragment {
                *copies.entry(operand).or_insert(0) += 1;
            } else if fragment && matches!(op.kind, OpKind::Length(_)) {
                measured.insert(operand);
            } else if fragment || (copy && input.ty != string) {
                reject(func, operand, problems);
            }
        }
    }
    for block in &func.blocks {
        for operand in terminator_operands(&block.terminator) {
            if copies.contains_key(&operand) {
                reject(func, operand, problems);
            }
        }
    }
    for (fragment, count) in copies {
        if count > 1 || (count == 0 && !measured.contains(&fragment)) {
            reject(func, fragment, problems);
        }
    }
}

/// Every scheduled `Param`; `check_dominance` checks the unscheduled ones it
/// reads, so each `Param` read anywhere is checked once per place.
fn check_parameters(func: &Func, problems: &mut Vec<Invalid>) {
    for &value in func.blocks.iter().flat_map(|block| &block.ops) {
        problems.extend(parameter_problem(func, value));
    }
}

/// `value` is a `Param` that names no parameter of `func` at its type.
fn parameter_problem(func: &Func, value: ValueId) -> Option<Invalid> {
    let op = func.values.get(value.0 as usize)?;
    let OpKind::Param(position) = op.kind else {
        return None;
    };
    let expected = func.params.get(position as usize).map(|param| &param.ty);
    (expected != Some(&op.ty)).then(|| Invalid::ParameterType {
        func: func.name.clone(),
        value,
        position,
        expected: expected.cloned(),
        found: op.ty.clone(),
    })
}

/// An operator's operands must be things it can be applied to.
///
/// Only the one rule that has a case behind it: arithmetic, ordering and the
/// bitwise operators cannot read an erased value, because the payload has to be
/// taken out of it first. `Eq` and `Ne` are excluded deliberately -- comparing
/// two erased values is `nts_value_strict_eq`, which is the whole point of
/// carrying a tag -- and `Concat` takes managed strings.
///
/// # A managed operand is not checked here, and could not be
///
/// Measured 2026-09-20. `(new C() as unknown as number) * 2` is accepted by the
/// lowering with **no refusal** and emits C that does not compile:
///
/// ```text
///     error: pointer cannot be cast to type 'double'
///         v3 = (double)v0;
/// ```
///
/// Lowering's own output is already ill-typed --- `mul %0, %1 : f64` where `%0`
/// is `managed<obj#1>` --- so both rules below would fire on it. Neither does,
/// because **`insert_conversions` runs first and repairs it**: a managed value
/// where an `f64` is wanted falls through that function's arms to the blanket
/// `_ => OpKind::Convert(operand)`, and by the time this walk sees the program
/// both operands agree at `f64`. The verifier is then correct about a program
/// that is not the one the lowering produced.
///
/// The comment on that blanket arm reasons about this exact hazard one case
/// over: *"a `Convert` is emitted as a C cast -- `(double)v` on a sixteen-byte
/// struct ... neither of which is C"*. It guards the **erased** boundary and
/// the managed one falls past it.
///
/// **Closed 2026-09-20 by removing the repair rather than adding a rule here.**
/// `insert_conversions` now leaves a managed-where-scalar mismatch standing ---
/// there is nothing to convert *to*, since no cast makes a pointer a number ---
/// and `OperandsDiffer` below reports it against the operator, before any C is
/// written. All four shapes above now report; all four controls still compile;
/// 307 examples produce no invalid HIR.
///
/// What is still owed is the *sentence*. A verifier failure renders as
/// `invalid HIR: OperandsDiffer { .. }`, which is Rust's `Debug` in front of a
/// person --- the defect `representation_word` exists to avoid, one file over.
/// The better answer is a refusal in the lowering, where `coerce` already has
/// the words: *an object where a number is wanted*, which is exactly why
/// `return (new C() as unknown as number)` on its own has always been refused
/// properly. That is a message change rather than a correctness one now.
///
/// The boundary, each arm measured rather than inferred:
///
/// ```text
///     (obj as unknown as number) * 2     bad C
///     (obj as unknown as number) + 1     bad C
///     ({a:1} as unknown as number) * 2   bad C
///     ("x" as unknown as number) * 2     bad C
///     return (obj as unknown as number)  REFUSED, correctly
///     (n as unknown as string)           REFUSED, correctly
///     (v as number) on an `unknown` param   compiles, correct
/// ```
///
/// Pre-existing: a binary built 2026-09-18 emits the same invalid C.
fn check_operands(func: &Func, problems: &mut Vec<Invalid>) {
    let executed = executed_values(func);
    for (index, op) in func.values.iter().enumerate() {
        if !executed.contains(&super::ValueId(u32::try_from(index).unwrap_or(u32::MAX))) {
            continue;
        }
        let OpKind::Binary { op: bin, lhs, rhs } = &op.kind else {
            continue;
        };
        let machine = match bin {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Rem => "%",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::BitAnd => "&",
            BinOp::BitOr => "|",
            BinOp::BitXor => "^",
            BinOp::Shl => "<<",
            BinOp::Shr => ">>",
            BinOp::UShr => ">>>",
            BinOp::Min => "Math.min",
            BinOp::Max => "Math.max",
            // `Eq` and `Ne` read a tag on purpose; `Concat` takes strings.
            BinOp::Eq | BinOp::Ne | BinOp::Concat => "==",
        };
        // **Both operands must agree on a machine width.** A different question
        // from the kind check below, and asked by nothing.
        //
        // Scalars only, and that restriction is the whole of what makes the rule
        // right. The hazard is an instruction that needs equal widths --
        // `icmp eq i64 %a, i128 %b` is not one -- and only a scalar has a width
        // to disagree about. **Two managed references of different `TypeId`s are
        // a pointer comparison and entirely legitimate**: `a === b` between
        // related object types is ordinary code, and `runtime/node` does it in
        // `PriorityQueue#percolateDown`, `MemoryHttpCacheStore#touch` and
        // `querystring`'s `stringify` among others. A first version of this rule
        // asked for type *identity* and reported all of them.
        //
        // A shift's amount is exempt for the same reason it always was: it is a
        // count rather than an operand of the same kind.
        let (left, right) = (
            func.values[lhs.0 as usize].ty.clone(),
            func.values[rhs.0 as usize].ty.clone(),
        );
        // `HirType::is_scalar` is `Bool | Int | Float` and **excludes `BigInt`**,
        // which is the one case this rule exists for -- so it is named here
        // rather than borrowed. `HirType`'s own `may_hold_a_reference` neighbour
        // writes `is_scalar() || ... || matches!(self, Self::BigInt)` for the same
        // reason.
        let has_a_width = |ty: &HirType| ty.is_scalar() || matches!(ty, HirType::BigInt);
        let widths_differ = left != right
            && has_a_width(&left)
            && has_a_width(&right)
            && !matches!(bin, BinOp::Shl | BinOp::Shr | BinOp::UShr);
        if widths_differ {
            problems.push(Invalid::MixedOperands {
                func: func.name.clone(),
                op: machine,
                left,
                right,
            });
        }
        // **`Concat` takes strings**, which the table above has said since it was
        // written and nothing checked. `unerase::narrow_parameters` turned an
        // unerase on a statically dead arm into the identity and handed a
        // `double` to `nts_concat`; `emit-c` exited 0 and `cc` said
        // *"passing 'double' to parameter of incompatible type 'const NtsString
        // *'"*, from `function describe(value: unknown)` called once with a
        // number. Pinned as
        // `outcomes/an-unknown-narrowed-by-typeof-called-with-one-type`.
        //
        // `Eq` and `Ne` keep their exemption for the reason given above: they
        // read a tag on purpose, so an erased operand is the point.
        if matches!(bin, BinOp::Concat) {
            for operand in [lhs, rhs] {
                let found = &func.values[operand.0 as usize].ty;
                if *found != HirType::Managed(super::ManagedType::String) {
                    problems.push(Invalid::OperandType {
                        func: func.name.clone(),
                        op: "a concatenation of something that is not a string",
                        found: found.clone(),
                    });
                }
            }
            continue;
        }
        if matches!(bin, BinOp::Eq | BinOp::Ne) {
            continue;
        }
        for operand in [lhs, rhs] {
            let found = &func.values[operand.0 as usize].ty;
            if *found == HirType::Erased {
                problems.push(Invalid::OperandType {
                    func: func.name.clone(),
                    op: machine,
                    found: found.clone(),
                });
            }
        }
        // And the two operands must agree with *each other*. Nothing checked
        // this, and nothing had to: C picks a type for a mixed-type `+` by its
        // usual arithmetic conversions and says nothing. The second backend had
        // to pick one too, so it grew a copy of C's rules -- which is C's
        // semantics living in a backend that should not know them.
        let (left, right) = (
            &func.values[lhs.0 as usize].ty,
            &func.values[rhs.0 as usize].ty,
        );
        if left != right && *left != HirType::Erased && *right != HirType::Erased {
            problems.push(Invalid::OperandsDiffer {
                func: func.name.clone(),
                op: machine,
                left: left.clone(),
                right: right.clone(),
            });
        }
        // And, for everything that is not a comparison, the result must be that
        // same type. A comparison answers a bool whatever it compared; `a + b`
        // answers what it worked in, and a slot of another width is a
        // conversion somebody has to write.
        if !bin.is_comparison() && op.ty != *left && *left != HirType::Erased {
            problems.push(Invalid::OperandsDiffer {
                func: func.name.clone(),
                op: machine,
                left: left.clone(),
                right: op.ty.clone(),
            });
        }
    }
}

/// Every jump must supply exactly the parameters its target declares, of the
/// types it declares them.
///
/// The count was checked and the types were not, and the difference is what an
/// edge is *for*: a block parameter is where two paths agree about what a name
/// holds, so an edge handing it something of another shape is the two paths
/// disagreeing. It reached the backend as C assigning a `double` to an
/// `NtsValue` -- caught, but by the C compiler, with no source location and
/// nothing naming the join.
pub(super) fn check_edge_arguments(
    func: &Func,
    from: BlockId,
    edge: &'static str,
    target: BlockId,
    args: &[ValueId],
    problems: &mut Vec<Invalid>,
) -> bool {
    let check = EdgeCheck {
        func,
        from,
        edge,
        target,
    };
    check.arguments(
        args.len(),
        |at, problems| check.value_type(args[at], at, "argument", problems),
        problems,
    )
}

/// Check the value contract of one logical outcome edge.
///
/// This relation does not by itself establish operation ownership, placement
/// or dominance. Whole-function verification must establish those before a
/// consumer treats this edge as executable control flow.
#[must_use]
pub fn check_outcome_edge(
    func: &Func,
    from: BlockId,
    operation: ValueId,
    kind: super::outcomes::EdgeKind,
    outcome: &super::outcomes::OutcomeEdge,
    problems: &mut Vec<Invalid>,
) -> bool {
    use super::outcomes::{EdgeKind, OutcomeValue};
    let Some(op) = checked_arena_value(func, from, operation, "outcome operation", problems) else {
        return false;
    };
    let check = EdgeCheck {
        func,
        from,
        edge: kind.label(),
        target: outcome.target,
    };
    check.arguments(
        outcome.args.len(),
        |at, problems| {
            let reason = match outcome.args[at] {
                OutcomeValue::Existing(value) if value == operation => {
                    "the invoked operation is not an existing SSA result"
                }
                OutcomeValue::Existing(value) => {
                    return check.value_type(value, at, "argument", problems);
                }
                OutcomeValue::Result if kind != EdgeKind::Normal => {
                    "the normal result is unavailable on a raised edge"
                }
                OutcomeValue::Result if matches!(op.ty, HirType::Void | HirType::Never) => {
                    "a void or never operation has no normal result"
                }
                OutcomeValue::Result => return Some(&op.ty),
                OutcomeValue::Thrown if kind == EdgeKind::Raised => return Some(&HirType::Erased),
                OutcomeValue::Detail if kind == EdgeKind::Raised => {
                    return Some(&HirType::Managed(ManagedType::String));
                }
                OutcomeValue::Thrown | OutcomeValue::Detail => {
                    "exceptional payload and detail are unavailable on a normal edge"
                }
            };
            problems.push(Invalid::OutcomeValue {
                func: func.name.clone(),
                from,
                operation,
                edge: kind.label(),
                at,
                reason,
            });
            None
        },
        problems,
    )
}

/// The source edge owns the count, checked arena and compatibility authority
/// for ordinary and outcome arguments alike. Valid operands allocate nothing.
struct EdgeCheck<'func> {
    func: &'func Func,
    from: BlockId,
    edge: &'static str,
    target: BlockId,
}

impl<'func> EdgeCheck<'func> {
    fn value_type(
        &self,
        value: ValueId,
        at: usize,
        which: &'static str,
        problems: &mut Vec<Invalid>,
    ) -> Option<&'func HirType> {
        let op = self.func.values.get(value.0 as usize);
        if op.is_none() {
            problems.push(Invalid::EdgeValue {
                func: self.func.name.clone(),
                from: self.from,
                edge: self.edge,
                target: self.target,
                at,
                which,
                value,
            });
        }
        op.map(|op| &op.ty)
    }

    fn arguments(
        &self,
        count: usize,
        mut argument_type: impl FnMut(usize, &mut Vec<Invalid>) -> Option<&'func HirType>,
        problems: &mut Vec<Invalid>,
    ) -> bool {
        let Some(block) = self.func.blocks.get(self.target.0 as usize) else {
            problems.push(Invalid::DanglingSuccessor {
                func: self.func.name.clone(),
                target: self.target,
            });
            return false;
        };
        let expected = block.params.len();
        if count != expected {
            problems.push(Invalid::ArgumentCount {
                func: self.func.name.clone(),
                from: self.from,
                edge: self.edge,
                target: self.target,
                expected,
                found: count,
            });
            return false;
        }
        let before = problems.len();
        for (at, parameter) in block.params.iter().enumerate() {
            let found = argument_type(at, problems);
            let want = self.value_type(*parameter, at, "parameter", problems);
            if let (Some(found), Some(want)) = (found, want)
                && !compatible(found, want)
            {
                problems.push(Invalid::EdgeType {
                    func: self.func.name.clone(),
                    target: self.target,
                    at,
                    expected: want.clone(),
                    found: found.clone(),
                });
            }
        }
        problems.len() == before
    }
}

fn check_arguments(func: &Func, id: BlockId, block: &Block, problems: &mut Vec<Invalid>) -> bool {
    let mut edges_sound = true;
    let mut check = |edge, target: BlockId, args: &[ValueId]| {
        edges_sound &= check_edge_arguments(func, id, edge, target, args, problems);
    };

    match &block.terminator {
        Terminator::Jump { target, args } => check("jump", *target, args),
        Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => {
            check("then", *then_target, then_args);
            check("else", *else_target, else_args);
        }
        Terminator::Return(value) => {
            // `never` is what a function that does not come back returns, and
            // it may carry a value or not -- a `throw` lowers to one either way.
            let found = value.map(|v| func.values[v.0 as usize].ty.clone());
            let agrees = match (&func.return_type, &found) {
                // A function that does not come back may carry a value or not:
                // a `throw` lowers to either shape.
                (HirType::Never, _) => true,
                // A `void` function returns nothing *at all* -- not even a
                // void-typed value, because C cannot spell one in a `return`
                // and the emitter declares no variable to hold it.
                (HirType::Void, carried) => carried.is_none(),
                // Otherwise the same rule a store and a call argument get: two
                // references are two pointers however their types relate, which
                // is what lets a function declared to return a function type
                // return the closure class that implements it.
                (wanted, Some(got)) => compatible(got, wanted),
                (_, None) => false,
            };
            if !agrees {
                problems.push(Invalid::ReturnType {
                    func: func.name.clone(),
                    block: id,
                    expected: func.return_type.clone(),
                    found,
                });
            }
        }
        Terminator::Unreachable | Terminator::FellThrough => {}
    }
    edges_sound
}

pub(super) fn reachable_blocks(func: &Func) -> FxHashSet<BlockId> {
    reachable_blocks_from(func, vec![BlockId(0)])
}

pub(super) fn reachable_blocks_from(func: &Func, mut worklist: Vec<BlockId>) -> FxHashSet<BlockId> {
    let mut seen = FxHashSet::default();
    while let Some(block) = worklist.pop() {
        if !seen.insert(block) {
            continue;
        }
        let block = &func.blocks[block.0 as usize];
        worklist.extend(block.terminator.successors());
        // A terminator is not the only thing that names a block. `Await`
        // carries the handler its promise rejects into -- the one edge into a
        // handler that no `throw` wrote -- and it is a real edge at run time,
        // so a handler reachable only that way is reachable.
        //
        // Found by removing unreachable blocks and deleting one of these. The
        // verifier had the same blind spot and had never reported it, because
        // every handler it had seen was also reachable from a `throw`.
        for value in &block.ops {
            if let OpKind::Await {
                rejects_to: Some(rejection),
                ..
            } = &func.values[value.0 as usize].kind
            {
                worklist.push(rejection.handler);
            }
        }
    }
    seen
}

/// Immediate dominators, by the iterative algorithm.
///
/// `idom[i]` is the immediate dominator of block `i`, or `None` for the entry and
/// for unreachable blocks.
pub(super) fn dominators(func: &Func, reachable: &FxHashSet<BlockId>) -> Vec<Option<BlockId>> {
    dominators_over(func, reachable, &|block: BlockId| {
        func.blocks[block.0 as usize].terminator.successors()
    })
}

/// [`dominators`], with each `await`'s rejection into its handler as an edge
/// from the awaiting block: a handler reached that way is dominated only by
/// what dominates that block, not by what the block's later operations reach.
pub(super) fn dominators_with_rejections(
    func: &Func,
    reachable: &FxHashSet<BlockId>,
) -> Vec<Option<BlockId>> {
    dominators_over(func, reachable, &|block: BlockId| {
        let block = &func.blocks[block.0 as usize];
        let mut targets = block.terminator.successors();
        for value in &block.ops {
            if let OpKind::Await {
                rejects_to: Some(rejection),
                ..
            } = &func.values[value.0 as usize].kind
            {
                targets.push(rejection.handler);
            }
        }
        targets
    })
}

fn dominators_over(
    func: &Func,
    reachable: &FxHashSet<BlockId>,
    successors: &dyn Fn(BlockId) -> Vec<BlockId>,
) -> Vec<Option<BlockId>> {
    let count = func.blocks.len();
    let mut predecessors: Vec<Vec<BlockId>> = vec![Vec::new(); count];
    for index in 0..count {
        let from = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        for target in successors(from) {
            predecessors[target.0 as usize].push(from);
        }
    }

    // Reverse postorder makes the fixpoint converge in few passes: a block is
    // visited after the predecessors that can reach it, except across back edges.
    let order = {
        let mut order = Vec::new();
        let mut seen = FxHashSet::default();
        postorder_over(BlockId(0), successors, &mut seen, &mut order);
        order.reverse();
        order
    };
    let mut position = vec![usize::MAX; count];
    for (rank, block) in order.iter().enumerate() {
        position[block.0 as usize] = rank;
    }

    let mut idom: Vec<Option<BlockId>> = vec![None; count];
    idom[0] = Some(BlockId(0));
    let mut changed = true;
    while changed {
        changed = false;
        for &block in order.iter().skip(1) {
            let mut new_idom = None;
            for &pred in &predecessors[block.0 as usize] {
                if idom[pred.0 as usize].is_none() {
                    continue;
                }
                new_idom = Some(match new_idom {
                    None => pred,
                    Some(current) => intersect(pred, current, &idom, &position),
                });
            }
            if new_idom.is_some() && idom[block.0 as usize] != new_idom {
                idom[block.0 as usize] = new_idom;
                changed = true;
            }
        }
    }

    idom[0] = None;
    for (index, entry) in idom.iter_mut().enumerate() {
        if !reachable.contains(&BlockId(u32::try_from(index).unwrap_or(u32::MAX))) {
            *entry = None;
        }
    }
    idom
}

fn intersect(
    mut a: BlockId,
    mut b: BlockId,
    idom: &[Option<BlockId>],
    position: &[usize],
) -> BlockId {
    while a != b {
        while position[a.0 as usize] > position[b.0 as usize] {
            match idom[a.0 as usize] {
                Some(next) if next != a => a = next,
                _ => return b,
            }
        }
        while position[b.0 as usize] > position[a.0 as usize] {
            match idom[b.0 as usize] {
                Some(next) if next != b => b = next,
                _ => return a,
            }
        }
    }
    a
}

pub(super) fn reverse_postorder(func: &Func) -> Vec<BlockId> {
    let mut order = Vec::new();
    let mut seen = FxHashSet::default();
    postorder(func, BlockId(0), &mut seen, &mut order);
    order.reverse();
    order
}

fn postorder_over(
    block: BlockId,
    successors: &dyn Fn(BlockId) -> Vec<BlockId>,
    seen: &mut FxHashSet<BlockId>,
    order: &mut Vec<BlockId>,
) {
    if !seen.insert(block) {
        return;
    }
    for target in successors(block) {
        postorder_over(target, successors, seen, order);
    }
    order.push(block);
}

fn postorder(func: &Func, block: BlockId, seen: &mut FxHashSet<BlockId>, order: &mut Vec<BlockId>) {
    if !seen.insert(block) {
        return;
    }
    for target in func.blocks[block.0 as usize].terminator.successors() {
        postorder(func, target, seen, order);
    }
    order.push(block);
}

/// Every use of a value must be dominated by its definition.
fn check_dominance(func: &Func, reachable: &FxHashSet<BlockId>, problems: &mut Vec<Invalid>) {
    let idom = dominators(func, reachable);

    // Which block defines each value.
    let mut defined_in = vec![None; func.values.len()];
    for (index, block) in func.blocks.iter().enumerate() {
        let id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        for value in block.params.iter().chain(&block.ops) {
            defined_in[value.0 as usize] = Some(id);
        }
    }

    let dominates = |definer: BlockId, user: BlockId| {
        let mut current = Some(user);
        while let Some(block) = current {
            if block == definer {
                return true;
            }
            current = idom[block.0 as usize];
        }
        false
    };

    let report = |value: ValueId,
                  used_in: BlockId,
                  used_by: Option<ValueId>,
                  problems: &mut Vec<Invalid>| {
        let Some(definer) = defined_in[value.0 as usize] else {
            // The entry defines a parameter no block lists, if it is one.
            if matches!(func.values[value.0 as usize].kind, OpKind::Param(_)) {
                problems.extend(parameter_problem(func, value));
            } else {
                problems.push(Invalid::Undefined {
                    func: func.name.clone(),
                    value,
                    used_in,
                    used_by,
                });
            }
            return;
        };
        if !dominates(definer, used_in) {
            problems.push(Invalid::NotDominated {
                func: func.name.clone(),
                value,
                used_in,
            });
        }
    };

    for (index, block) in func.blocks.iter().enumerate() {
        let id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        if !reachable.contains(&id) {
            continue;
        }

        for value in &block.ops {
            for operand in operands(&func.values[value.0 as usize].kind) {
                report(operand, id, Some(*value), problems);
            }
        }

        // A terminator's operands are used in *this* block, including the
        // arguments it passes onward — they are evaluated here, not there.
        for operand in terminator_operands(&block.terminator) {
            report(operand, id, None, problems);
        }
    }
}

/// The values an operation reads, in a new list allocated once at its length.
pub(crate) fn operands(kind: &OpKind) -> Vec<ValueId> {
    reads(kind).to_vec()
}

/// The values one operation reads, as their shape: none, one, two or three
/// of its fields, a list it carries, or a validation's check. Nothing is
/// allocated, so a pass that asks it of every op -- or of every op for each
/// array it is asked about, as `allocated_length_is_exact` does -- pays no
/// list per question. [`operands`] is this in a new list.
///
/// A list allocated per question was about four fifths of what two programs
/// took to compile: jetstream-flight-planner, through scalar replacement's
/// search over its module initializer's objects, and
/// jetstream-stanford-crypto-aes, through the length fold's over its arrays.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Reads<'a> {
    None,
    One(ValueId),
    Two(ValueId, ValueId),
    Three(ValueId, ValueId, ValueId),
    /// A call's arguments.
    List(&'a [ValueId]),
    /// An `await`'s promise, then every argument its rejection edge owes its
    /// handler.
    Then(ValueId, &'a [ValueId]),
    /// A validation's check, which lists its own values.
    Check(&'a super::validation::Check),
}

impl Reads<'_> {
    /// Each value, in order.
    pub(crate) fn each(self, mut visit: impl FnMut(ValueId)) {
        match self {
            Self::None => {}
            Self::One(a) => visit(a),
            Self::Two(a, b) => {
                visit(a);
                visit(b);
            }
            Self::Three(a, b, c) => {
                visit(a);
                visit(b);
                visit(c);
            }
            Self::List(list) => list.iter().copied().for_each(visit),
            Self::Then(first, list) => {
                visit(first);
                list.iter().copied().for_each(visit);
            }
            Self::Check(check) => check.visit_values(visit),
        }
    }

    /// Whether `value` is one of them.
    pub(crate) fn contains(self, value: ValueId) -> bool {
        match self {
            Self::None => false,
            Self::One(a) => a == value,
            Self::Two(a, b) => a == value || b == value,
            Self::Three(a, b, c) => a == value || b == value || c == value,
            Self::List(list) => list.contains(&value),
            Self::Then(first, list) => first == value || list.contains(&value),
            Self::Check(check) => {
                let mut found = false;
                check.visit_values(|read| found |= read == value);
                found
            }
        }
    }

    /// In a new list, allocated once at its length.
    pub(crate) fn to_vec(self) -> Vec<ValueId> {
        match self {
            Self::None => Vec::new(),
            Self::One(a) => vec![a],
            Self::Two(a, b) => vec![a, b],
            Self::Three(a, b, c) => vec![a, b, c],
            Self::List(list) => list.to_vec(),
            Self::Then(first, list) => {
                let mut read = Vec::with_capacity(1 + list.len());
                read.push(first);
                read.extend_from_slice(list);
                read
            }
            Self::Check(check) => {
                let mut read = Vec::new();
                check.visit_values(|value| read.push(value));
                read
            }
        }
    }
}

fn reads_call_or_continuation(kind: &OpKind) -> Reads<'_> {
    match kind {
        OpKind::Call { args, .. } => Reads::List(args),
        // Every argument the rejection edge owes its handler is read here,
        // which is what keeps them live to this point. Without it the values
        // were dead at the `await` and `rc` released them before the handler
        // could be given them.
        OpKind::Await {
            promise,
            rejects_to,
        } => Reads::Then(
            *promise,
            rejects_to
                .as_ref()
                .map_or(&[][..], |rejection| rejection.args.as_slice()),
        ),
        OpKind::Yield { value } => value.map_or(Reads::None, Reads::One),
        OpKind::Suspend { promise, frame, .. } => {
            promise.map_or(Reads::One(*frame), |promise| Reads::Two(promise, *frame))
        }
        OpKind::PromiseSubscribe {
            promise, reaction, ..
        } => Reads::Two(*promise, *reaction),
        _ => unreachable!("reads_call_or_continuation requires a call or continuation operation"),
    }
}

fn reads_indexed_memory(kind: &OpKind) -> Reads<'_> {
    match kind {
        OpKind::NativeIndexAddress {
            pointer: array,
            index,
        }
        | OpKind::NativeLoad {
            pointer: array,
            index,
        }
        | OpKind::ArrayGet { array, index, .. }
        | OpKind::RecordSlot { array, index, .. }
        | OpKind::IndexPresent { array, index } => Reads::Two(*array, *index),
        OpKind::NativeStore {
            pointer: array,
            index,
            value,
        }
        | OpKind::ArraySet {
            array,
            index,
            value,
            ..
        } => Reads::Three(*array, *index, *value),
        OpKind::RecordField {
            array,
            slot,
            stored,
            ..
        } => stored.map_or(Reads::Two(*array, *slot), |value| {
            Reads::Three(*array, *slot, value)
        }),
        _ => unreachable!("reads_indexed_memory requires an indexed operation"),
    }
}

/// The values an operation reads: the one definition of them, which
/// [`operands`] and every pass asking of an op's operands read.
pub(crate) fn reads(kind: &OpKind) -> Reads<'_> {
    match kind {
        OpKind::Call { .. }
        | OpKind::Await { .. }
        | OpKind::Yield { .. }
        | OpKind::Suspend { .. }
        | OpKind::PromiseSubscribe { .. } => reads_call_or_continuation(kind),
        OpKind::ArrayGet { .. }
        | OpKind::ArraySet { .. }
        | OpKind::IndexPresent { .. }
        | OpKind::RecordSlot { .. }
        | OpKind::RecordField { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeLoad { .. }
        | OpKind::NativeStore { .. } => reads_indexed_memory(kind),
        OpKind::Validation(witness) => Reads::Check(&witness.check),
        OpKind::Optional { defined, payload } => Reads::Two(*defined, *payload),
        OpKind::Erase { value, .. }
        | OpKind::TagOf { value }
        | OpKind::Unerase { value, .. }
        | OpKind::InstanceOf { value, .. }
        | OpKind::ViewOfClass { view: value, .. }
        | OpKind::SharedFieldGet { value, .. }
        | OpKind::OpenFieldGet { object: value, .. }
        | OpKind::OptionalDefined(value)
        | OpKind::OptionalPayload(value)
        | OpKind::GlobalSet { value, .. } => Reads::One(*value),
        // A receiver and a stored value, or a copy's two ends: two operands and
        // nothing else, whatever the fields are called.
        OpKind::OpenFieldSet {
            object: first,
            value: second,
            ..
        }
        | OpKind::NativeCopy {
            destination: first,
            source: second,
        } => Reads::Two(*first, *second),
        OpKind::CellReady { cell, .. } => Reads::One(*cell),
        OpKind::Param(_)
        | OpKind::BlockParam(_)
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
        | OpKind::GlobalGet(_)
        | OpKind::NativeLocal { .. }
        | OpKind::NativeSizeOf(_)
        | OpKind::ObjcClass { .. }
        | OpKind::ObjcSelector { .. }
        | OpKind::DelegateInvoke { .. } => Reads::None,
        // The cohort's handle is a use like any other: the site reads it, so
        // it is defined there and alive (`regions::place_cohorts`).
        OpKind::ObjectNew { region, .. } => region.map_or(Reads::None, Reads::One),
        OpKind::StringUnitAt { string, index, .. } => Reads::Two(*string, *index),
        OpKind::Binary { lhs, rhs, .. } => Reads::Two(*lhs, *rhs),
        // A view's string is an operand like a converted value's, and for the
        // same reason it matters: the view holds no count, so it leans on what
        // it reads (`rc`'s `Leaning`), and the string outlives its last read.
        OpKind::Unary { operand, .. }
        | OpKind::Convert(operand)
        | OpKind::NativeStringView { string: operand }
        | OpKind::FieldView { value: operand, .. } => Reads::One(*operand),
        OpKind::StringFragment { input, .. } => Reads::One(*input),
        OpKind::ConcatParts(parts) => Reads::List(parts),
        OpKind::ArrayNew { length, region, .. } => {
            region.map_or(Reads::One(*length), |region| Reads::Two(*length, region))
        }
        OpKind::Length(array) | OpKind::Retain(array) | OpKind::Release(array) => {
            Reads::One(*array)
        }
        OpKind::FieldGet { object, .. } => Reads::One(*object),
        OpKind::FieldSet { object, value, .. } => Reads::Two(*object, *value),
        OpKind::NativeBridge { closure, .. } => Reads::One(*closure),
        OpKind::NativeBlock {
            invoke, context, ..
        } => Reads::Two(*invoke, *context),
        OpKind::NativeMalloc { bytes } => Reads::One(*bytes),
        OpKind::NativeFieldAddress { pointer, .. }
        | OpKind::NativeBitLoad { pointer, .. }
        | OpKind::NativeFree { pointer }
        | OpKind::NativePointerBits { pointer } => Reads::One(*pointer),
        OpKind::NativeBitStore { pointer, value, .. } => Reads::Two(*pointer, *value),
        OpKind::KeyIndex { key, .. } => Reads::One(*key),
        OpKind::Return(value) => value.map_or(Reads::None, Reads::One),
    }
}

pub(crate) fn terminator_operands(terminator: &Terminator) -> Vec<ValueId> {
    match terminator {
        Terminator::Return(value) => value.iter().copied().collect(),
        Terminator::Jump { args, .. } => args.clone(),
        Terminator::Branch {
            cond,
            then_args,
            else_args,
            ..
        } => {
            let mut all = vec![*cond];
            all.extend(then_args);
            all.extend(else_args);
            all
        }
        Terminator::Unreachable | Terminator::FellThrough => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{HirType, Op, Param};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    fn origin() -> Origin {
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

    fn block(params: Vec<ValueId>, ops: Vec<ValueId>, terminator: Terminator) -> Block {
        Block {
            params,
            ops,
            terminator,
        }
    }

    fn func(values: Vec<Op>, blocks: Vec<Block>) -> Program {
        let params = values
            .iter()
            .filter_map(|op| match op.kind {
                OpKind::Param(at) => Some((
                    at,
                    Param {
                        name: format!("arg{at}"),
                        ty: op.ty.clone(),
                        origin: op.origin.clone(),
                        shape: super::super::ParamShape::Ordinary,
                        known: super::super::facts::Facts::TOP,
                        written: None,
                    },
                )),
                _ => None,
            })
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_values()
            .collect();
        Program {
            layouts: Vec::new(),
            globals: Vec::new(),
            funcs: vec![Func {
                name: "f".to_owned(),
                params,
                return_type: HirType::Float { bits: 64 },
                values,
                blocks,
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
            }],
            ..Program::default()
        }
    }

    fn optional_fixture() -> Program {
        let optional = HirType::PossiblyUndefined(Box::new(HirType::NUMBER));
        let value = |kind, ty| {
            let mut value = op(kind);
            value.ty = ty;
            value
        };
        func(
            vec![
                value(OpKind::Param(0), optional),
                value(OpKind::OptionalDefined(ValueId(0)), HirType::Bool),
                value(OpKind::OptionalPayload(ValueId(0)), HirType::NUMBER),
                value(OpKind::ConstFloat(9.0), HirType::NUMBER),
            ],
            vec![
                block(
                    vec![],
                    vec![ValueId(0), ValueId(1)],
                    Terminator::Branch {
                        cond: ValueId(1),
                        then_target: BlockId(1),
                        then_args: vec![],
                        else_target: BlockId(2),
                        else_args: vec![],
                    },
                ),
                block(
                    vec![],
                    vec![ValueId(2)],
                    Terminator::Return(Some(ValueId(2))),
                ),
                block(
                    vec![],
                    vec![ValueId(3)],
                    Terminator::Return(Some(ValueId(3))),
                ),
            ],
        )
    }

    /// A pass reads an op's operands one of three ways -- each in turn,
    /// whether one value is among them, or as a list -- and the three must
    /// agree, in order.
    #[test]
    fn the_three_readings_of_an_ops_operands_agree() {
        let kinds = [
            OpKind::ConstNull,
            OpKind::Return(Some(ValueId(4))),
            OpKind::FieldSet {
                object: ValueId(1),
                field: 0,
                value: ValueId(2),
            },
            OpKind::NativeStore {
                pointer: ValueId(1),
                index: ValueId(2),
                value: ValueId(3),
            },
            OpKind::Call {
                callee: Callee::External("f".to_owned()),
                args: vec![ValueId(3), ValueId(1), ValueId(2)],
                frame: None,
            },
        ];
        for kind in &kinds {
            let mut each = Vec::new();
            reads(kind).each(|value| each.push(value));
            assert_eq!(reads(kind).to_vec(), each);
            assert_eq!(operands(kind), each);
            for value in (0..6u32).map(ValueId) {
                assert_eq!(reads(kind).contains(value), each.contains(&value));
            }
        }
        assert_eq!(operands(&kinds[4]), [ValueId(3), ValueId(1), ValueId(2)]);
    }

    /// A cohort's handle, an array and an object made in it, and an append
    /// that grows the array there: `%0` the handle, `%2` the array, `%3` the
    /// append, `%4` the object, `%5` a second handle.
    fn region_fixture() -> Program {
        let value = |kind, ty| {
            let mut value = op(kind);
            value.ty = ty;
            value
        };
        let region = HirType::Managed(ManagedType::Region);
        let array = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        let cohort = || OpKind::Call {
            callee: Callee::External("nts_region_cohort".to_owned()),
            args: Vec::new(),
            frame: None,
        };
        func(
            vec![
                value(cohort(), region.clone()),
                value(OpKind::ConstFloat(0.0), HirType::NUMBER),
                value(
                    OpKind::ArrayNew {
                        length: ValueId(1),
                        fill: crate::hir::ArrayFill::Holes,
                        region: Some(ValueId(0)),
                    },
                    array,
                ),
                value(
                    OpKind::Call {
                        callee: Callee::External("nts_array_push_in".to_owned()),
                        args: vec![ValueId(0), ValueId(2), ValueId(1)],
                        frame: None,
                    },
                    HirType::NUMBER,
                ),
                value(
                    OpKind::ObjectNew {
                        frame: false,
                        region: Some(ValueId(0)),
                    },
                    HirType::Erased,
                ),
                value(cohort(), region),
            ],
            vec![block(
                vec![],
                (0..6).map(ValueId).collect(),
                Terminator::Return(Some(ValueId(3))),
            )],
        )
    }

    fn region_home(program: &Program, at: u32) -> bool {
        verify(program).is_err_and(|problems| {
            problems.iter().any(|problem| {
                matches!(problem, Invalid::RegionHome { value, .. } if *value == ValueId(at))
            })
        })
    }

    #[test]
    fn a_region_home_is_its_cohorts_handle() {
        let control = region_fixture();
        assert!(
            !region_home(&control, 2) && !region_home(&control, 3) && !region_home(&control, 4)
        );
        // A handle by its type alone is not a cohort's.
        let mut forged = control.clone();
        forged.funcs[0].values[0].kind = OpKind::ConstNull;
        assert!(region_home(&forged, 2) && region_home(&forged, 3) && region_home(&forged, 4));
        // Nor is a cohort call of another type.
        let mut untyped = control.clone();
        untyped.funcs[0].values[0].ty = HirType::Erased;
        assert!(region_home(&untyped, 2) && region_home(&untyped, 4));
    }

    #[test]
    fn a_region_home_dominates_what_it_makes() {
        let mut late = region_fixture();
        late.funcs[0].blocks[0].ops = [1, 0, 2, 3, 4, 5].map(ValueId).to_vec();
        assert_eq!(
            verify(&late),
            Ok(()),
            "the order is sound: the handle comes first"
        );
        late.funcs[0].blocks[0].ops = [1, 2, 0, 3, 4, 5].map(ValueId).to_vec();
        assert!(
            region_home(&late, 2),
            "the array names a handle made after it"
        );
        assert!(!region_home(&late, 3) && !region_home(&late, 4));
        // In a block the handle's does not dominate.
        let mut apart = region_fixture();
        apart.funcs[0].values[1] = {
            let mut cond = op(OpKind::ConstBool(true));
            cond.ty = HirType::Bool;
            cond
        };
        apart.funcs[0].values.push(op(OpKind::ConstFloat(0.0)));
        if let OpKind::ArrayNew { length, .. } = &mut apart.funcs[0].values[2].kind {
            *length = ValueId(6);
        }
        if let OpKind::Call { args, .. } = &mut apart.funcs[0].values[3].kind {
            args[2] = ValueId(6);
        }
        let jump = || Terminator::Jump {
            target: BlockId(3),
            args: vec![],
        };
        apart.funcs[0].blocks = vec![
            block(
                vec![],
                vec![ValueId(1), ValueId(6)],
                Terminator::Branch {
                    cond: ValueId(1),
                    then_target: BlockId(1),
                    then_args: vec![],
                    else_target: BlockId(2),
                    else_args: vec![],
                },
            ),
            block(vec![], vec![ValueId(0), ValueId(5)], jump()),
            block(vec![], vec![], jump()),
            block(
                vec![],
                vec![ValueId(2), ValueId(3), ValueId(4)],
                Terminator::Return(Some(ValueId(3))),
            ),
        ];
        let found = verify(&apart).expect_err("the array names a handle one path skips");
        assert!(
            found.iter().any(|problem| matches!(
                problem,
                Invalid::NotDominated {
                    value: ValueId(0),
                    ..
                }
            )),
            "{found:?}"
        );
    }

    #[test]
    fn an_object_is_framed_or_in_a_region_not_both() {
        let mut both = region_fixture();
        both.funcs[0].values[4].kind = OpKind::ObjectNew {
            frame: true,
            region: Some(ValueId(0)),
        };
        assert!(region_home(&both, 4));
    }

    #[test]
    fn a_region_append_grows_only_an_array_made_in_that_region() {
        let control = region_fixture();
        assert_eq!(verify(&control), Ok(()));
        // Another cohort's handle.
        let mut other = control.clone();
        if let OpKind::Call { args, .. } = &mut other.funcs[0].values[3].kind {
            args[0] = ValueId(5);
        }
        assert!(region_home(&other, 3));
        // An array made on the heap.
        let mut heap = control.clone();
        heap.funcs[0].values[2].kind = OpKind::ArrayNew {
            length: ValueId(1),
            fill: crate::hir::ArrayFill::Holes,
            region: None,
        };
        assert!(region_home(&heap, 3));
        // An array named through anything but its allocation.
        let mut copied = control;
        if let OpKind::Call { args, .. } = &mut copied.funcs[0].values[3].kind {
            args[1] = ValueId(4);
        }
        assert!(region_home(&copied, 3));
    }

    #[test]
    fn a_foreign_call_needs_the_projected_payload_not_the_optional_carrier() {
        let mut control = optional_fixture();
        let mut call = op(OpKind::Call {
            callee: Callee::External("foreign_number".to_owned()),
            args: vec![ValueId(2)],
            frame: None,
        });
        call.ty = HirType::NUMBER;
        control.funcs[0].values.push(call);
        control.funcs[0].blocks[1].ops.push(ValueId(4));
        control.funcs[0].blocks[1].terminator = Terminator::Return(Some(ValueId(4)));
        assert_eq!(verify(&control), Ok(()));
        let mut subject = control.clone();
        if let OpKind::Call { args, .. } = &mut subject.funcs[0].values[4].kind {
            args[0] = ValueId(0);
        }
        assert!(
            verify(&subject)
                .expect_err("the ABI cannot silently drop presence")
                .iter()
                .any(|problem| matches!(
                    problem,
                    Invalid::OptionalValue {
                        value: ValueId(4),
                        ..
                    }
                ))
        );
        let mut result = control;
        result.funcs[0].values[4].ty = HirType::PossiblyUndefined(Box::new(HirType::NUMBER));
        assert!(
            verify(&result)
                .expect_err("the foreign return has no coupled ABI declaration")
                .iter()
                .any(|problem| matches!(
                    problem,
                    Invalid::OptionalValue {
                        value: ValueId(4),
                        ..
                    }
                ))
        );
    }

    fn optional_store_receiver(array: bool) -> Program {
        use crate::hir::{Field, Layout, ManagedType};
        use nts_semantic_schema::TypeId;
        let payload = if array {
            HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)))
        } else {
            HirType::Managed(ManagedType::Object(TypeId(1)))
        };
        let mut maybe = op(OpKind::Param(0));
        maybe.ty = HirType::PossiblyUndefined(Box::new(payload.clone()));
        let mut receiver = op(OpKind::Param(1));
        receiver.ty = payload;
        let mut store = op(if array {
            OpKind::ArraySet {
                array: ValueId(0),
                index: ValueId(2),
                value: ValueId(3),
                checked: true,
            }
        } else {
            OpKind::FieldSet {
                object: ValueId(0),
                field: 0,
                value: ValueId(3),
            }
        });
        store.ty = HirType::Void;
        let mut program = func(
            vec![
                maybe,
                receiver,
                op(OpKind::ConstFloat(0.0)),
                op(OpKind::ConstFloat(7.0)),
                store,
            ],
            vec![block(
                vec![],
                (0..5).map(ValueId).collect(),
                Terminator::Return(Some(ValueId(3))),
            )],
        );
        if !array {
            program.layouts.push(Layout {
                types: vec![TypeId(1)],
                name: "OptionalReceiver".into(),
                fields: vec![Field {
                    name: "value".to_owned().into(),
                    ty: HirType::NUMBER,
                    written: None,
                    declared_by: None,
                    readonly: false,
                }],
                methods: std::collections::BTreeMap::new(),
                interfaces: vec![],
                base: None,
            });
        }
        program
    }
    #[test]
    fn a_store_preserves_its_value_but_cannot_discard_the_receivers_presence() {
        for array in [false, true] {
            let subject = optional_store_receiver(array);
            assert!(
                verify(&subject)
                    .expect_err("the receiver must first be projected")
                    .iter()
                    .any(|problem| matches!(
                        problem,
                        Invalid::OptionalValue {
                            value: ValueId(4),
                            ..
                        }
                    ))
            );
            let mut control = subject;
            match &mut control.funcs[0].values[4].kind {
                OpKind::ArraySet { array, .. } => *array = ValueId(1),
                OpKind::FieldSet { object, .. } => *object = ValueId(1),
                _ => unreachable!(),
            }
            assert_eq!(verify(&control), Ok(()));
        }
    }
    #[test]
    fn an_optional_array_index_cannot_be_mistaken_for_the_stored_value() {
        let mut subject = optional_store_receiver(true);
        let number = HirType::PossiblyUndefined(Box::new(HirType::NUMBER));
        subject.funcs[0].params[0].ty = number.clone();
        subject.funcs[0].values[0].ty = number;
        subject.funcs[0].values[4].kind = OpKind::ArraySet {
            array: ValueId(1),
            index: ValueId(0),
            value: ValueId(3),
            checked: true,
        };
        assert!(
            verify(&subject)
                .expect_err("the index must first be projected")
                .iter()
                .any(|problem| matches!(
                    problem,
                    Invalid::OptionalValue {
                        value: ValueId(4),
                        ..
                    }
                ))
        );
        if let OpKind::ArraySet { index, .. } = &mut subject.funcs[0].values[4].kind {
            *index = ValueId(2);
        }
        assert_eq!(verify(&subject), Ok(()));
    }

    #[test]
    fn virtual_results_cannot_invent_or_discard_optional_definedness() {
        use crate::hir::{Layout, ManagedType};
        use nts_semantic_schema::TypeId;
        let object = HirType::Managed(ManagedType::Object(TypeId(1)));
        let mut receiver = op(OpKind::Param(0));
        receiver.ty = object;
        let mut call = op(OpKind::Call {
            callee: Callee::Virtual {
                slot: 0,
                declared: "target".into(),
            },
            args: vec![ValueId(0)],
            frame: None,
        });
        call.ty = HirType::NUMBER;
        let mut control = func(
            vec![receiver.clone(), call],
            vec![block(
                vec![],
                vec![ValueId(0), ValueId(1)],
                Terminator::Return(Some(ValueId(1))),
            )],
        );
        let target = func(
            vec![receiver, op(OpKind::ConstFloat(7.0))],
            vec![block(
                vec![],
                vec![ValueId(0), ValueId(1)],
                Terminator::Return(Some(ValueId(1))),
            )],
        );
        let mut target = target.funcs.into_iter().next().expect("target function");
        target.name = "target".into();
        control.funcs.push(target);
        control.layouts.push(Layout {
            types: vec![TypeId(1)],
            name: "VirtualOptional".into(),
            fields: vec![],
            methods: [(0, "target".into())].into(),
            interfaces: vec![],
            base: None,
        });
        assert_eq!(verify(&control), Ok(()));
        let pair = HirType::PossiblyUndefined(Box::new(HirType::NUMBER));
        let mut subject = control.clone();
        subject.funcs[0].return_type = pair.clone();
        subject.funcs[0].values[1].ty = pair;
        assert!(
            verify(&subject)
                .expect_err("virtual dispatch must not invent definedness")
                .iter()
                .any(|problem| matches!(problem, Invalid::CallResultType { .. }))
        );
    }

    #[test]
    fn an_optional_payload_needs_the_same_values_defined_edge() {
        let program = optional_fixture();
        assert_eq!(verify(&program), Ok(()));
        let mut missing_test = program.clone();
        missing_test.funcs[0].values[1].kind = OpKind::ConstBool(true);
        assert!(
            verify(&missing_test)
                .expect_err("a true constant is not the optional test")
                .iter()
                .any(|invalid| matches!(
                    invalid,
                    Invalid::OptionalValue {
                        value: ValueId(2),
                        ..
                    }
                ))
        );
        let mut false_edge = program;
        false_edge.funcs[0].blocks[1].ops = vec![ValueId(3)];
        false_edge.funcs[0].blocks[1].terminator = Terminator::Return(Some(ValueId(3)));
        false_edge.funcs[0].blocks[2].ops = vec![ValueId(2)];
        false_edge.funcs[0].blocks[2].terminator = Terminator::Return(Some(ValueId(2)));
        assert!(
            verify(&false_edge)
                .expect_err("false is undefined")
                .iter()
                .any(|invalid| matches!(
                    invalid,
                    Invalid::OptionalValue {
                        value: ValueId(2),
                        ..
                    }
                ))
        );
    }

    #[test]
    fn one_optional_test_does_not_prove_another_values_payload() {
        let mut program = optional_fixture();
        let body = &mut program.funcs[0];
        let mut second = body.params[0].clone();
        second.name = "other".to_owned();
        body.params.push(second);
        let mut parameter = body.values[0].clone();
        parameter.kind = OpKind::Param(1);
        body.values.push(parameter);
        body.blocks[0].ops.insert(0, ValueId(4));
        body.values[2].kind = OpKind::OptionalPayload(ValueId(4));
        assert!(
            verify(&program)
                .expect_err("different logical values")
                .iter()
                .any(|invalid| matches!(
                    invalid,
                    Invalid::OptionalValue {
                        value: ValueId(2),
                        ..
                    }
                ))
        );
    }

    #[test]
    fn an_optional_cannot_lose_definedness_at_an_ordinary_conversion_or_return() {
        let mut program = optional_fixture();
        program.funcs[0].values[2].kind = OpKind::Convert(ValueId(0));
        assert!(
            verify(&program)
                .expect_err("ordinary conversion cannot discard presence")
                .iter()
                .any(|invalid| matches!(
                    invalid,
                    Invalid::OptionalValue {
                        value: ValueId(2),
                        ..
                    }
                ))
        );
        let mut program = optional_fixture();
        program.funcs[0].return_type = program.funcs[0].params[0].ty.clone();
        assert!(
            verify(&program)
                .expect_err("both return components are required")
                .iter()
                .any(|invalid| matches!(invalid, Invalid::ReturnType { .. }))
        );
    }

    #[test]
    fn a_rejoined_false_edge_does_not_prove_definedness() {
        let mut program = optional_fixture();
        program.funcs[0].blocks[2].ops.clear();
        program.funcs[0].blocks[2].terminator = Terminator::Jump {
            target: BlockId(1),
            args: vec![],
        };
        assert!(
            verify(&program)
                .expect_err("undefined can reach the payload block")
                .iter()
                .any(|invalid| matches!(
                    invalid,
                    Invalid::OptionalValue {
                        value: ValueId(2),
                        ..
                    }
                ))
        );
    }

    #[test]
    fn an_optional_reference_is_not_an_ordinary_pointer_at_a_typed_boundary() {
        let reference = HirType::Managed(crate::hir::ManagedType::String);
        let optional = HirType::PossiblyUndefined(Box::new(reference.clone()));
        assert!(!compatible(&optional, &reference));
        assert!(!compatible(&reference, &optional));
        assert!(compatible(&optional, &optional));
    }

    #[test]
    fn only_a_known_present_constructor_licenses_an_unguarded_payload() {
        let optional = HirType::PossiblyUndefined(Box::new(HirType::NUMBER));
        let mut present = op(OpKind::ConstBool(true));
        present.ty = HirType::Bool;
        let mut packed = op(OpKind::Optional {
            defined: ValueId(0),
            payload: ValueId(1),
        });
        packed.ty = optional;
        let mut program = func(
            vec![
                present,
                op(OpKind::ConstFloat(f64::NAN)),
                packed,
                op(OpKind::OptionalPayload(ValueId(2))),
            ],
            vec![block(
                vec![],
                vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)],
                Terminator::Return(Some(ValueId(3))),
            )],
        );
        assert_eq!(verify(&program), Ok(()));
        program.funcs[0].values[0].kind = OpKind::ConstBool(false);
        assert!(
            verify(&program)
                .expect_err("a false constructor hides its payload")
                .iter()
                .any(|invalid| matches!(
                    invalid,
                    Invalid::OptionalValue {
                        value: ValueId(3),
                        ..
                    }
                ))
        );
    }

    /// Two arrays of different elements are two different objects.
    ///
    /// `Square` where `Shape` is expected is one object seen through two types,
    /// and base-first layout makes the pointer interchangeable -- that leniency
    /// is load-bearing and stays. An array is not that: its element width *is*
    /// its storage.
    ///
    /// Neither native backend can tell. C spells every array `NtsArray *`, LLVM
    /// spells every reference `ptr`. The JVM puts the element in the descriptor
    /// and refused the class, which is how this was found.
    #[test]
    fn two_arrays_of_different_elements_are_not_compatible() {
        use crate::hir::ManagedType;

        let array = |element: HirType| HirType::Managed(ManagedType::Array(Box::new(element)));
        let i32_ty = HirType::Int {
            bits: 32,
            signed: true,
        };
        let f64_ty = HirType::Float { bits: 64 };

        assert!(
            !compatible(&array(i32_ty.clone()), &array(f64_ty.clone())),
            "an array of i32 does not fit a slot declared as an array of f64",
        );
        assert!(compatible(&array(f64_ty.clone()), &array(f64_ty)));

        // And the object leniency it must not disturb: two object types are two
        // pointers, which is what makes an upcast free.
        let object =
            |id: u32| HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(id)));
        assert!(compatible(&object(1), &object(2)));
    }

    #[test]
    fn a_string_array_write_requires_a_string_value() {
        use crate::hir::ManagedType;

        let string = HirType::Managed(ManagedType::String);
        let object = HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(1)));
        let value = |kind, ty| Op {
            kind,
            ty,
            origin: origin(),
        };
        for kind in [
            OpKind::ArraySet {
                array: ValueId(0),
                index: ValueId(3),
                value: ValueId(1),
                checked: true,
            },
            OpKind::Call {
                callee: Callee::External("nts_array_push_ref".to_owned()),
                args: vec![ValueId(0), ValueId(1)],
                frame: None,
            },
            OpKind::Call {
                callee: Callee::External("nts_array_unshift_ref".to_owned()),
                args: vec![ValueId(0), ValueId(1)],
                frame: None,
            },
        ] {
            let result = if matches!(kind, OpKind::ArraySet { .. }) {
                HirType::Void
            } else {
                HirType::NUMBER
            };
            let mut program = func(
                vec![
                    value(
                        OpKind::Param(0),
                        HirType::Managed(ManagedType::Array(Box::new(string.clone()))),
                    ),
                    value(OpKind::Param(1), string.clone()),
                    value(OpKind::Param(2), object.clone()),
                    op(OpKind::ConstFloat(0.0)),
                    value(kind, result),
                ],
                vec![block(
                    vec![],
                    (0..5).map(ValueId).collect(),
                    Terminator::Return(Some(ValueId(3))),
                )],
            );
            assert_eq!(verify(&program), Ok(()));
            match &mut program.funcs[0].values[4].kind {
                OpKind::ArraySet { value, .. } => *value = ValueId(2),
                OpKind::Call { args, .. } => args[1] = ValueId(2),
                _ => unreachable!(),
            }
            assert!(
                verify(&program)
                    .expect_err("object in a string slot")
                    .iter()
                    .any(|problem| {
                        matches!(problem, Invalid::StoreType { expected, found, .. }
                    if *expected == string && *found == object)
                    })
            );
        }
    }

    /// The append a cohort's region grows (`nts_array_push_ref_in`, the
    /// handle first) stores into the slot `nts_array_push_ref` does, and is
    /// held to the same string value.
    #[test]
    fn a_string_array_append_in_a_region_requires_a_string_value() {
        use crate::hir::ManagedType;

        let string = HirType::Managed(ManagedType::String);
        let object = HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(1)));
        let value = |kind, ty| Op {
            kind,
            ty,
            origin: origin(),
        };
        let mut program = func(
            vec![
                value(OpKind::Param(0), string.clone()),
                value(OpKind::Param(1), object.clone()),
                value(
                    OpKind::Call {
                        callee: Callee::External("nts_region_cohort".to_owned()),
                        args: Vec::new(),
                        frame: None,
                    },
                    HirType::Managed(ManagedType::Region),
                ),
                op(OpKind::ConstFloat(0.0)),
                value(
                    OpKind::ArrayNew {
                        length: ValueId(3),
                        fill: crate::hir::ArrayFill::Holes,
                        region: Some(ValueId(2)),
                    },
                    HirType::Managed(ManagedType::Array(Box::new(string.clone()))),
                ),
                value(
                    OpKind::Call {
                        callee: Callee::External("nts_array_push_ref_in".to_owned()),
                        args: vec![ValueId(2), ValueId(4), ValueId(0)],
                        frame: None,
                    },
                    HirType::NUMBER,
                ),
            ],
            vec![block(
                vec![],
                (0..6).map(ValueId).collect(),
                Terminator::Return(Some(ValueId(3))),
            )],
        );
        assert_eq!(verify(&program), Ok(()), "a string appended in the region");
        let OpKind::Call { args, .. } = &mut program.funcs[0].values[5].kind else {
            unreachable!()
        };
        args[2] = ValueId(1);
        assert!(
            verify(&program)
                .expect_err("object appended to a string array in the region")
                .iter()
                .any(|problem| {
                    matches!(problem, Invalid::StoreType { expected, found, .. }
                    if *expected == string && *found == object)
                })
        );
    }

    /// A store the function runs is checked; one no block lists is not.
    ///
    /// Both arms, because the change that added the second one is the
    /// permissive direction: a verifier that stopped looking would pass this
    /// test's *first* arm too if the arm did not exist. The two programs differ
    /// in exactly one thing — whether the block lists the store.
    ///
    /// The live arm is what `reconcile_stores` would have fixed and the dead
    /// arm is what it never sees: it walks `block.ops`, so a value dropped from
    /// a block keeps whatever type it had, correctly, since nothing runs it.
    #[test]
    fn only_a_store_a_block_runs_is_checked() {
        use crate::hir::{Field, Layout, ManagedType};
        use nts_semantic_schema::TypeId;

        let laid_out = Layout {
            types: vec![TypeId(1)],
            name: "Holder".to_owned(),
            interfaces: Vec::new(),
            fields: vec![Field {
                name: "count".to_owned().into(),
                ty: HirType::Int {
                    bits: 32,
                    signed: true,
                },
                readonly: false,
                declared_by: None,
                written: None,
            }],
            methods: std::collections::BTreeMap::new(),
            base: None,
        };

        // %0 the object, %1 an f64, %2 the store of %1 into an i32 field.
        let object = Op {
            kind: OpKind::ObjectNew {
                frame: false,
                region: None,
            },
            ty: HirType::Managed(ManagedType::Object(TypeId(1))),
            origin: origin(),
        };
        let values = vec![
            object,
            op(OpKind::ConstFloat(1.0)),
            op(OpKind::FieldSet {
                object: ValueId(0),
                field: 0,
                value: ValueId(1),
            }),
        ];

        let live = {
            let mut program = func(
                values.clone(),
                vec![block(
                    Vec::new(),
                    vec![ValueId(0), ValueId(1), ValueId(2)],
                    Terminator::Return(Some(ValueId(1))),
                )],
            );
            program.layouts = vec![laid_out.clone()];
            program
        };
        let Err(problems) = verify(&live) else {
            panic!("a store the block runs must be caught, and nothing was reported");
        };
        assert!(
            problems.iter().any(|p| matches!(
                p,
                Invalid::StoreType {
                    what: "a field",
                    ..
                }
            )),
            "a store the block runs must be caught: {problems:#?}"
        );

        let dead = {
            // The same values, with the store dropped from the block -- which
            // is what dead-code elimination leaves behind, since values are
            // addressed by index and removing one would renumber the rest.
            let mut program = func(
                values,
                vec![block(
                    Vec::new(),
                    vec![ValueId(0), ValueId(1)],
                    Terminator::Return(Some(ValueId(1))),
                )],
            );
            program.layouts = vec![laid_out];
            program
        };
        if let Err(problems) = verify(&dead) {
            panic!("a store no block runs is not in the emitted program: {problems:#?}");
        }
    }

    /// A field *read* is a slot too, and nothing asked until 2026-09-22.
    ///
    /// The same program as `only_a_store_a_block_runs_is_checked`, read
    /// instead of written: an `i32` field loaded as an `f64`. `FieldSet` has
    /// been checked against the layout for a long time and `ArrayGet` since
    /// the backend picked the result's type over the element's; `FieldGet`
    /// was the one of the four nobody had written down.
    #[test]
    fn a_field_read_is_checked_against_the_layout() {
        use crate::hir::{Field, Layout, ManagedType};
        use nts_semantic_schema::TypeId;

        let laid_out = Layout {
            types: vec![TypeId(1)],
            name: "Holder".to_owned(),
            interfaces: Vec::new(),
            fields: vec![Field {
                name: "count".to_owned().into(),
                ty: HirType::Int {
                    bits: 32,
                    signed: true,
                },
                readonly: false,
                declared_by: None,
                written: None,
            }],
            methods: std::collections::BTreeMap::new(),
            base: None,
        };

        // %0 the object, %1 the read of its `i32` field, typed `f64`.
        let values = vec![
            Op {
                kind: OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                ty: HirType::Managed(ManagedType::Object(TypeId(1))),
                origin: origin(),
            },
            Op {
                kind: OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
                ty: HirType::Float { bits: 64 },
                origin: origin(),
            },
        ];
        let mut program = func(
            values,
            vec![block(
                Vec::new(),
                vec![ValueId(0), ValueId(1)],
                Terminator::Return(None),
            )],
        );
        program.layouts = vec![laid_out];
        let Err(problems) = verify(&program) else {
            panic!("a field read of the wrong type must be caught, and nothing was reported");
        };
        assert!(
            problems.iter().any(|p| matches!(
                p,
                Invalid::StoreType {
                    what: "a field read",
                    ..
                }
            )),
            "the read must be reported against the layout: {problems:#?}"
        );
    }

    fn view_class_endpoint_program() -> Program {
        use crate::hir::ViewClass;
        use nts_semantic_schema::TypeId;

        let mut buffer = op(OpKind::Call {
            callee: Callee::External("nts_buffer_new".to_owned()),
            args: Vec::new(),
            frame: None,
        });
        buffer.ty = HirType::Managed(ManagedType::Buffer);
        let mut view = op(OpKind::Call {
            callee: Callee::External("nts_view_new".to_owned()),
            args: vec![ValueId(0), ValueId(1), ValueId(1), ValueId(2), ValueId(3)],
            frame: None,
        });
        view.ty = HirType::Managed(ManagedType::View(Box::new(HirType::NUMBER)));
        let mut length_tracking = op(OpKind::ConstBool(false));
        length_tracking.ty = HirType::Bool;
        let mut class = op(OpKind::ViewOfClass {
            view: ValueId(4),
            class: TypeId(1),
        });
        class.ty = HirType::Void;
        let mut program = func(
            vec![
                buffer,
                op(OpKind::ConstFloat(0.0)),
                op(OpKind::ConstFloat(8.0)),
                length_tracking,
                view,
                class,
            ],
            vec![block(
                Vec::new(),
                (0..6).map(ValueId).collect(),
                Terminator::Return(None),
            )],
        );
        program.funcs[0].return_type = HirType::Void;
        program.view_classes = vec![ViewClass {
            class: TypeId(1),
            name: "Bytes".to_owned(),
            source: None,
            element: HirType::NUMBER,
            base: None,
            species: None,
        }]
        .into();
        program
    }

    /// An object is no `RegExp`'s storage, nor the reverse. Two objects stay
    /// interchangeable pointers, and a `RegExp` passes only as itself.
    #[test]
    fn a_regexp_is_compatible_only_with_itself() {
        use nts_semantic_schema::TypeId;
        let regexp = HirType::Managed(ManagedType::RegExp);
        let object = HirType::Managed(ManagedType::Object(TypeId(1)));
        let base = HirType::Managed(ManagedType::Object(TypeId(2)));
        assert!(compatible(&object, &base));
        assert!(compatible(&regexp, &regexp));
        assert!(!compatible(&object, &regexp));
        assert!(!compatible(&regexp, &object));
        assert!(!compatible(&HirType::Managed(ManagedType::Date), &regexp));
    }

    #[test]
    fn view_class_endpoint_valid_view_control() {
        verify(&view_class_endpoint_program()).expect("the view operand exists");
    }

    #[test]
    fn view_class_endpoint_missing_view_refuses() {
        let mut program = view_class_endpoint_program();
        let OpKind::ViewOfClass { view, .. } = &mut program.funcs[0].values[5].kind else {
            panic!("the endpoint must contain the view-class operation");
        };
        *view = ValueId(99);
        let problems =
            verify(&program).expect_err("a missing view must be diagnosed instead of indexed");
        assert!(
            problems.iter().any(|problem| matches!(
                problem,
                Invalid::ValueDomain {
                    value: ValueId(99),
                    role: "operation operand",
                    ..
                }
            )),
            "{problems:?}"
        );
    }

    #[test]
    fn view_class_endpoint_valid_placed_control() {
        verify(&view_class_endpoint_program()).expect("the placed operation exists");
    }

    #[test]
    fn view_class_endpoint_invalid_placed_refuses() {
        let mut program = view_class_endpoint_program();
        program.funcs[0].blocks[0].ops[5] = ValueId(99);
        let problems = verify(&program)
            .expect_err("an absent placed operation must be diagnosed instead of indexed");
        assert!(
            problems.iter().any(|problem| matches!(
                problem,
                Invalid::ValueDomain {
                    value: ValueId(99),
                    role: "placed operation",
                    ..
                }
            )),
            "{problems:?}"
        );
    }

    /// A view is given its class only where nothing has read it since its
    /// making ([`Invalid::MisplacedViewClass`]): the JVM makes the class's own
    /// object in its place, so a reader between would hold the other one. A
    /// release of the buffer -- which reference counting puts there -- does not
    /// read the view and is accepted; a read, a call the view is passed to, and
    /// a store of it are each rejected.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one owned-HIR control exercises the view-class placement and kind negatives"
    )]
    fn a_view_is_given_its_class_before_anything_reads_it() {
        use crate::hir::{ManagedType, ViewClass};
        use nts_semantic_schema::TypeId;

        let view = HirType::Managed(ManagedType::View(Box::new(HirType::NUMBER)));
        let program = |between: Option<(OpKind, HirType)>| {
            let mut values = vec![
                Op {
                    kind: OpKind::Call {
                        callee: Callee::External("nts_buffer_new".to_owned()),
                        args: Vec::new(),
                        frame: None,
                    },
                    ty: HirType::Managed(ManagedType::Buffer),
                    origin: origin(),
                },
                Op {
                    kind: OpKind::Call {
                        callee: Callee::External("nts_view_new".to_owned()),
                        args: vec![ValueId(0), ValueId(2), ValueId(2), ValueId(3), ValueId(4)],
                        frame: None,
                    },
                    ty: view.clone(),
                    origin: origin(),
                },
                Op {
                    kind: OpKind::ConstFloat(0.0),
                    ty: HirType::NUMBER,
                    origin: origin(),
                },
                Op {
                    kind: OpKind::ConstFloat(8.0),
                    ty: HirType::NUMBER,
                    origin: origin(),
                },
                Op {
                    kind: OpKind::ConstBool(false),
                    ty: HirType::Bool,
                    origin: origin(),
                },
            ];
            if let Some((kind, ty)) = between {
                values.push(Op {
                    kind,
                    ty,
                    origin: origin(),
                });
            }
            values.push(Op {
                kind: OpKind::ViewOfClass {
                    view: ValueId(1),
                    class: TypeId(1),
                },
                ty: HirType::Void,
                origin: origin(),
            });
            let ops = [0, 2, 3, 4, 1]
                .into_iter()
                .map(ValueId)
                .chain((5..values.len()).map(|at| ValueId(u32::try_from(at).unwrap_or(u32::MAX))))
                .collect();
            let mut program = func(
                values,
                vec![block(Vec::new(), ops, Terminator::Return(None))],
            );
            program.funcs[0].return_type = HirType::Void;
            program.globals.push(crate::hir::Global {
                name: "saved_view".to_owned(),
                ty: view.clone(),
                written: None,
                constant: false,
                initial: 0.0,
                exported: false,
                deferred: true,
                origin: origin(),
            });
            program.view_classes = vec![ViewClass {
                class: TypeId(1),
                name: "Bytes".to_owned(),
                source: None,
                element: HirType::NUMBER,
                base: None,
                species: None,
            }]
            .into();
            program
        };
        let misplaced = |program: &Program| {
            verify(program)
                .err()
                .unwrap_or_default()
                .iter()
                .any(|problem| matches!(problem, Invalid::MisplacedViewClass { .. }))
        };
        verify(&program(None)).expect("the control must verify");
        let mut mismatched = program(None);
        mismatched.view_classes[0].element = HirType::Bool;
        assert!(
            misplaced(&mismatched),
            "the class element must match the actual creation"
        );
        let mut non_view = program(None);
        non_view.funcs[0].values[1].ty = HirType::Managed(ManagedType::Buffer);
        assert!(
            misplaced(&non_view),
            "only an actual view can be given a view class"
        );
        let mut wrong_kind = program(None);
        wrong_kind.funcs[0].values[3].kind = OpKind::ConstFloat(1.0);
        assert!(
            misplaced(&wrong_kind),
            "the helper's runtime element kind must agree too"
        );
        for invalid_kind in [f64::NAN, f64::INFINITY, -1.0, 2.0, 8.25, 9.0] {
            let mut invalid_tag = program(None);
            invalid_tag.funcs[0].values[3].kind = OpKind::ConstFloat(invalid_kind);
            assert!(
                misplaced(&invalid_tag),
                "non-element ABI literal {invalid_kind} must not acquire a view class"
            );
        }
        let mut zero_kind = program(None);
        zero_kind.funcs[0].values[3].kind = OpKind::ConstFloat(-0.0);
        zero_kind.funcs[0].values[1].ty =
            HirType::Managed(ManagedType::View(Box::new(HirType::Int {
                bits: 8,
                signed: true,
            })));
        zero_kind.view_classes[0].element = HirType::Int {
            bits: 8,
            signed: true,
        };
        assert!(
            !misplaced(&zero_kind),
            "negative zero encodes the integer tag zero"
        );
        let mut renamed = program(None);
        renamed.view_classes[0].class = TypeId(2);
        assert!(
            misplaced(&renamed),
            "owned metadata cannot hide a stale index"
        );

        assert!(
            !misplaced(&program(Some((OpKind::Release(ValueId(0)), HirType::Void)))),
            "releasing the buffer does not read the view"
        );
        assert!(
            misplaced(&program(Some((
                OpKind::Length(ValueId(1)),
                HirType::NUMBER
            )))),
            "a read of the view before its class"
        );
        let passed = OpKind::Call {
            callee: Callee::Direct("keep".to_owned()),
            args: vec![ValueId(1)],
            frame: None,
        };
        assert!(
            misplaced(&program(Some((passed, HirType::Void)))),
            "the view passed to a call before its class"
        );
        assert!(
            misplaced(&program(Some((
                OpKind::GlobalSet {
                    global: 0,
                    value: ValueId(1)
                },
                HirType::Void
            )))),
            "the view stored before its class"
        );
    }

    /// A reaction must be subscribed at the closure slot, and its table must fill
    /// it: the runtime calls `methods[slot]` unchecked, so either mistake is a
    /// null call the first time the promise settles. The control is the same
    /// program with both right, so the two arms each differ from it in one thing.
    #[test]
    fn a_reaction_is_subscribed_where_its_table_has_a_call() {
        use crate::hir::{Layout, ManagedType};
        use nts_semantic_schema::TypeId;

        let program = |slot: u32, filled: bool| {
            let values = vec![
                Op {
                    kind: OpKind::Call {
                        callee: Callee::External("nts_promise_new".to_owned()),
                        args: Vec::new(),
                        frame: None,
                    },
                    ty: HirType::Managed(ManagedType::Promise(Box::new(HirType::Void))),
                    origin: origin(),
                },
                Op {
                    kind: OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                    ty: HirType::Managed(ManagedType::Object(TypeId(1))),
                    origin: origin(),
                },
                Op {
                    kind: OpKind::PromiseSubscribe {
                        promise: ValueId(0),
                        reaction: ValueId(1),
                        slot,
                    },
                    ty: HirType::Void,
                    origin: origin(),
                },
            ];
            let mut program = func(
                values,
                vec![block(
                    Vec::new(),
                    vec![ValueId(0), ValueId(1), ValueId(2)],
                    Terminator::Return(None),
                )],
            );
            program.closure_slot = Some(0);
            program.layouts = vec![Layout {
                types: vec![TypeId(1)],
                name: "Closure0".to_owned(),
                interfaces: Vec::new(),
                fields: Vec::new(),
                methods: filled.then(|| (0, "f".to_owned())).into_iter().collect(),
                base: None,
            }];
            program
        };
        let unfilled = |program: &Program| {
            verify(program)
                .err()
                .unwrap_or_default()
                .iter()
                .any(|problem| matches!(problem, Invalid::UnfilledReaction { .. }))
        };
        assert!(!unfilled(&program(0, true)), "the control must verify");
        assert!(
            unfilled(&program(1, true)),
            "a slot other than the closure slot must be caught"
        );
        assert!(
            unfilled(&program(0, false)),
            "a table with nothing at the slot must be caught"
        );
    }

    /// An open read's arms may disagree about *where* and never about *what*.
    ///
    /// That is the op's whole contract on the machine-checkable side: per-arm
    /// indices are the point, per-arm *representations* are the bug, and the
    /// difference is a load that reads a `double` out of a slot holding a
    /// pointer. `SharedFieldGet` gets this for free from its one index; this op
    /// has to be told.
    #[test]
    fn an_open_read_is_checked_at_every_arm() {
        use crate::hir::{Field, FieldArm, Layout};
        use nts_semantic_schema::TypeId;

        let field = |name: &str, ty: HirType| Field {
            name: name.to_owned().into(),
            ty,
            readonly: false,
            declared_by: None,
            written: None,
        };
        let integer = HirType::Int {
            bits: 32,
            signed: true,
        };
        let laid_out = |id: u32, name: &str, fields: Vec<Field>| Layout {
            types: vec![TypeId(id)],
            name: name.to_owned(),
            interfaces: Vec::new(),
            fields,
            methods: std::collections::BTreeMap::new(),
            base: None,
        };

        // `count` at index 0 in one arm and index 1 in the other -- the shape
        // that has no single index and is the reason this op exists.
        let agreeing = vec![
            laid_out(1, "Plain", vec![field("count", integer.clone())]),
            laid_out(
                2,
                "Tagged",
                vec![
                    field("tag", integer.clone()),
                    field("count", integer.clone()),
                ],
            ),
        ];
        let arms = vec![
            FieldArm {
                ty: TypeId(1),
                field: 0,
            },
            FieldArm {
                ty: TypeId(2),
                field: 1,
            },
        ];

        let built = |layouts: Vec<Layout>, read: HirType| {
            let values = vec![
                op(OpKind::ObjectNew {
                    frame: false,
                    region: None,
                }),
                Op {
                    kind: OpKind::OpenFieldGet {
                        object: ValueId(0),
                        arms: arms.clone(),
                    },
                    ty: read,
                    origin: origin(),
                },
            ];
            let mut program = func(
                values,
                vec![block(
                    Vec::new(),
                    vec![ValueId(0), ValueId(1)],
                    Terminator::Return(None),
                )],
            );
            program.layouts = layouts;
            program
        };

        // This rule's own findings, and not every finding: the helper declares
        // an `f64` return and these blocks return nothing, which is a complaint
        // about the fixture rather than about the op.
        let mine = |program: &Program| match verify(program) {
            Ok(()) => Vec::new(),
            Err(problems) => problems
                .into_iter()
                .filter(|p| {
                    matches!(
                        p,
                        Invalid::StoreType {
                            what: "an open field read",
                            ..
                        }
                    )
                })
                .collect(),
        };

        // Disagreeing *indices* with an agreeing representation is the op
        // working, and must not be reported.
        let legal = mine(&built(agreeing.clone(), integer.clone()));
        assert!(
            legal.is_empty(),
            "arms that agree about the member's type are legal: {legal:#?}"
        );

        // **The control**, and without it the case above would also pass a rule
        // that reported nothing at all: the same program read as an `f64`.
        assert!(
            !mine(&built(agreeing.clone(), HirType::Float { bits: 64 })).is_empty(),
            "an open read at a type no arm declares must be caught"
        );

        // And **every** arm, not just the first: arm zero agrees here and arm
        // one does not, which is exactly what a rule checking `arms[0]` would
        // let through.
        let mut second_disagrees = agreeing;
        second_disagrees[1].fields[1].ty = HirType::Float { bits: 64 };
        assert!(
            !mine(&built(second_disagrees, integer)).is_empty(),
            "a disagreement behind arm zero must be reported, not just at arm zero"
        );
    }

    /// A base has to be laid out as the prefix every backend treats it as.
    ///
    /// The upcast is a pointer cast in C, nothing at all in LLVM, and a
    /// `super_class` the JVM verifier checks at load time. All three assume the
    /// base's fields sit at the front of the derived's, in order, and nothing
    /// asserted it until `Layout.base` existed to assert it against.
    #[test]
    fn a_base_must_be_the_prefix_of_what_extends_it() {
        use crate::hir::{Field, Layout};
        use nts_semantic_schema::TypeId;

        let field = |name: &str| Field {
            name: name.to_owned().into(),
            ty: HirType::Float { bits: 64 },
            readonly: false,
            declared_by: None,
            written: None,
        };
        let laid_out = |base: Option<TypeId>, id: u32, name: &str, fields: Vec<Field>| Layout {
            types: vec![TypeId(id)],
            name: name.to_owned(),
            interfaces: Vec::new(),
            fields,
            methods: std::collections::BTreeMap::new(),
            base,
        };

        let mut program = valid();
        program.layouts = vec![
            laid_out(None, 1, "Shape", vec![field("size")]),
            // Derived, and its first field is not the base's.
            laid_out(
                Some(TypeId(1)),
                2,
                "Circle",
                vec![field("radius"), field("size")],
            ),
        ];
        let problems = verify(&program).expect_err("a reordered base is not laid out");
        assert!(
            problems
                .iter()
                .any(|problem| matches!(problem, Invalid::BrokenBase { .. })),
            "expected a BrokenBase, got {problems:?}",
        );

        // The same two with the base first, which is what the compiler emits.
        program.layouts[1] = laid_out(
            Some(TypeId(1)),
            2,
            "Circle",
            vec![field("size"), field("radius")],
        );
        assert!(verify(&program).is_ok(), "base-first must verify");
    }

    /// `f() { b0: %0 = param 0; ret %0 }`
    fn valid() -> Program {
        func(
            vec![op(OpKind::Param(0))],
            vec![block(
                Vec::new(),
                vec![ValueId(0)],
                Terminator::Return(Some(ValueId(0))),
            )],
        )
    }

    #[test]
    fn a_well_formed_function_verifies() {
        assert!(verify(&valid()).is_ok());
    }

    #[test]
    fn a_value_used_where_its_definition_does_not_reach_is_caught() {
        // The exact shape loop lowering produced before it was fixed: b2 defines
        // %1, b1 branches to b2 or b3, and b3 returns %1 — which it does not
        // dominate. Nothing about this looks wrong until dominance is computed.
        let program = func(
            vec![op(OpKind::ConstBool(true)), op(OpKind::ConstFloat(1.0))],
            vec![
                block(
                    Vec::new(),
                    vec![ValueId(0)],
                    Terminator::Branch {
                        cond: ValueId(0),
                        then_target: BlockId(1),
                        then_args: Vec::new(),
                        else_target: BlockId(2),
                        else_args: Vec::new(),
                    },
                ),
                block(
                    Vec::new(),
                    vec![ValueId(1)],
                    Terminator::Jump {
                        target: BlockId(2),
                        args: Vec::new(),
                    },
                ),
                block(Vec::new(), Vec::new(), Terminator::Return(Some(ValueId(1)))),
            ],
        );

        let problems = verify(&program).expect_err("b2 does not dominate b3");
        assert!(
            problems
                .iter()
                .any(|p| matches!(p, Invalid::NotDominated { .. })),
            "{problems:?}",
        );
    }

    /// `f(a) { b0: %1 = neg %0; ret %1 }`, where no block schedules `%0`:
    /// `kind` is `param 0` in the control.
    fn reads_an_unscheduled(kind: OpKind) -> Program {
        let mut program = func(
            vec![
                op(OpKind::Param(0)),
                op(OpKind::Unary {
                    op: UnOp::Neg,
                    operand: ValueId(0),
                }),
            ],
            vec![block(
                Vec::new(),
                vec![ValueId(1)],
                Terminator::Return(Some(ValueId(1))),
            )],
        );
        program.funcs[0].values[0].kind = kind;
        program
    }

    #[test]
    fn an_unscheduled_parameter_is_defined_by_the_entry() {
        // Synthesized entries keep their parameters in `values` without a
        // block listing them; the function's entry defines them.
        assert_eq!(verify(&reads_an_unscheduled(OpKind::Param(0))), Ok(()));
    }

    #[test]
    fn an_unscheduled_parameter_names_one_of_its_function_at_its_type() {
        let program = reads_an_unscheduled(OpKind::Param(1));
        assert_eq!(
            verify(&program),
            Err(vec![Invalid::ParameterType {
                func: program.funcs[0].name.clone(),
                value: ValueId(0),
                position: 1,
                expected: None,
                found: HirType::Float { bits: 64 },
            }]),
        );

        let mut program = reads_an_unscheduled(OpKind::Param(0));
        program.funcs[0].values[0].ty = HirType::Float { bits: 32 };
        assert_eq!(
            verify(&program),
            Err(vec![Invalid::ParameterType {
                func: program.funcs[0].name.clone(),
                value: ValueId(0),
                position: 0,
                expected: Some(HirType::Float { bits: 64 }),
                found: HirType::Float { bits: 32 },
            }]),
        );
    }

    #[test]
    fn a_value_no_block_defines_is_caught() {
        // One difference from the control above: the read operand is an
        // operation, which only a block can define.
        let program = reads_an_unscheduled(OpKind::ConstFloat(1.0));
        assert_eq!(
            verify(&program),
            Err(vec![Invalid::Undefined {
                func: program.funcs[0].name.clone(),
                value: ValueId(0),
                used_in: BlockId(0),
                used_by: Some(ValueId(1)),
            }]),
        );
    }

    #[test]
    fn a_value_flowing_through_a_block_parameter_is_accepted() {
        // The same shape done correctly: b1 passes its value along the edge, and
        // b2 receives it as a parameter. This must verify, or the check would
        // reject every loop.
        let program = func(
            vec![
                op(OpKind::ConstBool(true)),
                op(OpKind::ConstFloat(1.0)),
                op(OpKind::ConstFloat(2.0)),
                op(OpKind::BlockParam(0)),
            ],
            vec![
                block(
                    Vec::new(),
                    vec![ValueId(0), ValueId(2)],
                    Terminator::Branch {
                        cond: ValueId(0),
                        then_target: BlockId(1),
                        then_args: Vec::new(),
                        else_target: BlockId(2),
                        else_args: vec![ValueId(2)],
                    },
                ),
                block(
                    Vec::new(),
                    vec![ValueId(1)],
                    Terminator::Jump {
                        target: BlockId(2),
                        args: vec![ValueId(1)],
                    },
                ),
                block(
                    vec![ValueId(3)],
                    Vec::new(),
                    Terminator::Return(Some(ValueId(3))),
                ),
            ],
        );
        assert_eq!(verify(&program), Ok(()));
    }

    #[test]
    fn a_dangling_successor_is_caught() {
        let program = func(
            vec![op(OpKind::Param(0))],
            vec![block(
                Vec::new(),
                vec![ValueId(0)],
                Terminator::Jump {
                    target: BlockId(9),
                    args: Vec::new(),
                },
            )],
        );
        let problems = verify(&program).expect_err("b9 does not exist");
        assert!(
            problems
                .iter()
                .any(|p| matches!(p, Invalid::DanglingSuccessor { .. })),
        );
    }

    #[test]
    fn an_edge_supplying_the_wrong_number_of_arguments_is_caught() {
        // The arguments *are* the edge's contribution to the target's parameters,
        // so a mismatch leaves a parameter with no value on that path.
        let program = func(
            vec![op(OpKind::ConstFloat(1.0)), op(OpKind::BlockParam(0))],
            vec![
                block(
                    Vec::new(),
                    vec![ValueId(0)],
                    Terminator::Jump {
                        target: BlockId(1),
                        args: Vec::new(),
                    },
                ),
                block(
                    vec![ValueId(1)],
                    Vec::new(),
                    Terminator::Return(Some(ValueId(1))),
                ),
            ],
        );
        let problems = verify(&program).expect_err("b1 takes one parameter");
        assert!(problems.iter().any(|p| matches!(
            p,
            Invalid::ArgumentCount {
                expected: 1,
                found: 0,
                ..
            }
        )));
    }

    #[test]
    fn parameters_on_the_entry_block_are_caught() {
        // Nothing can supply them: the entry has no predecessors. A function's own
        // arguments are `Param`, not block parameters.
        let program = func(
            vec![op(OpKind::BlockParam(0))],
            vec![block(
                vec![ValueId(0)],
                Vec::new(),
                Terminator::Return(Some(ValueId(0))),
            )],
        );
        let problems = verify(&program).expect_err("the entry cannot take parameters");
        assert!(
            problems
                .iter()
                .any(|p| matches!(p, Invalid::EntryHasParams { .. })),
        );
    }

    /// A reachable `FellThrough` is the wrong return type, and nothing else.
    ///
    /// The distinction this rests on: `Unreachable` in the same position is
    /// legitimate -- a `throw`, or a resumed generator's state dispatch -- so
    /// the check cannot be a rule about blocks that end without returning.
    #[test]
    fn falling_out_of_a_body_that_owes_a_value_is_caught() {
        let program = func(
            vec![op(OpKind::Param(0))],
            vec![block(Vec::new(), vec![ValueId(0)], Terminator::FellThrough)],
        );
        let problems = verify(&program).expect_err("the entry owes a value and returns none");
        assert!(
            problems
                .iter()
                .any(|p| matches!(p, Invalid::FellThrough { .. })),
            "{problems:?}",
        );
    }

    /// The same block, claiming rather than falling: nothing to report.
    #[test]
    fn a_claimed_unreachable_in_the_entry_is_allowed() {
        let program = func(
            vec![op(OpKind::Param(0))],
            vec![block(Vec::new(), vec![ValueId(0)], Terminator::Unreachable)],
        );
        assert!(verify(&program).is_ok());
    }

    #[test]
    fn an_unreachable_block_is_caught() {
        let program = func(
            vec![op(OpKind::Param(0))],
            vec![
                block(
                    Vec::new(),
                    vec![ValueId(0)],
                    Terminator::Return(Some(ValueId(0))),
                ),
                block(Vec::new(), Vec::new(), Terminator::Unreachable),
            ],
        );
        let problems = verify(&program).expect_err("b1 has no predecessor");
        assert!(
            problems
                .iter()
                .any(|p| matches!(p, Invalid::Unreachable { .. })),
        );
    }

    /// `g(x)` calling `f(a, b)`. The backend would emit a C call of the wrong
    /// arity and the C compiler would reject it; this says so in terms of the
    /// pass that produced it, and says it whether or not a C compiler runs.
    #[test]
    fn a_direct_call_must_agree_with_the_function_it_names() {
        let param = |name: &str| Param {
            name: name.to_owned(),
            ty: HirType::Float { bits: 64 },
            origin: origin(),
            known: crate::hir::facts::Facts::TOP,
            written: None,
            shape: crate::hir::ParamShape::Ordinary,
        };
        let takes_two = Func {
            name: "f".to_owned(),
            params: vec![param("a"), param("b")],
            return_type: HirType::Float { bits: 64 },
            values: vec![op(OpKind::Param(0))],
            blocks: vec![block(
                Vec::new(),
                vec![ValueId(0)],
                Terminator::Return(Some(ValueId(0))),
            )],
            origin: origin(),
            exported: false,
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
        let passes_one = Func {
            name: "g".to_owned(),
            params: vec![param("x")],
            return_type: HirType::Float { bits: 64 },
            values: vec![
                op(OpKind::Param(0)),
                op(OpKind::Call {
                    callee: Callee::Direct("f".to_owned()),
                    args: vec![ValueId(0)],
                    frame: None,
                }),
            ],
            blocks: vec![block(
                Vec::new(),
                vec![ValueId(0), ValueId(1)],
                Terminator::Return(Some(ValueId(1))),
            )],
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
        let program = Program {
            funcs: vec![takes_two, passes_one],
            layouts: Vec::new(),
            globals: Vec::new(),
            ..Program::default()
        };
        let problems = verify(&program).expect_err("one argument for two parameters");
        assert!(
            problems.iter().any(|problem| matches!(
                problem,
                Invalid::CallArgumentCount {
                    expected: 2,
                    found: 1,
                    ..
                }
            )),
            "{problems:?}"
        );
    }
}
