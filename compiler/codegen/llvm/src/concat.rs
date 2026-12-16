//! Frame storage and the native runtime calls for exact-size concatenation.

use std::fmt::Write as _;

use nts_codegen_common::string_concat::{self, ColdCopies, ColdNumber, Step};
use nts_core::hir::{HirType, OpKind, StringFormat, ValueId, layout, string_limit::StringLimit};

use super::{
    Diagnostic, Func, Operand, Platform, Site, conversion, frames, global, name, runtime_call,
    ty_of,
};

// NtsConcatPart's data, length, and tag. Strings carry only the width bit.
const PART: &str = "{ ptr, i32, i8 }";

pub(super) fn length(out: &str, fragment: &str) -> String {
    format!(
        "{out}.at = getelementptr {PART}, ptr {fragment}, i32 0, i32 1\n  {out}.raw = load i32, ptr {out}.at, align 4"
    )
}

pub(super) fn fragment(
    func: &Func,
    out: &str,
    value: &str,
    ty: &HirType,
    format: StringFormat,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let mut lines = String::new();
    let mut arguments = vec![Operand::new("ptr", out)];
    match format {
        StringFormat::Number => {
            let number = if *ty == HirType::NUMBER {
                value.to_owned()
            } else {
                let convert = conversion(ty, &HirType::NUMBER, func)?;
                let from = ty_of(ty, func)?;
                let _ = writeln!(lines, "{out}.number = {convert} {from} {value} to double");
                format!("{out}.number")
            };
            arguments.push(Operand::new("double", number));
        }
        StringFormat::Bool => arguments.push(Operand::new("i1", value)),
        StringFormat::BigInt => {
            let _ = writeln!(lines, "{out}.lo = trunc i128 {value} to i64");
            let _ = writeln!(lines, "{out}.top = lshr i128 {value}, 64");
            let _ = writeln!(lines, "{out}.hi = trunc i128 {out}.top to i64");
            arguments.extend([
                Operand::new("i64", format!("{out}.lo")),
                Operand::new("i64", format!("{out}.hi")),
            ]);
        }
    }
    lines.push_str(&runtime_call::call(
        Site::function(func),
        platform,
        format.helper(),
        &arguments,
    )?);
    Ok(lines)
}

pub(super) fn emit_wrappers(
    code: &mut String,
    func: &Func,
    limit: StringLimit,
    source: &str,
    platform: Platform,
    cold_copies: &ColdCopies,
    census: bool,
) -> Result<(), Diagnostic> {
    for (block, &cold) in func.blocks.iter().zip(&cold_copies.blocks) {
        if !cold {
            continue;
        }
        for &value in &block.ops {
            let OpKind::ConcatParts(parts) = &func.value(value).kind else {
                continue;
            };
            let wrapper = cold_name(source, value);
            let parameters = parts
                .iter()
                .enumerate()
                .map(|(index, &part)| {
                    let (ty, _) = cold_input(cold_copies, part);
                    format!("{ty} %input{index}")
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(
                code,
                "define internal ptr {wrapper}({parameters}) cold noinline nounwind {{"
            );
            let mut slots = Vec::new();
            for (index, &part) in parts.iter().enumerate() {
                if let Some(number) = cold_copies.number(part) {
                    let storage = format!("%fragment{index}");
                    let slot = frames::Slot::string_fragment(storage.clone(), census);
                    let mut declarations = Vec::new();
                    slot.declare(func, platform, &mut declarations)?;
                    for line in declarations {
                        let _ = writeln!(code, "{line}");
                    }
                    code.push_str(&fragment(
                        func,
                        &storage,
                        &format!("%input{index}"),
                        &func.value(number.input()).ty,
                        StringFormat::Number,
                        platform,
                    )?);
                    code.push('\n');
                    slots.push(slot);
                }
            }
            code.push_str(&copy_with(
                func,
                limit,
                value,
                "%result",
                parts,
                platform,
                |part| {
                    if cold_copies.number(part.source).is_some() {
                        format!("%fragment{}", part.index)
                    } else {
                        format!("%input{}", part.index)
                    }
                },
            )?);
            for slot in slots {
                if let Some(release) = slot.release(func, platform)? {
                    let _ = writeln!(code, "{release}");
                }
            }
            let _ = writeln!(code, "  ret ptr %result\n}}\n");
        }
    }
    Ok(())
}

pub(super) fn cold_call(
    site: Site<'_>,
    platform: Platform,
    source: &str,
    value: ValueId,
    parts: &[ValueId],
    cold_copies: &ColdCopies,
) -> Result<String, Diagnostic> {
    let arguments = parts
        .iter()
        .map(|&part| {
            let (ty, input) = cold_input(cold_copies, part);
            format!("{ty} {}", name(input))
        })
        .collect::<Vec<_>>()
        .join(", ");
    let callee = runtime_call::DirectCallee::global(site, platform, cold_name(source, value))?;
    let call = runtime_call::direct("ptr", &callee, arguments);
    Ok(format!("{} = {call}", name(value)))
}

fn cold_input(cold_copies: &ColdCopies, part: ValueId) -> (&'static str, ValueId) {
    match cold_copies.number(part) {
        Some(ColdNumber::I32(input)) => ("i32", input),
        Some(ColdNumber::Double(input)) => ("double", input),
        None => ("ptr", part),
    }
}

fn cold_name(source: &str, value: ValueId) -> String {
    global(&string_concat::cold_name(source, value))
}

pub(super) fn copy(
    func: &Func,
    limit: StringLimit,
    value: ValueId,
    out: &str,
    parts: &[ValueId],
    platform: Platform,
) -> Result<String, Diagnostic> {
    copy_with(func, limit, value, out, parts, platform, |part| {
        name(part.source)
    })
}

fn copy_with(
    func: &Func,
    limit: StringLimit,
    value: ValueId,
    out: &str,
    parts: &[ValueId],
    platform: Platform,
    input: impl Fn(string_concat::Part) -> String,
) -> Result<String, Diagnostic> {
    let mut code = String::new();
    let mut total = "0".to_owned();
    let mut kind = "0".to_owned();
    let mut offset = "0".to_owned();
    // Past the language's limit the copy is refused, as `nts_concat` refuses
    // it, wherever the parts' lengths could pass it (`hir::string_limit`). The
    // result is then the refused string and nothing is allocated or written.
    let refusable = nts_core::hir::string_limit::may_refuse(limit, func, value);
    let label = out.trim_start_matches('%');
    let made = if refusable {
        format!("{out}.made")
    } else {
        out.to_owned()
    };
    let out = made.as_str();
    for step in string_concat::steps(func, parts) {
        match step {
            Step::Size(part) => {
                let slot = format!("{out}.part{}", part.index);
                let input = input(part);
                if part.fragment {
                    let _ = writeln!(code, "{slot}.fragment = load {PART}, ptr {input}, align 8");
                    for (field, index) in [("data", 0), ("length", 1), ("kind", 2)] {
                        let _ = writeln!(
                            code,
                            "{slot}.{field} = extractvalue {PART} {slot}.fragment, {index}"
                        );
                    }
                } else {
                    string_part(&mut code, &slot, &input);
                }
                let _ = writeln!(code, "{slot}.size = zext i32 {slot}.length to i64");
                let _ = writeln!(code, "{slot}.total = add i64 {total}, {slot}.size");
                let _ = writeln!(code, "{slot}.combined = or i8 {kind}, {slot}.kind");
                total = format!("{slot}.total");
                kind = format!("{slot}.combined");
            }
            Step::Allocate => {
                if refusable {
                    let _ = writeln!(
                        code,
                        "%{label}.over = icmp ugt i64 {total}, {}\n  br i1 %{label}.over, label %{label}.refused, label %{label}.copy\n{label}.copy:",
                        limit.units()
                    );
                }
                let _ = writeln!(code, "{out}.flag = and i8 {kind}, {}", layout::STRING_WIDE);
                let _ = writeln!(code, "{out}.iswide = icmp ne i8 {out}.flag, 0");
                let _ = writeln!(code, "{out}.wide = zext i1 {out}.iswide to i32");
                let alloc = runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_str_concat_alloc",
                    &[
                        Operand::new("i64", total.as_str()),
                        Operand::new("i32", format!("{out}.wide")),
                    ],
                )?;
                let _ = writeln!(code, "{out} = {alloc}");
            }
            Step::Write { index, advance } => {
                let slot = format!("{out}.part{index}");
                let _ = writeln!(code, "{slot}.tag = zext i8 {slot}.kind to i32");
                let write = runtime_call::call(
                    Site::function(func),
                    platform,
                    "nts_str_concat_write_part",
                    &[
                        Operand::new("ptr", out),
                        Operand::new("i32", offset.as_str()),
                        Operand::new("ptr", format!("{slot}.data")),
                        Operand::new("i32", format!("{slot}.length")),
                        Operand::new("i32", format!("{slot}.tag")),
                        Operand::new("i32", format!("{out}.wide")),
                    ],
                )?;
                let _ = writeln!(code, "{write}");
                if advance {
                    let _ = writeln!(code, "{slot}.end = add i32 {offset}, {slot}.length");
                    offset = format!("{slot}.end");
                }
            }
        }
    }
    if refusable {
        let refused = refused_string(limit);
        let _ = writeln!(
            code,
            "br label %{label}.done\n{label}.refused:\n  br label %{label}.done\n{label}.done:\n  %{label} = phi ptr [ {out}, %{label}.copy ], [ {refused}, %{label}.refused ]"
        );
    }
    Ok(code)
}

/// The runtime's refused string for a program built for `limit`: only the
/// runtime compiled for the same limit defines it (`NTS_STRING_LIMIT_IS`).
pub(super) fn refused_string(limit: StringLimit) -> String {
    format!("@nts_string_refused_{}", limit.units())
}

fn string_part(code: &mut String, slot: &str, input: &str) {
    for (field, offset, ty, align) in [
        ("data", layout::STRING_DATA, "ptr", 8),
        ("length", layout::LENGTH_OFFSET, "i32", 4),
        ("flags", layout::LENGTH_OFFSET - 4, "i32", 4),
    ] {
        let _ = writeln!(
            code,
            "{slot}.{field}.addr = getelementptr inbounds i8, ptr {input}, i32 {offset}"
        );
        let _ = writeln!(
            code,
            "{slot}.{field} = load {ty}, ptr {slot}.{field}.addr, align {align}"
        );
    }
    let _ = writeln!(code, "{slot}.flags.byte = trunc i32 {slot}.flags to i8");
    let _ = writeln!(
        code,
        "{slot}.kind = and i8 {slot}.flags.byte, {}",
        layout::STRING_WIDE
    );
}
