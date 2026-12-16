use nts_codegen_common::string_concat::{self, ColdCopies, ColdNumber, Step};
use nts_core::hir::{Func, OpKind, StringFormat, ValueId, string_limit::StringLimit};

use super::{CodeWriter, Context, FrameSlots, value_name};

fn cold_name(func: &Func, value: ValueId, context: &Context<'_>) -> String {
    string_concat::cold_name(&context.program.function(&func.name), value)
}

pub(super) fn emit_wrappers(
    writer: &mut CodeWriter,
    func: &Func,
    context: &Context<'_>,
    cold_copies: &ColdCopies,
) {
    for (block, &cold) in func.blocks.iter().zip(&cold_copies.blocks) {
        if !cold {
            continue;
        }
        for &value in &block.ops {
            let op = func.value(value);
            let OpKind::ConcatParts(parts) = &op.kind else {
                continue;
            };
            let name = cold_name(func, value, context);
            let params: Vec<_> = parts
                .iter()
                .enumerate()
                .map(|(i, &part)| {
                    let ty = match cold_copies.number(part) {
                        Some(ColdNumber::I32(_)) => "int32_t",
                        Some(ColdNumber::Double(_)) => "double",
                        None => "const void *",
                    };
                    format!("{ty} input_{i}")
                })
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
            let mut frames = FrameSlots::default();
            for (index, &part) in parts.iter().enumerate() {
                if cold_copies.number(part).is_some() {
                    let storage = format!("fragment_{index}");
                    frames.declare(
                        writer,
                        &func.value(part).origin,
                        storage.clone(),
                        format!("NtsStringFragment {storage};"),
                        context.program.census.map(|_| 0),
                    );
                    let helper = StringFormat::Number.helper();
                    writer.line(
                        &func.value(part).origin,
                        format!("{helper}(&{storage}, input_{index});"),
                    );
                }
            }
            emit_copy(
                writer,
                func,
                context.program.source.string_limit,
                value,
                parts,
                "result",
                |part| {
                    if cold_copies.number(part.source).is_some() {
                        format!("&fragment_{}", part.index)
                    } else {
                        format!("input_{}", part.index)
                    }
                },
            );
            frames.release(writer);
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
    cold: Option<&ColdCopies>,
    context: &Context<'_>,
) {
    let origin = &func.value(value).origin;
    let out = value_name(value);
    if let Some(cold) = cold {
        let inputs: Vec<_> = parts
            .iter()
            .map(|&part| value_name(cold.number(part).map_or(part, ColdNumber::input)))
            .collect();
        let name = cold_name(func, value, context);
        writer.line(origin, format!("{out} = {name}({});", inputs.join(", ")));
    } else {
        writer.line(origin, "{");
        writer.indent();
        emit_copy(
            writer,
            func,
            context.program.source.string_limit,
            value,
            parts,
            &out,
            |part| value_name(part.source),
        );
        writer.dedent();
        writer.line(origin, "}");
    }
}

fn emit_copy(
    writer: &mut CodeWriter,
    func: &Func,
    limit: StringLimit,
    value: ValueId,
    parts: &[ValueId],
    out: &str,
    input: impl Fn(string_concat::Part) -> String,
) {
    let origin = &func.value(value).origin;
    // Past the language's limit the copy is refused, as `nts_concat` refuses
    // it, wherever the parts' lengths could pass it (`hir::string_limit`).
    let refusable = nts_core::hir::string_limit::may_refuse(limit, func, value);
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
                if refusable {
                    writer.line(origin, format!("{out} = NTS_REFUSED_STRING;"));
                    writer.line(origin, "if (total <= NTS_STRING_LIMIT) {");
                    writer.indent();
                }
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
    if refusable {
        writer.dedent();
        writer.line(origin, "}");
    }
}
