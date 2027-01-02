use super::context::{Context, Emission};
use super::functions::value_name;
use super::layouts::layout_of;
use super::types::c_type_of;
use super::{com, dispatch_abi, objc};
use nts_codegen_common::CodeWriter;
use nts_core::hir::{Callee, Func, HirType, ManagedType, OpKind, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;

/// Every parameter the runtime declares as `NtsHeader *`, by helper and
/// position.
///
/// The runtime stores one reference slot for every payload, so a helper that
/// takes *any* managed value names the base header and the caller supplies the
/// class. Our value has the class -- `NtsArray *`, `NtsObj_Foo *` -- and C
/// rejects the narrowing on the way in, so the cast is written here.
///
/// This was a hand-kept list of the four positions someone had hit, and it went
/// stale three times: `nts_promise_fulfill_tagged` is the same helper as
/// `nts_promise_fulfill_reference` with a tag, one line below it in the header,
/// and an `async` function returning an array is the most ordinary program that
/// reaches it. So it is no longer kept by hand. The header is the authority,
/// every position it declares is here, and `the_erasures_still_match_the_header`
/// reads it back out of clang.
///
/// Listing a position the emitter never reaches costs nothing: a cast to
/// `NtsHeader *` on a value that is already one is a cast to its own type.
// nts_access_key_description and nts_table_membership take NtsValue, so they
// need no erased-class row.
pub(super) const ERASES_CLASS: &[(&str, usize)] = &[
    ("nts_array_join_any", 0),
    ("nts_array_new_in", 0),
    ("nts_array_new_uninitialized_in", 0),
    ("nts_array_push_in", 0),
    ("nts_array_push_ref_in", 0),
    ("nts_array_push_value_in", 0),
    ("nts_array_to_string", 0),
    ("nts_bigint_view_to_string", 0),
    ("nts_bound_function_to_string", 0),
    ("nts_callback_task", 0),
    ("nts_closure_lend", 0),
    ("nts_closure_lend_once", 0),
    ("nts_coercing_object_to_string", 0),
    ("nts_concat_into", 0),
    ("nts_enqueue_job", 0),
    ("nts_environment_install_platform", 0),
    ("nts_function_to_string", 0),
    ("nts_node_timer_arm", 0),
    ("nts_number_to_string_into", 0),
    ("nts_object_new_in", 0),
    ("nts_object_reclaim", 0),
    ("nts_object_to_string", 0),
    ("nts_presence_clear", 0),
    ("nts_presence_clear_fn", 0),
    ("nts_presence_has", 0),
    ("nts_presence_has_error_message", 0),
    ("nts_presence_has_fn", 0),
    ("nts_presence_init", 0),
    ("nts_presence_init_fn", 0),
    ("nts_presence_set", 0),
    ("nts_presence_set_error_message", 0),
    ("nts_presence_set_fn", 0),
    ("nts_promise_fulfill_reference", 1),
    ("nts_promise_fulfill_tagged", 1),
    ("nts_promise_reject", 1),
    ("nts_region_detach", 0),
    ("nts_region_end_call", 0),
    ("nts_region_hold", 0),
    ("nts_region_keep", 0),
    ("nts_region_keep", 1),
    ("nts_release", 0),
    ("nts_release_foreign", 0),
    ("nts_release_inline_string", 0),
    ("nts_retain", 0),
    ("nts_set_timeout", 0),
    ("nts_str_at_into", 0),
    ("nts_str_char_at_into", 0),
    ("nts_str_slice_into", 0),
    ("nts_str_substring_general", 0),
    ("nts_str_substring_into", 0),
    ("nts_str_substring_into_fn", 0),
    ("nts_string_from_char_code_into", 0),
    ("nts_string_from_code_point_into", 0),
    ("nts_tag_of_reference", 0),
    ("nts_value_eq_reference", 1),
    ("nts_value_of_reference", 0),
    ("nts_view_to_string", 0),
];

pub(super) fn erases_class(callee: &Callee, at: usize) -> bool {
    matches!(callee, Callee::External(name) if ERASES_CLASS.binary_search(&(name.as_str(), at)).is_ok())
}

/// Whether a runtime helper *returns* a managed reference of any class.
///
/// The mirror of [`erases_class`], and it needs the same treatment for the
/// same reason: the runtime stores one reference slot for every payload, so it
/// hands back `NtsHeader *` and the caller supplies the class. The caller can,
/// because the payload's representation is in the type -- that is what
/// `ManagedType::Promise` carries it for.
///
/// A string and an object both went unnoticed here, because assigning to a
/// `NtsString *` from a `NtsHeader *` is the typedef and C allows it. An array
/// payload is the first one C objects to, which is a warning about how narrow
/// the accident of a passing test can be.
pub(super) fn erases_result(callee: &Callee) -> bool {
    matches!(callee, Callee::External(name) if matches!(name.as_str(), "nts_promise_reference" | "nts_environment_platform" | "nts_region_detach"))
}

fn callee_name(callee: &Callee) -> &str {
    match callee {
        Callee::Direct(target)
        | Callee::External(target)
        | Callee::Virtual {
            declared: target, ..
        } => target.as_str(),
        Callee::Native(target) => &target.name,
        Callee::Closure { .. } => "",
    }
}

/// The function a dispatch through `slot` reaches on `receiver`.
///
/// An interface field's selector falls back to its family's default where the
/// receiver's class has no row: see `nts_family_row`.
fn dispatched_entry(
    context: &Context<'_>,
    slot: u32,
    receiver: &str,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    let program = context.program;
    let default = program.interface_access.default_for(slot);
    let column = native_column(program, slot, origin)?;
    Ok(default.map_or_else(
        || format!("{receiver}->header.descriptor->methods[{column}]"),
        |default| {
            format!(
                "nts_family_row({receiver}->header.descriptor, {column}u, (void *){})",
                program.dispatch_abi.reference(
                    program,
                    default,
                    &mut context.uses.borrow_mut().dispatch,
                )
            )
        },
    ))
}

/// A call: static, external, or through the receiver's dispatch table.
pub(super) fn call_text(
    func: &Func,
    name: &str,
    value: ValueId,
    callee: &Callee,
    args: &[ValueId],
    context: &Context<'_>,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    // A virtual call names the implementation the receiver's *static* type would
    // reach. That is not the one that runs -- the table decides that -- but it
    // gives the call its logical signature; the shared entry plan appends
    // any unused physical tail that this selector requires.
    //
    // A *closure* call has no such declaration -- every closure of a type has
    // its own implementation -- so its signature comes from the call site
    // instead, which knows the argument types and the result type exactly.
    let target = callee_name(callee);

    // A derived object passed where a base is expected. The layout is base
    // first, so the two agree on every field the base has and the cast is a
    // no-op -- but C will not take one pointer for the other without being told,
    // and `super(...)` does exactly this.
    //
    // Only an *up*cast is reachable here: TypeScript checked assignability
    // before any of this ran, so an argument that is not the parameter's type is
    // a subtype of it.
    let declared = context.program.declaration(callee);
    let arguments = abi_arguments(func, callee, args, context, origin, declared)?;
    let call_name = match callee {
        Callee::Direct(target) => context.program.function(target),
        Callee::External(name) if name == "nts_check_or_grow_fn" => "nts_check_or_grow".to_owned(),
        Callee::External(name) if name == "nts_slot_or_grow_fn" => "nts_slot_or_grow".to_owned(),
        _ => target.to_owned(),
    };

    // The class a runtime or native helper hands its result back without:
    // a conversion of the *value*, so it belongs to the assignment below and
    // not to the call, which a discarded result still makes.
    let mut handed_back = None;
    let call = if let Callee::Closure { slot } = callee {
        let signature = closure_signature(func, value, args, context.program, origin)?;
        let slot = native_column(context.program, *slot, origin)?;
        let receiver = args
            .first()
            .map_or_else(|| "0".to_owned(), |value| value_name(*value));
        format!(
            "(({signature}){receiver}->header.descriptor->methods[{slot}])({})",
            arguments.join(", ")
        )
    } else if let Callee::Virtual { slot, .. } = callee {
        // The table stores untyped pointers, so the call spells the signature it
        // is making. `args[0]` is the receiver, and its descriptor is where the
        // table lives -- one load and one indirect call, which is what dispatch
        // costs when the compiler knows the whole hierarchy.
        let signature = virtual_signature(context.program, target, origin)?;
        let receiver = args
            .first()
            .map_or_else(|| "0".to_owned(), |value| value_name(*value));
        let entry = dispatched_entry(context, *slot, &receiver, origin)?;
        format!("(({signature}){entry})({})", arguments.join(", "))
    } else if let Callee::Native(native) = callee {
        let (call, managed) = native_call_expression(
            native,
            &arguments,
            context.program,
            &func.values[value.0 as usize].ty,
            origin,
        )?;
        handed_back = managed;
        call
    } else if matches!(callee, Callee::External(_))
        && matches!(
            func.values[value.0 as usize].kind,
            OpKind::Call { frame: Some(_), .. }
        )
    {
        // The `_into` form of the same helper, handed the storage declared
        // above. The frame is where the result lives; everything else about the
        // call is unchanged, which is the point of doing it this way rather than
        // with a second operation.
        format!(
            "{}_into(&{name}_frame.header, {})",
            call_name,
            arguments.join(", ")
        )
    } else if erases_result(callee) {
        // The runtime header returns a header pointer; the expression carries
        // the concrete managed type supplied by lowering.
        handed_back = Some(c_type_of(
            context.program,
            &func.values[value.0 as usize].ty,
            origin,
        )?);
        format!("{}({})", call_name, arguments.join(", "))
    } else {
        format!("{}({})", call_name, arguments.join(", "))
    };

    // A table entry is typed with the declared class's header; the value is
    // the static type's object.
    let wanted = &func.values[value.0 as usize].ty;
    let dispatched = if matches!(callee, Callee::Closure { .. } | Callee::Virtual { .. })
        && matches!(wanted, HirType::Managed(ManagedType::Object(_)))
    {
        Some(c_type_of(context.program, wanted, origin)?)
    } else {
        None
    };
    let cast = call_result_cast(declared, wanted, context, origin)?;

    // The recording this type exists for, at the one place a named call is
    // actually spelled: every later step just writes the returned text.
    // Recorded only once the call is known writable (the cast above is the
    // last thing that can refuse), and only for an external callee -- a
    // program function that happens to share a helper's name is spelled
    // through its own mangled C name, not the helper's.
    context.record_unicode_call(callee);

    // Every conversion above is of the result, so each is spelled only where
    // the result is assigned. A discarded result is a bare call statement:
    // converting a value nobody reads is an expression whose result is unused.
    // Nothing is owed for it here: a result that must be given back has its
    // release, which reads it, so it is assigned.
    Ok(if context.read.contains(&value) {
        let call = match handed_back {
            Some(ty) => format!("({ty}){call}"),
            None => call,
        };
        let call = match dispatched {
            Some(ty) => format!("({ty})({call})"),
            None => call,
        };
        match cast {
            Some(ty) => format!("{name} = ({ty}){call};"),
            None => format!("{name} = {call};"),
        }
    } else {
        // The call still happens; only its result is unwanted.
        format!("{call};")
    })
}

fn abi_arguments(
    func: &Func,
    callee: &Callee,
    args: &[ValueId],
    context: &Context<'_>,
    origin: &Origin,
    declared: Option<&Func>,
) -> Result<Vec<String>, Diagnostic> {
    let mut arguments = call_arguments(func, callee, args, context, origin, declared);
    if matches!(callee, Callee::Closure { .. } | Callee::Virtual { .. }) {
        for (at, argument) in args.iter().enumerate() {
            let ty = &func.value(*argument).ty;
            if at == 0 || matches!(ty, HirType::Managed(ManagedType::Object(_))) {
                arguments[at] = format!("(NtsHeader *){}", value_name(*argument));
            }
        }
    }
    if let Some(at) = dispatch_abi::slot_argument(callee)
        && let Some(value) = args.get(at)
        && let OpKind::DispatchSlot(selector) = func.value(*value).kind
    {
        let column = context
            .program
            .dispatch_abi
            .callbacks
            .column(selector)
            .ok_or_else(|| {
                Diagnostic::error(
                    "NTS2006",
                    "a runtime callback has no compatible C ABI column",
                    origin.location,
                )
            })?;
        arguments[at] = format!("{column}u");
    }
    match (callee, declared) {
        (Callee::Closure { .. }, _) => dispatch_abi::Convention::Internal
            .arguments(args.iter().map(|arg| &func.value(*arg).ty), &mut arguments),
        (Callee::Virtual { .. }, Some(declared)) => {
            context
                .program
                .dispatch_arguments(declared, &mut arguments)?;
        }
        (Callee::Direct(_), Some(declared)) => {
            context.program.direct_arguments(declared, &mut arguments)?;
        }
        _ => {}
    }
    Ok(arguments)
}

fn call_arguments(
    func: &Func,
    callee: &Callee,
    args: &[ValueId],
    context: &Context<'_>,
    origin: &Origin,
    declared: Option<&Func>,
) -> Vec<String> {
    args.iter()
        .enumerate()
        .map(|(at, argument)| {
            if let Callee::Native(native) = callee
                && let Some(nts_core::hir::native::Type::Managed(_)) = native.parameters.get(at)
            {
                return format!(
                    "({}){}",
                    native.parameters[at].c_type(),
                    value_name(*argument)
                );
            }
            // A runtime helper that takes a managed reference of *any* class
            // is declared in the header as `NtsHeader *`, and the emitter has
            // no signature for it -- `declared` only covers functions the
            // program itself defines. A string is already an `NtsHeader`, so
            // this went unnoticed until an object payload reached one.
            if erases_class(callee, at) {
                return format!("(NtsHeader *){}", value_name(*argument));
            }
            let wanted = declared.and_then(|func| func.params.get(at)).map(|p| &p.ty);
            let actual = &func.values[argument.0 as usize].ty;
            match wanted {
                Some(wanted)
                    if wanted != actual
                        && wanted.is_managed()
                        && !context.same_object_type(wanted, actual) =>
                {
                    match c_type_of(context.program, wanted, origin) {
                        Ok(ty) => format!("({ty}){}", value_name(*argument)),
                        Err(_) => value_name(*argument),
                    }
                }
                _ => value_name(*argument),
            }
        })
        .collect()
}

/// A result used at a different C object type than the callee declares.
///
/// `bump(): this` on a base class returns the base pointer, and a subclass
/// caller's `this` needs its own pointer spelling. Exact layout aliases need
/// none. Scalar conversions belong to specialization.
fn call_result_cast(
    declared: Option<&Func>,
    wanted: &HirType,
    context: &Context<'_>,
    origin: &Origin,
) -> Result<Option<String>, Diagnostic> {
    declared
        .filter(|declared| {
            declared.return_type != *wanted
                && wanted.is_managed()
                && !context.same_object_type(&declared.return_type, wanted)
        })
        .map(|_| c_type_of(context.program, wanted, origin))
        .transpose()
}

/// A native call, and the managed class its result converts to where it is
/// read: the caller spells that conversion only on an assignment.
fn native_call_expression(
    target: &nts_core::hir::native::Function,
    arguments: &[String],
    program: &Emission<'_>,
    result: &HirType,
    origin: &Origin,
) -> Result<(String, Option<String>), Diagnostic> {
    // A record crosses by value: each one read from the storage its argument
    // points at, and a record result assigned through the destination.
    let (arguments, destination) = by_value_arguments(target, arguments);
    let arguments = arguments.as_slice();
    // A send is refused a managed ABI where it is read, so the conversion
    // below is the whole of it.
    let mut managed = None;
    let call = if target.convention == nts_core::hir::native::Convention::Variable {
        // A constant: the variable itself, read where the value is used.
        program.native_name(target).to_owned()
    } else if let Some(send) = &target.send {
        objc::send_expression(target, send, arguments)
    } else if let Some(vtable) = &target.vtable {
        com::vtable_expression(target, vtable, arguments)
    } else {
        if matches!(target.result, nts_core::hir::native::Type::Managed(_)) {
            managed = Some(c_type_of(program, result, origin)?);
        }
        format!("{}({})", program.native_name(target), arguments.join(", "))
    };
    // A record result (the destination) and a managed one are exclusive.
    let call = match destination {
        Some(destination) => format!("*{destination} = {call}"),
        None => call,
    };
    Ok((call, managed))
}

/// The C arguments of a call through which records cross by value: `*vN` for
/// each record argument, and the destination -- the last HIR argument of a
/// call returning one -- taken off to be assigned through.
fn by_value_arguments(
    target: &nts_core::hir::native::Function,
    arguments: &[String],
) -> (Vec<String>, Option<String>) {
    use nts_core::hir::native::Type;
    let mut arguments: Vec<String> = arguments
        .iter()
        .enumerate()
        .map(|(at, argument)| match target.parameters.get(at) {
            Some(Type::Record(_)) => format!("*{argument}"),
            _ => argument.clone(),
        })
        .collect();
    let destination = target.destination().and_then(|_| arguments.pop());
    (arguments, destination)
}

/// A function-pointer type for calling a closure, taken from the call itself.
///
/// The receiver is the closure object, whose static type is the *function*
/// type -- an empty layout that every closure of that type has as its base. So
/// the pointer the table entry is called with is the same address the
/// implementation wants, and only the spelling differs.
fn closure_signature(
    func: &Func,
    value: ValueId,
    args: &[ValueId],
    program: &Emission<'_>,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    dispatch_abi::pointer_type(
        program,
        &func.value(value).ty,
        args.iter().map(|arg| &func.value(*arg).ty),
        "NtsHeader *",
        origin,
    )
}

/// A function-pointer type for calling one implementation of a virtual method.
pub(super) fn virtual_signature(
    program: &Emission<'_>,
    target: &str,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    let Some(func) = program.dispatch_abi.function_named(target) else {
        return Err(Diagnostic::error(
            "NTS2006",
            format!("no declaration for `{target}` to take a signature from"),
            origin.location,
        ));
    };
    dispatch_abi::pointer_type(
        program,
        &func.return_type,
        program.dispatch_abi.parameter_types(func),
        program.dispatch_abi.dispatch_receiver(func),
        origin,
    )
}

/// Module-scope variables, as file-scope storage.
///
/// `static` unless exported, so a name a program keeps to itself does not become
/// part of the artifact's ABI -- and so the linker can drop one nothing reads,
/// which is the same reachability argument `--gc-sections` makes for functions.
/// Where a closure's `call` sits in a descriptor's method table, published so
/// that hand-written C can reach it.
///
/// The compiler decides this number and nothing else can. `hir` puts a
/// closure's method *after* every named method in the program --
/// `closure_slot = hierarchy.slots.len()` -- so it is 0 only in a program that
/// declares no methods at all, and `nts_callback_call` indexes the table with
/// it directly: it casts `descriptor->methods[entry->slot]` to the callback's
/// signature and calls it, with no check that the entry is filled.
///
/// A binding that wants to post a compiled closure as a task has to pass that
/// slot to `nts_callback_task`, and neither it nor the runtime can work it out:
/// a descriptor's method table carries no count to scan for the one filled
/// entry. Measured across the built profile before this existed --
/// `async_hooks` 8, `diagnostics_channel` 5, `buffer` 5, `punycode` 0 -- which
/// is the worst possible distribution for a hardcoded constant, because the
/// module anyone tries first is the one where 0 happens to be right and the
/// three that matter dereference a null.
///
/// Each actual native reader checks the column independently of the planner.
pub(super) fn native_column(
    program: &Emission<'_>,
    selector: u32,
    origin: &Origin,
) -> Result<u32, Diagnostic> {
    program.native_column(selector).ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            format!("logical selector {selector} has no native dispatch column"),
            origin.location,
        )
    })
}

/// Emitted unconditionally. A program with no closures has nothing to call, so
/// the value is unused rather than wrong, and a declaration in `nts_runtime.h`
/// that some translation unit references must resolve in every link.
pub(super) fn emit_closure_call_slot(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
) -> Result<(), Diagnostic> {
    let slot = native_column(program, nts_core::hir::closure_call_slot(program), origin)?;
    writer.line(
        origin,
        format!("const uint32_t nts_closure_call_slot = {slot}u;"),
    );
    writer.blank(origin);
    Ok(())
}

/// The bridge's own name, as a value.
///
/// A function designator decays to a pointer to it, so there is no `&` and
/// nothing taken at run time: this is a link-time constant. Which bridge it is
/// comes from the closure's layout, the same route a virtual call takes.
pub(super) fn bridge_text(
    func: &Func,
    op: &nts_core::hir::Op,
    closure: ValueId,
    (signature, bridging): (&nts_core::hir::native::FnPointer, &nts_core::hir::Bridging),
    once: bool,
    name: &str,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let layout = layout_of(context.program, &func.value(closure).ty, &op.origin)?;
    let target = layout.closure_call().ok_or_else(|| {
        Diagnostic::error(
            "NTS2006",
            "a callback bridge whose closure publishes no function",
            op.origin.location,
        )
    })?;
    Ok(format!(
        "{name} = {};",
        nts_codegen_common::symbols::bridge_name(target, signature, once, bridging)
    ))
}
