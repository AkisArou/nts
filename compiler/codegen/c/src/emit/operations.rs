use super::calls::{call_text, native_column};
use super::context::Context;
use super::descriptors::{release_for, view_descriptor_name};
use super::fields::{open_field_chain, slot_load};
use super::functions::{units_name, value_name};
use super::globals::{global_name, upcast_to_global};
use super::layouts::instance_of;
use super::literals::{float_literal, integer_literal, literal_name};
use super::memory::memory_op;
use super::operators::{binary_text, erased_conversion, unary_text};
use super::types::c_type_of;
use super::{concat, objc, optional};
use nts_codegen_common::CodeWriter;
use nts_codegen_common::string_concat::ColdCopies;
use nts_core::hir::{Func, HirType, ManagedType, OpKind, ValueId};
use nts_diagnostics::Diagnostic;

/// `name = <global>;`: one module binding read, as a `GlobalGet` reads it
/// and as an array view rooted at one reads it again before its loop.
pub(super) fn global_load(
    program: &super::context::Emission<'_>,
    op: &nts_core::hir::Op,
    global: u32,
    name: &str,
) -> String {
    let read = slot_load(global_name(program, global), op.ty == HirType::Erased);
    format!("{name} = {read};")
}

#[allow(clippy::too_many_lines)] // Keep the exhaustive operation dispatch together.
pub(super) fn emit_op(
    writer: &mut CodeWriter,
    func: &Func,
    value: ValueId,
    context: &Context<'_>,
    cold: Option<&ColdCopies>,
) -> Result<(), Diagnostic> {
    let op = func.value(value);
    let name = value_name(value);
    let text = match &op.kind {
        OpKind::IndexPresent { .. } => {
            return Err(Diagnostic::error(
                "NTS2007",
                "an unexpanded indexed presence test reached code generation",
                op.origin.location,
            ));
        }
        OpKind::KeyIndex { key, names } => {
            let list = context.literals.names(names);
            let key = value_name(*key);
            if names.fields().is_empty() {
                format!("{name} = nts_key_index({key}, &__nts_names_{list});")
            } else {
                format!("{name} = __nts_find_name_{list}({key});")
            }
        }
        OpKind::Validation(_) => {
            return Err(Diagnostic::error(
                "NTS2007",
                "validation predicate lowering is not connected",
                op.origin.location,
            ));
        }
        OpKind::Optional { .. } | OpKind::OptionalDefined(_) | OpKind::OptionalPayload(_) => {
            optional::operation(func, value, context)?
        }
        OpKind::ConstUndefined if matches!(op.ty, HirType::PossiblyUndefined(_)) => {
            optional::operation(func, value, context)?
        }
        // Nothing to compute at the definition site. A parameter *is* the C
        // parameter; a block parameter is written by the edges that jump here;
        // a return is spelled by the terminator.
        OpKind::Param(_) | OpKind::BlockParam(_) | OpKind::Return(_) => return Ok(()),
        OpKind::DispatchSlot(_) if !context.read.contains(&value) => return Ok(()),
        // Answered by preparation's first step (`hir::features`); arriving with
        // one means a program was emitted unprepared.
        OpKind::Provided(helper) => {
            return Err(Diagnostic::error(
                "NTS2007",
                format!("`typeof {helper}` reached the emitter unanswered"),
                op.origin.location,
            ));
        }
        OpKind::ConstInt(v) => format!("{name} = {};", integer_literal(*v)),
        OpKind::ConstHandle(bits) => {
            let ty = c_type_of(context.program, &op.ty, &op.origin)?;
            format!("{name} = ({ty})(uintptr_t)UINT64_C({bits});")
        }
        // A concrete value becomes an erased one, and reading one back. Both
        // are one line and both can fail, so they live together in
        // `erased_conversion` rather than growing this match by twenty.
        OpKind::Erase { .. } | OpKind::Unerase { .. } => {
            erased_conversion(func, op, &name, &op.kind, context)?
        }
        OpKind::TagOf { value: at } => format!("{name} = nts_value_tag({});", value_name(*at)),
        // The helper fills one `NtsTask`. Census emission names its slot so
        // that the declaration and its lifetime can be checked.
        //
        // `repeating` is **false**, and `nts_callback_task`'s own documentation
        // says why it is the part not to get wrong: a task the host runs again
        // and again gives its reference back at `drop`, and releasing on every
        // round "frees the callback under the timer that is about to call it,
        // which is a use-after-free that leaves the trace right, the totals
        // balanced, and AddressSanitizer silent". A reaction runs once.
        OpKind::PromiseSubscribe {
            promise,
            reaction,
            slot,
        } => {
            let column = context
                .program
                .dispatch_abi
                .callbacks
                .column(*slot)
                .ok_or_else(|| {
                    Diagnostic::error(
                        "NTS2006",
                        "a reaction has no compatible C ABI column",
                        op.origin.location,
                    )
                })?;
            let task = format!(
                "nts_callback_task((NtsHeader *){}, {column}, false)",
                value_name(*reaction)
            );
            let task = if context.program.census.is_some() {
                let slot = format!("{name}_task");
                writer.line(&op.origin, format!("{slot} = {task};"));
                slot
            } else {
                task
            };
            format!("nts_promise_subscribe({}, {task});", value_name(*promise))
        }
        OpKind::InstanceOf {
            value: at, classes, ..
        } => instance_of(&name, func, *at, classes, context),
        // A view just made, given its class: the class's descriptor written
        // into it, unless the allocation failed and there is no view.
        OpKind::ViewOfClass { view, class } => {
            let subject = value_name(*view);
            let Some(described) = context.program.view_classes.get(*class) else {
                return Err(Diagnostic::error(
                    "NTS2009",
                    "a view made as a class this program has no descriptor for",
                    op.origin.location,
                ));
            };
            format!(
                "if ({subject}) {subject}->header.descriptor = &{}.descriptor;",
                view_descriptor_name(described)
            )
        }
        // The absent reference. Typed, because C distinguishes a null
        // `NtsString *` from a null `NtsObj_Point *` even though the address is
        // the same one.
        // The absent value in an erased slot is a tag, not a null pointer:
        // there is nothing to point at and `undefined` is a kind of value here
        // rather than the absence of one.
        // Erased, the two are different values and carry different tags --
        // which is the whole reason a union holding both cannot be a pointer.
        OpKind::ConstNull if op.ty == HirType::Erased => {
            format!("{name} = nts_value_of_null();")
        }
        OpKind::ConstUndefined if op.ty == HirType::Erased => {
            format!("{name} = nts_value_of_undefined();")
        }
        // As a pointer, they are the same address -- and only one of them can
        // reach a given pointer, because a type holding both is erased instead.
        OpKind::ConstNull | OpKind::ConstUndefined => {
            let ty = c_type_of(context.program, &op.ty, &op.origin)?;
            format!("{name} = ({ty})0;")
        }
        // Enough digits to round-trip an f64 exactly. Fewer would change the
        // program's arithmetic.
        OpKind::ConstFloat(v) => format!("{name} = {};", float_literal(*v)),
        OpKind::DispatchSlot(slot) => format!(
            "{name} = {};",
            float_literal(f64::from(native_column(
                context.program,
                *slot,
                &op.origin
            )?))
        ),
        // The cached, required lookup a class send makes (`emit/objc.rs`).
        OpKind::ObjcClass { name: class, .. } => {
            format!(
                "{name} = {}();",
                nts_codegen_common::objc::class_symbol(class)
            )
        }
        OpKind::ObjcSelector { name: selector } => {
            format!(
                "{name} = {}();",
                nts_codegen_common::objc::selector_symbol(selector)
            )
        }
        // The size is this target's, so it is resolved here and not in HIR.
        OpKind::NativeSizeOf(storage) => {
            let shape =
                nts_core::hir::layout::native_shape(storage, context.abi).ok_or_else(|| {
                    Diagnostic::error(
                        "NTS2006",
                        "sizeof needs a complete native layout",
                        op.origin.location,
                    )
                })?;
            format!("{name} = {};", float_literal(f64::from(shape.size)))
        }
        OpKind::StringUnitAt {
            string,
            index,
            checked,
        } => {
            let inline = context.inline_string(func, *string);
            let viewed = context.string_views.and_then(|views| views.read(value));
            // Proven inside the string, so there is no NaN to produce and no
            // range to test: a load, and the index is already an integer.
            if let Some((at, _)) = viewed {
                let units = units_name(at);
                let integral = func.value(*index).ty.is_scalar()
                    && !matches!(func.value(*index).ty, HirType::Float { .. });
                match (*checked, integral) {
                    (true, true) => format!(
                        "{name} = nts_units_char_code_at_int({units}, {});",
                        value_name(*index)
                    ),
                    (true, false) => format!(
                        "{name} = nts_units_char_code_at({units}, {});",
                        value_name(*index)
                    ),
                    (false, _) => format!(
                        "{name} = nts_units_at({units}, (uint32_t){});",
                        value_name(*index)
                    ),
                }
            } else if *checked {
                // An index specialization already made an integer does not go
                // back through a double to be range-tested. The general form
                // has to -- `s.charCodeAt(0.5)` is index 0 -- and paying that
                // per character is what the unchecked path exists to avoid,
                // which the checked path was quietly undoing.
                let integral = func.value(*index).ty.is_scalar()
                    && !matches!(func.value(*index).ty, HirType::Float { .. });
                let helper = match (inline, integral) {
                    (true, true) => "nts_inline_char_code_at_int",
                    (true, false) => "nts_inline_char_code_at",
                    (false, true) => "nts_str_char_code_at_int",
                    (false, false) => "nts_str_char_code_at",
                };
                format!(
                    "{name} = {helper}({}, {});",
                    value_name(*string),
                    value_name(*index)
                )
            } else {
                let helper = if inline {
                    "nts_inline_unit"
                } else {
                    "nts_unit"
                };
                format!(
                    "{name} = {helper}({}, (uint32_t){});",
                    value_name(*string),
                    value_name(*index)
                )
            }
        }
        // A module binding load only element accesses a storage view serves
        // read is read by nothing in C (`values_read`).
        OpKind::GlobalGet(global) => {
            if !context.read.contains(&value) {
                return Ok(());
            }
            global_load(context.program, op, *global, &name)
        }
        // A derived object stored where a base is declared, which for a global
        // is `let drain: Drain | undefined` holding an arrow: the closure's
        // class extends the signature's, so the two agree on every field and
        // the cast is a no-op -- but C will not take one pointer for the other
        // without being told, exactly as it will not at a call.
        //
        // The *alias* is what makes this visible. An inferred `let` takes the
        // closure's own class and needs nothing; a declared function type gives
        // the slot the signature's class, so the profile meets this where it
        // writes its host contracts down rather than everywhere it uses a
        // callback. Four sites in `events`, four in `stream`, three in `fs`.
        //
        // Only an *up*cast is reachable: TypeScript checked assignability
        // before any of this ran.
        OpKind::GlobalSet { global, value } => format!(
            "{} = {}{};",
            global_name(context.program, *global),
            upcast_to_global(*global, *value, func, context, &op.origin),
            value_name(*value)
        ),
        OpKind::ConstBool(v) => format!("{name} = {v};"),
        // A literal is immutable and known now, so it is static data rather
        // than an allocation. This is the difference between a string-heavy
        // program allocating once at startup and allocating in a loop.
        OpKind::ConstString(text) => {
            let literal = literal_name(context.literals, text);
            format!("{name} = (NtsString *)(void *)&{literal};")
        }
        OpKind::RegExpMatcher(matcher) => {
            let id = context.program.regexps.index(matcher);
            format!("{name} = (void *)&__nts_regexp_{id};")
        }
        OpKind::ConstTemplate { site, .. } => {
            context.literals.template(*site);
            format!("{name} = (NtsArray *)(void *)&__nts_template_{site};")
        }
        // An int32's text as three scalars, with what its input's facts proved
        // there (`hir::Digits`): no descriptor, and the digits are written at
        // the copy (`nts_str_concat_write_u32`).
        OpKind::StringFragment {
            input,
            format: nts_core::hir::StringFormat::Int32(digits),
        } => {
            use nts_core::hir::DigitSign;
            let input = value_name(*input);
            let (negative, magnitude) = match digits.sign {
                DigitSign::NonNegative => ("0u".to_owned(), format!("(uint32_t){input}")),
                DigitSign::Negative => ("1u".to_owned(), format!("0u - (uint32_t){input}")),
                DigitSign::Either => (
                    format!("(uint32_t)({input} < 0)"),
                    format!("{name}_negative != 0u ? 0u - (uint32_t){input} : (uint32_t){input}"),
                ),
            };
            writer.line(&op.origin, format!("{name}_negative = {negative};"));
            writer.line(&op.origin, format!("{name}_magnitude = {magnitude};"));
            format!(
                "{name}_length = nts_str_u32_length({name}_magnitude, {}u, {}u) + {name}_negative;",
                digits.min, digits.max
            )
        }
        OpKind::StringFragment { input, format } => {
            let input = value_name(*input);
            let arguments = match format {
                nts_core::hir::StringFormat::BigInt => {
                    format!("(uint64_t){input}, (uint64_t)((unsigned __int128){input} >> 64)")
                }
                _ => input,
            };
            writer.line(
                &op.origin,
                format!("{}(&{name}_storage, {arguments});", format.helper()),
            );
            format!("{name} = &{name}_storage;")
        }
        OpKind::ConcatParts(parts) => {
            concat::emit_site(writer, func, value, parts, cold, context);
            return Ok(());
        }
        OpKind::Binary { op: bin, lhs, rhs } => binary_text(
            func,
            op,
            &name,
            *bin,
            *lhs,
            *rhs,
            (
                func.exact.contains_key(&value),
                context.inline_comparison_mask(func, *lhs, *rhs),
            ),
        ),
        OpKind::Call { callee, args, .. } => {
            call_text(func, &name, value, callee, args, context, &op.origin)?
        }
        OpKind::Unary { op: un, operand } => {
            unary_text(func, &name, *un, *operand, &op.ty, &op.origin)?
        }
        OpKind::NativeLocal { .. }
        | OpKind::NativeMalloc { .. }
        | OpKind::NativeFree { .. }
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeLoad { .. }
        | OpKind::NativeStore { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. }
        | OpKind::ObjectNew { .. }
        | OpKind::ClosureStatic
        | OpKind::NativeBridge { .. }
        | OpKind::CellReady { .. }
        | OpKind::FieldGet { .. }
        | OpKind::SharedFieldGet { .. }
        | OpKind::FieldSet { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::Length(_)
        | OpKind::ArrayGet { .. }
        | OpKind::ArraySet { .. }
        | OpKind::RecordSlot { .. }
        | OpKind::RecordField { .. }
        | OpKind::Await { .. }
        | OpKind::Yield { .. }
        | OpKind::OwnFrame
        | OpKind::Suspend { .. } => return memory_op(writer, func, value, context),
        OpKind::OpenFieldGet { object, arms } => {
            return open_field_chain(writer, func, value, *object, arms, None, context);
        }
        OpKind::OpenFieldSet {
            object,
            arms,
            value: stored,
        } => {
            return open_field_chain(writer, func, value, *object, arms, Some(*stored), context);
        }
        OpKind::DelegateInvoke { signature } => {
            format!(
                "{name} = (void *){};",
                nts_codegen_common::com::delegate_invoke_symbol(signature)
            )
        }
        OpKind::NativeBlock {
            invoke,
            context,
            signature,
        } => objc::block_expression(
            &name,
            &value_name(*invoke),
            &value_name(*context),
            signature,
        ),
        // An erased value is not a pointer to cast: it is sixteen bytes that
        // hold one only when the tag says so, and the runtime helper is where
        // that question is asked. The compiler emits the same retain and
        // release it would for a reference and lets the tag decide -- which is
        // exactly the branch that specializing a site by its reaching
        // representations would remove.
        OpKind::Retain(object) | OpKind::Release(object) => {
            use nts_codegen_common::counting::{Counter, counter};
            let retain = matches!(op.kind, OpKind::Retain(_));
            let operand = value_name(*object);
            match counter(&func.value(*object).ty)
                .map_err(|why| Diagnostic::error("NTS2007", why, op.origin.location))?
            {
                Counter::Runtime if retain => format!("nts_retain((NtsHeader *){operand});"),
                Counter::Runtime if context.inline_string(func, *object) => {
                    format!("nts_release_inline_string((NtsHeader *){operand});")
                }
                Counter::Runtime => format!(
                    "{}((NtsHeader *){operand});",
                    release_for(context.program, context.typed, &func.value(*object).ty)
                ),
                Counter::Tagged if retain => format!("nts_value_retain({operand});"),
                Counter::Tagged => format!("nts_value_release({operand});"),
                Counter::Foreign(counting) => {
                    format!("{}((void *){operand});", counting.called(retain))
                }
            }
        }
        OpKind::FieldView { value: operand, .. } => {
            let target = c_type_of(context.program, &op.ty, &op.origin)?;
            format!("{name} = ({target}){};", value_name(*operand))
        }
        // A cast has no effect, so one nothing reads in C is not emitted: the
        // remainder `float_remainder` answers from the integers beneath its
        // operands leaves exactly that behind (`operands_in_c`). So does a
        // refusal test, which reads its built string's length and not the
        // refused string.
        OpKind::Convert(_) | OpKind::NativeStringView { .. } | OpKind::RefusedString
            if !context.read.contains(&value) =>
        {
            return Ok(());
        }
        // What a string-building helper answers past the language's limit
        // (`hir::string_limit`).
        OpKind::RefusedString => format!("{name} = NTS_REFUSED_STRING;"),
        // The string itself, as the opaque type C reads it through.
        OpKind::NativeStringView { string } => {
            let target = c_type_of(context.program, &op.ty, &op.origin)?;
            format!("{name} = ({target}){};", value_name(*string))
        }
        OpKind::Convert(operand) => {
            // A C cast. Between an integer and a double this is one instruction,
            // and every one is a place specialization decided two adjacent
            // values should live in different machine types.
            let target = c_type_of(context.program, &op.ty, &op.origin)?;
            let source = value_name(*operand);
            if matches!(
                func.value(*operand).ty,
                HirType::Managed(ManagedType::Template)
            ) && matches!(op.ty, HirType::Managed(ManagedType::Array(_)))
            {
                format!("{name} = ({target})nts_array_writable((NtsArray *){source});")
            } else {
                format!("{name} = ({target}){source};")
            }
        }
    };
    writer.line(&op.origin, text);
    Ok(())
}
