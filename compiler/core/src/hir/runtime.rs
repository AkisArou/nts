//! What the C runtime declares its parameters to be.
//!
//! # Why the middle end knows this
//!
//! A runtime helper's signature is C's and fixed: `nts_array_new` takes a
//! `double` length whatever specialization narrowed ours to, and something has
//! to convert. C does it at the call and says nothing, so the C backend never
//! had to; the LLVM backend wrote it out, and for a while it was the only place
//! the conversion existed.
//!
//! One conversion, written in two backends, is two chances to write it
//! differently -- which is exactly how `store i64` ended up in an array of
//! doubles. So it is inserted here instead, once, and both backends read it.
//!
//! # Why the types carry signedness and the LLVM table does not
//!
//! `i32` is both `int32_t` and `uint32_t`, and the difference is `fptosi`
//! against `fptoui` -- which reads 4294967295 as -1. The LLVM signature table
//! cannot answer it. These come from clang's AST dump of the same header, where
//! the C spelling survives.
//!
//! `None` is a parameter that is not a scalar: a pointer or an `NtsValue`,
//! neither of which is converted on the way in.
//!
//! `static inline` helpers are here too. The LLVM backend cannot *call* one --
//! there is no symbol -- but the C backend can, and its argument needs the same
//! conversion. Leaving them out left ten `nts_value_of_number(int32_t)` calls
//! converting implicitly in the generated C.
//!
//! Generated; `tests/runtime_signatures.rs` checks it against the header.

use super::HirType;
use super::array_helpers::{ArrayOp, operation};

pub(super) const STACK_EXHAUSTED: &str = "nts_stack_exhausted";
/// The stack-overflow error, moved out of the active call region its throw
/// outlives. Only `stack_checks` emits it; see [`super::regions`].
pub(super) const REGION_DETACH: &str = "nts_region_detach";
/// The check of a body whose overflow nothing catches, where the process
/// ends: it returns while the stack has room, and otherwise prints node's
/// uncaught `RangeError`, without an error made, and exits. Only
/// `stack_checks` emits it.
pub(super) const STACK_CHECK_OR_EXIT: &str = "nts_stack_check_or_exit";

/// One helper: name, optional scalar ABI normalization, result, and raising.
/// Pointer/erased-only additions need no normalization record; this preserves
/// the existing ABI conversion view while the effect catalog covers all helpers.
///
/// `None` in either position is something that is not a scalar -- a pointer or
/// an `NtsValue` -- which is not converted on the way in or out.
type Declared = (
    &'static str,
    Option<&'static [Option<HirType>]>,
    Option<HirType>,
    Raising,
);

/// Language-level raising behavior, independent of the physical return ABI.
/// A host refusal or allocation failure is not a catchable JavaScript value.
/// A nonreturning helper may still transfer a payload to an outer landing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Raising {
    NoRaise,
    MayRaise,
    /// Does not return, but can deliver values to a surviving outer landing.
    Transfers,
    /// Always ends the process; neither a return nor an exceptional edge.
    Diverges,
}

pub(super) const STRING_JOIN_LIMIT_TYPE: HirType = HirType::Int {
    bits: 32,
    signed: false,
};
const BOUNDED_JOIN_PARAMETERS: Option<&[Option<HirType>]> =
    Some(&[None, None, Some(STRING_JOIN_LIMIT_TYPE)]);

/// Read the hash word's C spelling from the Map column's declaration owner.
const fn map_hash_bits() -> u8 {
    let header = include_bytes!("../../../../runtime/c/nts_runtime.h");
    let prefix = b"#define NTS_MAP_HASH_TYPE uint";
    let mut at = 0;
    while at + prefix.len() < header.len() {
        let mut matched = 0;
        while matched < prefix.len() && header[at + matched] == prefix[matched] {
            matched += 1;
        }
        if matched == prefix.len() {
            at += matched;
            let mut width = 0;
            while header[at].is_ascii_digit() {
                width = width * 10 + (header[at] - b'0');
                at += 1;
            }
            assert!(width > 0 && header[at] == b'_' && header[at + 1] == b't');
            return width;
        }
        at += 1;
    }
    panic!("nts_runtime.h does not define the Map hash type");
}

const MAP_HASH_TYPE: HirType = HirType::Int {
    bits: map_hash_bits(),
    signed: false,
};

/// Every helper, sorted by name so a lookup is a binary search.
static SIGNATURES: &[Declared] = &[
    // The C `nts_access_key_description` formats primitive and symbol keys
    // and returns NULL for objects. It never runs user code, and allocation
    // failure aborts. The caller implements the catchable TypeError.
    (
        "nts_access_key_description",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_alloc",
        Some(&[Some(HirType::Int {
            bits: 64,
            signed: false,
        })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_append_slot", None, None, Raising::NoRaise),
    (
        "nts_array_at",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_at_bool",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_at_element",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_at_foreign",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_at_optional",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_at_ref",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_at_value",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_concat",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_concat_bool",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_concat_foreign",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_concat_ref",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_concat_value",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_dense", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_array_dense_value",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_element",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_extend",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_extend_bool",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_extend_foreign",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_extend_ref",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_extend_value",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_fill",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_fill_bool",
        Some(&[None, Some(HirType::Bool)]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_fill_foreign", None, None, Raising::NoRaise),
    ("nts_array_fill_from_nsarray", None, None, Raising::NoRaise),
    ("nts_array_fill_ref", None, None, Raising::NoRaise),
    ("nts_array_fill_ref_fresh", None, None, Raising::NoRaise),
    (
        "nts_array_fill_strings_from_nsarray",
        None,
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_fill_value",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_fill_value_fresh",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_from_handles",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            None,
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_handles", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_array_has_index_value",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_hole_at_value",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_hole_checked",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_hole_checked_value",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_hole_is",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_hole_put_value",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_hole_read", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_array_hole_read_value",
        Some(&[Some(HirType::Erased)]),
        Some(HirType::Erased),
        Raising::NoRaise,
    ),
    (
        "nts_array_holes_carried",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_holes_filled",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_holes_filled_value",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_holes_made_value",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_includes",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_includes_bool",
        Some(&[None, Some(HirType::Bool)]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_includes_ref",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_includes_str",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_includes_str_value",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_includes_value",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_array_index_of",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_index_of_bool",
        Some(&[None, Some(HirType::Bool)]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_index_of_ref",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_index_of_str",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_index_of_str_value",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_index_of_value",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_array_join_any", None, None, Raising::MayRaise),
    ("nts_array_join_num", None, None, Raising::NoRaise),
    (
        "nts_array_join_num_bounded",
        BOUNDED_JOIN_PARAMETERS,
        None,
        Raising::NoRaise,
    ),
    ("nts_array_join_str", None, None, Raising::NoRaise),
    (
        "nts_array_join_str_bounded",
        BOUNDED_JOIN_PARAMETERS,
        None,
        Raising::NoRaise,
    ),
    ("nts_array_keep_first", None, None, Raising::NoRaise),
    (
        "nts_array_last_index_of",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_last_index_of_bool",
        Some(&[None, Some(HirType::Bool)]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_array_last_index_of_ref", None, None, Raising::NoRaise),
    ("nts_array_last_index_of_str", None, None, Raising::NoRaise),
    (
        "nts_array_last_index_of_value",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_length",
        Some(&[None]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_array_mark_family",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_mark_null_slots", None, None, Raising::NoRaise),
    (
        "nts_array_new",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_new_in",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_new_uninitialized",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_new_uninitialized_in",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_of_numbers", None, None, Raising::NoRaise),
    (
        "nts_array_open",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_open_bool",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_open_ref",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_open_value",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_pop",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_array_pop_bool", Some(&[None]), None, Raising::NoRaise),
    ("nts_array_pop_optional", None, None, Raising::NoRaise),
    ("nts_array_pop_ref", None, None, Raising::NoRaise),
    ("nts_array_pop_value", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_array_present_from_value",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_push",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_push_bool",
        Some(&[None, Some(HirType::Bool)]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    // An append to an array a cohort's region made, growing it there
    // (`regions::REGION_APPENDS`): the region's box first.
    (
        "nts_array_push_in",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_push_ref",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_push_ref_in",
        Some(&[None, None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    // `push` on an array whose *elements* are erased. `unknown[]` and an array of
    // a union are the shapes; the element is a sixteen-byte `NtsValue`, which is
    // why it needs a row of its own rather than the widths above.
    (
        "nts_array_push_value",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_push_value_in",
        Some(&[None, None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_read_as",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_reverse", None, None, Raising::NoRaise),
    (
        "nts_array_reverse_bool",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_reverse_ref", None, None, Raising::NoRaise),
    (
        "nts_array_reverse_value",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_set_length",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_set_length_any",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_set_length_foreign",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_set_length_ref",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_set_length_value",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_set_width", None, None, Raising::NoRaise),
    (
        "nts_array_shift",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_shift_bool",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_shift_optional",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_shift_ref", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_array_shift_value",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_slice",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_slice_bool",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_slice_foreign",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_slice_ref",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_slice_value",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_sort_str",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_sort_writeback_ref",
        Some(&[None, None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_sort_writeback_value",
        Some(&[None, None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_splice",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_splice_bool",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_splice_ref",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_splice_value",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_to_string", None, None, Raising::MayRaise),
    ("nts_array_unlend", Some(&[None]), None, Raising::NoRaise),
    ("nts_array_unset", Some(&[]), None, Raising::NoRaise),
    (
        "nts_array_unshift",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_unshift_bool",
        Some(&[None, Some(HirType::Bool)]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_unshift_ref",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_unshift_value",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_array_with_family_slots",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_array_with_slots",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_array_writable", Some(&[None]), None, Raising::NoRaise),
    ("nts_assertion_failed", None, None, Raising::Diverges),
    (
        "nts_bigint_as_intn",
        Some(&[Some(HirType::Float { bits: 64 }), Some(HirType::BigInt)]),
        Some(HirType::BigInt),
        Raising::NoRaise,
    ),
    (
        "nts_bigint_as_uintn",
        Some(&[Some(HirType::Float { bits: 64 }), Some(HirType::BigInt)]),
        Some(HirType::BigInt),
        Raising::NoRaise,
    ),
    (
        "nts_bigint_box",
        Some(&[Some(HirType::BigInt)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_bigint_compare_string",
        Some(&[Some(HirType::BigInt), None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_bigint_from_number",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::BigInt),
        Raising::NoRaise,
    ),
    ("nts_bigint_overflow", Some(&[]), None, Raising::Diverges),
    (
        "nts_bigint_pow",
        Some(&[Some(HirType::BigInt), Some(HirType::BigInt)]),
        Some(HirType::BigInt),
        Raising::NoRaise,
    ),
    (
        "nts_bigint_shl",
        Some(&[Some(HirType::BigInt), Some(HirType::BigInt)]),
        Some(HirType::BigInt),
        Raising::NoRaise,
    ),
    (
        "nts_bigint_shr",
        Some(&[Some(HirType::BigInt), Some(HirType::BigInt)]),
        Some(HirType::BigInt),
        Raising::NoRaise,
    ),
    (
        "nts_bigint_to_string",
        Some(&[Some(HirType::BigInt)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_bigint_unbox",
        Some(&[None]),
        Some(HirType::BigInt),
        Raising::NoRaise,
    ),
    ("nts_bigint_view_copy", None, None, Raising::NoRaise),
    (
        "nts_bigint_view_element",
        Some(&[None, Some(HirType::NUMBER)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_bigint_view_fill",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::NUMBER),
            Some(HirType::NUMBER),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_bigint_view_join_bounded",
        BOUNDED_JOIN_PARAMETERS,
        None,
        Raising::NoRaise,
    ),
    ("nts_bigint_view_new", None, None, Raising::NoRaise),
    ("nts_bigint_view_sort_signed", None, None, Raising::NoRaise),
    (
        "nts_bigint_view_sort_unsigned",
        None,
        None,
        Raising::NoRaise,
    ),
    ("nts_bigint_view_to_string", None, None, Raising::NoRaise),
    (
        "nts_block_carry",
        Some(&[
            None,
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            None,
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_block_unlend", None, None, Raising::NoRaise),
    (
        "nts_bool_to_string",
        Some(&[Some(HirType::Bool)]),
        None,
        Raising::NoRaise,
    ),
    ("nts_bound_function_to_string", None, None, Raising::NoRaise),
    (
        "nts_bounds",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_boxed_new",
        Some(&[
            None,
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_boxed_unlend", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_buffer_byte_length",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_buffer_detached", None, None, Raising::NoRaise),
    ("nts_buffer_has_detach_key", None, None, Raising::NoRaise),
    ("nts_buffer_is_lent_to_c", None, None, Raising::NoRaise),
    (
        "nts_buffer_is_marked_as_untransferable",
        None,
        None,
        Raising::NoRaise,
    ),
    (
        "nts_buffer_mark_as_untransferable",
        None,
        None,
        Raising::NoRaise,
    ),
    (
        "nts_buffer_max_byte_length",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_buffer_new", None, None, Raising::NoRaise),
    ("nts_buffer_new_resizable", None, None, Raising::NoRaise),
    ("nts_buffer_resizable", None, None, Raising::NoRaise),
    ("nts_buffer_resize", None, None, Raising::NoRaise),
    ("nts_buffer_slice", None, None, Raising::NoRaise),
    ("nts_buffer_transfer", None, None, Raising::NoRaise),
    ("nts_callback_enter", None, None, Raising::NoRaise),
    ("nts_callback_leave", None, None, Raising::MayRaise),
    (
        "nts_callback_task",
        Some(&[None, Some(HirType::Float { bits: 64 }), Some(HirType::Bool)]),
        None,
        Raising::MayRaise,
    ),
    (
        "nts_callbacks_return_to_loop_when",
        None,
        None,
        Raising::NoRaise,
    ),
    ("nts_cancel_delayed", None, None, Raising::NoRaise),
    (
        "nts_casing_of_host",
        Some(&[]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_casing_of_locale",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_cell_unready", None, None, Raising::Diverges),
    (
        "nts_census_frame",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_census_native_alloc",
        Some(&[Some(HirType::Int {
            bits: 64,
            signed: false,
        })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_census_native_free", None, None, Raising::NoRaise),
    (
        "nts_census_site",
        Some(&[Some(HirType::Int {
            bits: 64,
            signed: false,
        })]),
        Some(HirType::Int {
            bits: 64,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_check",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_check_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_check_or_grow", None, None, Raising::NoRaise),
    ("nts_check_or_grow_fn", None, None, Raising::NoRaise),
    ("nts_checkpoint", None, None, Raising::MayRaise),
    (
        "nts_checkpoint_after_callbacks",
        Some(&[Some(HirType::Bool)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_clear_timeout",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_closure_lend", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_closure_lend_once",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_closure_notify", Some(&[]), None, Raising::NoRaise),
    ("nts_closure_unlend", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_closure_unlend_once",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_closures_owed", None, None, Raising::NoRaise),
    (
        "nts_coercing_object_to_string",
        None,
        None,
        Raising::MayRaise,
    ),
    ("nts_collect_cycles", None, None, Raising::NoRaise),
    ("nts_collection_epoch", None, None, Raising::NoRaise),
    ("nts_com_addref", None, None, Raising::MayRaise),
    ("nts_com_answer", None, None, Raising::MayRaise),
    ("nts_com_answer_string", None, None, Raising::MayRaise),
    (
        "nts_com_base",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_com_carry",
        Some(&[
            None,
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            None,
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_com_compose", None, None, Raising::MayRaise),
    (
        "nts_com_compose_named",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_com_delegate",
        Some(&[
            None,
            None,
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_com_delegates", None, None, Raising::MayRaise),
    ("nts_com_outer_addref", None, None, Raising::MayRaise),
    ("nts_com_outer_base", None, None, Raising::MayRaise),
    ("nts_com_outer_iids", None, None, Raising::MayRaise),
    ("nts_com_outer_instance", None, None, Raising::MayRaise),
    ("nts_com_outer_name", None, None, Raising::MayRaise),
    ("nts_com_outer_query", None, None, Raising::MayRaise),
    ("nts_com_outer_release", None, None, Raising::MayRaise),
    ("nts_com_outer_trust", None, None, Raising::MayRaise),
    (
        "nts_com_query",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_com_query_array",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_com_register", None, None, Raising::MayRaise),
    ("nts_com_release", None, None, Raising::MayRaise),
    (
        "nts_com_release_array",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_com_releases", None, None, Raising::MayRaise),
    ("nts_com_state", None, None, Raising::MayRaise),
    ("nts_com_take", None, None, Raising::MayRaise),
    ("nts_com_unlend", Some(&[None]), None, Raising::NoRaise),
    ("nts_command_line_argv", None, None, Raising::NoRaise),
    ("nts_command_line_argv0", None, None, Raising::NoRaise),
    ("nts_command_line_capture", None, None, Raising::NoRaise),
    ("nts_command_line_captured", None, None, Raising::NoRaise),
    ("nts_command_line_exec_argv", None, None, Raising::NoRaise),
    ("nts_concat", None, None, Raising::NoRaise),
    ("nts_concat_into", None, None, Raising::NoRaise),
    ("nts_concat_part", None, None, Raising::NoRaise),
    (
        "nts_console_write",
        Some(&[None, Some(HirType::Bool)]),
        None,
        Raising::NoRaise,
    ),
    ("nts_count_release", None, None, Raising::NoRaise),
    ("nts_counted_allocations", None, None, Raising::NoRaise),
    ("nts_counted_fact_units", None, None, Raising::NoRaise),
    ("nts_counted_peak_live", None, None, Raising::NoRaise),
    ("nts_counted_releases", None, None, Raising::NoRaise),
    ("nts_counted_retains", None, None, Raising::NoRaise),
    ("nts_counted_typed_deaths", None, None, Raising::NoRaise),
    ("nts_counting_reset", None, None, Raising::NoRaise),
    (
        "nts_cstring_release",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_cstrings_release",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_cycle_candidates",
        Some(&[]),
        Some(HirType::Int {
            bits: 64,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_dataview_buffer", None, None, Raising::NoRaise),
    (
        "nts_dataview_byte_length",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_dataview_byte_offset", None, None, Raising::NoRaise),
    ("nts_dataview_get_bigint64", None, None, Raising::NoRaise),
    ("nts_dataview_get_biguint64", None, None, Raising::NoRaise),
    ("nts_dataview_get_float32", None, None, Raising::NoRaise),
    ("nts_dataview_get_float64", None, None, Raising::NoRaise),
    ("nts_dataview_get_int16", None, None, Raising::NoRaise),
    ("nts_dataview_get_int32", None, None, Raising::NoRaise),
    ("nts_dataview_get_int8", None, None, Raising::NoRaise),
    ("nts_dataview_get_uint16", None, None, Raising::NoRaise),
    ("nts_dataview_get_uint32", None, None, Raising::NoRaise),
    ("nts_dataview_get_uint8", None, None, Raising::NoRaise),
    ("nts_dataview_out_of_bounds", None, None, Raising::NoRaise),
    ("nts_dataview_over", None, None, Raising::NoRaise),
    ("nts_dataview_part", None, None, Raising::NoRaise),
    ("nts_dataview_set_bigint64", None, None, Raising::NoRaise),
    ("nts_dataview_set_biguint64", None, None, Raising::NoRaise),
    ("nts_dataview_set_float32", None, None, Raising::NoRaise),
    ("nts_dataview_set_float64", None, None, Raising::NoRaise),
    ("nts_dataview_set_int16", None, None, Raising::NoRaise),
    ("nts_dataview_set_int32", None, None, Raising::NoRaise),
    ("nts_dataview_set_int8", None, None, Raising::NoRaise),
    ("nts_dataview_set_uint16", None, None, Raising::NoRaise),
    ("nts_dataview_set_uint32", None, None, Raising::NoRaise),
    ("nts_dataview_set_uint8", None, None, Raising::NoRaise),
    (
        "nts_date_new",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_date_value",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_decode_uri", None, None, Raising::NoRaise),
    (
        "nts_delay",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_dictionary_fill_from_nsdictionary",
        None,
        None,
        Raising::NoRaise,
    ),
    (
        "nts_dictionary_fill_strings_from_nsdictionary",
        None,
        None,
        Raising::NoRaise,
    ),
    ("nts_encode_uri", None, None, Raising::NoRaise),
    (
        "nts_enqueue_job",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::MayRaise,
    ),
    ("nts_enqueue_microtask", None, None, Raising::NoRaise),
    ("nts_enqueue_tick", None, None, Raising::NoRaise),
    ("nts_enter", None, None, Raising::NoRaise),
    ("nts_environment_create", None, None, Raising::NoRaise),
    ("nts_environment_current", None, None, Raising::NoRaise),
    ("nts_environment_destroy", None, None, Raising::NoRaise),
    ("nts_environment_enter", None, None, Raising::NoRaise),
    ("nts_environment_has_platform", None, None, Raising::NoRaise),
    (
        "nts_environment_install_platform",
        None,
        None,
        Raising::NoRaise,
    ),
    ("nts_environment_leave", None, None, Raising::NoRaise),
    ("nts_environment_platform", None, None, Raising::NoRaise),
    ("nts_family_row", None, None, Raising::NoRaise),
    ("nts_function_name", Some(&[None]), None, Raising::NoRaise),
    ("nts_function_to_string", None, None, Raising::NoRaise),
    (
        "nts_gobject_boxed",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_gobject_boxed_copy",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_gobject_boxed_new",
        Some(&[
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_gobject_is_boxed",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_gobject_made", None, None, Raising::NoRaise),
    ("nts_gobject_state", None, None, Raising::NoRaise),
    (
        "nts_handle_check",
        Some(&[
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_handle_family_register",
        Some(&[
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            None,
            None,
            None,
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_has_pending_work",
        Some(&[]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_hash_word_load", None, None, Raising::NoRaise),
    ("nts_hash_word_store", None, None, Raising::NoRaise),
    ("nts_host_activate", None, None, Raising::NoRaise),
    ("nts_host_checkpoint_end", None, None, Raising::NoRaise),
    ("nts_host_install", None, None, Raising::NoRaise),
    ("nts_host_loop", None, None, Raising::NoRaise),
    (
        "nts_hresult_clear",
        Some(&[
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_hresult_message",
        Some(&[Some(HirType::Int {
            bits: 32,
            signed: true,
        })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_hstring_release", None, None, Raising::NoRaise),
    (
        "nts_hstrings_release",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_in_callback", None, None, Raising::NoRaise),
    (
        "nts_index",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_index_fn",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_inline_char_code_at",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_inline_char_code_at_fn",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_inline_char_code_at_int",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: true,
            }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_inline_char_code_at_int_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: true,
            }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_inline_string_data", None, None, Raising::NoRaise),
    (
        "nts_inline_unit",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Int {
            bits: 16,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_inline_unit_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Int {
            bits: 16,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_inline_units", None, None, Raising::NoRaise),
    (
        "nts_is_array",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_bigint_view_kind",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_buffer",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_is_class", None, None, Raising::NoRaise),
    (
        "nts_is_data_view",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_date",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_finite",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_integer",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_map",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_owner_thread",
        Some(&[]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_promise",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_regexp",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_safe_integer",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_set",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_table",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_tagged_array",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_is_view_kind",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_json_first_escape",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_json_indent",
        BOUNDED_JOIN_PARAMETERS,
        None,
        Raising::NoRaise,
    ),
    (
        "nts_json_key_index",
        Some(&[
            None,
            None,
            Some(HirType::Float { bits: 64 }),
            None,
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_json_mismatch",
        Some(&[None, None, Some(HirType::Float { bits: 64 }), None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_json_missing",
        Some(&[None, None, Some(HirType::Float { bits: 64 }), None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_json_number",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_json_quote", None, None, Raising::NoRaise),
    (
        "nts_json_refused_key",
        Some(&[
            None,
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
            None,
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_json_string",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_json_syntax_message", None, None, Raising::NoRaise),
    ("nts_json_tape", None, None, Raising::NoRaise),
    ("nts_jvm_store_append", None, None, Raising::MayRaise),
    ("nts_jvm_store_close", None, None, Raising::MayRaise),
    ("nts_jvm_store_commit", None, None, Raising::MayRaise),
    ("nts_jvm_store_configure", None, None, Raising::MayRaise),
    ("nts_jvm_store_delete", None, None, Raising::MayRaise),
    ("nts_jvm_store_discard", None, None, Raising::MayRaise),
    ("nts_jvm_store_list", None, None, Raising::MayRaise),
    ("nts_jvm_store_open", None, None, Raising::MayRaise),
    ("nts_jvm_store_read", None, None, Raising::MayRaise),
    ("nts_jvm_store_size", None, None, Raising::MayRaise),
    ("nts_jvm_store_source_close", None, None, Raising::MayRaise),
    ("nts_jvm_store_source_open", None, None, Raising::MayRaise),
    ("nts_jvm_store_source_read", None, None, Raising::MayRaise),
    ("nts_jvm_store_source_size", None, None, Raising::MayRaise),
    ("nts_jvm_web_cancel_connect", None, None, Raising::MayRaise),
    ("nts_jvm_web_close", None, None, Raising::MayRaise),
    ("nts_jvm_web_connect", None, None, Raising::MayRaise),
    ("nts_jvm_web_connect_alpn", None, None, Raising::MayRaise),
    ("nts_jvm_web_network_changed", None, None, Raising::MayRaise),
    ("nts_jvm_web_open_count", None, None, Raising::MayRaise),
    ("nts_jvm_web_protocol", None, None, Raising::MayRaise),
    ("nts_jvm_web_random_fill", None, None, Raising::MayRaise),
    ("nts_jvm_web_read", None, None, Raising::MayRaise),
    (
        "nts_jvm_web_system_proxy_for",
        None,
        None,
        Raising::MayRaise,
    ),
    ("nts_jvm_web_write", None, None, Raising::MayRaise),
    (
        "nts_key_index",
        Some(&[None, None]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    ("nts_landing_detail", None, None, Raising::NoRaise),
    ("nts_landing_pop", None, None, Raising::NoRaise),
    ("nts_landing_push", None, None, Raising::NoRaise),
    ("nts_landing_thrown", None, None, Raising::NoRaise),
    ("nts_leave", None, None, Raising::MayRaise),
    ("nts_literal_tree", None, None, Raising::NoRaise),
    (
        "nts_live_bytes",
        Some(&[]),
        Some(HirType::Int {
            bits: 64,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_live_count",
        Some(&[]),
        Some(HirType::Int {
            bits: 64,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_map_clear", None, None, Raising::NoRaise),
    ("nts_map_copy", None, None, Raising::NoRaise),
    // The keyed helpers end with the key kind the call was written against
    // (`hir::tables`).
    (
        "nts_map_delete",
        Some(&[None, None, Some(super::tables::KIND_TYPE)]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_map_entry",
        Some(&[None, None, Some(super::tables::KIND_TYPE)]),
        Some(HirType::Int {
            bits: 64,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_map_entry_get",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            None,
            Some(super::tables::KIND_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_entry_get_f64",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            None,
            Some(super::tables::KIND_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::MAP_ENTRY_GET,
        Some(&[
            None,
            Some(super::entries::ENTRY_TYPE),
            None,
            Some(super::substring::RANGE_TYPE),
            Some(MAP_HASH_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::MAP_ENTRY_GET_F64,
        Some(&[
            None,
            Some(super::entries::ENTRY_TYPE),
            None,
            Some(super::substring::RANGE_TYPE),
            Some(MAP_HASH_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_entry_set",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            None,
            None,
            Some(super::tables::KIND_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_entry_set_f64",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            None,
            Some(HirType::NUMBER),
            Some(super::tables::KIND_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::MAP_ENTRY_SET,
        Some(&[
            None,
            Some(super::entries::ENTRY_TYPE),
            None,
            Some(super::substring::RANGE_TYPE),
            None,
            Some(MAP_HASH_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::MAP_ENTRY_SET_F64,
        Some(&[
            None,
            Some(super::entries::ENTRY_TYPE),
            None,
            Some(super::substring::RANGE_TYPE),
            Some(HirType::NUMBER),
            Some(MAP_HASH_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::MAP_ENTRY,
        Some(&[
            None,
            None,
            Some(super::substring::RANGE_TYPE),
            Some(MAP_HASH_TYPE),
        ]),
        Some(super::entries::ENTRY_TYPE),
        Raising::NoRaise,
    ),
    ("nts_map_extend", None, None, Raising::NoRaise),
    (
        "nts_map_get",
        Some(&[None, None, Some(super::tables::KIND_TYPE)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_get_f64",
        Some(&[None, None, Some(super::tables::KIND_TYPE)]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::MAP_GET,
        Some(&[None, None, Some(super::substring::RANGE_TYPE)]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::MAP_GET_F64,
        Some(&[None, None, Some(super::substring::RANGE_TYPE)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_has",
        Some(&[None, None, Some(super::tables::KIND_TYPE)]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        super::substring::MAP_HAS,
        Some(&[None, None, Some(super::substring::RANGE_TYPE)]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_map_key_at",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_map_keys_into", None, None, Raising::NoRaise),
    ("nts_map_keys_str", None, None, Raising::NoRaise),
    (
        "nts_map_new",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_new_f64",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_next",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_map_set",
        Some(&[None, None, None, Some(super::tables::KIND_TYPE)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_set_f64",
        Some(&[
            None,
            None,
            Some(HirType::NUMBER),
            Some(super::tables::KIND_TYPE),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_map_size", None, None, Raising::NoRaise),
    (
        "nts_map_value_at",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_map_value_at_f64",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        Some(HirType::NUMBER),
        Raising::NoRaise,
    ),
    ("nts_map_values_into", None, None, Raising::NoRaise),
    (
        "nts_math_acos",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_asin",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_atan",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_atan2",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_cbrt",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_cos",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_cosh",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_exp",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_expm1",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_f16round",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_fround",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_hypot",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_imul",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_log",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_log10",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_log1p",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_log2",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_pow",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_sign",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_sin",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_sinh",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_tan",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_math_tanh",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_max",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_max_fn",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_min",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_min_fn",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_no_arm", None, None, Raising::Diverges),
    ("nts_no_arm_of", None, None, Raising::Diverges),
    (
        "nts_node_timer_arm",
        Some(&[
            None,
            Some(HirType::NUMBER),
            Some(HirType::NUMBER),
            Some(HirType::Bool),
        ]),
        None,
        Raising::MayRaise,
    ),
    ("nts_node_timer_disarm", None, None, Raising::NoRaise),
    (
        "nts_node_timer_now",
        None,
        Some(HirType::NUMBER),
        Raising::NoRaise,
    ),
    (
        "nts_node_timer_refer",
        Some(&[Some(HirType::Bool)]),
        None,
        Raising::NoRaise,
    ),
    ("nts_nsarray_of_objects", None, None, Raising::NoRaise),
    ("nts_nsarray_of_strings", None, None, Raising::NoRaise),
    ("nts_nsdictionary_of_objects", None, None, Raising::NoRaise),
    ("nts_nsdictionary_of_strings", None, None, Raising::NoRaise),
    ("nts_nsset_of_objects", None, None, Raising::NoRaise),
    ("nts_nsset_of_strings", None, None, Raising::NoRaise),
    ("nts_nsstring_of", None, None, Raising::NoRaise),
    (
        "nts_number_to_exponential",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_number_to_fixed",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_number_to_precision",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_number_to_string",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_number_to_string_into",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_number_to_string_radix",
        Some(&[
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_objc_adopt", None, None, Raising::NoRaise),
    ("nts_objc_register_class", None, None, Raising::NoRaise),
    ("nts_objc_state", None, None, Raising::NoRaise),
    ("nts_object_new", None, None, Raising::NoRaise),
    ("nts_object_new_in", None, None, Raising::NoRaise),
    ("nts_object_reclaim", None, None, Raising::NoRaise),
    ("nts_object_to_string", None, None, Raising::NoRaise),
    ("nts_parse_float", None, None, Raising::NoRaise),
    (
        "nts_parse_int",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_pending_begin", None, None, Raising::NoRaise),
    ("nts_pending_count", None, None, Raising::NoRaise),
    ("nts_pending_end", None, None, Raising::NoRaise),
    ("nts_permanent_count", None, None, Raising::NoRaise),
    (
        "nts_post_delayed",
        Some(&[None, Some(HirType::Float { bits: 64 }), Some(HirType::Bool)]),
        None,
        Raising::NoRaise,
    ),
    ("nts_post_from_any_thread", None, None, Raising::NoRaise),
    ("nts_post_task", None, None, Raising::NoRaise),
    (
        "nts_presence_clear",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_presence_clear_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_presence_has",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_presence_has_error_message",
        None,
        None,
        Raising::NoRaise,
    ),
    (
        "nts_presence_has_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_presence_has_value",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_presence_init",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_presence_init_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_presence_set",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_presence_set_error_message",
        None,
        None,
        Raising::NoRaise,
    ),
    (
        "nts_presence_set_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_primitive_equal",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_primitive_order",
        Some(&[None, None]),
        Some(HirType::NUMBER),
        Raising::NoRaise,
    ),
    ("nts_process_start", None, None, Raising::NoRaise),
    ("nts_program_start", None, None, Raising::NoRaise),
    ("nts_promise_adopt", None, None, Raising::MayRaise),
    ("nts_promise_all", None, None, Raising::MayRaise),
    (
        "nts_promise_boolean",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_promise_claim",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_promise_fulfill_boolean",
        Some(&[None, Some(HirType::Bool)]),
        None,
        Raising::MayRaise,
    ),
    (
        "nts_promise_fulfill_number",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::MayRaise,
    ),
    (
        "nts_promise_fulfill_pointer",
        Some(&[None, None]),
        None,
        Raising::MayRaise,
    ),
    (
        "nts_promise_fulfill_reference",
        None,
        None,
        Raising::MayRaise,
    ),
    (
        "nts_promise_fulfill_tagged",
        Some(&[
            None,
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::MayRaise,
    ),
    ("nts_promise_fulfill_value", None, None, Raising::MayRaise),
    ("nts_promise_fulfill_void", None, None, Raising::MayRaise),
    (
        "nts_promise_is_rejected",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_promise_join", None, None, Raising::MayRaise),
    ("nts_promise_new", None, None, Raising::NoRaise),
    (
        "nts_promise_number",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_promise_pair",
        Some(&[None]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_promise_pointer", Some(&[None]), None, Raising::NoRaise),
    ("nts_promise_race", None, None, Raising::MayRaise),
    ("nts_promise_reason", None, None, Raising::NoRaise),
    ("nts_promise_reference", None, None, Raising::NoRaise),
    ("nts_promise_reject", None, None, Raising::MayRaise),
    ("nts_promise_reject_error", None, None, Raising::NoRaise),
    ("nts_promise_reject_value", None, None, Raising::MayRaise),
    ("nts_promise_reject_with", None, None, Raising::MayRaise),
    ("nts_promise_resolve_value", None, None, Raising::MayRaise),
    ("nts_promise_state", None, None, Raising::NoRaise),
    ("nts_promise_subscribe", None, None, Raising::MayRaise),
    ("nts_promise_suspend", None, None, Raising::MayRaise),
    ("nts_promise_value", None, None, Raising::NoRaise),
    ("nts_raise", None, None, Raising::MayRaise),
    ("nts_raise_take", None, None, Raising::NoRaise),
    ("nts_raising", None, None, Raising::NoRaise),
    ("nts_refused", None, None, Raising::Diverges),
    ("nts_refused_observed", None, None, Raising::Diverges),
    ("nts_regexp_advance_repeat", None, None, Raising::NoRaise),
    ("nts_regexp_backreference", None, None, Raising::NoRaise),
    (
        "nts_regexp_backreference_folded",
        None,
        None,
        Raising::NoRaise,
    ),
    (
        "nts_regexp_backtrack",
        Some(&[None]),
        Some(HirType::Int {
            bits: 64,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_regexp_begin_repeat", None, None, Raising::NoRaise),
    ("nts_regexp_capture", None, None, Raising::NoRaise),
    ("nts_regexp_choice", None, None, Raising::NoRaise),
    ("nts_regexp_clear_captures", None, None, Raising::NoRaise),
    ("nts_regexp_find", None, None, Raising::NoRaise),
    (
        "nts_regexp_last_index",
        Some(&[None]),
        Some(HirType::NUMBER),
        Raising::NoRaise,
    ),
    ("nts_regexp_new", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_regexp_repeat",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_regexp_set_last_index",
        Some(&[None, Some(HirType::NUMBER)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_regexp_test",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_region_begin", None, None, Raising::NoRaise),
    ("nts_region_cohort", None, None, Raising::NoRaise),
    (REGION_DETACH, None, None, Raising::NoRaise),
    ("nts_region_end_call", None, None, Raising::NoRaise),
    ("nts_region_hold", None, None, Raising::NoRaise),
    ("nts_region_keep", None, None, Raising::NoRaise),
    ("nts_region_open", None, None, Raising::NoRaise),
    ("nts_region_owns", None, None, Raising::NoRaise),
    ("nts_region_reset", None, None, Raising::NoRaise),
    ("nts_region_suspend", None, None, Raising::NoRaise),
    ("nts_register_holders", None, None, Raising::NoRaise),
    ("nts_release", None, None, Raising::NoRaise),
    ("nts_release_foreign", None, None, Raising::NoRaise),
    ("nts_release_inline_string", None, None, Raising::NoRaise),
    ("nts_rem_i32", None, None, Raising::NoRaise),
    ("nts_retain", None, None, Raising::NoRaise),
    (
        "nts_round",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_round_fn",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_set_add",
        Some(&[None, None, Some(super::tables::KIND_TYPE)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_set_add_f64",
        Some(&[None, Some(HirType::NUMBER)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_set_delete_f64",
        Some(&[None, Some(HirType::NUMBER)]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_set_has_f64",
        Some(&[None, Some(HirType::NUMBER)]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_set_key_at_f64",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        Some(HirType::NUMBER),
        Raising::NoRaise,
    ),
    (
        "nts_set_new",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_set_new_f64",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_set_timeout",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Bool),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::MayRaise,
    ),
    (
        "nts_shl",
        Some(&[
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_shr",
        Some(&[
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    ("nts_slot_or_grow", None, None, Raising::NoRaise),
    ("nts_slot_or_grow_fn", None, None, Raising::NoRaise),
    (STACK_CHECK_OR_EXIT, None, None, Raising::NoRaise),
    (
        STACK_EXHAUSTED,
        Some(&[]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_stderr_is_tty",
        Some(&[]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_stdout_is_tty",
        Some(&[]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_str_alloc", None, None, Raising::NoRaise),
    (
        "nts_str_append",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_append_at",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_append_char_at",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_append_char_code",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_str_append_json_quoted", None, None, Raising::NoRaise),
    (
        "nts_str_append_number",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_append_slice",
        Some(&[
            None,
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_at",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_at_into",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_bigint_fragment",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_str_bool_fragment", None, None, Raising::NoRaise),
    (
        "nts_str_char_at",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_char_at_into",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_char_code_at",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_char_code_at_fn",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_char_code_at_int",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: true,
            }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_char_code_at_int_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: true,
            }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_code_point_at",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_concat_alloc",
        Some(&[
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            None,
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_concat_at",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_concat_char_at",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_concat_char_code",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_str_concat_grown", None, None, Raising::NoRaise),
    ("nts_str_concat_json_quoted", None, None, Raising::NoRaise),
    (
        "nts_str_concat_number",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_concat_slice",
        Some(&[
            None,
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_str_concat_write_part", None, None, Raising::NoRaise),
    ("nts_str_concat_write_u32", None, None, Raising::NoRaise),
    (
        "nts_str_ends_with",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_str_ends_with_at",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_str_facts", None, None, Raising::NoRaise),
    (
        "nts_str_includes",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_str_includes_from",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_str_index_of",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_index_of_from",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_str_inline_flags", None, None, Raising::NoRaise),
    ("nts_str_is_inline", None, None, Raising::NoRaise),
    (
        "nts_str_is_well_formed",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_str_last_index_of",
        Some(&[None, None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_last_index_of_from",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_normalization_form",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_normalize",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_normalize_nfc",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_normalize_nfd",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_normalize_nfkc",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_normalize_nfkd",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_str_number_fragment", None, None, Raising::NoRaise),
    (
        "nts_str_pad_end",
        Some(&[None, Some(HirType::Float { bits: 64 }), None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_pad_start",
        Some(&[None, Some(HirType::Float { bits: 64 }), None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_point_width",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_str_proved", None, None, Raising::NoRaise),
    ("nts_str_raw", None, None, Raising::NoRaise),
    ("nts_str_relative_at", None, None, Raising::NoRaise),
    (
        "nts_str_repeat",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    ("nts_str_replace", None, None, Raising::NoRaise),
    ("nts_str_replace_all", None, None, Raising::NoRaise),
    ("nts_str_scan_facts", None, None, Raising::NoRaise),
    ("nts_str_set_word", None, None, Raising::NoRaise),
    (
        "nts_str_slice",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_slice_into",
        Some(&[
            None,
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_str_split", None, None, Raising::NoRaise),
    (
        "nts_str_starts_with",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_str_starts_with_at",
        Some(&[None, None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_str_substring",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_substring_general",
        Some(&[
            None,
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::HASH_RANGE,
        Some(&[None, Some(super::substring::RANGE_TYPE)]),
        Some(MAP_HASH_TYPE),
        Raising::NoRaise,
    ),
    (
        "nts_str_substring_into",
        Some(&[
            None,
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_substring_into_fn",
        Some(&[
            None,
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        super::substring::PREPARE_RANGE,
        Some(&[None, Some(HirType::NUMBER), Some(HirType::NUMBER)]),
        Some(super::substring::RANGE_TYPE),
        Raising::NoRaise,
    ),
    ("nts_str_terminate", None, None, Raising::NoRaise),
    (
        "nts_str_to_locale_lower_case",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_to_locale_upper_case",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_to_lower_case",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_to_lower_case_changed",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_to_number",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_str_to_upper_case",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_to_upper_case_changed",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_str_to_well_formed",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_str_trim", None, None, Raising::NoRaise),
    ("nts_str_trim_end", None, None, Raising::NoRaise),
    ("nts_str_trim_start", None, None, Raising::NoRaise),
    ("nts_str_u32_length", None, None, Raising::NoRaise),
    ("nts_str_word", None, None, Raising::NoRaise),
    ("nts_string_adopt", None, None, Raising::NoRaise),
    ("nts_string_adopt_foreign", None, None, Raising::NoRaise),
    ("nts_string_cmp", None, None, Raising::NoRaise),
    ("nts_string_cmp_storage", None, None, Raising::NoRaise),
    ("nts_string_copy_hstring", None, None, Raising::NoRaise),
    (
        "nts_string_eq",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_string_eq_storage",
        Some(&[
            None,
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_string_from_char_code",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_string_from_char_code_into",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_string_from_code_point",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_string_from_code_point_into",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_string_from_cstring",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_string_from_hstring", None, None, Raising::NoRaise),
    (
        "nts_string_from_required_cstring",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_string_from_required_view",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_string_from_utf8",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_string_from_view",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_string_of_nsstring", None, None, Raising::NoRaise),
    (
        "nts_string_to_cstring",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_string_to_hstring", None, None, Raising::NoRaise),
    ("nts_string_to_owned_cstring", None, None, Raising::NoRaise),
    ("nts_string_to_utf16", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_string_truthy",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_string_unlend", Some(&[None]), None, Raising::NoRaise),
    ("nts_string_view", None, None, Raising::NoRaise),
    (
        "nts_strings_from_cstrings",
        Some(&[None, Some(HirType::Bool)]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_strings_to_cstrings",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_strings_to_hstrings",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_symbol_description",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_symbol_for", Some(&[None]), None, Raising::NoRaise),
    ("nts_symbol_key_for", Some(&[None]), None, Raising::NoRaise),
    ("nts_symbol_new", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_symbol_to_string",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_table_has_null_proto",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_table_membership",
        Some(&[None, None]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_table_new",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_table_new_null_proto",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_tag_name",
        Some(&[Some(HirType::Int {
            bits: 32,
            signed: false,
        })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_tag_of_reference",
        Some(&[None]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_task_run", None, None, Raising::MayRaise),
    (
        "nts_template_reflection",
        Some(&[Some(HirType::Erased)]),
        None,
        Raising::NoRaise,
    ),
    ("nts_thrown_class", None, None, Raising::NoRaise),
    (
        // ToIndex of a number the lowering has already range-checked: a
        // `double`, which `flow` sharpens to the whole number it was given.
        // Without this row nothing held the call at the type C returns, and
        // a sharper fact retyped the call itself (`: i32` over a `double`).
        "nts_to_index",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_to_int16",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 16,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    ("nts_to_int16_fn", None, None, Raising::NoRaise),
    (
        "nts_to_int32",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_to_int32_fn",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_to_int8",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 8,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    ("nts_to_int8_fn", None, None, Raising::NoRaise),
    (
        "nts_to_integer",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_to_primitive",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        None,
        Raising::MayRaise,
    ),
    (
        "nts_to_uint16",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 16,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_to_uint16_fn", None, None, Raising::NoRaise),
    (
        "nts_to_uint32",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_to_uint32_fn",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_to_uint8",
        Some(&[Some(HirType::Float { bits: 64 })]),
        Some(HirType::Int {
            bits: 8,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_to_uint8_clamped",
        Some(&[Some(HirType::NUMBER)]),
        Some(HirType::Int {
            bits: 8,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_to_uint8_fn", None, None, Raising::NoRaise),
    ("nts_uncaught", None, None, Raising::Transfers),
    (
        "nts_uncaught_reports_to_process",
        Some(&[]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_unit",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Int {
            bits: 16,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_unit_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Int {
            bits: 16,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    ("nts_units", None, None, Raising::NoRaise),
    ("nts_units_at", None, None, Raising::NoRaise),
    (
        "nts_units_at_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        Some(HirType::Int {
            bits: 16,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_units_char_code_at",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_units_char_code_at_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Float { bits: 64 }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_units_char_code_at_int",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: true,
            }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_units_char_code_at_int_fn",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: true,
            }),
        ]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_ushr",
        Some(&[
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_utf16_release",
        Some(&[None, None]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_value_boolean",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_value_eq_boolean",
        Some(&[None, Some(HirType::Bool)]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_value_eq_boolean_fn",
        Some(&[None, Some(HirType::Bool)]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_value_eq_handle", None, None, Raising::NoRaise),
    (
        "nts_value_eq_number",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_value_eq_number_fn",
        Some(&[None, Some(HirType::Float { bits: 64 })]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_value_eq_reference",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_value_eq_string",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_value_handle", None, None, Raising::NoRaise),
    ("nts_value_inspect", None, None, Raising::MayRaise),
    (
        "nts_value_is_view",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_value_load", None, None, Raising::NoRaise),
    ("nts_value_native", None, None, Raising::NoRaise),
    (
        "nts_value_number",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_value_number_or", None, None, Raising::NoRaise),
    (
        "nts_value_of_boolean",
        Some(&[Some(HirType::Bool)]),
        None,
        Raising::NoRaise,
    ),
    ("nts_value_of_handle", None, None, Raising::NoRaise),
    ("nts_value_of_null", None, None, Raising::NoRaise),
    (
        "nts_value_of_number",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_value_of_reference",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_value_of_undefined", None, None, Raising::NoRaise),
    ("nts_value_reference", None, None, Raising::NoRaise),
    ("nts_value_release", None, None, Raising::NoRaise),
    ("nts_value_retain", None, None, Raising::NoRaise),
    (
        "nts_value_strict_eq",
        Some(&[None, None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_value_tag",
        Some(&[None]),
        Some(HirType::Int {
            bits: 32,
            signed: false,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_value_to_implicit_string",
        None,
        None,
        Raising::MayRaise,
    ),
    (
        "nts_value_to_number",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_value_to_number_explicit",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_value_to_string", None, None, Raising::MayRaise),
    (
        "nts_value_truthy",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_value_truthy_fn",
        Some(&[None]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    ("nts_view_buffer", None, None, Raising::NoRaise),
    (
        "nts_view_byte_length",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_view_byte_offset", None, None, Raising::NoRaise),
    ("nts_view_bytes", None, None, Raising::NoRaise),
    ("nts_view_check", None, None, Raising::NoRaise),
    ("nts_view_check_fn", None, None, Raising::NoRaise),
    ("nts_view_copy_within", None, None, Raising::NoRaise),
    ("nts_view_fill", None, None, Raising::NoRaise),
    ("nts_view_from_bytes", None, None, Raising::NoRaise),
    ("nts_view_from_elements", None, None, Raising::NoRaise),
    ("nts_view_get", None, None, Raising::NoRaise),
    ("nts_view_index", None, None, Raising::NoRaise),
    ("nts_view_index_fn", None, None, Raising::NoRaise),
    (
        "nts_view_join_bounded",
        BOUNDED_JOIN_PARAMETERS,
        None,
        Raising::NoRaise,
    ),
    ("nts_view_lend_bytes", None, None, Raising::NoRaise),
    (
        "nts_view_length",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    ("nts_view_like", None, None, Raising::NoRaise),
    ("nts_view_make_instance", None, None, Raising::NoRaise),
    ("nts_view_new", None, None, Raising::NoRaise),
    ("nts_view_out_of_bounds", None, None, Raising::NoRaise),
    ("nts_view_put", None, None, Raising::NoRaise),
    ("nts_view_set", None, None, Raising::NoRaise),
    ("nts_view_slice", None, None, Raising::NoRaise),
    ("nts_view_sort", None, None, Raising::NoRaise),
    ("nts_view_subarray", None, None, Raising::NoRaise),
    ("nts_view_to_string", None, None, Raising::NoRaise),
    ("nts_view_unlend", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_winrt_activate",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_winrt_activations", None, None, Raising::MayRaise),
    (
        "nts_winrt_alloc",
        Some(&[Some(HirType::Float { bits: 64 })]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_winrt_array_items",
        Some(&[None]),
        None,
        Raising::NoRaise,
    ),
    ("nts_winrt_box", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_winrt_factory",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_winrt_free", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_winrt_is",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        Some(HirType::Bool),
        Raising::NoRaise,
    ),
    (
        "nts_winrt_listen",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            None,
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_winrt_received",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Float { bits: 64 }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_winrt_received_handles",
        Some(&[
            None,
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_winrt_received_strings",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    (
        "nts_winrt_reference",
        Some(&[
            None,
            Some(HirType::Float { bits: 64 }),
            Some(HirType::Int {
                bits: 32,
                signed: true,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
        ]),
        None,
        Raising::NoRaise,
    ),
    ("nts_winrt_unbox", Some(&[None]), None, Raising::NoRaise),
    (
        "nts_winrt_unlisten",
        Some(&[
            None,
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 64,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            Some(HirType::Int {
                bits: 32,
                signed: false,
            }),
            None,
        ]),
        Some(HirType::Int {
            bits: 32,
            signed: true,
        }),
        Raising::NoRaise,
    ),
    (
        "nts_write_stderr",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
    (
        "nts_write_stdout",
        Some(&[None]),
        Some(HirType::Float { bits: 64 }),
        Raising::NoRaise,
    ),
];

#[must_use]
fn declared(name: &str) -> Option<&'static Declared> {
    SIGNATURES
        .binary_search_by(|(known, _, _, _)| (*known).cmp(name))
        .ok()
        .map(|at| &SIGNATURES[at])
}

/// Every helper with a scalar-normalization record, in its sorted order.
///
/// Exposed so a classification elsewhere can be **asserted against the table**
/// rather than hand-maintained beside it. `hir::changes_array_length` is the
/// case that motivated it: a literal list of five prefixes whose omission does
/// not fail at the list, because a helper missing from it produces a working
/// helper and a whole-program array representation that cannot express what it
/// does.
pub fn declared_names() -> impl Iterator<Item = &'static str> {
    SIGNATURES.iter().filter(|it| it.1.is_some()).map(|it| it.0)
}

/// Every runtime helper in the shared catalog, including helpers which need no
/// scalar ABI normalization. Unknown external functions are not in this view.
pub fn helper_names() -> impl Iterator<Item = &'static str> {
    SIGNATURES.iter().map(|it| it.0)
}

/// Whether any function of `program`, a nested one included, calls a helper
/// of this catalog ([`helper_names`]).
///
/// Every hash the runtime takes -- a table key's, a symbol's, a static
/// string's -- is taken inside such a helper, so a program that calls none
/// hashes nothing, and links without the runtime when it builds nothing the
/// runtime owns (`docs/targets/native.md`). A library that calls one has a
/// start (`nts_codegen_common::product::START`), which draws the process key
/// before an export can hash under it. Any helper counts, not only those that
/// hash: a helper can hash inside itself, through the runtime's own internals,
/// and a flag missed there would hash under no key, where a start too many
/// costs a key draw at load and an acquire load in each export.
#[must_use]
pub fn uses_runtime_helper(program: &super::Program) -> bool {
    program.funcs.iter().any(|func| {
        func.blocks.iter().flat_map(|block| &block.ops).any(|&op| {
            matches!(
                &func.value(op).kind,
                super::OpKind::Call {
                    callee: super::Callee::External(name),
                    ..
                } if declared(name).is_some()
            )
        })
    })
}

/// Whether a helper whose answer is an erased value (C's `NtsValue`) can hand
/// the program an erased array or view it did not erase itself
/// (`lower::printed::may_erase_a_joined_object`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasedArrays {
    /// It can: a value it makes, or one that arrives from a host or a
    /// promise the runtime settled (`Promise.all`'s array).
    MayMake,
    /// It answers only what the program stored or erased itself: an element
    /// read back, a map entry, a primitive wrapped.
    NeverMakes,
}

/// Every helper whose answer is an erased value, with what it may answer
/// ([`ErasedArrays`]), sorted by name. `tests/runtime_signatures.rs` checks
/// it against every `NtsValue`-returning declaration in the header, so a new
/// helper fails there until it is answered. A helper missing here, or any
/// other external, may make an array.
const ERASED_ANSWERS: &[(&str, ErasedArrays)] = &[
    ("nts_array_at_bool", ErasedArrays::NeverMakes),
    ("nts_array_at_element", ErasedArrays::NeverMakes),
    ("nts_array_at_optional", ErasedArrays::NeverMakes),
    ("nts_array_at_value", ErasedArrays::NeverMakes),
    ("nts_array_element", ErasedArrays::NeverMakes),
    ("nts_array_hole_read_value", ErasedArrays::NeverMakes),
    ("nts_array_pop_bool", ErasedArrays::NeverMakes),
    ("nts_array_pop_optional", ErasedArrays::NeverMakes),
    ("nts_array_pop_value", ErasedArrays::NeverMakes),
    ("nts_array_shift_bool", ErasedArrays::NeverMakes),
    ("nts_array_shift_optional", ErasedArrays::NeverMakes),
    ("nts_array_shift_value", ErasedArrays::NeverMakes),
    ("nts_bigint_view_element", ErasedArrays::NeverMakes),
    // An unhandled rejection's reason lands here too (`nts_promise_reason`).
    ("nts_landing_thrown", ErasedArrays::MayMake),
    ("nts_map_entry_get", ErasedArrays::NeverMakes),
    (super::substring::MAP_ENTRY_GET, ErasedArrays::NeverMakes),
    ("nts_map_get", ErasedArrays::NeverMakes),
    (super::substring::MAP_GET, ErasedArrays::NeverMakes),
    ("nts_map_key_at", ErasedArrays::NeverMakes),
    ("nts_map_value_at", ErasedArrays::NeverMakes),
    // A rejection's reason may be any value a host or a combinator rejects with.
    ("nts_promise_reason", ErasedArrays::MayMake),
    // `Promise.all` and `allSettled` settle with an array the runtime makes.
    ("nts_promise_value", ErasedArrays::MayMake),
    // Only compiled code calls `nts_raise`, with a value it holds.
    ("nts_raise_take", ErasedArrays::NeverMakes),
    // The failed conversion can return its input, but no callback result can be an array.
    ("nts_to_primitive", ErasedArrays::NeverMakes),
    ("nts_value_load", ErasedArrays::NeverMakes),
    ("nts_value_of_boolean", ErasedArrays::NeverMakes),
    ("nts_value_of_handle", ErasedArrays::MayMake),
    ("nts_value_of_null", ErasedArrays::NeverMakes),
    ("nts_value_of_number", ErasedArrays::NeverMakes),
    // Erases whatever reference it is handed, an array's included.
    ("nts_value_of_reference", ErasedArrays::MayMake),
    ("nts_value_of_undefined", ErasedArrays::NeverMakes),
    ("nts_winrt_unbox", ErasedArrays::MayMake),
];

/// What an erased-answering helper may answer ([`ErasedArrays`]); `None` for
/// a helper not answered, which a reader takes as [`ErasedArrays::MayMake`].
#[must_use]
pub fn erased_arrays(name: &str) -> Option<ErasedArrays> {
    ERASED_ANSWERS
        .binary_search_by(|(known, _)| (*known).cmp(name))
        .ok()
        .map(|at| ERASED_ANSWERS[at].1)
}

/// Every helper [`erased_arrays`] answers, in its sorted order.
pub fn erased_answer_names() -> impl Iterator<Item = &'static str> {
    ERASED_ANSWERS.iter().map(|it| it.0)
}

/// The helper's explicit language-level raising contract. `None` is an
/// unknown external contract, never permission to erase an exceptional edge.
#[must_use]
pub fn raising(name: &str) -> Option<Raising> {
    declared(name).map(|it| it.3)
}

/// Whether a helper can expose an exceptional outcome to a surviving caller.
/// Unknown contracts fail closed. Physical `noreturn` alone is insufficient:
/// a nonlocal transfer can preserve its payload beyond the allocating frame.
#[must_use]
pub fn has_exceptional_outcome(name: &str) -> bool {
    match raising(name) {
        Some(Raising::NoRaise | Raising::Diverges) => false,
        Some(Raising::MayRaise | Raising::Transfers) | None => true,
    }
}

/// The descriptor attached to a helper's result. The contract is about the
/// emitted header, including the cyclic bit even where the HIR type cannot
/// form cycles. Some helpers take a descriptor or preserve an input's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllocationDescriptor {
    Acyclic,
    Cyclic,
    /// The output has the first argument's descriptor.
    FirstArgument,
    /// The emitted call passes a descriptor explicitly.
    PassedIn,
    /// The literal stream selects the built-in table descriptor or an emitted
    /// descriptor from the call's table of layouts.
    FromLiteral,
    /// A projected payload keeps the descriptor its own producer supplied.
    FromPayload,
    /// The allocation has no managed header.
    Unmanaged,
}

/// Descriptor contracts for array-returning and allocating runtime helpers.
/// The runtime declaration coverage test checks every corresponding helper.
#[must_use]
pub fn allocation_descriptor(name: &str) -> Option<AllocationDescriptor> {
    use AllocationDescriptor::{
        Acyclic, Cyclic, FirstArgument, FromLiteral, FromPayload, PassedIn, Unmanaged,
    };
    Some(match name {
        // These projections can have an array result. They return an
        // existing header with its original descriptor.
        "nts_promise_reference" | "nts_array_hole_read" | "nts_array_hole_checked" => FromPayload,
        "nts_alloc" | "nts_string_to_owned_cstring" | "nts_strings_to_cstrings" => Unmanaged,
        "nts_array_new"
        | "nts_array_new_in"
        | "nts_array_new_uninitialized"
        | "nts_array_new_uninitialized_in"
        | "nts_array_from_handles"
        | "nts_object_new"
        | "nts_object_new_in" => PassedIn,
        "nts_literal_tree" => FromLiteral,
        "nts_array_sort_str"
        | "nts_array_read_as"
        | "nts_array_with_slots"
        | "nts_array_with_family_slots"
        | "nts_array_writable"
        | "nts_region_detach" => FirstArgument,
        // The array itself, or a new one of its kind.
        _ if matches!(
            operation(name),
            Some((
                ArrayOp::Concat
                    | ArrayOp::Fill
                    | ArrayOp::Reverse
                    | ArrayOp::Slice
                    | ArrayOp::Splice,
                _
            ))
        ) =>
        {
            FirstArgument
        }
        "nts_map_new"
        | "nts_map_new_f64"
        | "nts_map_copy"
        | "nts_set_new"
        | "nts_set_new_f64"
        | "nts_table_new"
        | "nts_table_new_null_proto"
        | "nts_promise_all"
        | "nts_promise_new"
        | "nts_promise_race"
        | "nts_view_new"
        | "nts_bigint_view_new"
        | "nts_view_subarray"
        | "nts_view_slice"
        | "nts_view_like"
        | "nts_view_from_bytes"
        | "nts_view_from_elements"
        | "nts_winrt_received"
        | "nts_array_unset" => Cyclic,
        "nts_array_of_numbers"
        | "nts_json_tape"
        | "nts_date_new"
        | "nts_regexp_new"
        | "nts_symbol_new"
        | "nts_symbol_to_string"
        | "nts_buffer_new"
        | "nts_buffer_new_resizable"
        | "nts_buffer_slice"
        | "nts_buffer_transfer"
        | "nts_dataview_over"
        | "nts_dataview_part" => Acyclic,
        _ if returns_acyclic_string(name) => Acyclic,
        _ if STRING_ARRAY_PRODUCERS.contains(&name) => Acyclic,
        _ => return None,
    })
}

/// The helpers that make a fresh array whose every element is a string:
/// `split`, `Object.keys`, the command line, and C and `WinRT` string arrays.
/// Each carries the descriptor [`super::Cycles::array`] gives `string[]`, the
/// acyclic `nts_desc_ref_acyclic`: a string holds no reference, so the array
/// is never buffered on its own. The descriptor agreement test checks both
/// the emitted header and that `Cycles::array` still answers no for strings.
pub const STRING_ARRAY_PRODUCERS: &[&str] = &[
    "nts_command_line_argv",
    "nts_command_line_exec_argv",
    "nts_map_keys_str",
    "nts_str_split",
    "nts_strings_from_cstrings",
    "nts_winrt_received_strings",
];

/// The string-returning helpers: each allocates a fresh acyclic string.
fn returns_acyclic_string(name: &str) -> bool {
    matches!(
        name,
        "nts_concat"
            | "nts_str_concat_alloc"
            | "nts_str_slice"
            | "nts_str_substring"
            | "nts_str_substring_general"
            | "nts_str_at"
            | "nts_str_char_at"
            | "nts_str_relative_at"
            | "nts_str_repeat"
            | "nts_str_pad_start"
            | "nts_str_pad_end"
            | "nts_str_to_well_formed"
            | "nts_str_to_locale_lower_case"
            | "nts_str_to_locale_upper_case"
            | "nts_str_to_lower_case"
            | "nts_str_to_lower_case_changed"
            | "nts_str_to_upper_case"
            | "nts_str_to_upper_case_changed"
            | "nts_str_normalize"
            | "nts_str_normalize_nfc"
            | "nts_str_normalize_nfd"
            | "nts_str_normalize_nfkc"
            | "nts_str_normalize_nfkd"
            | "nts_string_from_char_code"
            | "nts_string_from_code_point"
            | "nts_string_from_utf8"
            | "nts_string_from_cstring"
            | "nts_string_from_required_cstring"
            | "nts_string_from_view"
            | "nts_string_from_required_view"
            | "nts_number_to_string"
            | "nts_number_to_string_radix"
            | "nts_number_to_exponential"
            | "nts_number_to_fixed"
            | "nts_number_to_precision"
            | "nts_array_join_str"
            | "nts_array_join_str_bounded"
            | "nts_array_join_num_bounded"
            | "nts_view_join_bounded"
            | "nts_bigint_view_join_bounded"
            | "nts_json_indent"
            | "nts_json_quote"
            | "nts_json_syntax_message"
            | "nts_json_string"
            | "nts_json_mismatch"
            | "nts_json_missing"
            | "nts_json_refused_key"
    )
}

/// What `name` declares its parameters to be, if the runtime declares it.
#[must_use]
pub fn parameters(name: &str) -> Option<&'static [Option<HirType>]> {
    declared(name).and_then(|it| it.1)
}

/// What `name` declares it returns, where that is a scalar.
///
/// `nts_math_pow` returns a `double` and the operation that calls it carries
/// `bigint`, so the result needs converting as much as the arguments did -- and
/// C did that at the assignment without being asked, which is the whole shape
/// of this file.
#[must_use]
pub fn result(name: &str) -> Option<&'static HirType> {
    declared(name).and_then(|it| it.2.as_ref())
}

/// Argument slots a runtime helper may let outlive the call.
///
/// `escape` escapes every argument of every external call, because a body it
/// cannot see could do anything with what it is handed. These it can see: they
/// are in `runtime/c`, and what they do with a string is *read* it.
///
/// That blanket was measured once and found to cost nothing, on a suite where
/// no case handed a string to a helper. `out += String.fromCharCode(c)` is that
/// case: the one-unit string on the right dies on the next line, and could sit
/// in the frame if anything knew that `nts_str_append` does not keep it.
///
/// `None` is the honest default and means every argument. An entry is a promise
/// about a function in this repository, checked by nothing but the reading of
/// it, so the list is short and only grows where a measurement asks.
/// The canonical name of a bound Java member, used as a `Callee::External`
/// name.
///
/// `java/io/OutputStream.write:([B)V` -- owner, member, descriptor, in the
/// spelling the class file uses.
///
/// **One derivation, because two would drift.** The binding generator writes
/// this key and [`keeps`] reads it; if each built its own, a disagreement would
/// surface as a silently-missing escape answer -- the argument would be assumed
/// to escape, the program would stay correct, and the optimisation would just
/// never happen. That is the worst kind of divergence: it costs speed and
/// reports nothing.
///
/// **Keyed by descriptor rather than by a resolved id**, which is the JVM
/// lane's call and the reason is that a descriptor is what the class file
/// guarantees where an id is a fact about our loader. It also has to be the
/// descriptor because an overload set shares a name: without it there is no way
/// to say that `write([B)V` keeps nothing while `write([BII)V` does.
#[must_use]
pub fn foreign_key(owner: &str, member: &str, descriptor: &str) -> String {
    format!("{owner}.{member}:{descriptor}")
}

/// Whether a `Callee::External` name is a bound Java member rather than one of
/// our runtime helpers.
///
/// By shape rather than by a flag, matching `is_signature_name`'s precedent in
/// `lower`: a runtime helper is a C identifier and can contain neither `/` nor
/// `:`, and a JVM binary name always contains a `/` for anything outside the
/// default package.
/// Whether a **layout** stands for a class in somebody's jar.
///
/// The `/` is the whole test: a name this compiler generates is a TypeScript
/// identifier and cannot contain one, while a bound class is named by its JVM
/// binary name -- `com/example/Catalog`.
///
/// **One definition because there were two.** `hir::lower`'s `is_foreign_name`
/// and `codegen/jvm`'s `types::class_name` each had this test written out, and
/// the second carried a comment asserting it matched the first. A comment is
/// not an agreement: it cannot fail when one of them changes. Both now call
/// here.
#[must_use]
pub fn is_foreign_layout_name(name: &str) -> bool {
    name.contains('/')
}

#[must_use]
pub fn is_foreign_key(name: &str) -> bool {
    name.contains(':') && name.contains('/')
}

/// How a bound foreign member is invoked.
///
/// A declaration's `@ntsJvm` contract, indexed by the checker-selected node.
/// Retention proofs remain in the semantic metadata; escape analysis currently
/// treats foreign calls conservatively through [`foreign_keeps`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignCall {
    /// `owner.member:descriptor`, the shape [`foreign_key`] builds.
    pub key: String,
    /// Which JVM instruction this becomes. A backend that cannot classify a row
    /// refuses by name rather than guessing `invokevirtual`: getting virtual
    /// and interface the wrong way round is an `IncompatibleClassChangeError`
    /// at link time, in the user's program.
    pub kind: ForeignKind,
}

/// Every bound member in a program, keyed by `(source, span end)` of the
/// declaration the checker resolved to.
///
/// A named alias because the bare `FxHashMap` in a parameter position fixes
/// the hasher for every caller, which clippy's `implicit_hasher` is right
/// about -- and because the key is the load-bearing half: two tables of bound
/// members exist and they are keyed differently on purpose.
pub type ForeignTable = rustc_hash::FxHashMap<(u32, u32), ForeignCall>;

/// The six ways a bound member is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignKind {
    Static,
    Virtual,
    Interface,
    Special,
    Field,
    StaticField,
}

impl ForeignKind {
    /// Parse the spelling `nts bind` writes.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "static" => Self::Static,
            "virtual" => Self::Virtual,
            "interface" => Self::Interface,
            "special" => Self::Special,
            "field" => Self::Field,
            "staticfield" => Self::StaticField,
            _ => return None,
        })
    }
}

/// What a **bound Java member** retains, if anything is known about it.
///
/// Always `None` today, and that is the sound default: an absent entry means
/// "assume every argument escapes", which is never wrong, only pessimistic.
/// Declaration metadata carries bytecode retention evidence, but this query
/// does not yet consume it. Native methods without a body remain unknown.
///
/// Separate from [`keeps`] rather than folded into it, because the two have
/// different lifetimes: that table is a fact about a header this repository
/// owns, and this one is a fact about somebody else's jar.
#[must_use]
pub fn foreign_keeps(_key: &str) -> Option<&'static [usize]> {
    None
}

#[must_use]
pub fn keeps(name: &str) -> Option<&'static [usize]> {
    // A bound Java member is not in the table below and never will be: that
    // table is this repository's own helpers. Asking the foreign table first
    // keeps `escape`'s single call site unchanged -- it already asks `keeps`
    // and already treats `None` as "everything escapes".
    if is_foreign_key(name) {
        return foreign_keeps(name);
    }
    match name {
        // Both read, neither kept: the result is a fresh string. And a
        // table's keys or values copied into the array the caller sized: the
        // table is read and the array written, neither kept, as the
        // `nts_map_next` / `nts_map_key_at` walk they replace never made the
        // table escape.
        "nts_concat"
        | "nts_json_indent"
        | "nts_json_quote"
        | "nts_json_first_escape"
        // A typed `JSON.parse`'s scan and reads: text, tape and keys read,
        // none kept; each result is fresh or a number.
        | "nts_json_tape"
        | "nts_json_syntax_message"
        | "nts_json_key_index"
        | "nts_json_string"
        | "nts_json_number"
        | "nts_json_mismatch"
        | "nts_json_missing"
        | "nts_json_refused_key"
        | "nts_str_concat_at"
        | "nts_str_concat_char_at"
        | "nts_str_concat_char_code"
        | "nts_str_concat_grown"
        | "nts_str_concat_json_quoted"
        | "nts_str_concat_number"
        | "nts_str_concat_slice"
        | "nts_string_eq"
        | "nts_str_index_of"
        | "nts_str_index_of_from"
        | "nts_str_last_index_of"
        | "nts_str_last_index_of_from"
        | "nts_str_includes"
        | "nts_str_includes_from"
        | "nts_str_starts_with"
        | "nts_str_starts_with_at"
        | "nts_str_ends_with"
        | "nts_str_ends_with_at"
        | "nts_map_keys_into"
        | "nts_map_values_into"
        | super::substring::MAP_ENTRY
        | super::substring::MAP_ENTRY_GET
        | super::substring::MAP_ENTRY_GET_F64
        | super::substring::MAP_GET
        | super::substring::MAP_GET_F64
        | super::substring::MAP_HAS
        | super::substring::HASH_RANGE
        | super::substring::PREPARE_RANGE => Some(&[]),
        // A newly stored substring can retain the backing of its source.
        super::substring::MAP_ENTRY_SET_F64 => Some(&[2]),
        super::substring::MAP_ENTRY_SET => Some(&[2, 4]),
        // The left is consumed and the result may *be* it, so it is kept; the
        // right is only read. The same for the appends that write a number, a
        // unit, a slice or a string's quoted form without making a string of
        // it.
        name if CONSUMES_STRING.contains(&name) => Some(&[0]),
        // The presence helpers touch one word of the header and keep nothing.
        //
        // Saying so is what lets the object stay on the stack. Without it,
        // handing the receiver to a call is an escape, and **every object with
        // an optional property somebody asks about moved to the heap**: the
        // memory suite's `deleted-field` and `optional-unassigned` both went
        // from 0 allocations to 17, which is the whole of what those cases
        // measure. The helpers are `static inline` in C, so the call the
        // analysis was reasoning about is not even emitted there.
        name if name.starts_with("nts_presence_") => Some(&[]),
        // `nts_com_take` reads the result slot an `@ntsHresult` call wrote,
        // which is the caller's local, and keeps nothing of it. A COM object
        // asked for another of its interfaces (`nts_com_query`) answers a
        // reference of its own and keeps none of the object's; an event's
        // listener table keeps the object uncounted (a weak reference) and the
        // delegate through the source, never the program's reference.
        // `own::held_to_the_end` reads these as borrows, so the object keeps
        // its anchor.
        // And `nts_gobject_made`, which sinks a floating GObject for a
        // never-free program and does nothing under counting: read, not held.
        // `nts_winrt_reference` copies the value it is handed into the
        // reference it makes, and keeps nothing of the caller's storage.
        // `nts_hresult_clear` writes the output storage but never retains its
        // address. It is deliberately not reads-only or stores-nothing.
        "nts_array_mark_family"
        | "nts_hresult_clear"
        | "nts_com_take"
        | "nts_com_query"
        | "nts_com_query_array"
        | "nts_com_release_array"
        | "nts_com_unlend"
        | "nts_winrt_listen"
        | "nts_winrt_unlisten"
        | "nts_winrt_box"
        | "nts_winrt_is"
        | "nts_winrt_reference"
        | "nts_gobject_made" => Some(&[]),
        _ => None,
    }
}

/// The name of a helper's frame-placed form.
///
/// `nts_str_slice_into` is a real function; `nts_str_substring_into` is a
/// `static inline` fast path with a linkable companion beside it. Preferring
/// the plain `_into` and falling back to `_into_fn` picks whichever exists.
#[must_use]
pub fn into_form(target: &str) -> String {
    let into = format!("{target}_into");
    if parameters(&into).is_some() {
        into
    } else {
        format!("{into}_fn")
    }
}

/// Runtime helpers that **read and do not store**.
///
/// The header marks them `NTS_READS_ONLY`, which is `__attribute__((pure))`,
/// and `tests/runtime_signatures.rs` checks this list against it — so a helper
/// that gains or loses the attribute cannot leave the two disagreeing.
///
/// # What reads it
///
/// `own::mutating`, which decides whether a borrow survives a call. Its own
/// comment named this gap: *"An external call has no body in this program, so
/// it mutates too. That second one is coarser than it needs to be… Until it
/// does, an external call ends a borrow."*
///
/// The cost of that coarseness, measured on `tests/memory/dates`:
/// reading `this.atime` to hand to `nts_date_value` — a helper that loads a
/// double and returns it — took a retain and a release per iteration, **34 of
/// that case's 51 operations**.
///
/// `nts_date_value` is how it was found and is one of twenty-eight. The header
/// has marked the rest of them for a long time and nothing on this side read
/// it, so every `xs.indexOf`, `s.startsWith`, `m.has` and `xs.at` ended a
/// borrow it had no way to invalidate.
pub const READS_ONLY: &[&str] = &[
    // Not nts_access_key_description: it allocates or retains its result.
    "nts_array_at",
    // Not `nts_array_at_ref` or `_value`: each retains what it returns.
    "nts_array_at_bool",
    "nts_array_at_optional",
    // A hole's questions compare an address and retain nothing.
    "nts_array_has_index_value",
    "nts_array_hole_at_value",
    "nts_array_hole_is",
    "nts_array_hole_read",
    "nts_array_hole_read_value",
    "nts_array_includes",
    "nts_array_includes_bool",
    "nts_array_includes_ref",
    "nts_array_includes_str",
    "nts_array_includes_str_value",
    "nts_array_includes_value",
    "nts_array_index_of",
    "nts_array_index_of_bool",
    "nts_array_index_of_ref",
    "nts_array_index_of_str",
    "nts_array_index_of_str_value",
    "nts_array_index_of_value",
    "nts_array_last_index_of",
    "nts_array_last_index_of_bool",
    "nts_array_last_index_of_ref",
    "nts_array_last_index_of_str",
    "nts_array_last_index_of_value",
    "nts_array_present_from_value",
    "nts_bigint_compare_string",
    "nts_bigint_unbox",
    "nts_buffer_byte_length",
    "nts_buffer_detached",
    "nts_buffer_has_detach_key",
    "nts_buffer_is_lent_to_c",
    "nts_buffer_is_marked_as_untransferable",
    "nts_buffer_max_byte_length",
    "nts_buffer_resizable",
    "nts_casing_of_locale",
    // A view reads its buffer and does not retain it: `byteOffset` is a
    // field, and `byteLength` and the out-of-bounds test read the buffer's
    // length, which only `resize` and `transfer` (not pure) write.
    "nts_dataview_byte_length",
    "nts_dataview_byte_offset",
    // The bigint pair is `pure` for a reason the rest of the family does not
    // need stated: it returns `__int128` **by value**, so unlike every other
    // helper that yields a `bigint` it allocates nothing and there is nothing
    // for a folded-away second call to leak. Both were marked in the header and
    // neither was listed here, which is a missed elision rather than a hazard --
    // and it survived a commit because the two lists are checked by a test and
    // the commit wrapper runs clippy, not tests.
    "nts_dataview_get_bigint64",
    "nts_dataview_get_biguint64",
    "nts_dataview_get_float32",
    "nts_dataview_get_float64",
    "nts_dataview_get_int16",
    "nts_dataview_get_int32",
    "nts_dataview_get_int8",
    "nts_dataview_get_uint16",
    "nts_dataview_get_uint32",
    "nts_dataview_get_uint8",
    "nts_dataview_out_of_bounds",
    "nts_date_value",
    "nts_gobject_is_boxed",
    "nts_is_array",
    "nts_is_buffer",
    "nts_is_class",
    "nts_is_data_view",
    "nts_is_date",
    "nts_is_regexp",
    "nts_is_map",
    "nts_is_promise",
    "nts_is_set",
    "nts_is_table",
    "nts_is_tagged_array",
    "nts_is_bigint_view_kind",
    "nts_is_view_kind",
    "nts_json_key_index",
    "nts_json_number",
    "nts_landing_detail",
    "nts_landing_thrown",
    "nts_promise_is_rejected",
    "nts_promise_pair",
    "nts_promise_state",
    "nts_table_has_null_proto",
    "nts_thrown_class",
    "nts_to_index",
    "nts_value_is_view",
    "nts_value_number_or",
    "nts_value_to_number_explicit",
    "nts_view_byte_length",
    "nts_view_byte_offset",
    "nts_view_bytes",
    "nts_view_get",
    "nts_view_length",
    "nts_view_out_of_bounds",
    "nts_map_next",
    "nts_map_value_at_f64",
    "nts_set_has_f64",
    "nts_set_key_at_f64",
    "nts_regexp_backreference",
    "nts_regexp_backreference_folded",
    "nts_regexp_find",
    "nts_regexp_last_index",
    "nts_inline_char_code_at_fn",
    "nts_str_char_code_at_fn",
    "nts_inline_char_code_at_int_fn",
    "nts_str_char_code_at_int_fn",
    "nts_str_code_point_at",
    "nts_str_ends_with",
    "nts_str_ends_with_at",
    "nts_str_includes",
    "nts_str_includes_from",
    "nts_str_index_of",
    "nts_str_index_of_from",
    "nts_str_last_index_of",
    "nts_str_last_index_of_from",
    "nts_str_normalization_form",
    "nts_str_point_width",
    "nts_str_starts_with",
    "nts_str_starts_with_at",
    "nts_string_truthy",
    "nts_inline_unit_fn",
    "nts_unit_fn",
    "nts_units_at_fn",
    "nts_units_char_code_at_fn",
    "nts_units_char_code_at_int_fn",
    "nts_value_eq_boolean_fn",
    "nts_value_eq_number_fn",
    "nts_value_truthy_fn",
];

/// Whether a runtime helper is one a borrow survives.
#[must_use]
pub fn reads_only(name: &str) -> bool {
    READS_ONLY.contains(&name)
}

/// Helpers that store nothing yet are not [`READS_ONLY`]: their one effect is
/// to retain the reference they return, which is how the runtime hands back a
/// managed one. A retain invalidates no borrow, so a borrow survives a call to
/// one of these as it survives a reads-only one; but the caller owns the
/// result, which is counting to do, so a function calling one is not inert.
/// `nts_array_at_ref` was on `READS_ONLY` until 2026-10-14, and that second half
/// is the leak it caused: `return xs.find(...)` never released what it found.
pub const RETAINS_ONLY_ITS_RESULT: &[&str] = &[
    "nts_array_at_ref",
    super::substring::MAP_ENTRY_GET,
    super::substring::MAP_GET,
    "nts_map_key_at",
    "nts_map_value_at",
];

/// Whether a helper only records string header facts. A slot borrow survives
/// these stores, and the caller must keep the call visible to C and LLVM.
#[must_use]
pub fn records_string_facts(name: &str) -> bool {
    matches!(
        memory_effect(name),
        Some(MemoryEffect::StringFacts | MemoryEffect::KeyHeaderCache { host_keys: false })
    )
}

/// Helpers that read a settled promise's payload, store nothing, release
/// nothing, run no program code, and stop by name when the promise is not in
/// the state the compiler said it was. The stop keeps them off [`READS_ONLY`],
/// whose calls may be deleted, as it keeps `nts_refused` off it; what they
/// hand back is a borrow of the promise's slot (`own::RUNTIME_LENDS_A_SLOT`).
///
/// A borrow survives them. An `await` resumes by reading the frame's awaited
/// promise through one of these, and while they ended the borrow, every
/// resumption retained that promise and released it again -- a release of a
/// cyclic object at a count above one, so the promise became a cycle candidate
/// on every `await` and was taken out of the buffer again when it died.
pub const READS_A_SETTLEMENT: &[&str] = &[
    "nts_promise_boolean",
    "nts_promise_number",
    "nts_promise_pointer",
    "nts_promise_reason",
    "nts_promise_reference",
    "nts_promise_value",
];

/// Effects of helpers with a known memory contract, independent of their
/// raising and calling conventions.
#[derive(Clone, Copy)]
pub(super) enum MemoryEffect {
    /// Scalar computation. Any temporary storage is private to the helper.
    ScalarRead,
    /// Allocates a result without authored iteration or callback.
    FreshAllocation,
    /// Reads string units and produces a string without dispatching a conversion.
    StringResult,
    /// Records content facts and a proved prefix. No slot, value or reference
    /// count changes.
    StringFacts,
    /// May fill a string key's hash and content facts in its header. The
    /// cache preserves the table and key identities and all program-visible
    /// state. A helper accepting host keys can also call Objective-C methods.
    KeyHeaderCache { host_keys: bool },
    /// May cache a string key's header facts, retain the tagged result, or
    /// dispatch to Objective-C hash and equality methods for a host key.
    TableKeyLookup,
    /// Moves a payload into the runtime's pending exception slot.
    Raise,
    /// Moves the pending payload out and clears that slot.
    TakeRaise,
    /// Copies snapshot elements to the target, restoring its length if
    /// necessary. An in-place permutation can also write the order tape.
    SortWriteback,
}

impl MemoryEffect {
    /// Knows the key kinds that dispatch into Objective-C hash and equality.
    pub(super) const fn may_call_host_key_methods(self) -> bool {
        matches!(
            self,
            Self::TableKeyLookup | Self::KeyHeaderCache { host_keys: true }
        )
    }

    pub(super) const fn preserves_table_entry(self, foreign_counts: bool) -> bool {
        matches!(self, Self::KeyHeaderCache { .. })
            && !(foreign_counts && self.may_call_host_key_methods())
    }
}

pub(super) fn memory_effect(name: &str) -> Option<MemoryEffect> {
    Some(match name {
        // pow's operands are doubles. The numeric coercion switches on the
        // tag, reads string units and may refuse BigInt. The object arm
        // returns NaN without running ToPrimitive. Its parser only allocates
        // private scratch, and neither helper releases a program value.
        // The lowering has already converted these operands to doubles.
        // Narrowing the scalar cannot dispatch a user conversion. A
        // finiteness test reads its double and nothing else.
        "nts_math_pow"
        | "nts_is_finite"
        | "nts_str_to_number"
        | "nts_value_to_number"
        | "nts_to_index"
        | "nts_to_integer"
        | "nts_to_int8"
        | "nts_to_int8_fn"
        | "nts_to_int16"
        | "nts_to_int16_fn"
        | "nts_to_int32"
        | "nts_to_int32_fn"
        | "nts_to_uint8"
        | "nts_to_uint8_fn"
        | "nts_to_uint8_clamped"
        | "nts_to_uint16"
        | "nts_to_uint16_fn"
        | "nts_to_uint32"
        | "nts_to_uint32_fn"
        | super::substring::MAP_ENTRY
        | super::substring::MAP_ENTRY_GET_F64
        | super::substring::MAP_GET_F64
        | super::substring::MAP_HAS
        | super::substring::HASH_RANGE
        | super::substring::PREPARE_RANGE => MemoryEffect::ScalarRead,
        "nts_bigint_to_string"
        | "nts_map_new"
        | "nts_map_new_f64"
        | "nts_promise_new"
        | "nts_set_new"
        | "nts_table_new"
        | "nts_table_new_null_proto" => MemoryEffect::FreshAllocation,
        "nts_str_to_locale_lower_case"
        | "nts_str_to_locale_upper_case"
        | "nts_str_to_lower_case"
        | "nts_str_to_upper_case"
        | "nts_str_normalize"
        | "nts_str_normalize_nfc"
        | "nts_str_normalize_nfd"
        | "nts_str_normalize_nfkc"
        | "nts_str_normalize_nfkd" => MemoryEffect::StringResult,
        "nts_json_first_escape" => MemoryEffect::StringFacts,
        "nts_table_membership" => MemoryEffect::KeyHeaderCache { host_keys: false },
        "nts_map_has" => MemoryEffect::KeyHeaderCache { host_keys: true },
        "nts_map_get"
        | super::entries::ENTRY
        | super::entries::ENTRY_GET
        | super::tables::GET_F64
        | super::tables::ENTRY_GET_F64 => MemoryEffect::TableKeyLookup,
        "nts_raise" => MemoryEffect::Raise,
        "nts_raise_take" => MemoryEffect::TakeRaise,
        "nts_array_sort_writeback_ref" | "nts_array_sort_writeback_value" => {
            MemoryEffect::SortWriteback
        }
        _ => return None,
    })
}

/// Whether a call overwrites no program storage a borrow depends on.
///
/// This is not purity: diagnostics and stopping are observable effects.
/// `nts_refused` prints and aborts without storing into the program or calling
/// its code, so it cannot invalidate a borrow. It must stay out of
/// [`READS_ONLY`], whose calls may be deleted. A body that stores before this
/// stop still mutates through that store.
#[must_use]
pub fn stores_nothing(name: &str) -> bool {
    matches!(memory_effect(name), Some(MemoryEffect::ScalarRead))
        || reads_only(name)
        || records_string_facts(name)
        || CONSUMES_STRING.contains(&name)
        || MAKES_A_LEAF_STRING.contains(&name)
        || RETAINS_ONLY_ITS_RESULT.contains(&name)
        || READS_A_SETTLEMENT.contains(&name)
        || REGION_CALLS.contains(&name)
        || READS_THE_STACK.contains(&name)
        || name == "nts_refused"
}

/// Helpers that put a reference they are handed into an array and give none
/// back.
const APPENDS_A_REFERENCE: &[&str] = &[
    "nts_array_push_ref",
    "nts_array_push_ref_in",
    "nts_array_push_value",
    "nts_array_push_value_in",
    "nts_array_unshift_ref",
    "nts_array_unshift_value",
];

/// Whether a helper is known to start no cycle collection: it releases nothing
/// but a string, whose release never polls, and allocation polls nothing. An
/// unlisted helper may. A region's calls are left out: closing one gives up
/// what it kept.
pub(super) fn polls_no_collector(name: &str) -> bool {
    (stores_nothing(name) && !REGION_CALLS.contains(&name))
        || matches!(memory_effect(name), Some(MemoryEffect::FreshAllocation))
        || APPENDS_A_REFERENCE.contains(&name)
        || matches!(name, "nts_array_fill_ref_fresh" | "nts_array_pop_ref")
}

/// Helpers whose operands already have their native representation and whose
/// execution cannot call an authored function or assign an authored binding.
/// Allocation writes a fresh object, and the raise helpers write runtime
/// exception state. Neither write belongs to an authored binding, or to a
/// field of an object the program already holds.
pub(super) fn cannot_write_authored_bindings(name: &str) -> bool {
    stores_nothing(name)
        || matches!(
            memory_effect(name),
            Some(
                MemoryEffect::FreshAllocation
                    | MemoryEffect::StringResult
                    | MemoryEffect::Raise
                    | MemoryEffect::TakeRaise
            )
        )
        || matches!(name, "nts_raising" | "nts_uncaught")
}

/// Settlement helpers whose only destination is the promise in argument zero.
/// Adoption and erased resolution involve only runtime jobs. A caller that
/// proves the destination private also rules out registered authored reactions.
pub(super) fn settles_private_promise(name: &str) -> bool {
    matches!(
        name,
        "nts_promise_adopt"
            | "nts_promise_fulfill_boolean"
            | "nts_promise_fulfill_number"
            | "nts_promise_fulfill_pointer"
            | "nts_promise_fulfill_reference"
            | "nts_promise_fulfill_tagged"
            | "nts_promise_fulfill_value"
            | "nts_promise_fulfill_void"
            | "nts_promise_reject"
            | "nts_promise_reject_value"
            | "nts_promise_reject_with"
            | "nts_promise_resolve_value"
    )
}

/// Whether the call preserves program slots with this program's foreign
/// handle capability. A native table lookup can still write key header facts.
pub(super) fn leaves_slots_untouched(name: &str, foreign_counts: bool) -> bool {
    stores_nothing(name)
        || (!foreign_counts
            && memory_effect(name).is_some_and(MemoryEffect::may_call_host_key_methods))
}

/// Helpers that allocate a buffer, or a view over the buffer they are handed,
/// and write nothing else: no slot of the program, no release, and none of its
/// code. Not [`stores_nothing`], because the view keeps the buffer it was
/// handed.
pub(super) fn makes_a_view_or_buffer(name: &str) -> bool {
    matches!(
        name,
        "nts_buffer_new" | "nts_buffer_new_resizable" | "nts_view_new" | "nts_bigint_view_new"
    )
}

/// The native stack checks. Each reads the stack pointer and its thread's
/// limit, which it measures on its first call; the one for an uncaught
/// overflow prints and ends the process past it, as `nts_refused` does.
/// Neither stores into the program, releases, or runs its code, so a borrow
/// survives them: a recursion's `tree.left` passed to its next call stays a
/// borrow across the check before that call. Both stay off [`READS_ONLY`]:
/// they take no argument and answer by where they are called, which is the
/// hazard `NTS_READS_ONLY`'s note names.
pub const READS_THE_STACK: &[&str] = &[STACK_CHECK_OR_EXIT, STACK_EXHAUSTED];

/// Consumes only its left string, and cannot modify a field or element slot
/// or run program code. This is the same family `keeps` uses for argument 0.
/// It is deliberately not `READS_ONLY`: an unused call still consumes a string.
///
/// All seven C entries write in place only where `nts_str_fits` holds, at
/// reserved == 1; otherwise their `_grown` half copies the bytes
/// (`nts_str_grow_copy`) or refuses past the string limit with no write.
/// Slices/substrings copy their units (`nts_str_range`), and char reads return
/// a value. `nts_str_retire` frees or decrements only a string, whose payload
/// contains no managed/foreign references. Its surviving non-cyclic decrement
/// never polls the collector; its final free is leaf cleanup, never an object,
/// handle or callback. Pending collection waits for a new cyclic candidate,
/// checkpoint or explicit collection. Roots cannot grow without candidate
/// releases, which poll. The result preserves its input's prefix. A live
/// slot/string alias remains unchanged.
pub const CONSUMES_STRING: &[&str] = &[
    "nts_str_append",
    "nts_str_append_at",
    "nts_str_append_char_at",
    "nts_str_append_char_code",
    "nts_str_append_json_quoted",
    "nts_str_append_number",
    "nts_str_append_slice",
];

/// Makes a fresh string from scalars or another string's units, and cannot
/// modify a field or element slot, release a reference or run program code:
/// the non-appending siblings of [`CONSUMES_STRING`]'s writers, each answering
/// what its sibling appends. A string's payload holds no references, and
/// allocation polls no collector. So a borrow survives the call, and a
/// function that calls one can still be a destination variant's
/// (`destinations::refusal_transparent`).
pub const MAKES_A_LEAF_STRING: &[&str] = &[
    "nts_bigint_to_string",
    "nts_bool_to_string",
    "nts_json_indent",
    "nts_json_quote",
    "nts_number_to_string",
    "nts_str_at",
    "nts_str_char_at",
    "nts_str_slice",
    "nts_string_from_char_code",
    "nts_string_from_code_point",
];

/// Helpers whose own slot writes affect only the table they are handed first.
/// A keyed write can also cache the string key's hash and content facts.
///
/// Checked against `runtime/c/nts_runtime.c`: `nts_map_set` (through
/// `nts_map_set_as` and `nts_map_set_unpromised`), `nts_map_entry_set`,
/// `nts_set_add`, `nts_map_delete` and `nts_map_clear`, and a raw Set's
/// `nts_set_add_f64` and `nts_set_delete_f64`, which store and remove doubles
/// and release nothing. Between them they
/// insert a key (`nts_map_insert_at`, which retains it), overwrite a value
/// (`nts_map_overwrite`, which retains the new one before releasing the old),
/// delete or clear entries (releasing the key and value each held), and grow
/// or widen the table (`nts_map_rehash`, `nts_map_widen`). None of them
/// releases an argument, and hashing and comparing a key call no program code
/// except for an Objective-C key (`tables::OBJC`), whose `-hash` and
/// `-isEqual:` are foreign calls -- and a counted foreign handle, below.
///
/// # What a borrow can say about one
///
/// No borrow rests on what they write. A table's storage is no field and no
/// element in HIR -- a table is `ManagedType::Table`, which has no layout --
/// and table reads retain the references they hand back. What table writes
/// release can free only what nothing else holds, and a borrow's
/// container is held by something else: a parameter's caller, an owned local,
/// a settled global, or the anchored slot it was read from.
///
/// The one way such a release could reach program code is a counted
/// **foreign** handle: giving up a `GObject` can run its handlers, which can
/// write any slot. A table's static types do not rule one out -- a
/// `Map<string, number>` can be written through a `Map<string, unknown>`
/// alias of the same table -- so `own` lets a borrow survive one of these only
/// in a program that holds no counted foreign handle at all, the caution
/// `keeps_field_borrows` takes with its `_foreign` helpers: **table writes end
/// no borrow unless the program counts a foreign handle.** Which tables can
/// receive a foreign value is a finer fact this does not derive.
pub const WRITES_ONLY_ITS_TABLE: &[&str] = &[
    "nts_map_clear",
    "nts_map_delete",
    "nts_map_entry_set",
    "nts_map_entry_set_f64",
    super::substring::MAP_ENTRY_SET,
    super::substring::MAP_ENTRY_SET_F64,
    "nts_map_set",
    "nts_map_set_f64",
    "nts_set_add",
    "nts_set_add_f64",
    "nts_set_delete_f64",
];

/// Whether a helper's own slot writes affect only its first argument
/// ([`WRITES_ONLY_ITS_TABLE`]).
#[must_use]
pub fn writes_only_its_table(name: &str) -> bool {
    WRITES_ONLY_ITS_TABLE.contains(&name)
}

/// What `regions::rewrite` puts around a call it serves, and what a cohort's
/// placement (`regions::place_cohorts`) makes for the allocations it
/// selects to name. None stores into the program: they make, open and close
/// the runtime's own region, retain an argument into its kept list, or do
/// nothing at all (`nts_region_hold`). A call that may store would break
/// every borrow across it, and the caller's walk of the result -- the whole
/// point -- is borrows.
pub const REGION_CALLS: &[&str] = &[
    "nts_region_begin",
    "nts_region_cohort",
    "nts_region_end_call",
    "nts_region_hold",
    "nts_region_keep",
];

#[cfg(test)]
mod tests {
    #[test]
    fn consuming_string_helpers_preserve_slots_but_must_not_be_dropped_as_reads() {
        for &name in super::CONSUMES_STRING {
            assert_eq!(
                super::keeps(name),
                Some(&[0][..]),
                "{name} consumes its left string"
            );
            assert!(
                super::stores_nothing(name),
                "{name} cannot overwrite a slot or invoke program code"
            );
            assert!(
                !super::reads_only(name),
                "{name} still consumes a reference"
            );
        }
        assert!(
            !super::stores_nothing("nts_checkpoint"),
            "queued callbacks may write published slots"
        );
    }

    use super::SIGNATURES;

    /// Each table writer is a table helper the runtime declares, so a rename
    /// fails here rather than leaving a contract that names nothing.
    #[test]
    fn every_table_writer_is_a_declared_table_helper() {
        for name in super::WRITES_ONLY_ITS_TABLE {
            assert!(
                super::declared(name).is_some(),
                "`{name}` is in WRITES_ONLY_ITS_TABLE but the runtime declares no such helper"
            );
            // A raw Set's writers take a number and no kind.
            assert!(
                super::super::tables::kind_at(name).is_some()
                    || super::super::tables::column_use(name).is_some()
                    || *name == "nts_map_clear",
                "`{name}` is not a keyed table helper"
            );
            assert!(
                !super::stores_nothing(name),
                "`{name}` writes its table; it cannot also store nothing"
            );
        }
    }

    /// The same guard the LLVM backend's table has, and for the same reason it
    /// was written there: [`declared`] is a binary search, an unsorted entry
    /// answers `None`, and `None` here does not fail -- it means "the runtime
    /// does not declare this", which is a sentence about the runtime that is
    /// simply false.
    ///
    /// What it costs is quiet. `parameters` answering `None` makes
    /// [`into_form`] fall back to the `_into_fn` spelling; `result` answering
    /// `None` skips a conversion the operation needed. Neither says anything.
    ///
    /// It had drifted in six places when this was added -- among them
    /// `nts_bigint_from_number`, three rows after `nts_bigint_shr` -- and the
    /// LLVM table's copy of this test had been catching its own version of the
    /// same mistake for some time. One table had a guard and the other did not.
    #[test]
    fn the_table_is_sorted_because_it_is_binary_searched() {
        for pair in SIGNATURES.windows(2) {
            assert!(
                pair[0].0 < pair[1].0,
                "signatures out of order: `{}` must come after `{}`",
                pair[0].0,
                pair[1].0
            );
        }
    }
}

#[cfg(test)]
mod foreign_key_tests {
    use super::{foreign_key, is_foreign_key, keeps};

    #[test]
    fn the_key_carries_the_descriptor_because_overloads_share_a_name() {
        let one = foreign_key("java/io/OutputStream", "write", "([B)V");
        let three = foreign_key("java/io/OutputStream", "write", "([BII)V");
        assert_eq!(one, "java/io/OutputStream.write:([B)V");
        // The whole reason the descriptor is in the key: these are different
        // methods with one name, and they can retain different arguments.
        assert_ne!(one, three);
    }

    #[test]
    fn a_foreign_key_is_told_from_a_helper_by_shape() {
        assert!(is_foreign_key("java/io/OutputStream.write:([B)V"));
        assert!(is_foreign_key("android/view/View.setOnTouchListener:(L;)V"));

        // A runtime helper is a C identifier: no `/`, no `:`. These are the
        // names already in `keeps`, and treating one as foreign would route it
        // to a table that knows nothing and silently lose its answer.
        assert!(!is_foreign_key("nts_str_append"));
        assert!(!is_foreign_key("nts_presence_get"));
        assert!(!is_foreign_key("nts_concat"));
    }

    #[test]
    fn routing_a_foreign_key_does_not_disturb_the_helpers() {
        // The control, and it is the one that matters: every existing answer
        // must be unchanged. `nts_str_append` keeps its left argument and
        // `nts_concat` keeps nothing, both from the table below.
        assert_eq!(keeps("nts_str_append"), Some(&[0][..]));
        assert_eq!(keeps("nts_concat"), Some(&[][..]));
        assert_eq!(keeps("nts_presence_has"), Some(&[][..]));
        assert_eq!(keeps("something_unknown"), None);

        // And a foreign key answers `None` -- assume everything escapes, which
        // is sound and is what happens until a binding table exists.
        assert_eq!(keeps("java/io/OutputStream.write:([B)V"), None);
    }
}
