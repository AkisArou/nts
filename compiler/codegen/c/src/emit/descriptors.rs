use super::context::{BodyUses, Emission, HelperName};
use super::dispatch_abi;
use super::fields::c_member_at;
use super::layouts::{
    Demand, a_closure_with_nothing_to_call, published_class_layouts, static_closure_name,
};
use super::literals::{c_string, literal_name};
use super::memory::{array_element_kind, descriptor_name};
#[cfg(doc)]
use super::support::{RUNTIME_HEADER, RUNTIME_SOURCE};
use super::types::c_type;
use nts_codegen_common::CodeWriter;
use nts_codegen_common::literals::Pool as Literals;
use nts_codegen_common::publication::{ConstructionEntry, construction_entries, object_type_name};
use nts_codegen_common::release::{
    Action, CLOSED_PAIR_PROBE_PREFIX, CYCLIC_CLOSED_PAIR, TypedReleases,
};
use nts_codegen_common::symbols::c_identifier;
use nts_core::hir::closed_pairs::Test as PairTest;
use nts_core::hir::{Func, FunctionName, HirType, ManagedType, OpKind, Printed};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{JsText, Origin};
use rustc_hash::FxHashSet;

/// The numbers both backends write into headers, each checked against the
/// runtime's macro, so a backend that disagrees fails to compile.
pub(super) fn emit_header_constants(writer: &mut CodeWriter, origin: &Origin) {
    // One number both backends write into a count word, checked against the
    // macro that defines it. A backend that got this wrong would produce
    // storage the collector believes it may free.
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_IMMORTAL == {}u, \"NTS_IMMORTAL is not what nts writes\");",
            nts_core::hir::layout::IMMORTAL
        ),
    );
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_DYING == {}u, \"NTS_DYING is not what nts writes\");",
            nts_core::hir::layout::DYING
        ),
    );
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_ARRAY_IMMUTABLE == {}u, \"template immutability flag differs\");",
            nts_core::hir::layout::TEMPLATE_IMMUTABLE
        ),
    );
    // The string prefix and inline tail are shared with LLVM and frame sizing.
    writer.line(
        origin,
        format!(
            "_Static_assert(offsetof(NtsInlineString, data) == {}u && NTS_STRING_UNITS == {}u, \"native string layout differs\");",
            nts_core::hir::layout::STRING_DATA,
            nts_core::hir::layout::STRING_UNITS
        ),
    );
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_CONCAT_WIDE == {}u && sizeof(NtsConcatPart) == {}u && offsetof(NtsConcatPart, length) == sizeof(void *) && offsetof(NtsConcatPart, kind) == sizeof(void *) + 4 && sizeof(NtsStringFragment) == {}u, \"string part layout differs\");",
            nts_core::hir::layout::STRING_WIDE,
            nts_core::hir::layout::STRING_PART_BYTES,
            nts_core::hir::layout::STRING_FRAGMENT_BYTES,
        ),
    );
    for (flag, value) in [
        ("NTS_STRING_ASCII", nts_core::hir::layout::STRING_ASCII),
        (
            "NTS_STRING_JSON_CLEAN",
            nts_core::hir::layout::STRING_JSON_CLEAN,
        ),
        (
            "NTS_STRING_WELL_FORMED",
            nts_core::hir::layout::STRING_WELL_FORMED,
        ),
        (
            "NTS_STRING_TERMINATED",
            nts_core::hir::layout::STRING_TERMINATED,
        ),
        ("NTS_STRING_STATIC", nts_core::hir::layout::STRING_STATIC),
        (
            "NTS_STRING_NUL_FREE",
            nts_core::hir::layout::STRING_NUL_FREE,
        ),
    ] {
        writer.line(
            origin,
            format!("_Static_assert({flag} == {value}u, \"literal string flag differs\");"),
        );
    }
    // Where a literal's word of the static-string hash table starts.
    writer.line(
        origin,
        format!(
            "_Static_assert(NTS_RUNTIME_STATIC_STRINGS == {}u, \"the runtime's static strings differ\");",
            nts_core::hir::layout::RUNTIME_STATIC_STRINGS
        ),
    );
}

fn primitive_adapter(name: &str, program: &Emission<'_>) -> String {
    format!("{}_primitive_entry", program.function(name))
}

fn emit_primitive_adapter(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    name: &str,
) -> Result<(), Diagnostic> {
    let Some(func) = program.funcs.iter().find(|func| func.name == name) else {
        return Ok(());
    };
    let receiver = super::types::c_type_of(program, &func.params[0].ty, origin)?;
    writer.line(origin, format!(
        "static void {}(NtsHeader *object, NtsValue *result) {{ *result = {}(({receiver})object); }}",
        primitive_adapter(name, program),
        program.function(name),
    ));
    Ok(())
}

/// Every layout's descriptor. After the literals, because a descriptor points
/// at its function's name (`Program::function_names`), which is one.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
pub(super) fn emit_object_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    (cycles, typed, typed_arrays): (&nts_core::hir::Cycles, &TypedReleases, &[usize]),
    (defined, demand): (&rustc_hash::FxHashSet<String>, &Demand<'_>),
    literals: &Literals,
    diagnostics: &mut Vec<Diagnostic>,
) -> dispatch_abi::DispatchUses {
    let mut uses = dispatch_abi::DispatchUses::default();
    let cyclic_layouts = &cycles.cyclic;
    emit_typed_release_prototypes(writer, origin, program, typed);
    let needed = demand.layouts;
    let published = published_class_layouts(program);
    let mut emitted_rows = rustc_hash::FxHashSet::default();
    let mut primitive_adapters = FxHashSet::default();
    let mut pair_probes = Vec::new();
    for (index, layout) in program.layouts.iter().enumerate() {
        // A layout nothing allocates *and* nothing tests against needs no
        // descriptor. It still needs its struct, because something is declared
        // as a pointer to it -- a closure's signature type is exactly that:
        // every value of it is really a closure, and the closure's own
        // descriptor is the one at runtime.
        //
        // "And nothing tests against" is the second half, and it was missing.
        // See `layouts_needing_descriptors`.
        if !needed.contains(&index) {
            continue;
        }
        let name = object_type_name(layout);
        // The reference map: where this object's references are, as byte
        // offsets. Written with `offsetof` so the compiler that laid the struct
        // out is the one that says where its fields are -- padding, alignment
        // and field order are its business, and duplicating its arithmetic here
        // would be a second source of truth that agrees until it does not.
        //
        // Nothing reads this under NoGC, where a reference field is a pointer
        // and costs nothing. It is emitted anyway, because it is a fact about
        // the layout.
        // The class's dispatch table, where the hierarchy has one. A slot the
        // class does not implement is null, which is unreachable: a call only
        // uses a slot the receiver's static type declares, and every class at or
        // below that type fills it.
        diagnostics.extend(a_closure_with_nothing_to_call(
            program, defined, layout, origin,
        ));
        // A slot naming a function this program does not define is written as
        // null rather than as its address. The middle end drops a body long
        // after the layout that named it was built -- a refusal, then pruning,
        // then reshaping -- and nothing goes back to clear the slot, so the
        // descriptor took the address of a symbol nothing declares. Two in
        // `fs`, one in `timers`, and each one stopped the whole module.
        //
        // Null is what the slot already means when a class does not implement
        // it, and it is unreachable for the same reason: a call uses a slot the
        // receiver's static type declares, and a class whose method was refused
        // is one no surviving call can reach. A *closure* is the exception, and
        // is refused above rather than nulled here.
        let projected = match program.dispatch_abi.physical_row(layout) {
            Ok(row) => row,
            Err(why) => {
                diagnostics.push(Diagnostic::error("NTS2006", why, origin.location));
                continue;
            }
        };
        let mut row_uses = FxHashSet::default();
        let mut row_callbacks = FxHashSet::default();
        let entries: Vec<_> = projected
            .into_iter()
            .map(|entry| {
                let entry = entry
                    .filter(|target| defined.contains(&program.function(target.function())))?;
                let symbol = match entry {
                    dispatch_abi::RowTarget::Entry(name) => {
                        program.dispatch_abi.reference(program, name, &mut row_uses)
                    }
                    dispatch_abi::RowTarget::Callback(name, None) => program.function(name),
                    dispatch_abi::RowTarget::Callback(_, Some(at)) => {
                        row_callbacks.insert(at);
                        program.dispatch_abi.callbacks.adapters()[at].name.clone()
                    }
                };
                Some(format!("(void *){symbol}"))
            })
            .collect();
        let methods = if entries.iter().all(Option::is_none) {
            "0".to_owned()
        } else {
            let table = if program.dispatch_abi.callbacks.has_columns() {
                let at = program
                    .dispatch_abi
                    .callbacks
                    .row_index(layout)
                    .unwrap_or(index);
                format!("__nts_abi_vtable_{at}")
            } else {
                match program.native_table_index(layout) {
                    Ok(Some(index)) => format!("__nts_vtable_shared_{index}"),
                    Ok(None) => format!("__nts_vtable_{name}"),
                    Err(why) => {
                        diagnostics.push(Diagnostic::error("NTS2006", why, origin.location));
                        continue;
                    }
                }
            };
            if emitted_rows.insert(table.clone()) {
                uses.entries.extend(row_uses);
                uses.callbacks.extend(row_callbacks);
                writer.line(
                    origin,
                    format!(
                        "static void *const {table}[] = {{ {} }};",
                        entries
                            .iter()
                            .map(|entry| entry.as_deref().unwrap_or("0"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                );
            }
            table
        };

        // The *pointer* slots, not every slot that may hold a reference: an
        // erased one belongs in the table below and in this one it would be
        // read as a pointer. See `HirType::holds_a_pointer`.
        let release = nts_codegen_common::release::Fields::of(layout);
        let references = &release.managed;
        let offsets = if references.is_empty() {
            // No table, and no `static const uint32_t x[] = {};` either: a
            // zero-length array is not C.
            "0".to_owned()
        } else {
            let entries: Vec<String> = references
                .iter()
                .map(|at| format!("offsetof({name}, {})", c_member_at(layout, *at)))
                .collect();
            writer.line(
                origin,
                format!(
                    "static const uint32_t __nts_refs_{name}[] = {{ {} }};",
                    entries.join(", ")
                ),
            );
            format!("__nts_refs_{name}")
        };
        // Slots holding an erased value, which is a reference only when its tag
        // says so. Emitted the same way and for the same reason as the
        // reference table above: `offsetof`, so the compiler that laid the
        // struct out is the one that says where its fields are.
        let erased = &release.erased;
        let erased_offsets = if erased.is_empty() {
            "0".to_owned()
        } else {
            let entries: Vec<String> = erased
                .iter()
                .map(|at| format!("offsetof({name}, {})", c_member_at(layout, *at)))
                .collect();
            writer.line(
                origin,
                format!(
                    "static const uint32_t __nts_erased_{name}[] = {{ {} }};",
                    entries.join(", ")
                ),
            );
            format!("__nts_erased_{name}")
        };
        // Whether an object of this type could be in a reference cycle. The
        // collector reads it to stay away from the programs that have none,
        // which is nearly all of them.
        let is_cyclic = cyclic_layouts.get(index).copied().unwrap_or(true);
        let pairs = if is_cyclic {
            pairs_with_named_peers(program, demand, index)
        } else {
            Vec::new()
        };
        let probe = if pairs.is_empty() {
            None
        } else {
            let probe = format!("{CLOSED_PAIR_PROBE_PREFIX}{name}");
            writer.line(origin, format!("static NtsHeader *{probe}(NtsHeader *);"));
            Some(probe)
        };
        let cyclic = if probe.is_some() {
            CYCLIC_CLOSED_PAIR
        } else {
            u32::from(is_cyclic)
        };
        // A tuple gets its own kind, and only so that `Array.isArray` can
        // answer for one that reached an `unknown`. It manages no storage and
        // behaves as an object at every site that switches on a kind.
        let kind = if nts_core::hir::is_tuple_layout_name(&layout.name) {
            "NTS_KIND_TUPLE"
        } else {
            "NTS_KIND_OBJECT"
        };
        let shared = format!(
            "{kind}, sizeof({name}), {}u, {cyclic}u, {offsets}, {methods}",
            references.len()
        );
        let (foreign, foreign_slots) = foreign_slot_table(writer, origin, layout, &name);
        let release_fields = emit_reference_fields(
            writer,
            origin,
            program,
            (layout, typed),
            &name,
            &release,
            Action::Release,
        );
        let trace_fields = if program.provider == nts_core::hir::Memory::ReferenceCounting {
            emit_reference_fields(
                writer,
                origin,
                program,
                (layout, typed),
                &name,
                &release,
                Action::Trace,
            )
        } else {
            "NULL".to_owned()
        };
        // How an object of this layout, or of one class sharing it, prints
        // (`Program::printing`), which the runtime reads off the descriptor. A
        // function this program does not define is null, as a table entry is,
        // and null is a refusal by name.
        let to_string =
            |class: Option<&nts_core::hir::ClassIdentity>| match program.printing(layout, class) {
                Some(Printed::By(function)) => {
                    if defined.contains(&program.function(function)) {
                        program.dispatch_abi.printer_symbol(program, function)
                    } else {
                        "NULL".to_owned()
                    }
                }
                Some(Printed::Object) => "nts_object_to_string".to_owned(),
                Some(Printed::Function) => "nts_function_to_string".to_owned(),
                Some(Printed::BoundFunction) => "nts_bound_function_to_string".to_owned(),
                Some(Printed::Refused) | None => "NULL".to_owned(),
            };
        // And what a function of it is called (`Program::function_names`): a
        // literal, or the runtime's marker for a bound function that reads
        // its target's. Null refuses by name.
        let function_name = match program.function_names.get(&layout.name) {
            Some(FunctionName::Is(text)) => {
                format!(
                    "(const NtsHeader *)&{}",
                    literal_name(literals, &JsText::from(text))
                )
            }
            Some(FunctionName::Bound) => "&nts_bound_function_name".to_owned(),
            None => "NULL".to_owned(),
        };
        let message_offset = layout.message_field().map_or_else(
            || "0u".to_owned(),
            |field| format!("offsetof({name}, {})", c_member_at(layout, field as usize)),
        );
        // How its foreign contents are given up: the runtime's walk where it
        // has an erased or a foreign slot, and nothing where it can hold none,
        // which is what spares every free of such an object the walk's tests.
        let release_foreign = if erased.is_empty() && foreign == 0 {
            "NULL"
        } else {
            "nts_release_foreign"
        };
        let conversion_slot = |class: Option<&nts_core::hir::ClassIdentity>| {
            let print = to_string(class);
            let Some(methods) = program.primitive_methods(layout, class) else {
                return (print, None);
            };
            let entry = |name: Option<&str>| {
                name.filter(|name| defined.contains(&program.function(name)))
                    .map_or_else(
                        || "NULL".to_owned(),
                        |name| primitive_adapter(name, program),
                    )
            };
            let value_of = entry(methods.value_of.as_deref());
            let to_string = entry(methods.to_string.as_deref());
            let table = format!("{{ {value_of}, {to_string}, {print}, false }}");
            let printer = if to_string == "NULL" {
                print
            } else {
                "nts_coercing_object_to_string".to_owned()
            };
            (printer, Some(table))
        };
        let descriptors = demand.descriptors(program, index, layout);
        for (_, class) in &descriptors {
            if let Some(methods) = program.primitive_methods(layout, *class) {
                for name in methods
                    .entries()
                    .filter(|name| defined.contains(&program.function(name)))
                {
                    if primitive_adapters.insert(name)
                        && let Err(diagnostic) =
                            emit_primitive_adapter(writer, origin, program, name)
                    {
                        diagnostics.push(diagnostic);
                    }
                }
            }
        }
        let tail = |class: Option<&nts_core::hir::ClassIdentity>| {
            let (printer, methods) = conversion_slot(class);
            let flags = if methods.is_some() {
                "NTS_DESC_PRIMITIVE"
            } else {
                "0u"
            };
            let fields = format!(
                "{}u, {erased_offsets}, NTS_ARRAY_UNKNOWN, {foreign}u, {foreign_slots}, \
                 {{ .to_string = {printer} }}, {function_name}, {release_fields}, {trace_fields}, \
                 {message_offset}, {flags}, {release_foreign}",
                erased.len(),
            );
            (fields, methods)
        };
        emit_layout_descriptors(
            writer,
            origin,
            layout,
            descriptors,
            (&shared, &tail),
            probe.as_deref(),
        );
        if let Some(probe) = probe {
            pair_probes.push((layout, probe, pairs));
        }
        uses.layouts.insert(index);
        if published.contains(&index) {
            // One hole per semantic class, even when their storage is shared.
            // The constructor receiver chooses an instantiated layout; the
            // class type chooses the descriptor carrying its own identity.
            for entry in construction_entries(program) {
                if entry.layout == index {
                    let descriptor = descriptor_for(program, layout, Some(entry.class.receiver));
                    writer.line(origin, construction_hole(&entry, &descriptor));
                }
            }
        }

        // A named function used as a value is one object, so it is emitted
        // rather than allocated: static, immortal, and nothing in it but the
        // header. `NTS_IMMORTAL` is what keeps reference counting away from
        // storage that was never allocated and must never be freed.
        if demand.static_closures.contains(&index) {
            let immutable = if layout.is_intrinsic(program) {
                "const "
            } else {
                ""
            };
            writer.line(
                origin,
                format!(
                    "static {immutable}{name} {} = {{{{&__nts_desc_{name}, NTS_IMMORTAL, 0, 0}}}};",
                    static_closure_name(layout)
                ),
            );
        }
        writer.blank(origin);
    }
    for (layout, probe, pairs) in pair_probes {
        emit_closed_pair_probe(writer, origin, program, layout, &probe, &pairs);
    }
    emit_view_class_descriptors(writer, origin, program, demand);
    emit_typed_releases(writer, origin, (program, demand), typed);
    emit_typed_array_descriptors(writer, origin, program, typed_arrays);
    super::memory::emit_record_arrays(writer, origin, program);
    uses
}

fn pairs_with_named_peers(
    program: &Emission<'_>,
    demand: &Demand<'_>,
    index: usize,
) -> Vec<PairTest> {
    program
        .closed_pairs
        .for_layout(index)
        .iter()
        .copied()
        .filter(|test| match *test {
            PairTest::SelfEdge(_) => true,
            PairTest::Pair { peer, .. } => {
                let layout = &program.layouts[peer];
                program.identities.at(layout).distinct().is_empty()
                    && demand.descriptors(program, peer, layout).len() == 1
            }
        })
        .collect()
}

fn emit_closed_pair_probe(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    layout: &nts_core::hir::Layout,
    probe: &str,
    tests: &[PairTest],
) {
    let base = object_type_name(layout);
    writer.line(
        origin,
        format!("static NtsHeader *{probe}(NtsHeader *object) {{"),
    );
    writer.line(origin, format!("    {base} *self = ({base} *)object;"));
    for (at, test) in tests.iter().enumerate() {
        match *test {
            PairTest::SelfEdge(field) => {
                let field = c_member_at(layout, field);
                writer.line(
                    origin,
                    format!("    if ((NtsHeader *)self->{field} == object) {{"),
                );
                writer.line(origin, format!("        self->{field} = NULL;"));
                writer.line(origin, "        return object;");
            }
            PairTest::Pair { field, peer, back } => {
                let peer = &program.layouts[peer];
                let field = c_member_at(layout, field);
                let back = c_member_at(peer, back);
                let desc = descriptor_for(program, peer, None);
                let ty = object_type_name(peer);
                let other = format!("other_{at}");
                writer.line(
                    origin,
                    format!("    NtsHeader *{other} = (NtsHeader *)self->{field};"),
                );
                writer.line(origin, format!(
                    "    if ({other} && {other} != object && {other}->descriptor == &{desc} &&\n\
                     \x20       {other}->reserved == 1 && !({other}->flags & NTS_DYING) &&\n\
                     \x20       (NtsHeader *)(({ty} *){other})->{back} == object) {{"
                ));
                writer.line(origin, format!("        self->{field} = NULL;"));
                writer.line(origin, format!("        (({ty} *){other})->{back} = NULL;"));
                writer.line(origin, format!("        return {other};"));
            }
        }
        writer.line(origin, "    }");
    }
    writer.line(origin, "    return NULL;");
    writer.line(origin, "}");
}

/// One descriptor per class extending a typed array that the program makes or
/// tests ([`nts_core::hir::ViewClass`]): the runtime view's in everything but
/// its name, so its instances are read, printed and released as views, and
/// `instanceof` compares it as it compares any class's descriptor. Chosen by
/// the same answer as a layout's (`hir::described_classes`), so a class
/// nothing makes or tests has none to be unused.
fn emit_view_class_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    demand: &Demand<'_>,
) {
    for view in &program.view_classes {
        if !demand.classes.contains(&view.class) {
            continue;
        }
        let (descriptor, printer) = if view.element.is_bigint() {
            ("NtsBigIntViewDescriptor", "nts_bigint_view_to_string")
        } else {
            ("NtsViewDescriptor", "nts_view_to_string")
        };
        let bigint = view.element.is_bigint();
        let inner = if bigint { "{" } else { "" };
        let erased_read = if bigint {
            "}, nts_bigint_view_element"
        } else {
            ""
        };
        writer.line(
            origin,
            format!(
                "static const {descriptor} {} = {{{inner}{{NTS_KIND_VIEW, (uint32_t)sizeof(NtsView), \
                 1u, 1u, (const uint32_t[]){{(uint32_t)offsetof(NtsView, buffer)}}, 0, {}, 0u, 0, \
                 NTS_ARRAY_UNKNOWN, 0u, NULL, {{ {printer} }}, NULL, NULL, NULL, 0u, 0u, NULL}}, NULL{erased_read}}};",
                view_descriptor_name(view),
                c_string(&view.name)
            ),
        );
    }
}

/// The C name of a view class's descriptor object.
fn view_descriptor_name(view: &nts_core::hir::ViewClass) -> String {
    format!(
        "__nts_view_desc_{}",
        nts_codegen_common::symbols::c_identifier(&view.name)
    )
}

/// The descriptor header shared by every managed object, within the view descriptor.
pub(super) fn view_descriptor_header(view: &nts_core::hir::ViewClass) -> String {
    let name = view_descriptor_name(view);
    if view.element.is_bigint() {
        format!("{name}.view.descriptor")
    } else {
        format!("{name}.descriptor")
    }
}

/// The construction hole for a published class, and the only symbol among these
/// that leaves the translation unit.
///
/// It hands back a header rather than the typed pointer, so nothing outside can
/// reach a field without going through a method: the descriptor stays private,
/// and a caller holding one of these can allocate and nothing else. That keeps
/// the rule which refuses object *parameters* at the boundary -- `program.c`
/// keeps its own layouts -- while letting a wrapper build the one thing it must.
pub(super) fn construction_hole(entry: &ConstructionEntry<'_>, descriptor: &str) -> String {
    format!(
        "NtsHeader *{}(void) {{ return nts_object_new(&{descriptor}); }}",
        entry.symbol()
    )
}

/// Managed edges only: foreign values retain the runtime's separate,
/// clear-before-release finalization order, including those in erased slots.
fn emit_reference_fields(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    (layout, typed): (&nts_core::hir::Layout, &TypedReleases),
    name: &str,
    fields: &nts_codegen_common::release::Fields,
    action: nts_codegen_common::release::Action,
) -> String {
    if fields.is_empty() {
        return "NULL".to_owned();
    }
    let callback = format!("{}_{name}", action.symbol_prefix());
    let [object, receiver, visitor, slot_prefix] = program.helper_scope([
        HelperName::Object,
        HelperName::Receiver,
        HelperName::Visitor,
        HelperName::Slot,
    ]);
    let (parameters, visit) = match action {
        Action::Release => (format!("NtsHeader *{object}"), "nts_release"),
        Action::Trace => (
            format!("NtsHeader *{object}, void (*{visitor})(NtsHeader *)"),
            visitor,
        ),
    };
    writer.line(origin, format!("static void {callback}({parameters}) {{"));
    writer.line(
        origin,
        format!("    {name} *{receiver} = ({name} *){object};"),
    );
    for at in &fields.managed {
        let field = c_member_at(layout, *at);
        // A field whose static type has a typed release gives its object up
        // through it; the release itself checks the object's layout.
        let visit = match action {
            Action::Release => typed.for_type(&layout.fields[*at].ty).map_or_else(
                || visit.to_owned(),
                |child| typed_release_name(program, child),
            ),
            Action::Trace => visit.to_owned(),
        };
        writer.line(
            origin,
            format!("    if ({receiver}->{field}) {visit}((NtsHeader *){receiver}->{field});"),
        );
    }
    for at in &fields.erased {
        let field = c_member_at(layout, *at);
        let slot = format!("{slot_prefix}_{at}");
        writer.line(
            origin,
            format!("    NtsValue {slot} = nts_value_load(&{receiver}->{field});"),
        );
        writer.line(origin, format!("    if (NTS_TAG_IS_MANAGED(nts_value_tag({slot})) && nts_value_reference({slot})) {{"));
        writer.line(
            origin,
            format!("        {visit}(nts_value_reference({slot}));"),
        );
        writer.line(origin, "    }");
    }
    writer.line(origin, "}");
    callback
}

/// A layout's release specialized by type (`nts_runtime.h`, "A release
/// specialized by type").
fn typed_release_name(program: &Emission<'_>, layout: usize) -> String {
    format!(
        "__nts_typed_release_{}",
        object_type_name(&program.layouts[layout])
    )
}

/// The release a value of this static type is given up with: its layout's
/// typed release, or the runtime's.
pub(super) fn release_for(program: &Emission<'_>, typed: &TypedReleases, ty: &HirType) -> String {
    typed.for_type(ty).map_or_else(
        || "nts_release".to_owned(),
        |at| typed_release_name(program, at),
    )
}

/// Declared before every descriptor, so a contents callback and a body can
/// call any of them. `NTS_MAYBE_UNUSED`: one per eligible layout, and a
/// program need not reach every one.
fn emit_typed_release_prototypes(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    typed: &TypedReleases,
) {
    let [object] = program.helper_scope([HelperName::Object]);
    for at in 0..program.layouts.len() {
        if typed.of(at).is_some() {
            writer.line(
                origin,
                format!(
                    "NTS_MAYBE_UNUSED static inline void {}(NtsHeader *{object});",
                    typed_release_name(program, at)
                ),
            );
        }
    }
}

/// The typed releases themselves, after every descriptor they compare.
fn emit_typed_releases(
    writer: &mut CodeWriter,
    origin: &Origin,
    (program, demand): (&Emission<'_>, &Demand<'_>),
    typed: &TypedReleases,
) {
    let [object, receiver] = program.helper_scope([HelperName::Object, HelperName::Receiver]);
    for (at, layout) in program.layouts.iter().enumerate() {
        let Some(plan) = typed.of(at) else {
            continue;
        };
        let shape = object_type_name(layout);
        let name = typed_release_name(program, at);
        let mine: Vec<String> = demand
            .descriptors(program, at, layout)
            .iter()
            .map(|(symbol, _)| format!("{object}->descriptor != &{symbol}"))
            .collect();
        writer.line(
            origin,
            format!("static inline void {name}(NtsHeader *{object}) {{"),
        );
        // Another layout, null included, is the runtime's to release.
        let other = if mine.is_empty() {
            "1".to_owned()
        } else {
            mine.join(" && ")
        };
        writer.line(origin, format!("    if (!{object} || ({other})) {{"));
        writer.line(origin, format!("        nts_release({object});"));
        writer.line(origin, "        return;");
        writer.line(origin, "    }");
        writer.line(origin, "#ifdef NTS_COUNT_OPERATIONS");
        writer.line(
            origin,
            format!("    {}();", nts_codegen_common::release::ARRIVAL_COUNT),
        );
        writer.line(origin, "#endif");
        writer.line(origin, format!("    if ({object}->reserved == 1u) {{"));
        writer.line(origin, format!("        {object}->reserved = 0;"));
        writer.line(origin, format!("        {object}->flags |= NTS_DYING;"));
        let fields = nts_codegen_common::release::Fields::of(layout);
        if !fields.managed.is_empty() {
            writer.line(
                origin,
                format!("        {shape} *{receiver} = ({shape} *){object};"),
            );
        }
        for (field, child) in fields.managed.iter().zip(&plan.children) {
            let member = c_member_at(layout, *field);
            let release = child.map_or_else(
                || "nts_release".to_owned(),
                |child| typed_release_name(program, child),
            );
            writer.line(
                origin,
                format!(
                    "        if ({receiver}->{member}) {release}((NtsHeader *){receiver}->{member});"
                ),
            );
        }
        writer.line(origin, format!("        nts_object_reclaim({object});"));
        writer.line(origin, "        return;");
        writer.line(origin, "    }");
        writer.line(
            origin,
            format!(
                "    if ({object}->reserved == NTS_IMMORTAL || ({object}->flags & NTS_DYING)) return;"
            ),
        );
        writer.line(origin, format!("    {object}->reserved--;"));
        writer.line(origin, "}");
    }
}

/// The element layouts whose arrays this program allocates with a typed
/// array descriptor, from the bodies that survived: `element_descriptor`'s
/// answer for each `ArrayNew` they run.
pub(super) fn typed_array_elements(
    bodies: &[(String, CodeWriter, &Func, BodyUses)],
    typed: &TypedReleases,
    cycles: &nts_core::hir::Cycles,
) -> Vec<usize> {
    let mut found = Vec::new();
    for func in bodies.iter().map(|(_, _, func, _)| *func) {
        for op in func.placed() {
            if let (OpKind::ArrayNew { fill, .. }, HirType::Managed(ManagedType::Array(element))) =
                (&op.kind, &op.ty)
                && !matches!(fill, nts_core::hir::ArrayFill::Record(_))
                && let Some(at) = typed_array_element(typed, cycles, element)
                && !found.contains(&at)
            {
                found.push(at);
            }
        }
    }
    found.sort_unstable();
    found
}

/// An array of references whose element type has a typed release, where the
/// array is proved acyclic: the runtime's `nts_desc_ref_acyclic` in every
/// field but its contents callback, which releases each slot through the
/// element's typed release. Nothing compares an array's descriptor by
/// identity, and each slot's object is still checked before it is assumed.
pub(super) fn typed_array_element(
    typed: &TypedReleases,
    cycles: &nts_core::hir::Cycles,
    element: &HirType,
) -> Option<usize> {
    typed.for_type(element).filter(|_| !cycles.array(element))
}

pub(super) fn typed_array_descriptor_name(program: &Emission<'_>, element: usize) -> String {
    format!(
        "__nts_typed_array_{}",
        object_type_name(&program.layouts[element])
    )
}

fn emit_typed_array_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    program: &Emission<'_>,
    elements: &[usize],
) {
    let [object, slot, out] =
        program.helper_scope([HelperName::Object, HelperName::Slot, HelperName::Out]);
    for &element in elements {
        let shape = object_type_name(&program.layouts[element]);
        let callback = format!("__nts_typed_slots_{shape}");
        writer.line(
            origin,
            format!("static void {callback}(NtsHeader *{object}) {{"),
        );
        writer.line(
            origin,
            format!("    NtsHeader **{slot} = NTS_ITEMS((NtsArray *){object}, NtsHeader *);"),
        );
        writer.line(
            origin,
            format!("    NtsHeader **{out} = {slot} + {object}->length;"),
        );
        writer.line(
            origin,
            format!(
                "    for (; {slot} != {out}; {slot}++) if (*{slot}) {}(*{slot});",
                typed_release_name(program, element)
            ),
        );
        writer.line(origin, "}");
        writer.line(
            origin,
            format!(
                "static const NtsDescriptor {} = {{ NTS_KIND_ARRAY, sizeof(void *), 1u, 0u, 0, 0, \"reference\", 0u, 0, NTS_ARRAY_REFERENCE, 0u, 0, {{ nts_array_to_string }}, NULL, {callback}, NULL, 0u, 0u, NULL }};",
                typed_array_descriptor_name(program, element)
            ),
        );
    }
}

/// A layout's foreign slots: the fields holding a counted foreign object, each
/// with its family (`NTS_FAMILY_*`) and its family's `NtsFamilyOps`, whose
/// release `nts_free` calls when the object dies. Answers how many, and the table's name (`0` for
/// none).
fn foreign_slot_table(
    writer: &mut CodeWriter,
    origin: &Origin,
    layout: &nts_core::hir::Layout,
    name: &str,
) -> (usize, String) {
    let slots: Vec<String> = layout
        .fields
        .iter()
        .enumerate()
        .filter_map(|(at, field)| {
            let ops = nts_codegen_common::counting::ops_name(&field.ty.counting()?);
            let family = field
                .ty
                .counted_family()
                .map_or(0, nts_core::hir::native::Family::runtime_id);
            Some(format!(
                "{{ offsetof({name}, {}), {family}u, &{ops} }}",
                c_member_at(layout, at)
            ))
        })
        .collect();
    if slots.is_empty() {
        return (0, "0".to_owned());
    }
    writer.line(
        origin,
        format!(
            "static const NtsForeignSlot __nts_foreign_{name}[] = {{ {} }};",
            slots.join(", ")
        ),
    );
    (slots.len(), format!("__nts_foreign_{name}"))
}

/// The per-program data: a descriptor per element type this program allocates.
///
/// The runtime itself is [`RUNTIME_HEADER`] and [`RUNTIME_SOURCE`] -- real C,
/// compiled separately -- so none of it is generated. What is generated is what
/// depends on the program.
pub(super) fn emit_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    descriptors: &[&'static str],
) {
    for element in descriptors {
        // For an array, `erased` is a fact about every element rather than a
        // table of offsets -- exactly as `references` is. An array of erased
        // values whose descriptor said `0` would never be walked, so a string
        // held in one would be released while something still pointed at it.
        //
        // And `cyclic` with it. An erased element can be any object, the array
        // itself included (`xs.push(xs)` on an `unknown[]`), and a cycle among
        // containers alone passes through no layout for `cyclic_layouts` to
        // find (`Cycles::array`). The collector walks the elements already;
        // a `cyclic` of 0 only kept it from ever starting at one, so every
        // such cycle leaked under counting.
        let erased = u32::from(**element == *"NtsValue");
        writer.line(
            origin,
            format!(
                "static const NtsDescriptor {} = \
                 {{ NTS_KIND_ARRAY, sizeof({element}), 0, {erased}, 0, 0, \"{element}[]\", {erased}, 0, {}, 0u, 0, {{ nts_array_to_string }}, NULL, NULL, NULL, 0u, 0u, {} }};",
                descriptor_name(element),
                array_element_kind(element),
                // Erased elements can be handles, which the walk gives back.
                if erased == 1 { "nts_release_foreign" } else { "NULL" },
            ),
        );
    }
    if !descriptors.is_empty() {
        writer.blank(origin);
    }
}

/// The element types the emitted functions actually allocate.
///
/// One descriptor per element type rather than per array: a descriptor is
/// immutable and describes the shape, not any particular array's contents.
pub(super) fn descriptors_reached(
    bodies: &[(String, CodeWriter, &Func, BodyUses)],
) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = Vec::new();
    for func in bodies.iter().map(|(_, _, func, _)| *func) {
        for op in func.placed() {
            if !matches!(op.kind, OpKind::ArrayNew { .. }) {
                continue;
            }
            let HirType::Managed(ManagedType::Array(element)) = &op.ty else {
                continue;
            };
            // Arrays of references share the runtime's own descriptor: every
            // reference is a pointer, so they are all the same shape.
            // An array of foreign objects has its family's descriptor, which
            // `counting_declarations` writes beside the family's operations.
            if element.is_managed()
                || nts_codegen_common::counting::counted_element(element).is_some()
            {
                continue;
            }
            if let Ok(spelling) = c_type(element, &op.origin)
                && !found.contains(&spelling)
            {
                found.push(spelling);
            }
        }
    }
    found
}

/// **One constant per class needing its own identity or reported name.**
///
/// Identical in every field a descriptor holds -- kind, size, references,
/// offsets, cyclic, table -- and differing in their **address**, which is what
/// `nts_is_class` compares, and in the name each reports as its own.
///
/// An ordinary class whose layout already has its name needs no extra constant.
/// A lone class on an interface-named layout still needs its declared name.
/// A descriptor's fields after its name, for the shape (`None`) or for one
/// class sharing it: they differ in how the object prints.
type DescriptorTail<'a> =
    &'a dyn Fn(Option<&nts_core::hir::ClassIdentity>) -> (String, Option<String>);

pub(super) fn emit_layout_descriptors(
    writer: &mut CodeWriter,
    origin: &Origin,
    layout: &nts_core::hir::Layout,
    descriptors: Vec<(String, Option<&nts_core::hir::ClassIdentity>)>,
    body: (&str, DescriptorTail<'_>),
    probe: Option<&str>,
) {
    let (shared, tail) = body;
    // Each class its own tail: it prints as that class does, which two
    // classes of one shape need not agree on (`Program::printed_classes`).
    for (symbol, class) in descriptors {
        let (fields, methods) = tail(class);
        let name = class.map_or(layout.name.as_str(), |class| class.name.as_str());
        let descriptor = format!("{{ {shared}, \"{name}\", {fields} }}");
        if let Some(probe) = probe {
            let (ty, base, initializer) = if let Some(methods) = methods {
                (
                    "NtsPrimitiveClosedPairDescriptor",
                    "primitive.base",
                    format!("{{ {descriptor}, {methods} }}"),
                )
            } else {
                ("NtsClosedPairDescriptor", "base", descriptor)
            };
            writer.line(
                origin,
                format!("static const {ty} {symbol}_pair = {{ {initializer}, {probe} }};"),
            );
            writer.line(origin, format!("#define {symbol} ({symbol}_pair.{base})"));
        } else if let Some(methods) = methods {
            writer.line(origin, format!(
                "static const NtsPrimitiveDescriptor {symbol}_primitive = {{ {descriptor}, {methods} }};"
            ));
            writer.line(
                origin,
                format!("#define {symbol} ({symbol}_primitive.base)"),
            );
        } else {
            writer.line(
                origin,
                format!("static const NtsDescriptor {symbol} = {descriptor};"),
            );
        }
    }
}

/// The spelling of one class's descriptor within its shape.
///
/// The declared name, and the **symbol** as well when two classes of one name
/// share a layout -- two modules may each declare a `ProtocolError`, and
/// without this they emit one C symbol twice: `redefinition of
/// 'nts_desc_NtsObj_RangeError__ProtocolError'`. The same rule
/// `unshared_layout_name` uses for a layout, applied one level down.
///
/// Used by both the definition and every reference, so the two cannot drift.
pub(super) fn identity_suffix(
    sharing: &nts_core::hir::LayoutClasses<'_>,
    class: &nts_core::hir::ClassIdentity,
) -> String {
    let spelling = c_identifier(&class.name);
    if sharing.shares_name(class) {
        return format!("{spelling}_{}", class.symbol);
    }
    spelling
}

/// The descriptor a value of this type carries.
///
/// The layout's own when nothing shares it, which is almost everything and
/// costs nothing. Where two classes share the shape they get one constant each,
/// pointing at the same struct and the same table and differing in the one
/// thing `nts_is_class` reads: their **address**. That is the whole fix --
/// `new B() instanceof A` compared one descriptor with itself and answered
/// `true`.
pub(super) fn descriptor_for(
    program: &Emission<'_>,
    layout: &nts_core::hir::Layout,
    ty: Option<nts_core::hir::ClassId>,
) -> String {
    let shape = object_type_name(layout);
    let sharing = program.identities.at(layout);
    match ty.and_then(|ty| sharing.distinct_for(ty)) {
        Some(class) => format!("__nts_desc_{shape}__{}", identity_suffix(sharing, class)),
        // A type in a shared layout that is not one of the classes -- an
        // interface or a literal's anonymous type. It has no identity of its
        // own and the shape's descriptor is the honest answer.
        None => format!("__nts_desc_{shape}"),
    }
}
