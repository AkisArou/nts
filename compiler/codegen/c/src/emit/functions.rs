use super::context::{BodyUses, Context, Emission, RetainedFacts};
use super::fields::upcast;
use super::layouts::layout_of;
use super::operations::emit_op;
#[cfg(doc)]
use super::program::emit;
use super::types::{c_type_of, return_c_type};
use super::{concat, dispatch_abi, literal_data};
use nts_codegen_common::counting::suspension_helper;
use nts_codegen_common::literals::Pool as Literals;
use nts_codegen_common::publication::object_type_name;
use nts_codegen_common::release::TypedReleases;
use nts_codegen_common::string_concat::ColdCopies;
use nts_codegen_common::{CodeWriter, Copy, block_order, destruct};
use nts_core::hir::literal_data::Plans;
use nts_core::hir::native::NativeAbi;
use nts_core::hir::string_units::FuncViews;
use nts_core::hir::{BlockId, Func, HirType, OpKind, Terminator, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;
use std::cell::RefCell;

/// The operands a value reads *in C*.
///
/// Everything `operands_of` says, less what the C answers without reading.
/// Counting one of those would declare a local that is assigned and never
/// read, which is `-Wunused-but-set-variable` and an error under the flags this
/// file is compiled with. Two of them:
///
/// - **A bridge's closure.** A bridge is emitted as the name of a generated
///   function, so nothing reads the closure at run time -- but it is a real
///   operand in the HIR, where it is what identifies the function and what
///   keeps the body reachable.
/// - **A remainder's converts, when it is over two `i32`s.** `float_remainder`
///   answers it from the integers beneath them
///   ([`nts_core::hir::specialize::integral_remainder`]), and the HIR keeps the
///   converts as its operands so the analyses read it unchanged. Counted, they
///   were two locals assigned and never read, and `event-state` stopped
///   compiling.
/// - **A refusal test's refused string.** The test reads the built string's
///   length (`binary_text`), so the refused string it is compared with in the
///   HIR is not read.
fn operands_in_c(func: &Func, op: &nts_core::hir::Op) -> Vec<ValueId> {
    if let Some(built) = nts_core::hir::string_limit::refused(func, op) {
        return vec![built];
    }
    match &op.kind {
        OpKind::NativeBridge { .. } => Vec::new(),
        OpKind::Call { callee, args, .. }
            if dispatch_abi::slot_argument(callee)
                .and_then(|at| args.get(at))
                .is_some_and(|value| {
                    matches!(func.value(*value).kind, OpKind::DispatchSlot(_))
                }) =>
        {
            let slot = dispatch_abi::slot_argument(callee);
            args.iter()
                .enumerate()
                .filter_map(|(at, value)| (Some(at) != slot).then_some(*value))
                .collect()
        }
        other => nts_core::hir::specialize::integral_remainder(func, op).map_or_else(
            || nts_core::hir::operands_of(other),
            |(dividend, divisor)| vec![dividend, divisor],
        ),
    }
}

/// Every value some operation or terminator in a function reads, in C.
///
/// An unchecked element access a storage view serves indexes the view
/// (`hir::array_storage`), not its array: a read of the array's slot in the
/// loop that only such accesses use is read by nothing in C, and is neither
/// declared nor emitted. A checked one still reads its array for the bound.
/// A view's root value is read where the view is loaded.
fn values_read(
    func: &Func,
    views: Option<&nts_core::hir::array_storage::FuncViews>,
    literal_data: &Plans,
) -> rustc_hash::FxHashSet<ValueId> {
    let mut read = rustc_hash::FxHashSet::default();
    for block in &func.blocks {
        read.extend(nts_core::hir::operands_of_terminator(&block.terminator));
        for &value in &block.ops {
            if literal_data.omitted(value) || literal_data.constructs(value) {
                continue;
            }
            let op = &func.values[value.0 as usize];
            let mut operands = operands_in_c(func, op);
            if let OpKind::ArrayGet {
                array,
                checked: false,
                ..
            }
            | OpKind::ArraySet {
                array,
                checked: false,
                ..
            } = op.kind
                && views.is_some_and(|views| views.access(value).is_some())
                && let Some(at) = operands.iter().position(|&operand| operand == array)
            {
                operands.remove(at);
            }
            read.extend(operands);
        }
    }
    for view in views.into_iter().flat_map(|views| &views.views) {
        if let nts_core::hir::array_storage::Root::Value(root) = view.root {
            read.insert(root);
        }
    }
    read
}

/// Whether a runtime helper takes a managed reference of any class here.
///
/// The header spells that `NtsHeader *`, which C will not accept a
/// `NtsObj_Error *` for without being told -- and every managed object in a
/// program is one of those. A *string* is a `NtsHeader` by typedef, so a
/// `Promise<string>` worked and a `Promise<SomeClass>` did not, which is the
/// kind of gap that shows up as one payload type failing and the rest passing.
/// Whether a value crosses to a hand-written binding as its header pointer.
///
/// A binding is C somebody wrote, in a file that cannot include the generated
/// header: `NtsObj_Closure14` is a name this compilation invented and the next
/// one will invent a different one. So a class instance and a closure cross as
/// `NtsHeader *`, which every managed object begins with, and the binding casts
/// back if it needs to.
///
/// This is why `nts_node.h` declares `void nts_node_enqueue_microtask(NtsHeader
/// *callback)` and why its comment says naming the parameter otherwise "is what
/// produced the incompatible-pointer clang error in three modules". The header
/// was right and the emitter was generating a prototype from the *call's*
/// argument types, so the two disagreed and neither could be changed to match
/// the other: the binding cannot name the struct and the call cannot know the
/// binding.
///
/// A string, an array, a map and a view are **not** here. Their C types are the
/// runtime's own -- `NtsString *`, `NtsArray *` -- so a binding can name them,
/// and `runtime/node`'s bindings do.
/// Every function this translation unit will define, and the refusals that took
/// the rest.
///
/// Split from [`emit`] for the length limit, and it is the natural seam: above
/// it is what the file needs before any function can be written, below it is
/// what the file does with the functions it got.
pub(super) fn emit_bodies<'a>(
    program: &Emission<'a>,
    abi: NativeAbi,
    (cycles, typed): (&nts_core::hir::Cycles, &TypedReleases),
    (literals, enters): (&Literals, bool),
    diagnostics: &mut Vec<Diagnostic>,
    refused: &mut Vec<String>,
) -> Vec<(String, CodeWriter, &'a Func, BodyUses)> {
    let mut bodies = Vec::new();
    let emitter = BodyEmitter::new(program, abi, (cycles, typed), (literals, enters));
    for func in program.source.native_funcs() {
        // An `abstract` method is a signature and no body. It is in `funcs` so
        // that a call through the slot can take its function-pointer type from
        // it; nothing calls it and no vtable names it, because an abstract
        // class is never instantiated. Emitting the stub gave clang an
        // `unused function 'Shape__area'` under `-Werror`, which only the
        // benchmark build turns on -- so `tests/programs/abstract-methods` passed and
        // `benchmarks/cases/upcast` did not.
        if func.abstract_declaration {
            continue;
        }
        match emitter.emit(func) {
            Ok((signature, body, uses)) => bodies.push((signature, body, func, uses)),
            Err(diagnostic) => {
                diagnostics.push(diagnostic);
                refused.push(func.name.clone());
            }
        }
    }

    bodies
}

pub(super) struct BodyEmitter<'e, 'p> {
    program: &'e Emission<'p>,
    abi: NativeAbi,
    layouts: nts_core::hir::fields::LayoutIndex,
    cycles: &'e nts_core::hir::Cycles,
    typed: &'e TypedReleases,
    literals: &'e Literals,
    templates: bool,
    enters: bool,
    /// Plans an edited body's element storage views again.
    arrays: nts_core::hir::array_storage::Planner<'p>,
}

impl<'e, 'p> BodyEmitter<'e, 'p> {
    pub(super) fn new(
        program: &'e Emission<'p>,
        abi: NativeAbi,
        (cycles, typed): (&'e nts_core::hir::Cycles, &'e TypedReleases),
        (literals, enters): (&'e Literals, bool),
    ) -> Self {
        Self {
            program,
            abi,
            layouts: nts_core::hir::fields::LayoutIndex::build(program),
            cycles,
            typed,
            literals,
            templates: nts_core::hir::templates::present(program),
            enters,
            arrays: nts_core::hir::array_storage::Planner::new(program.source),
        }
    }

    pub(super) fn emit(&self, func: &Func) -> Result<(String, CodeWriter, BodyUses), Diagnostic> {
        self.emit_with_facts(
            func,
            (
                self.program.string_views.of(func),
                self.program.array_views.of(func),
            ),
            None,
        )
    }

    /// Emit with the settled view schedule and retain facts of the surviving
    /// definitions when the body itself was edited.
    pub(super) fn emit_replanned(
        &self,
        func: &Func,
        string_views: Option<&FuncViews>,
        edited: bool,
    ) -> Result<(String, CodeWriter, BodyUses), Diagnostic> {
        let facts = edited.then(|| RetainedFacts::from_body(self.program, func));
        // An edited body's views are planned on the edit: the program's plan
        // names the original body's values.
        let replanned = edited.then(|| self.arrays.plan(func));
        let array_views = if edited {
            replanned.as_ref().filter(|views| !views.views.is_empty())
        } else {
            self.program.array_views.of(func)
        };
        self.emit_with_facts(func, (string_views, array_views), facts.as_ref())
    }

    fn emit_with_facts(
        &self,
        func: &Func,
        (string_views, array_views): (
            Option<&FuncViews>,
            Option<&nts_core::hir::array_storage::FuncViews>,
        ),
        retained: Option<&RetainedFacts>,
    ) -> Result<(String, CodeWriter, BodyUses), Diagnostic> {
        let mut body = CodeWriter::new();
        let body_literals = self.literals.for_body(&func.name);
        let literal_data = if self.program.census.is_none() {
            Plans::native(self.program.source, func)
        } else {
            Plans::default()
        };
        let context = Context {
            program: self.program,
            layouts: &self.layouts,
            cycles: self.cycles,
            typed: self.typed,
            abi: self.abi,
            literals: &body_literals,
            literal_data: &literal_data,
            templates: self.templates,
            enters: self.enters,
            read: values_read(func, array_views, &literal_data),
            string_views,
            array_views,
            retained,
            uses: RefCell::default(),
        };
        let signature = emit_func(&mut body, func, &context)?;
        Ok((signature, body, context.uses.into_inner()))
    }
}

/// One function's signature, used for both its definition and its prototype.
///
/// `static` unless exported, which the globals next door have always been and
/// functions never were. Same argument: a name a program keeps to itself should
/// not become part of the artifact's ABI, and the linker can drop one nothing
/// reads.
///
/// Not a speed change, and it was pursued as one. `accumulate` runs faster
/// through the LLVM backend, which emits `internal` for the same function, so
/// external linkage looked like the reason. It is not -- `tooling/bench` builds
/// with `-flto`, where clang internalizes what nothing outside needs, so this
/// was already happening. Measured before and after: 1.81us and 1.82us.
pub(super) fn signature(program: &Emission<'_>, func: &Func) -> Result<String, Diagnostic> {
    let entry = program.entry_declaration(func);
    let returns = return_c_type(program, &func.return_type, &func.origin)?;
    let public = program.source_symbols.is_public(func.name.as_str());
    let mut params = Vec::new();
    for (index, value) in parameter_values(func)?.into_iter().enumerate() {
        let name = if index == 0 && program.dispatch_abi.receiver_type(entry).is_some() {
            "__nts_receiver".to_owned()
        } else {
            parameter_name(index, value)
        };
        program.dispatch_abi.definition_parameter(
            program,
            entry,
            index,
            Some(&name),
            &mut params,
        )?;
    }
    for at in 0..program.dispatch_abi.parameters.extra(entry).len() {
        let name = format!("__nts_ignored{at}");
        program.dispatch_abi.definition_parameter(
            program,
            entry,
            func.params.len() + at,
            Some(&name),
            &mut params,
        )?;
    }
    let signature = format_signature(&program.function(&func.name), &returns, &params, public);
    // Throw-only blocks moved out of a hot function (`cold_regions`): kept
    // out of every caller, so its blocks never rejoin the caller's machine
    // function, and weighed as never run.
    Ok(if program.outlined.contains_key(&func.name) {
        format!("__attribute__((cold, noinline)) {signature}")
    } else {
        signature
    })
}

/// Argument positions locate actual parameter definitions, not arena indices.
/// A binding pattern can emit extraction operations before the next argument.
/// Dead definitions remain in the arena, so unused arguments keep their names.
fn parameter_values(func: &Func) -> Result<Vec<Option<ValueId>>, Diagnostic> {
    func.parameter_values().ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "a parameter has no unique value definition",
            func.origin.location,
        )
    })
}

/// A parameter's C name: its definition's, or -- for one nothing reads, which
/// has no `Param` op -- a name of its own that no value can take.
fn parameter_name(index: usize, value: Option<ValueId>) -> String {
    value.map_or_else(|| format!("__nts_unread{index}"), value_name)
}

fn emit_parameter_locals(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let program = context.program;
    let plan = &program.dispatch_abi;
    let entry = program.entry_declaration(func);
    let convention = plan.definition_convention(entry);
    for (at, (param, id)) in func.params.iter().zip(parameter_values(func)?).enumerate() {
        let name = parameter_name(at, id);
        let read = id.is_some_and(|id| context.read.contains(&id));
        if at == 0
            && let Some(receiver) = plan.receiver_type(entry)
        {
            if read {
                let ty = c_type_of(program, &param.ty, &param.origin)?;
                writer.line(
                    &param.origin,
                    format!("{ty} {name} = ({ty})__nts_receiver;"),
                );
            } else {
                writer.line(&param.origin, format!("(void)({receiver})__nts_receiver;"));
            }
        } else if convention.splits(&param.ty) && read {
            let value = dispatch_abi::erased_value(&name);
            writer.line(&param.origin, format!("NtsValue {name} = {value};"));
        } else if !read {
            discard_parameter(writer, &param.origin, &name, convention.splits(&param.ty));
        }
    }
    for (at, ty) in plan.parameters.extra(entry).iter().enumerate() {
        discard_parameter(
            writer,
            &func.origin,
            &format!("__nts_ignored{at}"),
            convention.splits(ty),
        );
    }
    Ok(())
}

fn discard_parameter(writer: &mut CodeWriter, origin: &Origin, name: &str, split: bool) {
    if split {
        writer.line(origin, format!("(void){name}_tag; (void){name}_payload;"));
    } else {
        writer.line(origin, format!("(void){name};"));
    }
}

pub(super) fn format_signature(
    name: &str,
    returns: &str,
    params: &[String],
    public: bool,
) -> String {
    let visibility = if public { "" } else { "static " };
    let params = if params.is_empty() {
        "void".to_owned()
    } else {
        params.join(", ")
    };
    format!("{visibility}{returns} {name}({params})")
}

/// The C name of a value.
///
/// A parameter definition is the C parameter itself. Its name uses its actual
/// arena index, just like every other value; argument position is independent.
pub(super) fn value_name(value: ValueId) -> String {
    format!("__nts_v{}", value.0)
}

fn block_label(block: BlockId) -> String {
    format!("__nts_b{}", block.0)
}

/// The string parameters `func` adopts on entry, a library's export's
/// (`nts_codegen_common::product::Product::adopted`).
fn adopted(func: &Func, context: &Context<'_>) -> Vec<ValueId> {
    let public = context.program.source_symbols.is_public(func.name.as_str());
    context.program.product.adopted(func, public)
}

/// The copy an export made of string parameter `value`, NULL when the
/// string was already its runtime's own.
fn adopted_name(value: ValueId) -> String {
    format!("__nts_adopted{}", value.0)
}

/// Emit one function, returning its signature so a declaration can be written.
fn emit_func(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let signature = signature(context.program, func)?;
    let cold_copies = ColdCopies::new(func);
    concat::emit_wrappers(writer, func, context, &cold_copies);
    literal_data::builders(writer, func, context)?;
    writer.line(&func.origin, format!("{signature} {{"));
    // A library's export is a host's entry: the host can call it before any
    // constructor of the library or the runtime has run, on any thread.
    writer.indent();
    if context.enters && context.program.source_symbols.is_public(func.name.as_str()) {
        writer.line(&func.origin, "__nts_product_entry();");
    }
    // And a host can hand it a string another library's runtime made, which
    // it makes its own runtime's (`Product::adopted`). The test is the
    // runtime's inline `nts_string_adopt`: no call for its own string.
    let adopted = adopted(func, context);
    for &value in &adopted {
        let (name, copy) = (value_name(value), adopted_name(value));
        let adopt = nts_codegen_common::product::ADOPT;
        writer.line(
            &func.origin,
            format!("NtsString *{copy} = {adopt}({name});"),
        );
        writer.line(
            &func.origin,
            format!("if (__builtin_expect({copy} != NULL, 0)) {name} = {copy};"),
        );
    }
    writer.dedent();
    emit_body(writer, func, context, (&cold_copies, &adopted))?;
    writer.line(&func.origin, "}");
    writer.blank(&func.origin);
    Ok(signature)
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn emit_body(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    (cold_copies, adopted): (&ColdCopies, &[ValueId]),
) -> Result<(), Diagnostic> {
    let order = block_order(func);

    // Every value except the parameters becomes a local. C scoping would not let
    // a value defined in one block be read in another, so they are all declared
    // at the top — where SSA guarantees each is assigned before any use.
    //
    // Declared from the block contents rather than from the value arena, so that
    // a value dead-code elimination dropped does not leave an unused local
    // behind. The arena keeps dead entries on purpose: a `ValueId` is an index
    // into it, and compacting would invalidate every reference in the function.
    let mut declared = rustc_hash::FxHashSet::default();
    for block in &func.blocks {
        declared.extend(block.params.iter().copied());
        declared.extend(block.ops.iter().copied());
    }
    let read = &context.read;

    // A call whose result nobody reads is emitted as a bare statement, so it has
    // nothing to declare. `c.advance();` written for its effect is exactly that,
    // and a local assigned by nobody is `-Wunused-variable`. A convert nobody
    // reads in C is not emitted at all (`operands_in_c`), and neither is a load
    // a storage view leaves unread (`values_read`).
    declared.retain(|value| {
        !context.literal_data.omitted(*value)
            && (read.contains(value)
                || (!context.literal_data.constructs(*value)
                    && !matches!(
                        func.values[value.0 as usize].kind,
                        OpKind::ClosureStatic
                            | OpKind::DispatchSlot(_)
                            | OpKind::FieldGet { .. }
                            | OpKind::GlobalGet(_)
                            | OpKind::Call { .. }
                            | OpKind::NativeMalloc { .. }
                            | OpKind::ArrayGet { .. }
                            | OpKind::Convert(_)
                            | OpKind::NativeStringView { .. }
                            | OpKind::RefusedString
                    )))
    });

    // A parameter nothing reads is an error under -Werror, and constant folding
    // produces them for real: `fixed(scale: 8) { return scale * scale }` folds
    // to `64` and stops looking at its argument. The signature still has to
    // match, so the parameter stays and is discarded explicitly.
    writer.indent();
    emit_parameter_locals(writer, func, context)?;
    writer.dedent();

    writer.indent();
    // The operations a block holds: the arena keeps the ones a fold pruned
    // with their block, and nothing names their storage.
    let held: rustc_hash::FxHashSet<ValueId> = func
        .blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .collect();
    let census = context.program.census;
    let mut frames = FrameSlots::default();
    for (index, op) in func.values.iter().enumerate() {
        let value = ValueId(u32::try_from(index).unwrap_or(0));
        let name = value_name(value);
        // A parameter is already declared by the signature, a value nothing
        // reads was dropped by dead-code elimination, and an operation that
        // produces nothing has nothing to hold — `void v4;` is not a variable.
        // A string built in the frame needs room for its code units, and the
        // statement names that room whether or not anything reads the result --
        // so the storage is declared on the strength of the *frame* rather than
        // of the value, above the skip below.
        //
        // Reachable since `for (const c of s)` existed: constant folding turns
        // `c.length` on a literal into a number, the slice becomes a call
        // nobody reads, and the assignment is dropped while the frame it writes
        // into is still named.
        //
        // **Only for a call a block holds.** A call in an arm a fold pruned --
        // the TypeScript side of a `Provided` question the target answers with
        // its kernel, as `String#json`'s escape loop is on C -- is never
        // emitted, and its frame was an unused variable `-Werror` refused.
        if let OpKind::Call {
            frame: Some(units), ..
        } = op.kind
            && held.contains(&value)
        {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_frame"),
                format!("NTS_FRAME_STRING({units}) {name}_frame;"),
                census.map(|_| context.census_site(func, value).result),
            );
        }
        if census.is_some()
            && held.contains(&value)
            && matches!(op.kind, OpKind::PromiseSubscribe { .. })
        {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_task"),
                format!("NtsTask {name}_task;"),
                Some(0),
            );
        }
        if matches!(op.kind, OpKind::Param(_))
            || matches!(op.ty, HirType::Void)
            || !declared.contains(&value)
            || cold_copies.moved(value)
        {
            continue;
        }
        let ty = c_type_of(context.program, &op.ty, &op.origin)?;
        if let OpKind::NativeLocal { count } = op.kind
            && let HirType::NativePointer(element) = &op.ty
        {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_storage"),
                format!("{} {name}_storage[{count}];", element.c_type()),
                census.map(|_| 0),
            );
        }
        // An int32's text is three scalars, with no descriptor or frame.
        if let OpKind::StringFragment {
            format: nts_core::hir::StringFormat::Int32(_),
            ..
        } = op.kind
        {
            writer.line(
                &op.origin,
                format!("uint32_t {name}_magnitude, {name}_length, {name}_negative;"),
            );
            continue;
        }
        if matches!(op.kind, OpKind::StringFragment { .. }) {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_storage"),
                format!("NtsStringFragment {name}_storage;"),
                census.map(|_| 0),
            );
        }
        // An object that does not escape lives here rather than on the heap, so
        // it needs storage as well as a pointer to it. Declared with the other
        // locals, which means one slot per allocation site rather than one per
        // execution of it -- correct precisely because nothing outlives the
        // iteration that made it.
        // A block's frame slot, beside the frame objects: see
        // `OpKind::NativeBlock`.
        if let OpKind::NativeBlock { .. } = op.kind {
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_block"),
                format!("struct __nts_block {name}_block;"),
                census.map(|_| 0),
            );
        }
        if let OpKind::ObjectNew { frame: true, .. } = op.kind {
            let layout = layout_of(context.program, &op.ty, &op.origin)?;
            frames.declare(
                writer,
                &op.origin,
                format!("{name}_frame"),
                format!("{} {name}_frame;", object_type_name(layout)),
                census.map(|_| context.census_site(func, value).result),
            );
        }
        writer.line(&op.origin, format!("{ty} {name};"));
    }

    declare_scratches(writer, func, context)?;
    // An array's element storage, loaded once before a loop for the loop's
    // element accesses (`hir::array_storage`).
    super::memory::declare_storage(writer, func, context)?;
    // A string's header, loaded once before a loop for the loop's reads of it
    // (`hir::string_units`).
    if let Some(views) = context.string_views {
        for at in 0..views.views.len() {
            writer.line(&func.origin, format!("NtsUnits {};", units_name(at)));
        }
    }
    if census.is_some() {
        writer.line(
            &func.origin,
            "uint64_t __nts_census_scope = nts_census_site(UINT64_C(0));",
        );
    }
    writer.dedent();

    // Only blocks something actually jumps to need a label, and an unreferenced
    // label is a warning in every C compiler worth using. "Actually" is the load-
    // bearing word: a jump to the next block in this order emits no `goto`, so
    // the successor edge exists in the HIR and no label is needed for it. This
    // has to mirror the rule in `emit_terminator` exactly or the two disagree.
    let mut targeted = rustc_hash::FxHashSet::default();
    for (position, block) in order.iter().enumerate() {
        let next = order.get(position + 1).copied();
        match &func.blocks[block.0 as usize].terminator {
            Terminator::Jump { target, .. } if next == Some(*target) => {}
            terminator => targeted.extend(terminator.successors()),
        }
    }

    for (position, block) in order.iter().enumerate() {
        let next = order.get(position + 1).copied();
        emit_block(
            writer,
            func,
            *block,
            next,
            (targeted.contains(block), cold_copies, adopted),
            context,
            &frames,
        )?;
    }
    Ok(())
}

fn emit_block(
    writer: &mut CodeWriter,
    func: &Func,
    block: BlockId,
    next: Option<BlockId>,
    (labelled, cold_copies, adopted): (bool, &ColdCopies, &[ValueId]),
    context: &Context<'_>,
    frames: &FrameSlots<'_>,
) -> Result<(), Diagnostic> {
    let record = &func.blocks[block.0 as usize];
    let cold = cold_copies.blocks[block.0 as usize].then_some(cold_copies);
    let origin = func
        .values
        .get(record.ops.first().map_or(0, |v| v.0 as usize))
        .map_or_else(|| func.origin.clone(), |op| op.origin.clone());

    if labelled {
        writer.line(&origin, format!("{}:;", block_label(block)));
    }
    writer.indent();

    let mut suspension_slots = FrameSlots::default();
    for &value in &record.ops {
        if context.literal_data.omitted(value) {
            continue;
        }
        if context.literal_data.constructs(value) {
            literal_data::construct(writer, func, value, context);
            continue;
        }
        if cold_copies.moved(value) {
            continue;
        }
        let op = func.value(value);
        let sites = context.census_site(func, value).packed();
        if sites != 0 {
            writer.line(
                &op.origin,
                format!("(void)nts_census_site(UINT64_C({sites}));"),
            );
        }
        if context.program.census.is_some()
            && let OpKind::Suspend { frame, resume, .. } = &op.kind
        {
            let slot = format!("{}_task", value_name(value));
            let resume = context.program.function(resume);
            let frame = value_name(*frame);
            suspension_slots.declare(
                writer,
                &op.origin,
                slot.clone(),
                format!("NtsTask {slot} = {{ &{resume}, 0, {frame} }};"),
                Some(0),
            );
        }
        emit_op(writer, func, value, context, cold)?;
        if sites != 0 {
            writer.line(&op.origin, "(void)nts_census_site(UINT64_C(0));");
        }
    }
    if let Some(views) = context.string_views {
        for &at in views.at_end(block) {
            load_units(writer, func, context, views, at);
        }
    }
    if let Some(views) = context.array_views {
        for &at in views.at_end(block) {
            super::memory::load_storage(writer, func, context, at, &views.views[at])?;
        }
    }
    if matches!(record.terminator, Terminator::Return(_)) {
        // Every way out of an export releases what it adopted on entry; a
        // throw leaves through a return too, with the throw pending.
        for &value in adopted {
            let copy = adopted_name(value);
            writer.line(
                &origin,
                format!(
                    "if (__builtin_expect({copy} != NULL, 0)) nts_release((NtsHeader *){copy});"
                ),
            );
        }
    }
    if context.program.census.is_some() && matches!(record.terminator, Terminator::Return(_)) {
        suspension_slots.release(writer);
        frames.release(writer);
        writer.line(&origin, "(void)nts_census_site(__nts_census_scope);");
    } else if !suspension_slots.0.is_empty() {
        return Err(Diagnostic::error(
            "NTS2007",
            "a suspension task must leave its frame at a return",
            origin.location,
        ));
    }
    emit_terminator(writer, func, block, next, &origin, context);

    writer.dedent();
    Ok(())
}

/// The local holding view `at`'s loads.
pub(super) fn units_name(at: usize) -> String {
    format!("__nts_units{at}")
}

/// Load view `at` of `views`: the string's data pointer, length and width.
/// A string stored inline has its units right after its header, which is an
/// address and not a load.
fn load_units(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    views: &nts_core::hir::string_units::FuncViews,
    at: usize,
) {
    let string = views.views[at].string;
    let helper = if context.inline_string(func, string) {
        "nts_inline_units"
    } else {
        "nts_units"
    };
    writer.line(
        &func.values[string.0 as usize].origin,
        format!("{} = {helper}({});", units_name(at), value_name(string)),
    );
}

#[derive(Default)]
pub(super) struct FrameSlots<'a>(Vec<FrameSlot<'a>>);

struct FrameSlot<'a> {
    name: String,
    origin: &'a Origin,
    site: u32,
}

impl<'a> FrameSlots<'a> {
    pub(super) fn declare(
        &mut self,
        writer: &mut CodeWriter,
        origin: &'a Origin,
        name: String,
        declaration: String,
        site: Option<u32>,
    ) {
        writer.line(origin, declaration);
        if let Some(site) = site {
            let slot = FrameSlot { name, origin, site };
            slot.hook(writer, true);
            self.0.push(slot);
        }
    }

    pub(super) fn release(&self, writer: &mut CodeWriter) {
        for slot in &self.0 {
            slot.hook(writer, false);
        }
    }
}

impl FrameSlot<'_> {
    fn hook(&self, writer: &mut CodeWriter, entering: bool) {
        let Self { name, origin, site } = self;
        writer.line(
            origin,
            format!(
                "nts_census_frame(&{name}, {site}, sizeof {name}, {});",
                u32::from(entering)
            ),
        );
    }
}

/// The two operations `hir::suspend` deals in.
///
/// `Await` never reaches here: the pass rewrites every one away, so arriving
/// with one means an `async` function was transformed by nobody, and there is
/// no C for "stop here and come back later".
pub(super) fn suspension(
    op: &nts_core::hir::Op,
    name: &str,
    program: &Emission<'_>,
) -> Result<String, Diagnostic> {
    match &op.kind {
        // `drop` is null: the frame is released by the resumption that runs it,
        // and a task the queue discards instead is one the runtime never had --
        // the subscription either keeps the task or hands it to the microtask
        // queue.
        OpKind::Suspend {
            promise,
            frame,
            resume,
            shared,
        } => {
            let helper = suspension_helper(promise.is_some(), *shared);
            let task = if program.census.is_some() {
                format!("{name}_task")
            } else {
                format!(
                    "(NtsTask){{ &{}, 0, {} }}",
                    program.function(resume),
                    value_name(*frame)
                )
            };
            Ok(if let Some(promise) = promise {
                format!("{helper}({}, {task});", value_name(*promise))
            } else {
                // An already available value resumes directly on the queue.
                format!("{helper}({task});")
            })
        }
        _ => Err(Diagnostic::error(
            "NTS2007",
            "an `await` reached code generation",
            op.origin.location,
        )),
    }
}

/// One scratch per parallel-copy cycle depth **and per C type**: a cycle swaps
/// values of its own type, and that type is whatever the values are --
/// `double` was every scratch's once, which is right for numbers and C that
/// does not compile for two arrays swapped in a loop (`t0 = a; a = b; b = t0;`).
fn declare_scratches(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let mut scratches = std::collections::BTreeSet::new();
    for block in &func.blocks {
        for (target, args) in destruct::outgoing(&block.terminator) {
            for copy in destruct::edge_copies(&func.blocks[target.0 as usize].params, &args) {
                if let Copy::Save { temp, from } = copy {
                    let ty = c_type_of(context.program, &func.value(from).ty, &func.origin)?;
                    scratches.insert((scratch_name(temp, &ty), ty));
                }
            }
        }
    }
    for (name, ty) in &scratches {
        writer.line(&func.origin, format!("{ty} {name};"));
    }
    Ok(())
}

/// The scratch a parallel copy saves a value of C type `ty` into: one per
/// cycle depth and type, so the name carries both.
fn scratch_name(temp: u32, ty: &str) -> String {
    let spelled: String = ty
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c
            } else if c == '*' {
                'p'
            } else {
                '_'
            }
        })
        .collect();
    format!("__nts_t{temp}_{spelled}")
}

fn emit_terminator(
    writer: &mut CodeWriter,
    func: &Func,
    block: BlockId,
    next: Option<BlockId>,
    origin: &Origin,
    context: &Context<'_>,
) {
    let record = &func.blocks[block.0 as usize];

    // The copies an edge implies run before control leaves. A saved value
    // goes into the scratch of its own C type, and comes out of it with the
    // cast a move would have had.
    let emit_edge = |writer: &mut CodeWriter, target: BlockId, args: &[ValueId]| {
        let params = &func.blocks[target.0 as usize].params;
        let mut saved: Vec<(u32, ValueId)> = Vec::new();
        let scratch = |temp: u32, from: ValueId| {
            let ty = c_type_of(context.program, &func.value(from).ty, origin)
                .unwrap_or_else(|_| "double".to_owned());
            scratch_name(temp, &ty)
        };
        for copy in destruct::edge_copies(params, args) {
            let text = match copy {
                Copy::Move { to, from } => format!(
                    "{} = {}{};",
                    value_name(to),
                    upcast(func, context, &func.value(to).ty, from),
                    value_name(from)
                ),
                Copy::Save { temp, from } => {
                    saved.push((temp, from));
                    format!("{} = {};", scratch(temp, from), value_name(from))
                }
                Copy::Restore { to, temp } => {
                    let Some(&(_, from)) = saved.iter().rev().find(|(held, _)| *held == temp)
                    else {
                        continue;
                    };
                    format!(
                        "{} = {}{};",
                        value_name(to),
                        upcast(func, context, &func.value(to).ty, from),
                        scratch(temp, from)
                    )
                }
            };
            writer.line(origin, text);
        }
    };

    match &record.terminator {
        Terminator::Return(Some(value)) => {
            // A derived reference where a base is declared. The layout is base
            // first so the pointer is already right; C wants to be told.
            let cast = upcast(func, context, &func.return_type, *value);
            writer.line(origin, format!("return {cast}{};", value_name(*value)));
        }
        Terminator::Return(None) => writer.line(origin, "return;"),
        Terminator::Unreachable | Terminator::FellThrough => {
            // A claim the compiler made. Saying so lets the C compiler optimize on
            // it, and makes a violated claim a crash rather than a fall-through.
            //
            // The same code for both, and safe for the second only because the
            // verifier has already established that a `FellThrough` block is
            // unreachable. It is what this rendered before that check existed
            // that made the check worth having: a setter with a wrong return
            // type came out as a store followed by this line, which the C
            // compiler read as a licence to compute anything at all.
            writer.line(origin, "__builtin_unreachable();");
        }
        Terminator::Jump { target, args } => {
            emit_edge(writer, *target, args);
            // The block order exists so this is usually free.
            if next != Some(*target) {
                writer.line(origin, format!("goto {};", block_label(*target)));
            }
        }
        Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => {
            // Each arm's copies belong to that arm, so they are emitted inside it.
            writer.line(origin, format!("if ({}) {{", value_name(*cond)));
            writer.nested(|writer| {
                emit_edge(writer, *then_target, then_args);
                writer.line(origin, format!("goto {};", block_label(*then_target)));
            });
            writer.line(origin, "} else {");
            writer.nested(|writer| {
                emit_edge(writer, *else_target, else_args);
                writer.line(origin, format!("goto {};", block_label(*else_target)));
            });
            writer.line(origin, "}");
        }
    }
}
