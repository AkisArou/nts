//! The language's limit on a string's length, and how a program asks whether
//! an operation that builds a string passed it.
//!
//! An operation that would build a string longer than [`MAX_STRING_LENGTH`]
//! throws `RangeError: Invalid string length` in node, before it allocates and
//! before anything evaluated after it. Here the operation refuses instead: a
//! concatenation, an append (`nts_str_append` and its siblings) or a fused copy
//! (`str.concat.parts`) answers null and builds nothing, and the program tests
//! the answer against null and throws on that edge (`lower::string_lengths`).
//! A grown string's capacity never passes the limit, so only growth refuses,
//! and once an append is inlined its answer is the string it was given on the
//! path with room: the test costs that path nothing.
//!
//! The test is `eq %built, null` on the string-building operation's own
//! answer, read by nothing else before it. Passes that replace the operation
//! carry the test with it ([`refused`]).

use super::{BinOp, Func, Op, OpKind, ValueId};

/// Maximum string length in UTF-16 code units: node's limit on 64-bit hosts,
/// and the runtime's `NTS_STRING_LIMIT`.
pub const MAX_STRING_LENGTH: u32 = 536_870_888;

/// The string-building operation whose refusal `op` tests, if `op` is such a
/// test: `eq %built, null`.
#[must_use]
pub fn refused(func: &Func, op: &Op) -> Option<ValueId> {
    match op.kind {
        OpKind::Binary {
            op: BinOp::Eq,
            lhs,
            rhs,
        } if matches!(
            func.values.get(rhs.0 as usize).map(|it| &it.kind),
            Some(OpKind::ConstNull)
        ) && func.values.get(lhs.0 as usize).is_some_and(builds_a_string) =>
        {
            Some(lhs)
        }
        _ => None,
    }
}

/// Whether some live operation of `func` tests `value` for refusal.
#[must_use]
pub fn tested_for_refusal(func: &Func, value: ValueId) -> bool {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .any(|&op| refused(func, func.value(op)) == Some(value))
}

/// An operation that can refuse past the limit and answer null.
fn builds_a_string(op: &Op) -> bool {
    match &op.kind {
        OpKind::Binary {
            op: BinOp::Concat, ..
        }
        | OpKind::ConcatParts(_) => true,
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } => refuses(name),
        // A destination variant answers null where an append it makes for
        // its caller refuses (`destinations`).
        OpKind::Call {
            callee: super::Callee::Direct(_),
            ..
        } => op.ty == super::HirType::Managed(super::ManagedType::String),
        _ => false,
    }
}

/// A runtime helper that answers null past the limit (`NTS_STRING_LIMIT`).
#[must_use]
pub fn refuses(helper: &str) -> bool {
    matches!(
        helper,
        "nts_concat"
            | "nts_str_append"
            | "nts_str_concat_grown"
            | "nts_str_append_number"
            | "nts_str_concat_number"
            | "nts_str_append_at"
            | "nts_str_concat_at"
            | "nts_str_append_char_at"
            | "nts_str_concat_char_at"
            | "nts_str_append_char_code"
            | "nts_str_concat_char_code"
            | "nts_str_append_slice"
            | "nts_str_concat_slice"
            | "nts_str_append_json_quoted"
            | "nts_str_concat_json_quoted"
            | "nts_array_join_num_bounded"
            | "nts_array_join_str_bounded"
            | "nts_view_join_bounded"
    )
}

/// Whether evaluating `op` can be seen by nothing but its answer: no store, no
/// call into code that could see or change the program's state, and no throw.
/// A stop (`nts_check`, a refused value) ends the program in any order.
pub(super) fn unobservable(op: &Op) -> bool {
    match &op.kind {
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } => {
            super::runtime::raising(name) == Some(super::runtime::Raising::NoRaise)
                && super::runtime::cannot_write_authored_bindings(name)
        }
        OpKind::Call { .. } => false,
        OpKind::ArrayGet { .. } => true,
        _ => !super::dce::has_effects(op),
    }
}
