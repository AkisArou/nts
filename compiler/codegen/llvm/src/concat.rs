//! Frame storage and the native runtime calls for exact-size concatenation.

use std::fmt::Write as _;

use nts_core::hir::{HirType, OpKind, StringFormat, ValueId, layout};

use super::{Diagnostic, Func, Operand, Platform, Site, conversion, name, runtime_call, ty_of};

// NtsConcatPart's data, length, and tag. Strings carry only the width bit.
const PART: &str = "{ ptr, i32, i8 }";

fn parts_type(count: usize) -> String {
    format!("[{count} x {PART}]")
}

pub(super) fn fragment(
    func: &Func,
    out: &str,
    input: ValueId,
    format: StringFormat,
    platform: Platform,
) -> Result<String, Diagnostic> {
    let mut lines = String::new();
    let value = name(input);
    let mut arguments = vec![Operand::new("ptr", out)];
    match format {
        StringFormat::Number => {
            let ty = &func.value(input).ty;
            let number = if *ty == HirType::NUMBER {
                value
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

pub(super) fn copy(
    func: &Func,
    out: &str,
    parts: &[ValueId],
    platform: Platform,
) -> Result<String, Diagnostic> {
    let mut code = String::new();
    let parts_type = parts_type(parts.len());
    for (index, &part) in parts.iter().enumerate() {
        let slot = format!("{out}.part{index}");
        let input = name(part);
        let _ = writeln!(
            code,
            "{slot} = getelementptr inbounds {parts_type}, ptr {out}.frame, i32 0, i32 {index}"
        );
        if matches!(func.value(part).kind, OpKind::StringFragment { .. }) {
            let _ = writeln!(code, "{slot}.fragment = load {PART}, ptr {input}, align 8");
            let _ = writeln!(code, "store {PART} {slot}.fragment, ptr {slot}, align 8");
        } else {
            string_units(&mut code, &slot, &input);
        }
    }
    let call = runtime_call::call(
        Site::function(func),
        platform,
        "nts_str_concat_parts",
        &[
            Operand::new("ptr", format!("{out}.frame")),
            Operand::new("i32", parts.len().to_string()),
        ],
    )?;
    let _ = write!(code, "{out} = {call}");
    Ok(code)
}

fn string_units(code: &mut String, slot: &str, input: &str) {
    for (index, (field, offset, ty, align)) in [
        ("data", layout::STRING_DATA, "ptr", 8),
        ("length", layout::LENGTH_OFFSET, "i32", 4),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = writeln!(
            code,
            "{slot}.{field}.addr = getelementptr inbounds i8, ptr {input}, i32 {offset}"
        );
        let _ = writeln!(
            code,
            "{slot}.{field} = load {ty}, ptr {slot}.{field}.addr, align {align}"
        );
        let _ = writeln!(
            code,
            "{slot}.{field}.out = getelementptr inbounds {PART}, ptr {slot}, i32 0, i32 {index}"
        );
        let _ = writeln!(
            code,
            "store {ty} {slot}.{field}, ptr {slot}.{field}.out, align {align}"
        );
    }
    let flags_offset = layout::LENGTH_OFFSET - 4;
    let wide_flag = layout::STRING_WIDE;
    let _ = writeln!(
        code,
        "{slot}.flags.addr = getelementptr inbounds i8, ptr {input}, i32 {flags_offset}"
    );
    let _ = writeln!(
        code,
        "{slot}.flags = load i32, ptr {slot}.flags.addr, align 4"
    );
    let _ = writeln!(code, "{slot}.flags.byte = trunc i32 {slot}.flags to i8");
    let _ = writeln!(code, "{slot}.wide = and i8 {slot}.flags.byte, {wide_flag}");
    let _ = writeln!(
        code,
        "{slot}.wide.out = getelementptr inbounds {PART}, ptr {slot}, i32 0, i32 2"
    );
    let _ = writeln!(code, "store i8 {slot}.wide, ptr {slot}.wide.out, align 1");
}
