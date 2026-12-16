//! The language's limit on a string's length, and how a program asks whether
//! an operation that builds a string passed it.
//!
//! An operation that would build a string longer than the limit ([`StringLimit`])
//! throws `RangeError: Invalid string length` in node, before it allocates and
//! before anything evaluated after it. Here the operation refuses instead: a
//! concatenation, an append (`nts_str_append` and its siblings), a fused copy
//! (`str.concat.parts`) or a bounded join answers the refused string
//! ([`OpKind::RefusedString`]) and builds nothing, and the program compares
//! the answer with it and throws on that edge (`lower::string_lengths`). A
//! grown string's capacity never passes the limit, so only growth refuses,
//! and once an append is inlined its answer is the string it was given on the
//! path with room: the test costs that path nothing.
//!
//! A refusal carries: an operation handed a refused string in a position that
//! only measures it ([`carries`]) refuses too, so one test at the end of a
//! run of such operations tests them all ([`super::refusal_spans`]).
//!
//! The test is `eq %built, refused` on a string-building operation's answer.
//! Passes that replace the operation carry the test with it ([`refused`]).
//! The native backends emit it as a test of the answer's length past the
//! limit, which only the refused string has: the length is in the header the
//! operation just wrote, where an address compare keeps the refused string's
//! address live in a register across the run.

use super::{BinOp, BlockId, Func, Op, OpKind, ValueId};

/// Maximum string length in UTF-16 code units: node's limit on 64-bit hosts,
/// and the only default of a program's [`StringLimit`]. The C runtime's
/// `NTS_STRING_LIMIT` falls back to the same number, which its crate's tests
/// check.
pub const MAX_STRING_LENGTH: u32 = 536_870_888;

/// The limit a program is built for: [`MAX_STRING_LENGTH`], except in a test
/// that builds a program for a smaller one to reach it cheaply
/// ([`super::Options::string_limit`]). Lowering reads it once and records it
/// on [`super::Program::string_limit`], where every pass and backend reads it:
/// the native runtime is compiled for the same limit (`NTS_STRING_LIMIT`), and
/// a program that builds strings links only against a runtime compiled for its
/// own ([`builds_strings`], `NTS_STRING_LIMIT_IS`); the JVM passes it to each
/// refusing helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StringLimit(u32);

impl StringLimit {
    /// A limit of `units` UTF-16 code units, at most [`MAX_STRING_LENGTH`]: a
    /// larger one would build strings node refuses.
    #[must_use]
    pub fn new(units: u32) -> Self {
        assert!(
            units <= MAX_STRING_LENGTH,
            "a string limit of {units} passes the language's {MAX_STRING_LENGTH}"
        );
        Self(units)
    }

    /// The limit, in UTF-16 code units.
    #[must_use]
    pub fn units(self) -> u32 {
        self.0
    }
}

impl Default for StringLimit {
    fn default() -> Self {
        Self(MAX_STRING_LENGTH)
    }
}

/// The string-building operation whose refusal `op` tests, if `op` is such a
/// test: `eq %built, refused`.
#[must_use]
pub fn refused(func: &Func, op: &Op) -> Option<ValueId> {
    match op.kind {
        OpKind::Binary {
            op: BinOp::Eq,
            lhs,
            rhs,
        } if matches!(
            func.values.get(rhs.0 as usize).map(|it| &it.kind),
            Some(OpKind::RefusedString)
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

/// Whether `value`, a string-building operation's answer, can be the refused
/// string: whether the lengths it builds from are not known to stay within
/// the limit. A backend builds such an operation with its runtime's refusing
/// helper; one whose lengths are known needs no test and builds without it.
#[must_use]
pub fn may_refuse(limit: StringLimit, func: &Func, value: ValueId) -> bool {
    let limit = f64::from(limit.units());
    super::memory::storage::string_span(func, value)
        .is_none_or(|span| span.hi.is_nan() || span.hi > limit)
}

/// Whether `op`, handed the refused string in each of the operand positions
/// `refused` names, refuses in turn without reading a unit of it: an operand
/// it only measures. The appended string of an append or a concatenation is
/// one; the string a slice, an index or a JSON quote reads is not.
pub(super) fn carries(op: &Op, refused: impl Fn(ValueId) -> bool) -> bool {
    let measured: &[usize] = match &op.kind {
        OpKind::Binary {
            op: BinOp::Concat,
            lhs,
            rhs,
        } => return refused(*lhs) || refused(*rhs),
        OpKind::ConcatParts(parts) => return parts.iter().any(|part| refused(*part)),
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } => match name.as_str() {
            "nts_concat" | "nts_str_append" | "nts_str_concat_grown" => &[0, 1],
            "nts_str_append_number"
            | "nts_str_concat_number"
            | "nts_str_append_char_code"
            | "nts_str_concat_char_code"
            | "nts_str_append_at"
            | "nts_str_concat_at"
            | "nts_str_append_char_at"
            | "nts_str_concat_char_at"
            | "nts_str_append_slice"
            | "nts_str_concat_slice"
            | "nts_str_append_json_quoted"
            | "nts_str_concat_json_quoted" => &[0],
            _ => &[],
        },
        _ => &[],
    };
    let OpKind::Call { args, .. } = &op.kind else {
        return false;
    };
    let mut any = false;
    for (at, &arg) in args.iter().enumerate() {
        if refused(arg) {
            if !measured.contains(&at) {
                return false;
            }
            any = true;
        }
    }
    any
}

/// An operation that can refuse past the limit and answer the refused string.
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
        // A destination variant answers the refused string where an append
        // it makes for its caller refuses (`destinations`).
        OpKind::Call {
            callee: super::Callee::Direct(_),
            ..
        } => op.ty == super::HirType::Managed(super::ManagedType::String),
        _ => false,
    }
}

/// Whether `program` builds a string past which the runtime could refuse: a
/// concatenation, a fused copy or a call to a refusing helper ([`refuses`]).
/// Only such a program can tell one runtime limit from another, so only such a
/// program names its limit to the linker (`NTS_STRING_LIMIT_IS`); one that
/// builds no string can link without the runtime at all.
#[must_use]
pub fn builds_strings(program: &super::Program) -> bool {
    program.funcs.iter().any(|func| {
        func.blocks.iter().flat_map(|block| &block.ops).any(|&op| {
            let op = func.value(op);
            !matches!(
                op.kind,
                OpKind::Call {
                    callee: super::Callee::Direct(_),
                    ..
                }
            ) && builds_a_string(op)
        })
    })
}

/// A runtime helper that answers the refused string past the limit
/// (`NTS_STRING_LIMIT`).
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

/// A branch's edge: its target and the arguments it carries.
#[derive(Clone, Copy)]
pub(super) struct Edge<'a> {
    pub(super) target: BlockId,
    pub(super) args: &'a [ValueId],
}

/// Block `at`'s then-edge, where its terminator is a branch.
pub(super) fn then_edge(func: &Func, at: usize) -> Option<Edge<'_>> {
    match &func.blocks[at].terminator {
        super::Terminator::Branch {
            then_target,
            then_args,
            ..
        } => Some(Edge {
            target: *then_target,
            args: then_args,
        }),
        _ => None,
    }
}

/// Whether two refusal tests' then-edges throw the same error to the same
/// place with the same state.
///
/// The same edge, or two throwing blocks that are one block apart from the
/// values each defines itself: the same operations in order, reading the same
/// values from outside, and ending the same way -- a jump to one block with
/// the same arguments, or out of the function. Lowering builds each test's
/// throw from the same template, so two throws to one handler differ only in
/// the arguments, which is exactly where a handler would see a difference.
pub(super) fn same_throw(func: &Func, earlier: Edge<'_>, later: Edge<'_>) -> bool {
    if earlier.args != later.args {
        return false;
    }
    if earlier.target == later.target {
        return true;
    }
    let (a, b) = (
        &func.blocks[earlier.target.0 as usize],
        &func.blocks[later.target.0 as usize],
    );
    if a.params.len() != b.params.len() || a.ops.len() != b.ops.len() {
        return false;
    }
    // The later block's own values, by position, as the earlier block's.
    let mut own: rustc_hash::FxHashMap<ValueId, ValueId> = b
        .params
        .iter()
        .copied()
        .zip(a.params.iter().copied())
        .collect();
    own.extend(b.ops.iter().copied().zip(a.ops.iter().copied()));
    let as_earlier = |value: ValueId| own.get(&value).copied().unwrap_or(value);
    let same_ops = a.ops.iter().zip(&b.ops).all(|(&x, &y)| {
        let (x, y) = (func.value(x), func.value(y));
        let mut kind = y.kind.clone();
        super::simplify::substitute(&mut kind, as_earlier);
        x.ty == y.ty && x.kind == kind
    });
    let mut ends = b.terminator.clone();
    super::simplify::substitute_terminator(&mut ends, as_earlier);
    same_ops && ends == a.terminator
}

/// Where refusal test `test` throws: the then-edge of the branch it decides.
pub(super) fn throw_of(func: &Func, test: ValueId) -> Option<Edge<'_>> {
    (0..func.blocks.len()).find_map(|at| match &func.blocks[at].terminator {
        super::Terminator::Branch { cond, .. } if *cond == test => then_edge(func, at),
        _ => None,
    })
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
