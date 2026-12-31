//! A property key's position in a closed list of names: the call, and the
//! constant data it reads (`NtsKeyNames`).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::sync::Arc;

use nts_codegen_common::key_names::slots;
use nts_codegen_common::literals::Pool;
use nts_core::hir::key_names::KeyNames;
use nts_core::hir::{Func, ValueId};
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
    let call = runtime_call::call(
        Site::function(func),
        platform,
        "nts_key_index",
        &[
            Operand::new("ptr", name(key)),
            Operand::new("ptr", format!("@__nts_names_{list}")),
        ],
    )?;
    Ok(format!("{out} = {call}"))
}

/// Each list the kept bodies look a key up in. The C backend's
/// `emit_key_names` is the same data.
pub(super) fn data(pool: &Pool, kept: &BTreeSet<&str>) -> String {
    let mut out = String::new();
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
    }
    out
}
