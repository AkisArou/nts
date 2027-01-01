//! An array read out of an erased value, whose slots are checked where it is
//! read: `nts_array_read_as` of `nts_runtime.h`, which the C backend calls.
//!
//! The function is `internal` and inlined into each read, where what is asked
//! is constant: two loads settle numbers and booleans, and a look at the first
//! element settles references. Everything else is `nts_array_with_slots`'s,
//! which walks to the first element there is or stops the program by name.

use std::fmt::Write as _;

use nts_codegen_common::counting::{Slots, checked_slots};
use nts_core::hir::layout::{ELEMENTS_OFFSET, LENGTH_OFFSET};
use nts_core::hir::tags;
use nts_diagnostics::Diagnostic;

use super::runtime_call::{self, Operand, Site};
use super::{Emission, Platform, tbaa};

const WITH_FAMILY: &str = "nts_array_with_family_slots";

/// `out = ` the array at `reference`, which has `slots` or stops the program.
pub(super) fn read(
    site: Site<'_>,
    platform: Platform,
    out: &str,
    reference: &str,
    slots: Slots,
) -> Result<String, Diagnostic> {
    if slots.recorded_family {
        let call = runtime_call::call(
            site,
            platform,
            WITH_FAMILY,
            &[
                Operand::new("ptr", reference),
                Operand::new("i32", slots.element.to_string()),
                Operand::new("i32", slots.size.to_string()),
                Operand::new("i32", slots.holds.to_string()),
            ],
        )?;
        return Ok(format!("{out} = {call}"));
    }
    Ok(format!(
        "{out} = call ptr @__nts_array_read_as(ptr {reference}, i32 {}, i32 {}, i32 {})",
        slots.element, slots.size, slots.holds
    ))
}

/// Define the check, for a program with a read that asks for it.
pub(super) fn emit(
    out: &mut String,
    program: &Emission<'_>,
    platform: Platform,
) -> Result<(), Diagnostic> {
    let (mut ordinary, mut recorded) = (false, false);
    for slots in program.native_funcs().flat_map(|func| {
        func.values
            .iter()
            .filter_map(|op| checked_slots(&op.kind, &op.ty))
    }) {
        recorded |= slots.recorded_family;
        ordinary |= !slots.recorded_family;
    }
    if recorded {
        let declare = super::declaration(WITH_FAMILY, platform, program.census.is_some())
            .ok_or_else(|| {
                Site::synthetic(program, "an array read out of an erased value")
                    .refuse("the array family check has no declared runtime signature")
            })?;
        let _ = writeln!(out, "{declare}");
    }
    if !ordinary {
        return Ok(());
    }
    let helper = runtime_call::call(
        Site::synthetic(program, "an array read out of an erased value"),
        platform,
        "nts_array_with_slots",
        &[
            Operand::new("ptr", "%array"),
            Operand::new("i32", "%element"),
            Operand::new("i32", "%size"),
            Operand::new("i32", "%holds"),
        ],
    )?;
    let (pointer, word) = (tbaa("ptr"), tbaa("i32"));
    let (string, symbol) = (tags::STRING, tags::SYMBOL);
    let _ = write!(
        out,
        "@nts_array_hole = external constant %NtsHeader
define internal ptr @__nts_array_read_as(ptr %array, i32 %element, i32 %size, i32 %holds) \
         alwaysinline nounwind {{
entry:
  %absent = icmp eq ptr %array, null
  br i1 %absent, label %same, label %look
look:
  %descriptor = load ptr, ptr %array{pointer}
  %found.at = getelementptr inbounds %NtsDescriptor, ptr %descriptor, i32 0, i32 {ELEMENT}
  %found = load i32, ptr %found.at{word}
  %width.at = getelementptr inbounds %NtsDescriptor, ptr %descriptor, i32 0, i32 {SIZE}
  %width = load i32, ptr %width.at{word}
  %is.found = icmp eq i32 %found, %element
  %is.width = icmp eq i32 %width, %size
  %alike = and i1 %is.found, %is.width
  br i1 %alike, label %slots, label %ask
slots:
  %family = and i32 %holds, {FAMILY}
  %plain = icmp eq i32 %family, 0
  br i1 %plain, label %same, label %references
references:
  %length.at = getelementptr inbounds i8, ptr %array, i64 {LENGTH_OFFSET}
  %length = load i32, ptr %length.at{word}
  %empty = icmp eq i32 %length, 0
  br i1 %empty, label %same, label %filled
filled:
  %items.at = getelementptr inbounds i8, ptr %array, i64 {ELEMENTS_OFFSET}
  %items = load ptr, ptr %items.at{pointer}
  %first = load ptr, ptr %items{pointer}
  %is.null = icmp eq ptr %first, null
  %is.hole = icmp eq ptr %first, @nts_array_hole
  %unsaid = or i1 %is.null, %is.hole
  br i1 %unsaid, label %ask, label %said
said:
  %first.descriptor = load ptr, ptr %first{pointer}
  %kind = load i32, ptr %first.descriptor{word}
  %is.string = icmp eq i32 %kind, {KIND_STRING}
  %is.symbol = icmp eq i32 %kind, {KIND_SYMBOL}
  %is.either = or i1 %is.string, %is.symbol
  %is.other = xor i1 %is.either, true
  %strings = icmp eq i32 %family, {string}
  %symbols = icmp eq i32 %family, {symbol}
  %symbols.or = select i1 %symbols, i1 %is.symbol, i1 %is.other
  %held = select i1 %strings, i1 %is.string, i1 %symbols.or
  br i1 %held, label %same, label %ask
ask:
  %asked = {helper}
  %copy = and i32 %holds, {COPY}
  %is.same = icmp eq i32 %copy, 0
  %taken = select i1 %is.same, ptr %array, ptr %asked
  ret ptr %taken
same:
  ret ptr %array
}}
"
    );
    Ok(())
}

/// Where `%NtsDescriptor` has `size` and `element`.
const SIZE: usize = 1;
const ELEMENT: usize = 9;

/// `NTS_HOLDS_FAMILY`: the tag in what an array is asked to hold.
const FAMILY: u32 = 0xff;
/// `NTS_SLOTS_COPY`, where the answer may be another array.
const COPY: u32 = 0x800;

/// `NTS_KIND_STRING` and `NTS_KIND_SYMBOL`.
const KIND_STRING: u32 = 1;
const KIND_SYMBOL: u32 = 4;
