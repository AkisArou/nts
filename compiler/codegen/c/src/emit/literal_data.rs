//! Materialize the shared literal plan with ordinary native allocations.

use super::context::Context;
use super::functions::value_name;
use super::memory::{element_descriptor, element_type};
use nts_codegen_common::CodeWriter;
use nts_core::hir::literal_data::{Array, Item, NumberData, Plan};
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
    let call = format!("{}()", name(context, func, root));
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
    let expression = match item {
        Item::Array(child) => {
            array(writer, func, context, child)?;
            value_name(child.sample)
        }
        Item::Number(encoding) => number(writer, origin, *encoding),
    };
    writer.line(origin, format!("{items}[{at}] = {expression};"));
    writer.dedent();
    writer.line(origin, "}");
    if matches!(item, Item::Number(NumberData::Float)) && **destination == HirType::NUMBER {
        writer.line(origin, "#endif");
    }
    Ok(())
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
