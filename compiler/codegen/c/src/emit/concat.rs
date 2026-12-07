use nts_codegen_common::string_concat::{self, Step};
use nts_core::hir::{Func, OpKind, ValueId};

use super::{CodeWriter, Context, value_name};

fn cold_name(func: &Func, value: ValueId, context: &Context<'_>) -> String {
    string_concat::cold_name(&context.program.function(&func.name), value)
}

pub(super) fn emit_wrappers(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    cold_blocks: &[bool],
) {
    for (block, &cold) in func.blocks.iter().zip(cold_blocks) {
        if !cold {
            continue;
        }
        for &value in &block.ops {
            let op = func.value(value);
            let OpKind::ConcatParts(parts) = &op.kind else {
                continue;
            };
            let name = cold_name(func, value, context);
            let params: Vec<_> = (0..parts.len())
                .map(|i| format!("const void *input_{i}"))
                .collect();
            writer.line(
                &op.origin,
                format!(
                    "static NTS_NOINLINE __attribute__((cold)) NtsString *{name}({}) {{",
                    params.join(", ")
                ),
            );
            writer.indent();
            writer.line(&op.origin, "NtsString *result;");
            emit_copy(writer, func, value, parts, "result", |part| {
                format!("input_{}", part.index)
            });
            writer.line(&op.origin, "return result;");
            writer.dedent();
            writer.line(&op.origin, "}");
        }
    }
}

pub(super) fn emit_site(
    writer: &mut CodeWriter,
    func: &Func,
    value: ValueId,
    parts: &[ValueId],
    cold: bool,
    context: &Context<'_>,
) {
    let origin = &func.value(value).origin;
    let out = value_name(value);
    if cold {
        let inputs: Vec<_> = parts.iter().copied().map(value_name).collect();
        let name = cold_name(func, value, context);
        writer.line(origin, format!("{out} = {name}({});", inputs.join(", ")));
    } else {
        writer.line(origin, "{");
        writer.indent();
        emit_copy(writer, func, value, parts, &out, |part| {
            value_name(part.source)
        });
        writer.dedent();
        writer.line(origin, "}");
    }
}

fn emit_copy(
    writer: &mut CodeWriter,
    func: &Func,
    value: ValueId,
    parts: &[ValueId],
    out: &str,
    input: impl Fn(string_concat::Part) -> String,
) {
    let origin = &func.value(value).origin;
    writer.line(origin, "uint64_t total = 0;");
    writer.line(origin, "unsigned kind = 0;");
    for step in string_concat::steps(func, parts) {
        match step {
            Step::Size(part) => {
                let source = input(part);
                let name = format!("part_{}", part.index);
                let descriptor = if part.fragment {
                    format!("((const NtsStringFragment *){source})->part")
                } else {
                    format!("nts_concat_part((const NtsString *){source})")
                };
                writer.line(
                    origin,
                    format!("const NtsConcatPart {name} = {descriptor};"),
                );
                writer.line(origin, format!("total += {name}.length;"));
                writer.line(origin, format!("kind |= {name}.kind;"));
            }
            Step::Allocate => {
                writer.line(origin, "const int wide = (kind & NTS_CONCAT_WIDE) != 0;");
                writer.line(
                    origin,
                    format!("{out} = nts_str_concat_alloc(total, wide);"),
                );
                writer.line(origin, "uint32_t offset = 0;");
            }
            Step::Write { index, advance } => {
                let part = format!("part_{index}");
                writer.line(origin, format!("nts_str_concat_write_part({out}, offset, {part}.data, {part}.length, {part}.kind, wide);"));
                if advance {
                    writer.line(origin, format!("offset += {part}.length;"));
                }
            }
        }
    }
}
