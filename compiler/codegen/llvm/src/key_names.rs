//! A property key's position in a closed list of names: the call, and the
//! constant data it reads (`NtsKeyNames`).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use nts_codegen_common::key_names::{
    FieldName, FieldNames, StaticName, literal_slots, short_fields, slots, static_fields,
};
use nts_codegen_common::literals::Pool;
use nts_core::hir::key_names::KeyNames;
use nts_core::hir::{Func, JsText, ValueId};
use nts_diagnostics::Diagnostic;

use super::runtime_call::{self, Operand, Site};
use super::{Platform, name};

/// `NtsKeySlot`.
const SLOT: &str = "{ ptr, i64, i64, i32, i32 }";

/// `nts_key_index` over one list.
pub(super) fn lookup(
    func: &Func,
    platform: Platform,
    pool: &Pool,
    (key, names): (ValueId, &Arc<KeyNames>),
    out: &str,
) -> Result<String, Diagnostic> {
    let list = pool.names(names);
    if !names.fields().is_empty() {
        return Ok(format!(
            "{out} = call i32 @__nts_find_name_{list}(ptr {})",
            name(key)
        ));
    }
    let call = runtime_lookup(Site::function(func), platform, list, &name(key))?;
    Ok(format!("{out} = {call}"))
}

fn runtime_lookup(
    site: Site<'_>,
    platform: Platform,
    list: usize,
    key: &str,
) -> Result<String, Diagnostic> {
    runtime_call::call(
        site,
        platform,
        "nts_key_index",
        &[
            Operand::new("ptr", key),
            Operand::new("ptr", format!("@__nts_names_{list}")),
        ],
    )
}

/// Each list the kept bodies look a key up in. The C backend's
/// `emit_key_names` is the same data.
pub(super) fn data(
    pool: &Pool,
    kept: &BTreeSet<&str>,
    definitions: &[(usize, JsText)],
    (site, platform): (Site<'_>, Platform),
) -> Result<String, Diagnostic> {
    let mut out = String::new();
    let mut ids = None;
    for (index, list) in pool.name_lists(kept) {
        let string = |at: usize| format!("ptr @nts_str_{}", pool.string(&list.names()[at]));
        let count = list.names().len();
        let names: Vec<_> = (0..count).map(string).collect();
        let slots = slots(&list);
        let held: Vec<_> = slots
            .held
            .iter()
            .map(|slot| {
                slot.map_or_else(
                    || format!("{SLOT} {{ ptr null, i64 0, i64 0, i32 -1, i32 -1 }}"),
                    |slot| {
                        format!(
                            "{SLOT} {{ {}, i64 {}, i64 {}, i32 {}, i32 {} }}",
                            string(slot.position),
                            slot.head.cast_signed(),
                            slot.tail.cast_signed(),
                            slot.length,
                            slot.position
                        )
                    },
                )
            })
            .collect();
        let _ = writeln!(
            out,
            "@__nts_names_{index}_each = internal constant [{count} x ptr] [{}]\n\
             @__nts_names_{index}_slots = internal constant [{} x {SLOT}] [{}]\n\
             @__nts_names_{index} = internal constant {{ ptr, ptr, i64, i32, i32 }} \
             {{ ptr @__nts_names_{index}_each, ptr @__nts_names_{index}_slots, i64 {}, i32 {count}, i32 {} }}",
            names.join(", "),
            held.len(),
            held.join(", "),
            slots.multiplier.cast_signed(),
            slots.shift,
        );
        if !list.fields().is_empty() {
            let ids = ids.get_or_insert_with(|| literal_slots(definitions));
            let names = static_fields(&list, pool, ids);
            let fallback = runtime_lookup(site, platform, index, "%key")?;
            field_lookup(&mut out, index, &short_fields(&list), &names, &fallback);
        }
    }
    Ok(out)
}

fn field_lookup(
    out: &mut String,
    list: usize,
    fields: &[FieldNames],
    names: &[StaticName],
    fallback: &str,
) {
    use nts_core::hir::layout::{FLAGS_OFFSET, STRING_STATIC, STRING_WIDE};
    let text = if fields.is_empty() { "miss" } else { "select" };
    let kind = STRING_STATIC | STRING_WIDE;
    let _ = writeln!(
        out,
        "define internal i32 @__nts_find_name_{list}(ptr %key) alwaysinline {{
entry:
  %flags.at = getelementptr i8, ptr %key, i64 {FLAGS_OFFSET}
  %flags = load i32, ptr %flags.at
  %kind = and i32 %flags, {kind}
  %plain = icmp eq i32 %kind, 0
  br i1 %plain, label %{text}, label %special
special:
  %static = icmp uge i32 %kind, {STRING_STATIC}
  br i1 %static, label %literal, label %miss"
    );
    literal_selector(out, names);
    if !fields.is_empty() {
        text_selector(out, fields);
        for group in fields {
            let _ = writeln!(out, "length.{}:", group.length);
            emit_field_group(out, group);
        }
    }
    for name in names {
        let position = name.position;
        let _ = writeln!(out, "found.{position}:\n  ret i32 {position}");
    }
    let _ = writeln!(
        out,
        "miss:\n  %position = {fallback}\n  ret i32 %position\n}}"
    );
}

fn literal_selector(out: &mut String, names: &[StaticName]) {
    use nts_core::hir::layout::STRING_UNITS;
    let offset = STRING_UNITS - 4;
    let _ = writeln!(
        out,
        "literal:
  %slot.at = getelementptr i8, ptr %key, i64 {offset}
  %slot = load atomic i32, ptr %slot.at monotonic, align 4
  switch i32 %slot, label %miss ["
    );
    for name in names {
        let _ = writeln!(
            out,
            "    i32 {}, label %literal.{}",
            name.slot, name.position
        );
    }
    out.push_str("  ]\n");
    for name in names {
        let position = name.position;
        let literal = name.literal;
        let _ = writeln!(
            out,
            "literal.{position}:
  %same.{position} = icmp eq ptr %key, @nts_str_{literal}
  br i1 %same.{position}, label %found.{position}, label %miss"
        );
    }
}

fn text_selector(out: &mut String, fields: &[FieldNames]) {
    use nts_core::hir::layout::{LENGTH_OFFSET, STRING_DATA};
    let _ = writeln!(
        out,
        "select:
  %length.at = getelementptr i8, ptr %key, i64 {LENGTH_OFFSET}
  %length = load i32, ptr %length.at
  %data.at = getelementptr i8, ptr %key, i64 {STRING_DATA}
  %data = load ptr, ptr %data.at
  switch i32 %length, label %miss ["
    );
    for group in fields {
        let length = group.length;
        let _ = writeln!(out, "    i32 {length}, label %length.{length}");
    }
    out.push_str("  ]\n");
}

fn emit_field_group(out: &mut String, group: &FieldNames) {
    if group.candidates.len() > 1 {
        let (length, unit) = (group.length, group.unit);
        let _ = writeln!(
            out,
            "  %unit.at.{length} = getelementptr i8, ptr %data, i64 {unit}
  %unit.{length} = load i8, ptr %unit.at.{length}, align 1
  switch i8 %unit.{length}, label %miss ["
        );
        for (byte, fields) in &group.candidates {
            let _ = writeln!(out, "    i8 {byte}, label %name.{}", fields[0].position);
        }
        out.push_str("  ]\n");
    } else if let Some(fields) = group.candidates.values().next() {
        let _ = writeln!(out, "  br label %name.{}", fields[0].position);
    }
    for fields in group.candidates.values() {
        for (at, field) in fields.iter().enumerate() {
            emit_field_candidate(out, field, fields.get(at + 1));
        }
    }
}

fn emit_field_candidate(out: &mut String, field: &FieldName, next: Option<&FieldName>) {
    let position = field.position;
    let width = field.bytes.len() * 8;
    // The native targets are little-endian. An exact-width load reads only
    // the field's units, including for slices that end at this key.
    let mut bytes = [0; 16];
    bytes[..field.bytes.len()].copy_from_slice(&field.bytes);
    let word = u128::from_le_bytes(bytes);
    let next = next.map_or_else(
        || "%miss".to_owned(),
        |next| format!("%name.{}", next.position),
    );
    let _ = writeln!(
        out,
        "name.{position}:
  %word.{position} = load i{width}, ptr %data, align 1
  %matches.{position} = icmp eq i{width} %word.{position}, {word}
  br i1 %matches.{position}, label %found.{position}, label {next}"
    );
}
