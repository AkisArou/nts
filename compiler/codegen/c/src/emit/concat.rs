use nts_codegen_common::string_concat::{self, ColdCopies, ColdNumber, Site, Source, Step, Width};
use nts_core::hir::{Func, OpKind, StringFormat, ValueId, string_limit::StringLimit};

use super::functions::units_name;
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
                string_concat::plan(func, value, parts, Site::Cold(cold_copies)),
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
        let views = context.program.string_views.of(func);
        emit_copy(
            writer,
            func,
            context.program.source.string_limit,
            value,
            string_concat::plan(func, value, parts, Site::Hot(views)),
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
    plan: string_concat::Plan,
    out: &str,
    input: impl Fn(string_concat::Part) -> String,
) {
    let origin = &func.value(value).origin;
    // Past the language's limit the copy is refused, as `nts_concat` refuses
    // it, wherever the parts' lengths could pass it (`hir::string_limit`).
    let refusable = nts_core::hir::string_limit::may_refuse(limit, func, value);
    let dynamic = plan.width == Width::Dynamic;
    writer.line(origin, "uint64_t total = 0;");
    if dynamic {
        writer.line(origin, "unsigned kind = 0;");
    }
    for step in plan.steps {
        match step {
            Step::Size(part) => {
                let name = format!("part_{}", part.index);
                let descriptor = match part.read {
                    Source::String => {
                        format!("nts_concat_part((const NtsString *){})", input(part))
                    }
                    // The header loaded before the loop (`hir::string_units`).
                    Source::Viewed(at) => {
                        let units = units_name(at);
                        format!(
                            "(NtsConcatPart){{{units}.data, {units}.length, (uint8_t)({units}.wide ? NTS_CONCAT_WIDE : 0u)}}"
                        )
                    }
                    Source::Fragment => {
                        format!("((const NtsStringFragment *){})->part", input(part))
                    }
                    Source::Decimal(_) => {
                        writer.line(
                            origin,
                            format!("total += {}_length;", value_name(part.source)),
                        );
                        continue;
                    }
                };
                writer.line(
                    origin,
                    format!("const NtsConcatPart {name} = {descriptor};"),
                );
                writer.line(origin, format!("total += {name}.length;"));
                if dynamic {
                    writer.line(origin, format!("kind |= {name}.kind;"));
                }
            }
            Step::Allocate => {
                if refusable {
                    writer.line(origin, format!("{out} = NTS_REFUSED_STRING;"));
                    writer.line(origin, "if (total <= NTS_STRING_LIMIT) {");
                    writer.indent();
                }
                writer.line(
                    origin,
                    match plan.width {
                        // Every part is proved narrow (`hir::string_width`).
                        Width::Narrow => "const int wide = 0;",
                        Width::Dynamic => "const int wide = (kind & NTS_CONCAT_WIDE) != 0;",
                    },
                );
                writer.line(
                    origin,
                    format!("{out} = nts_str_concat_alloc(total, wide);"),
                );
                writer.line(origin, "uint32_t offset = 0;");
            }
            Step::Write { part, advance } => {
                let length = if let Source::Decimal(_) = part.read {
                    let decimal = value_name(part.source);
                    writer.line(origin, format!("nts_str_concat_write_u32({out}, offset, {decimal}_magnitude, {decimal}_length, {decimal}_negative, wide);"));
                    format!("{decimal}_length")
                } else {
                    let name = format!("part_{}", part.index);
                    writer.line(origin, format!("nts_str_concat_write_part({out}, offset, {name}.data, {name}.length, {name}.kind, wide);"));
                    format!("{name}.length")
                };
                if advance {
                    writer.line(origin, format!("offset += {length};"));
                }
            }
        }
    }
    if refusable {
        writer.dedent();
        writer.line(origin, "}");
    }
}
