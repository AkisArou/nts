//! Bounds on storage at a producer, independent of how long it lives.

use super::super::{
    BinOp, Callee, Func, HirType, Op, OpKind, StringFormat, ValueId,
    facts::{self, Facts},
};
use super::Storage;

// NTS_NUMBER_STRING_MAX in the native runtime header.
const NUMBER_STRING_MAX: u32 = 40;

/// The bound witness for a dynamically sized allocation. Fixed-layout
/// objects take their size from the layout.
pub(super) fn string_frame_units(func: &Func, value: ValueId, storage: Storage) -> Option<u32> {
    if storage != Storage::CallResult {
        return None;
    }
    frame_capacity(func, value)
}

/// Frame storage for a fresh string, where one is worth having.
///
/// An object's size is its type's, so keeping one in the frame needs no number.
/// A string's is not, and nothing at the allocation site says what it will be —
/// which is why this needs [`string_span`], and why a *tokenizer* is the
/// program that gains: it makes strings whose length is written down nowhere.
///
/// The caller has already established the other half, that the reference does
/// not outlive the frame. Both are required and neither implies the other.
pub(in crate::hir) fn frame_capacity(func: &Func, value: ValueId) -> Option<u32> {
    /// Code units a frame string may hold.
    ///
    /// Storage is per allocation *site*, so a function with several pays for all
    /// of them for its whole call — and a deep recursion pays again per level.
    /// Past this the heap is the right answer, and a long slice is one where the
    /// allocation is a smaller share of the copy anyway.
    const LIMIT: u32 = 128;

    let op = func.values.get(value.0 as usize)?;
    let OpKind::Call {
        callee: Callee::External(name),
        ..
    } = &op.kind
    else {
        return None;
    };
    // `String(x)`, whose length is bounded by what a double *is* rather than by
    // any argument: the shortest round-tripping decimal needs at most 17
    // significant digits, and the widest shape around them is
    // `-1.2345678901234567e-308` at twenty-four characters.
    //
    // This is the difference between `String(x)` and `toLowerCase`, which
    // cannot be placed at all: one has a bound the compiler can know before the
    // call and the other's output length is its input's. `NTS_NUMBER_STRING_MAX`
    // in the runtime header is the same number, and `nts_number_to_string_into`
    // takes the heap rather than trusting it if a value ever exceeds it.
    if name == "nts_number_to_string" {
        return Some(NUMBER_STRING_MAX);
    }
    // The helpers with an `_into` form: each returns a *fresh* string, so
    // nothing else can hold the one this builds.
    if !matches!(
        name.as_str(),
        "nts_str_substring"
            | "nts_str_slice"
            | "nts_str_char_at"
            | "nts_concat"
            | "nts_string_from_char_code"
            | "nts_string_from_code_point"
    ) {
        return None;
    }
    let span = string_span(func, value)?;
    if !(span.hi >= 0.0 && span.hi <= f64::from(LIMIT)) {
        return None;
    }
    // Exact: the test above put it inside `0..=LIMIT`, and every whole number
    // there is representable in both.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some(span.hi as u32)
}

pub(in crate::hir) fn string_span(func: &Func, value: ValueId) -> Option<Facts> {
    string_span_of(&func.values, value)
}

pub(in crate::hir) fn string_span_of(values: &[Op], value: ValueId) -> Option<Facts> {
    span_at(values, value, 0)
}

fn span_at(values: &[Op], value: ValueId, depth: u32) -> Option<Facts> {
    /// A slice of a slice of a slice is worth following; an unbounded chain is
    /// not, and a cheap cap means this needs no reasoning about cycles.
    const MAX_DEPTH: u32 = 8;

    if depth > MAX_DEPTH {
        return None;
    }
    let span = |of: ValueId| Some(span_at(values, of, depth + 1)?.hi);
    Some(match &values.get(value.0 as usize)?.kind {
        // A literal's length is written down in the literal. It is the count of
        // UTF-16 code units and not of characters, which is what
        // `String::length` means -- an emoji is two.
        OpKind::ConstString(text) => {
            let units = text.encode_utf16().count();
            Facts::constant(f64::from(u32::try_from(units).unwrap_or(u32::MAX)))
        }
        OpKind::Binary {
            op: BinOp::Concat,
            lhs,
            rhs,
        } => upto(span(*lhs)? + span(*rhs)?),
        OpKind::ConcatParts(parts) => upto(
            parts
                .iter()
                .try_fold(0.0, |sum, &part| Some(sum + span(part)?))?,
        ),
        OpKind::StringFragment { input, format } => upto(match format {
            StringFormat::Number => {
                let input = values.get(input.0 as usize)?;
                // Widening an i32 to the formatter's double preserves its digits.
                let ty = match input.kind {
                    OpKind::Convert(source) if input.ty == HirType::NUMBER => {
                        &values.get(source.0 as usize)?.ty
                    }
                    _ => &input.ty,
                };
                match ty {
                    HirType::Int {
                        bits: 32,
                        signed: true,
                    } => 11.0, // Ten digits and a sign.
                    _ => f64::from(NUMBER_STRING_MAX),
                }
            }
            StringFormat::Bool => 5.0,    // "false"
            StringFormat::BigInt => 40.0, // A signed native i128 has up to 39 digits and a sign.
        }),
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => match (name.as_str(), args.first()) {
            ("nts_number_to_string", _) => upto(f64::from(NUMBER_STRING_MAX)),
            ("nts_bool_to_string", _) => upto(5.0),
            ("nts_bigint_to_string", _) => upto(40.0),
            // Both clamp into the receiver, so neither can be longer than it.
            ("nts_str_substring" | "nts_str_slice", Some(&source)) => upto(span(source)?),
            // At most one code unit, for two different reasons: `charAt` clamps
            // into the receiver and yields none where the index is out of
            // range, while `fromCharCode` truncates its argument to sixteen
            // bits and always yields exactly one.
            //
            ("nts_str_at" | "nts_str_char_at", _) => upto(1.0),
            ("nts_string_from_char_code", _) => Facts::constant(1.0),
            // One or two: a code point above the basic plane is a surrogate
            // pair, which is what makes this a different function.
            ("nts_string_from_code_point", _) => upto(2.0),
            // `a.concat(b)`. The `a + b` spelling is a `BinOp::Concat` and is
            // handled above.
            ("nts_concat", _) => match (args.first(), args.get(1)) {
                (Some(&a), Some(&b)) => upto(span(a)? + span(b)?),
                _ => return None,
            },
            _ => return None,
        },
        _ => return None,
    })
}

/// `[0, hi]`, saturating at the largest length a string can have.
fn upto(hi: f64) -> Facts {
    Facts::new(0.0, hi.min(facts::U32_MAX), true, false, false)
}
