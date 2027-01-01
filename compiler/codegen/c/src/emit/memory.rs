use super::calls::bridge_text;
use super::context::{Context, Emission};
use super::descriptors::{descriptor_for, typed_array_descriptor_name, typed_array_element};
use super::fields::{c_member_at, field_load, field_store, shared_field_load, slot_load};
use super::functions::{suspension, units_name, value_name};
use super::layouts::{layout_of, static_closure_text};
use super::native_memory;
use super::operations::global_load;
use super::types::{c_type, c_type_of};
use nts_codegen_common::CodeWriter;
use nts_codegen_common::publication::object_type_name;
use nts_core::hir::array_storage::{Root, View, record_layouts, record_name};
use nts_core::hir::{ArrayFill, Func, HirType, ManagedType, OpKind, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;

/// `new C(...)`, on the heap, in the frame, or in the cohort region its
/// `region` names.
///
/// **The descriptor is the class being constructed, not the shape it shares.**
/// The two differ only where several classes have one layout, and there the
/// shape's descriptor would make every one of them answer to the first class's
/// name -- which is what made `new B() instanceof A` true.
pub(super) fn allocate_object(
    writer: &mut CodeWriter,
    op: &nts_core::hir::Op,
    name: &str,
    frame: bool,
    region: Option<ValueId>,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let layout = layout_of(context.program, &op.ty, &op.origin)?;
    let type_name = object_type_name(layout);
    let descriptor = match &op.ty {
        HirType::Managed(ManagedType::Object(ty)) => {
            descriptor_for(context.program, layout, Some(*ty))
        }
        _ => descriptor_for(context.program, layout, None),
    };
    if frame {
        start_frame_object(writer, &op.origin, name, &descriptor, layout);
        return Ok(format!("{name} = &{name}_frame;"));
    }
    Ok(match region {
        Some(region) => format!(
            "{name} = ({type_name} *)nts_object_new_in({}, &{descriptor});",
            value_name(region)
        ),
        None => format!("{name} = ({type_name} *)nts_object_new(&{descriptor});"),
    })
}

/// The C spelling of an array's element type.
/// Which addressing an element access uses.
///
/// An array's elements sit inline after its header; a view's are in a buffer
/// somewhere else. The two macros differ only in how they find the base.
fn items_macro(receiver: &HirType) -> &'static str {
    match receiver {
        HirType::Managed(ManagedType::View(_)) => "NTS_VIEW_ITEMS",
        _ => "NTS_ITEMS",
    }
}

/// Where a value's length comes from.
///
/// A string *is* a header, so its length is a direct member. An array, a map
/// and a set have one as their first field and reach through it. A view has
/// neither: its length is **computed**, because one built without an explicit
/// count follows its buffer through `resize` -- so there is no field to read,
/// which is the point of it.
fn length_expression(ty: &HirType, value: ValueId) -> String {
    match ty {
        HirType::Managed(ManagedType::View(_)) => {
            format!("nts_view_length({})", value_name(value))
        }
        HirType::Managed(
            ManagedType::Array(_)
            | ManagedType::Template
            | ManagedType::Map(_, _)
            | ManagedType::Table(_, _)
            | ManagedType::Set(_),
        ) => format!("{}->header.length", value_name(value)),
        // Array identity includes tuples; only the actual indexed storage
        // contract supplies a live count.
        HirType::Erased => format!("nts_array_length({})", value_name(value)),
        _ => format!("{}->length", value_name(value)),
    }
}

/// The element type an array or view holds, as an `HirType`.
///
/// [`element_type`] answers the same question in C, which is what the store
/// needs to *write*; this is what it needs to *compare*, because two managed
/// types can differ and share a spelling only by accident.
fn element_declared(array: &HirType) -> Option<HirType> {
    match array {
        HirType::Managed(ManagedType::View(kind)) => Some(kind.storage_type().clone()),
        HirType::Managed(ManagedType::Template) => Some(HirType::Managed(ManagedType::String)),
        _ => array.indexed_element().cloned(),
    }
}

/// The local holding array view `at`'s element storage
/// (`hir::array_storage`).
pub(super) fn storage_name(at: usize) -> String {
    format!("__nts_storage{at}")
}

/// The local a view rooted at a slot read loads the array into.
fn storage_root_name(at: usize) -> String {
    format!("__nts_storage{at}_root")
}

/// Declare the locals of `func`'s array views: each view's storage pointer,
/// and the array a slot-rooted view loads it through.
pub(super) fn declare_storage(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let Some(views) = context.array_views else {
        return Ok(());
    };
    for (at, view) in views.views.iter().enumerate() {
        let element = element_type(context.program, &view.ty, &func.origin)?;
        writer.line(&func.origin, format!("{element} *{};", storage_name(at)));
        if let Root::Read(read) = view.root {
            let ty = c_type_of(context.program, &func.value(read).ty, &func.origin)?;
            writer.line(&func.origin, format!("{ty} {};", storage_root_name(at)));
        }
    }
    Ok(())
}

/// Load array view `at`'s element storage, at the end of the block entering
/// its loop. A view rooted at a slot read reads the slot once more, the way
/// the read itself does: nothing in the loop stores it.
pub(super) fn load_storage(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    at: usize,
    view: &View,
) -> Result<(), Diagnostic> {
    let element = element_type(context.program, &view.ty, &func.origin)?;
    let array = match view.root {
        Root::Value(array) => value_name(array),
        Root::Read(read) => {
            let op = func.value(read);
            let root = storage_root_name(at);
            let load = match op.kind {
                OpKind::FieldGet { object, field } => {
                    field_load(func, op, object, field, &root, context)?
                }
                OpKind::GlobalGet(global) => global_load(context.program, op, global, &root),
                _ => {
                    return Err(Diagnostic::error(
                        "NTS2005",
                        "an array view rooted at something that reads no slot",
                        op.origin.location,
                    ));
                }
            };
            writer.line(&op.origin, load);
            root
        }
    };
    writer.line(
        &func.origin,
        format!("{} = NTS_ITEMS({array}, {element});", storage_name(at)),
    );
    Ok(())
}

/// Where an element access finds its array's elements: through a view's
/// storage loaded before the loop (`hir::array_storage`), or through the
/// array.
fn elements_of(
    func: &Func,
    access: ValueId,
    array: ValueId,
    element: &str,
    context: &Context<'_>,
) -> String {
    match context.array_views.and_then(|views| views.access(access)) {
        Some((at, _)) => storage_name(at),
        None => format!(
            "{}({}, {element})",
            items_macro(&func.values[array.0 as usize].ty),
            value_name(array)
        ),
    }
}

pub(super) fn element_type(
    program: &Emission<'_>,
    array: &HirType,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    match array {
        HirType::Managed(ManagedType::View(nts_core::hir::builtin::ElementKind::BigInt64)) => {
            return Ok("NtsViewSignedWord".to_owned());
        }
        HirType::Managed(ManagedType::View(nts_core::hir::builtin::ElementKind::BigUint64)) => {
            return Ok("NtsViewUnsignedWord".to_owned());
        }
        _ => {}
    }
    let element = element_declared(array).ok_or_else(|| {
        Diagnostic::error(
            "NTS2005",
            "an array operation on something that is not an array",
            origin.location,
        )
    })?;
    c_type_of(program, &element, origin)
}

pub(super) fn element_descriptor(
    array: &HirType,
    origin: &Origin,
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let HirType::Managed(ManagedType::Array(element)) = array else {
        return Err(Diagnostic::error(
            "NTS2005",
            "an array operation on something that is not an array",
            origin.location,
        ));
    };
    if let Some(at) = typed_array_element(context.typed, context.cycles, element) {
        return Ok(typed_array_descriptor_name(context.program, at));
    }
    if element.is_managed() {
        // The acyclic twin is never buffered as a candidate. See `Cycles::array`.
        return Ok(if context.cycles.array(element) {
            "nts_desc_ref"
        } else {
            "nts_desc_ref_acyclic"
        }
        .to_owned());
    }
    if let Some(counting) = nts_codegen_common::counting::counted_element(element) {
        return Ok(nts_codegen_common::counting::array_descriptor_name(
            &counting,
        ));
    }
    Ok(descriptor_name(c_type(element, origin)?))
}

/// The descriptor a given element type uses. One per element type, not per
/// array: the descriptor is immutable and says nothing about a particular
/// array's contents.
/// What `nts_array_element` should read out of a slot of this C type.
///
/// The descriptor already carries `size` and `references`, which is enough to
/// *find* an element and not to read one: eight bytes is a `double` or an
/// `int64_t`, and eight bytes is what element narrowing picks for an array that
/// leaves the `i32` range and stays inside the safe integers. So the ambiguity
/// is on the default path rather than an exotic one.
///
/// Every spelling `c_type` can produce for a scalar element is answered here,
/// including the ones narrowing does not currently choose. An unlisted spelling
/// would fall to `NTS_ARRAY_UNKNOWN`, and unknown means the read refuses -- a
/// correct outcome for a runtime that was never taught, and a wrong one for a
/// type this backend can spell perfectly well. Failing to list one would look
/// exactly like the honest case.
pub(super) fn array_element_kind(element: &str) -> &'static str {
    match element {
        "__int128" => "NTS_ARRAY_BIGINT",
        "NtsValue" => "NTS_ARRAY_VALUE",
        "bool" => "NTS_ARRAY_BOOL",
        "float" | "double" => "NTS_ARRAY_FLOAT",
        "int8_t" | "int16_t" | "int32_t" | "int64_t" => "NTS_ARRAY_INT",
        "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t" => "NTS_ARRAY_UINT",
        _ => "NTS_ARRAY_UNKNOWN",
    }
}

pub(super) fn descriptor_name(element: &str) -> String {
    format!("__nts_desc_{}", element.replace(' ', "_"))
}

/// The subscript for an element access, with or without a bounds test.
///
/// An unsigned comparison catches a negative index in the same instruction as
/// a too-large one, since a negative wraps to something enormous. Where the
/// analysis proved the index in range, there is no test at all.
fn index_expression(func: &Func, array: ValueId, index: ValueId, checked: bool) -> String {
    slot_expression(func, array, index, checked, false)
}

/// The same, for a **write**, which may extend the array by one.
///
/// `growing` picks `nts_slot_or_grow` over `nts_index`: the same two
/// comparisons inline, and an out-of-line append where they fail by exactly
/// one. `hir::array_write_may_grow` decides when that is asked for, in one
/// place for all three backends.
fn write_slot_expression(func: &Func, array: ValueId, index: ValueId, checked: bool) -> String {
    let growing = checked && nts_core::hir::array_write_may_grow(func, array);
    slot_expression(func, array, index, checked, growing)
}

fn slot_expression(
    func: &Func,
    array: ValueId,
    index: ValueId,
    checked: bool,
    growing: bool,
) -> String {
    if !checked {
        // Proven in range, so the cast is exact whichever representation it
        // arrived in.
        return format!("(uint32_t){}", value_name(index));
    }
    // A view's bound is computed rather than stored, so it has its own pair of
    // helpers. The choice is the receiver's type, exactly as the addressing is.
    let view = matches!(
        func.values[array.0 as usize].ty,
        HirType::Managed(ManagedType::View(_))
    );
    let index_type = &func.value(index).ty;
    let word = if growing {
        nts_core::hir::array_index_fits_word(index_type)
    } else {
        matches!(index_type, HirType::Int { .. })
    };
    if word {
        let helper = match (view, growing) {
            (true, _) => "nts_view_check",
            (false, true) => "nts_check_or_grow",
            (false, false) => "nts_check",
        };
        format!(
            "{helper}({}, (uint32_t){})",
            value_name(array),
            value_name(index)
        )
    } else {
        let helper = match (view, growing) {
            (true, _) => "nts_view_index",
            (false, true) => "nts_slot_or_grow",
            (false, false) => "nts_index",
        };
        format!("{helper}({}, {})", value_name(array), value_name(index))
    }
}

/// Allocation and field or element access: the operations that go through a
/// managed object's header.
/// Prepare an object that lives in the frame rather than on the heap.
///
/// The storage is a local declared with the others; this fills in what the
/// allocator would have. The descriptor because anything that reads an object
/// reads it there, and the count as `NTS_IMMORTAL` so that a retain or release
/// which somehow reaches a frame object is a no-op rather than `free` on a stack
/// address.
///
/// Every field starts zero, as it does in `nts_object_new`. This includes scalar
/// fields such as a captured binding's `ready` flag, not just references. A frame
/// slot is reused by every execution of the site that declares it, so on the second
/// pass through a loop it holds the pointers the first pass released -- and the
/// compiler emits a release of each reference field where the object ends.
/// Zeroing is what makes that release read a null rather than a pointer to
/// memory that is gone, on any path where a field was not written.
///
/// Clearing happens at the allocation site on every execution, rather than only
/// when the function's frame storage is declared. Clang can remove zeroes that
/// are overwritten before a read.
pub(super) fn start_frame_object(
    writer: &mut CodeWriter,
    origin: &Origin,
    name: &str,
    descriptor: &str,
    layout: &nts_core::hir::Layout,
) {
    writer.line(
        origin,
        format!("{name}_frame.header.descriptor = &{descriptor};"),
    );
    writer.line(
        origin,
        format!("{name}_frame.header.reserved = NTS_IMMORTAL;"),
    );
    writer.line(origin, format!("{name}_frame.header.flags = 0;"));
    // Typed stores let clang discard defaults overwritten by constructors.
    // A whole-struct memset can retain a wide store spanning those fields and
    // padding, even when the fields are written immediately afterwards.
    for (at, field) in layout.fields.iter().enumerate() {
        let zero = if field.ty == HirType::Erased {
            // Match the heap's zero memory: undefined's tag and payload are
            // both zero. Aggregate initialization spells that storage value.
            "(NtsValue){0}"
        } else {
            "0"
        };
        writer.line(
            origin,
            format!("{name}_frame.{} = {zero};", c_member_at(layout, at)),
        );
    }
}

/// A checked read can survive solely for its bounds refusal.
fn array_read(
    func: &Func,
    value: ValueId,
    (array, index, checked): (ValueId, ValueId, bool),
    context: &Context<'_>,
) -> Result<String, Diagnostic> {
    let op = &func.values[value.0 as usize];
    let source = &func.values[array.0 as usize].ty;
    let element = element_type(context.program, source, &op.origin)?;
    let slot = index_expression(func, array, index, checked);
    let read = format!(
        "{}[{slot}]",
        elements_of(func, value, array, &element, context)
    );
    let read = slot_load(read, element == "NtsValue");
    Ok(if context.read.contains(&value) {
        format!("{} = {read};", value_name(value))
    } else {
        format!("(void){read};")
    })
}

pub(super) fn emit_record_arrays(writer: &mut CodeWriter, origin: &Origin, program: &Emission<'_>) {
    for layout in record_layouts(program) {
        let name = record_name(layout);
        writer.line(
            origin,
            format!("typedef struct NTS_OBJECT_STRUCT {name} {{"),
        );
        for (index, field) in program.layouts[layout].fields.iter().enumerate() {
            let ty = c_type(&field.ty, origin).expect("record array field type");
            writer.line(origin, format!("    {ty} f{index};"));
        }
        writer.line(origin, format!("}} {name};"));
        writer.line(
            origin,
            format!("static const NtsDescriptor {name}_desc = {{ .kind = NTS_KIND_ARRAY, .size = sizeof({name}), .name = \"record[]\" }};"),
        );
    }
}

fn record_slot(func: &Func, id: ValueId, context: &Context<'_>) -> String {
    let OpKind::RecordSlot {
        array,
        index,
        layout,
        checked,
        grow,
    } = func.value(id).kind
    else {
        unreachable!()
    };
    let offset = slot_expression(func, array, index, checked, grow);
    if !context.read.contains(&id) {
        return format!("(void){offset};");
    }
    let shape = record_name(layout);
    format!(
        "{{ uint32_t __nts_slot = {offset}; {} = &NTS_ITEMS({}, {shape})[__nts_slot]; }}",
        value_name(id),
        value_name(array)
    )
}

fn record_field(
    func: &Func,
    id: ValueId,
    slot: ValueId,
    field: u32,
    stored: Option<ValueId>,
) -> String {
    let OpKind::RecordSlot { layout, .. } = func.value(slot).kind else {
        unreachable!()
    };
    let member = format!(
        "(({} *){})->f{field}",
        record_name(layout),
        value_name(slot)
    );
    match stored {
        Some(value) => format!("{member} = {};", value_name(value)),
        None => format!("{} = {member};", value_name(id)),
    }
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
pub(super) fn memory_op(
    writer: &mut CodeWriter,
    func: &Func,
    value: ValueId,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    let op = func.value(value);
    let name = value_name(value);
    let text = match &op.kind {
        OpKind::NativeMalloc { .. } if !context.read.contains(&value) => native_memory::operation(
            func,
            &op.kind,
            &op.ty,
            "",
            &op.origin,
            context.abi,
            context.program.census.is_some(),
        )?,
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
        | OpKind::NativeCopy { .. } => native_memory::operation(
            func,
            &op.kind,
            &op.ty,
            &name,
            &op.origin,
            context.abi,
            context.program.census.is_some(),
        )?,
        // One predictable branch. The string is compile-time text and is only
        // touched on the path that ends the program.
        OpKind::CellReady { cell, name } => format!(
            "if (!{}->ready) nts_cell_unready(\"{}\");",
            value_name(*cell),
            name.escape_default()
        ),
        // One instance, emitted once beside its descriptor. No allocation and
        // no reference counting: it is immortal, and there is nothing in it.
        // Read only by a bridge, which names a symbol instead. A field load
        // only element accesses a storage view serves read is read by nothing
        // in C (`values_read`).
        OpKind::ClosureStatic | OpKind::FieldGet { .. } if !context.read.contains(&value) => {
            return Ok(());
        }
        OpKind::ClosureStatic => static_closure_text(op, &name, context)?,
        OpKind::NativeBridge {
            closure,
            signature,
            once,
            bridging,
            ..
        } => bridge_text(
            func,
            op,
            *closure,
            (signature, bridging),
            *once,
            &name,
            context,
        )?,
        OpKind::ObjectNew { frame, region } => {
            allocate_object(writer, op, &name, *frame, *region, context)?
        }
        OpKind::FieldGet { object, field } => {
            field_load(func, op, *object, *field, &name, context)?
        }
        OpKind::SharedFieldGet { value, arms, field } => {
            shared_field_load(op, *value, arms, *field, &name, context)?
        }
        OpKind::FieldSet {
            object,
            field,
            value: stored,
        } => field_store(func, op, *object, *field, *stored, context)?,
        OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::OwnFrame | OpKind::Suspend { .. } => {
            suspension(op, &name, context.program)?
        }
        OpKind::ArrayNew {
            length,
            fill,
            region,
        } => {
            // Two entry points rather than a flag argument, so the branch is
            // taken here rather than once per allocation at run time; each
            // with a form that names the cohort region it allocates in.
            let allocate = if fill.zeroed() {
                "nts_array_new"
            } else {
                "nts_array_new_uninitialized"
            };
            let descriptor = match fill {
                ArrayFill::Record(layout) => format!("{}_desc", record_name(*layout)),
                _ => element_descriptor(&op.ty, &op.origin, context)?,
            };
            match region {
                Some(region) => format!(
                    "{name} = {allocate}_in({}, &{descriptor}, {});",
                    value_name(*region),
                    value_name(*length)
                ),
                None => format!(
                    "{name} = {allocate}(&{descriptor}, {});",
                    value_name(*length)
                ),
            }
        }
        OpKind::Length(fragment)
            if matches!(
                func.value(*fragment).kind,
                OpKind::StringFragment {
                    format: nts_core::hir::StringFormat::Int32(_),
                    ..
                }
            ) =>
        {
            let target = c_type(&op.ty, &op.origin)?;
            format!("{name} = ({target}){}_length;", value_name(*fragment))
        }
        OpKind::Length(fragment)
            if matches!(func.value(*fragment).kind, OpKind::StringFragment { .. }) =>
        {
            let target = c_type(&op.ty, &op.origin)?;
            format!(
                "{name} = ({target})((const NtsStringFragment *){})->part.length;",
                value_name(*fragment)
            )
        }
        OpKind::Length(array) => {
            let target = c_type(&op.ty, &op.origin)?;
            match context.string_views.and_then(|views| views.read(value)) {
                // Read from the string's view, loaded once for every read it
                // serves (`hir::string_units`).
                Some((at, _)) => format!("{name} = ({target}){}.length;", units_name(at)),
                // A string *is* a header, so its length is a direct member.
                // Everything else here has one as its first field and reaches
                // through it -- an array because it can grow and a string
                // cannot, a table because it owns three arrays besides.
                None => format!(
                    "{name} = ({target}){};",
                    length_expression(&func.values[array.0 as usize].ty, *array)
                ),
            }
        }
        OpKind::ArrayGet {
            array,
            index,
            checked,
        } => array_read(func, value, (*array, *index, *checked), context)?,
        OpKind::RecordSlot { .. } => record_slot(func, value, context),
        OpKind::RecordField {
            slot,
            field,
            stored,
            ..
        } => record_field(func, value, *slot, *field, *stored),
        OpKind::ArraySet {
            array,
            index,
            value: stored,
            checked,
        } => {
            let element = element_type(
                context.program,
                &func.values[array.0 as usize].ty,
                &op.origin,
            )?;
            let slot = write_slot_expression(func, *array, *index, *checked);
            let elements = elements_of(func, value, *array, &element, context);
            // The third storage this family needs and the third time it has
            // been found by a program rather than by looking: an argument gets
            // the cast at the call, a global gets it at the store, and an
            // element did not get it anywhere. `const entries: Entry[] = [...,
            // derived, ...]` is the plainest way anyone fills an array of a
            // base, and it emitted `NTS_ITEMS(v6, NtsObj_Entry *)[i] = v1;`
            // with `v1` an `NtsObj_Extended *`.
            //
            // Only an upcast is reachable -- the checker settled assignability
            // long before this -- and base-first layout makes one free: the
            // same address, with the base's fields at the base's offsets.
            let stored_ty = &func.values[stored.0 as usize].ty;
            let cast = match element_declared(&func.values[array.0 as usize].ty) {
                Some(declared)
                    if declared != *stored_ty
                        && (declared.is_managed()
                            && !context.same_object_type(&declared, stored_ty)
                            || *stored_ty == HirType::BigInt
                                && matches!(func.value(*array).ty, HirType::Managed(ManagedType::View(kind)) if kind.is_bigint())) =>
                {
                    format!("({element})")
                }
                _ => String::new(),
            };
            // **Two statements, because a growing write reallocates.** C does
            // not order the subscript against the `NTS_ITEMS` read beside it,
            // so `NTS_ITEMS(v, T)[nts_slot_or_grow(v, i)] = x;` may take the
            // items pointer *before* the call that moves it -- a store through
            // a freed block, on the one path in a thousand that grows.
            //
            // Sequenced whether or not this store can grow: one shape is easier
            // to read than two, the slot is a local the C compiler folds away
            // where nothing moved, and a rule that applies only sometimes is one
            // that will be got wrong when the next helper is added.
            format!(
                "{{ uint32_t __nts_store_slot = {slot}; {elements}[__nts_store_slot] = {cast}{}; }}",
                value_name(*stored)
            )
        }
        _ => unreachable!("memory_op is only reached for memory operations"),
    };
    writer.line(&op.origin, text);
    Ok(())
}
