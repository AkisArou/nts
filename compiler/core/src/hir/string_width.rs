//! Which strings are stored one byte a unit.
//!
//! A native string records its storage width in its header, and a copy of
//! several strings into one (`ConcatParts`) allocates at the widest of its
//! parts. Where every part is proved narrow, the copy's width is decided
//! here, once, and both native emitters allocate and fill at one byte a unit
//! with no width read or dispatch ([`nts_codegen_common`'s
//! `string_concat`](../../../nts_codegen_common/string_concat/index.html)).
//!
//! The fact is about storage, not content: a view keeps its backing
//! storage's width, so a Latin-1 slice of a wide string is wide. Only the
//! producers whose storage width is their content's are proved:
//!
//! - a literal, stored narrow exactly when every unit fits a byte
//!   ([`super::layout::string_literal_wide`], the rule both literal emitters
//!   store by);
//! - a primitive formatted into a concatenation (`StringFragment`): number,
//!   boolean and bigint text is ASCII;
//! - a concatenation whose operands are all narrow, which the runtime
//!   allocates narrow (`nts_concat`, `nts_str_concat_alloc`).
//!
//! Anything else is not known narrow, and its copy reads the width at run
//! time.

use super::{BinOp, Func, OpKind, StringFormat, ValueId, layout};

/// Whether `value`, a string, is stored one byte a unit wherever it is a
/// string. A point query following operands a few levels, as
/// [`super::memory::storage::string_span`] does.
#[must_use]
pub fn narrow(func: &Func, value: ValueId) -> bool {
    narrow_at(func, value, 0)
}

fn narrow_at(func: &Func, value: ValueId, depth: u32) -> bool {
    /// A chain this deep is folded into one copy long before it reaches
    /// here; the cap only bounds the walk without reasoning about cycles.
    const MAX_DEPTH: u32 = 8;

    if depth > MAX_DEPTH {
        return false;
    }
    let Some(op) = func.values.get(value.0 as usize) else {
        return false;
    };
    match &op.kind {
        OpKind::ConstString(text) => {
            !layout::string_literal_wide(&text.encode_utf16().collect::<Vec<_>>())
        }
        OpKind::StringFragment { format, .. } => format_is_ascii(*format),
        OpKind::ConcatParts(parts) => parts.iter().all(|&part| narrow_at(func, part, depth + 1)),
        OpKind::Binary {
            op: BinOp::Concat,
            lhs,
            rhs,
        } => narrow_at(func, *lhs, depth + 1) && narrow_at(func, *rhs, depth + 1),
        _ => false,
    }
}

/// Whether every text a fragment of `format` can format is ASCII. Matched
/// without a wildcard, so a new format states its own answer.
#[must_use]
pub const fn format_is_ascii(format: StringFormat) -> bool {
    match format {
        // Number: digits, a sign, a point, an exponent, `NaN` and `Infinity`.
        // Int32 and BigInt: digits and a sign. Bool: `true` and `false`.
        StringFormat::Number
        | StringFormat::Int32(_)
        | StringFormat::BigInt
        | StringFormat::Bool => true,
    }
}
