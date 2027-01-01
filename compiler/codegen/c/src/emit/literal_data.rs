//! Materialize the shared literal plan with ordinary native allocations.

use super::context::Context;
use super::functions::value_name;
use super::memory::{allocate_object, element_descriptor, element_type};
use nts_codegen_common::CodeWriter;
use nts_core::hir::literal_data::{Array, Item, NumberData, Plan, Record, TreePlan};
use nts_core::hir::{Func, HirType, ManagedType, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::Origin;
use std::fmt::Write as _;

fn name(context: &Context<'_>, func: &Func, root: ValueId) -> String {
    format!(
        "__nts_literal_{}_{}",
        context.program.function(&func.name),
        root.0
    )
}

pub(super) fn construct(
    writer: &mut CodeWriter,
    func: &Func,
    root: ValueId,
    context: &Context<'_>,
) {
    let name = name(context, func, root);
    let call = if let Some(tree) = context.literal_data.tree(root) {
        let table = |suffix, present| {
            if present {
                format!("{name}_{suffix}")
            } else {
                "NULL".to_owned()
            }
        };
        let strings = table("strings", !tree.strings.is_empty());
        let descriptors = table("descriptors", !tree.descriptors.is_empty());
        let keys = table("keys", !tree.keys.is_empty());
        format!("(void *)nts_literal_tree({name}_data, {strings}, {descriptors}, {keys})")
    } else {
        format!("{name}()")
    };
    let text = if context.read.contains(&root) {
        format!("{} = {call};", value_name(root))
    } else {
        format!("(void){call};")
    };
    writer.line(&func.value(root).origin, text);
}

pub(super) fn builders(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
) -> Result<(), Diagnostic> {
    for plan in &context.literal_data.sites {
        builder(writer, func, context, plan)?;
    }
    for plan in &context.literal_data.trees {
        tree(writer, func, context, plan)?;
    }
    Ok(())
}

fn tree(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    plan: &TreePlan,
) -> Result<(), Diagnostic> {
    let origin = &func.value(plan.root).origin;
    let name = name(context, func, plan.root);
    data(writer, origin, &name, &plan.data);
    if !plan.strings.is_empty() {
        writer.line(
            origin,
            format!("static const NtsString *const {name}_strings[] = {{"),
        );
        for text in &plan.strings {
            let string = super::literals::literal_name(context.literals, text);
            writer.line(
                origin,
                format!("    (const NtsString *)(const void *)&{string},"),
            );
        }
        writer.line(origin, "};");
    }
    if !plan.descriptors.is_empty() {
        writer.line(
            origin,
            format!("static const NtsDescriptor *const {name}_descriptors[] = {{"),
        );
        for &sample in &plan.descriptors {
            let op = func.value(sample);
            let descriptor = match &op.ty {
                HirType::Managed(ManagedType::Object(id)) => {
                    let layout = super::layouts::layout_of(context.program, &op.ty, &op.origin)?;
                    super::descriptors::descriptor_for(context.program, layout, Some(*id))
                }
                _ => element_descriptor(&op.ty, &op.origin, context)?,
            };
            writer.line(origin, format!("    &{descriptor},"));
        }
        writer.line(origin, "};");
    }
    if !plan.keys.is_empty() {
        writer.line(origin, format!("static const uint32_t {name}_keys[] = {{"));
        for row in plan.keys.chunks(16) {
            let mut line = String::new();
            for key in row {
                let _ = write!(line, "{key}u, ");
            }
            writer.line(origin, line);
        }
        writer.line(origin, "};");
    }
    writer.blank(origin);
    Ok(())
}

fn data(writer: &mut CodeWriter, origin: &Origin, name: &str, data: &[u8]) {
    writer.line(
        origin,
        format!("static const unsigned char {name}_data[] ="),
    );
    writer.indent();
    for chunk in data.chunks(256) {
        let mut line = String::with_capacity(chunk.len() * 4 + 2);
        line.push('"');
        for &byte in chunk {
            match byte {
                // Fixed-width escape, independent of the following byte.
                b'"' | b'\\' | b'?' | 0..=31 | 127..=255 => {
                    let _ = write!(line, "\\{byte:03o}");
                }
                _ => line.push(char::from(byte)),
            }
        }
        line.push('"');
        writer.line(origin, line);
    }
    writer.line(origin, ";");
    writer.dedent();
}

fn builder(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    plan: &Plan,
) -> Result<(), Diagnostic> {
    let origin = &func.value(plan.root).origin;
    let name = name(context, func, plan.root);
    if !plan.data.is_empty() {
        data(writer, origin, &name, &plan.data);
    }
    writer.line(
        origin,
        format!("__attribute__((noinline)) static NtsArray *{name}(void) {{"),
    );
    writer.indent();
    if !plan.data.is_empty() {
        writer.line(
            origin,
            format!("const unsigned char *cursor = {name}_data;"),
        );
    }
    array(writer, func, context, &plan.array)?;
    writer.line(origin, format!("return {};", value_name(plan.array.sample)));
    writer.dedent();
    writer.line(origin, "}");
    writer.blank(origin);
    Ok(())
}

fn array(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    plan: &Array,
) -> Result<(), Diagnostic> {
    let op = func.value(plan.sample);
    let origin = &op.origin;
    let name = value_name(plan.sample);
    let count = format!("{name}_length");
    if let Some(length) = plan.fixed_length {
        writer.line(origin, format!("uint32_t {count} = {length}u;"));
    } else {
        read_integer(writer, origin, &count, 4);
    }
    let descriptor = element_descriptor(&op.ty, origin, context)?;
    // The parent owns a fully scannable, initially zeroed allocation while
    // children are made. Each completed child moves its fresh count to this
    // parent. No store ever replaces a live reference.
    writer.line(
        origin,
        format!("NtsArray *{name} = nts_array_new(&{descriptor}, {count});"),
    );
    let Some(item) = &plan.item else {
        return Ok(());
    };
    let element = element_type(context.program, &op.ty, origin)?;
    let items = format!("{name}_items");
    writer.line(
        origin,
        format!("{element} *{items} = NTS_ITEMS({name}, {element});"),
    );
    let HirType::Managed(ManagedType::Array(destination)) = &op.ty else {
        unreachable!("literal array plan has an array type");
    };
    if matches!(item, Item::Number(NumberData::Float)) && **destination == HirType::NUMBER {
        writer.line(origin, "#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__");
        writer.line(
            origin,
            format!("__builtin_memcpy({items}, cursor, (size_t){count} * sizeof(*{items}));"),
        );
        writer.line(
            origin,
            format!("cursor += (size_t){count} * sizeof(*{items});"),
        );
        writer.line(origin, "#else");
    }
    let at = format!("{name}_index");
    writer.line(
        origin,
        format!("for (uint32_t {at} = 0; {at} < {count}; ++{at}) {{"),
    );
    writer.indent();
    let expression = item_value(writer, func, context, item, origin)?;
    writer.line(origin, format!("{items}[{at}] = {expression};"));
    writer.dedent();
    writer.line(origin, "}");
    if matches!(item, Item::Number(NumberData::Float)) && **destination == HirType::NUMBER {
        writer.line(origin, "#endif");
    }
    Ok(())
}

fn item_value(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    item: &Item,
    origin: &Origin,
) -> Result<String, Diagnostic> {
    Ok(match item {
        Item::Array(child) => {
            array(writer, func, context, child)?;
            value_name(child.sample)
        }
        Item::Record(child) => record(writer, func, context, child)?,
        Item::Number(encoding) => number(writer, origin, *encoding),
        Item::Bool => number(
            writer,
            origin,
            NumberData::Integer {
                bytes: 1,
                signed: false,
            },
        ),
    })
}

fn record(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    record: &Record,
) -> Result<String, Diagnostic> {
    let op = func.value(record.sample);
    let origin = &op.origin;
    let layout = super::layouts::layout_of(context.program, &op.ty, origin)?;
    let ty = nts_codegen_common::publication::object_type_name(layout);
    let name = value_name(record.sample);
    writer.line(origin, format!("{ty} *{name};"));
    let allocate = allocate_object(writer, op, &name, false, None, context)?;
    writer.line(origin, allocate);
    for field in &record.fields {
        let member = super::fields::c_member_at(layout, field.index as usize);
        writer.line(origin, "{");
        writer.indent();
        let value = item_value(writer, func, context, &field.item, origin)?;
        writer.line(origin, format!("{name}->{member} = {value};"));
        writer.dedent();
        writer.line(origin, "}");
    }
    Ok(name)
}

fn read_integer(writer: &mut CodeWriter, origin: &Origin, name: &str, bytes: u8) {
    let bits = bytes * 8;
    writer.line(origin, format!("uint{bits}_t {name};"));
    writer.line(
        origin,
        format!("__builtin_memcpy(&{name}, cursor, {bytes});"),
    );
    writer.line(origin, format!("cursor += {bytes};"));
    if bytes > 1 {
        writer.line(origin, "#if __BYTE_ORDER__ != __ORDER_LITTLE_ENDIAN__");
        writer.line(origin, format!("{name} = __builtin_bswap{bits}({name});"));
        writer.line(origin, "#endif");
    }
}

fn number(writer: &mut CodeWriter, origin: &Origin, encoding: NumberData) -> String {
    match encoding {
        NumberData::Integer { bytes, signed } => {
            read_integer(writer, origin, "bits", bytes);
            if signed {
                format!("(int{}_t)bits", bytes * 8)
            } else {
                "bits".to_owned()
            }
        }
        NumberData::Float => {
            read_integer(writer, origin, "bits", 8);
            writer.line(origin, "double number;");
            writer.line(origin, "__builtin_memcpy(&number, &bits, sizeof(number));");
            "number".to_owned()
        }
    }
}
