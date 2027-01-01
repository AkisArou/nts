//! The runtime's array helpers: which one performs an operation on an array
//! of a given element, and what operation a helper performs.
//!
//! An element type has one [`Slots`] kind, which fixes what a slot is: its
//! width, and what copying or dropping one counts. The C runtime has one body
//! per operation, instantiated at each kind under its own name, so choosing a
//! helper is choosing a kind. **At the wrong one it reads unrelated memory**
//! -- a `boolean[]` read eight bytes at a time -- so every site that needs a
//! helper asks [`helper`], and every analysis that must know what one does
//! asks [`operation`].

use super::{HirType, ManagedType};

/// What one slot of an array holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slots {
    /// A `double`.
    Numbers,
    /// A one-byte `bool`.
    Booleans,
    /// A counted pointer to a managed value.
    References,
    /// A foreign object, counted through its family.
    Foreign,
    /// A tagged value, a reference where its tag says so.
    Values,
}

impl Slots {
    /// The slots of an array of `element`; `None` for an element no helper
    /// reads, which is one narrower than a `double`: a typed array's.
    pub(crate) fn of(element: &HirType) -> Option<Self> {
        Some(match element {
            HirType::Managed(_) => Self::References,
            counted if counted.counting().is_some() => Self::Foreign,
            HirType::Float { bits: 64 } => Self::Numbers,
            HirType::Bool => Self::Booleans,
            HirType::Erased => Self::Values,
            _ => return None,
        })
    }

    const ALL: [Self; 5] = [
        Self::Numbers,
        Self::Booleans,
        Self::References,
        Self::Foreign,
        Self::Values,
    ];
}

/// What a helper does to the array it is handed first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ArrayOp {
    /// Append one element, taking the caller's count of it; the new length.
    Push,
    /// Insert one element at the front, as [`Self::Push`] appends one.
    Unshift,
    /// Remove and answer the last element, with the array's own count of it.
    Pop,
    /// Remove and answer the first element, as [`Self::Pop`] does the last.
    Shift,
    /// The element at a relative index, with a count of its own.
    At,
    /// The first index of an element equal by `===`, or -1.
    IndexOf,
    /// The last one.
    LastIndexOf,
    /// Whether an element is `SameValueZero`-equal.
    Includes,
    /// A new array of a run of the elements, each counted again.
    Slice,
    /// A new array of two arrays' elements, each counted again.
    Concat,
    /// Remove a run and answer it as a new array, which owns its counts.
    Splice,
    /// Open a run of empty slots at a relative index, for elements the caller
    /// stores before anything else runs; where the run starts.
    Open,
    /// Append another array's elements, each counted again.
    Extend,
    /// Store one element in every slot; the array.
    Fill,
    /// Reverse the elements in place; the array.
    Reverse,
    /// Write `length`, giving up what is cut.
    SetLength,
    /// Commit a comparator sort's permutation.
    SortWriteback,
}

/// Every operation's helper at each kind of slot, in [`Slots::ALL`]'s order.
/// A foreign object moves as a reference does, a move changing no count, so
/// the two share those helpers.
const HELPERS: &[(ArrayOp, [Option<&str>; 5])] = &[
    (
        ArrayOp::Push,
        [
            Some("nts_array_push"),
            Some("nts_array_push_bool"),
            Some("nts_array_push_ref"),
            Some("nts_array_push_ref"),
            Some("nts_array_push_value"),
        ],
    ),
    (
        ArrayOp::Unshift,
        [
            Some("nts_array_unshift"),
            Some("nts_array_unshift_bool"),
            Some("nts_array_unshift_ref"),
            Some("nts_array_unshift_ref"),
            Some("nts_array_unshift_value"),
        ],
    ),
    (
        ArrayOp::Pop,
        [
            Some("nts_array_pop_optional"),
            Some("nts_array_pop_bool"),
            Some("nts_array_pop_ref"),
            Some("nts_array_pop_ref"),
            Some("nts_array_pop_value"),
        ],
    ),
    (
        ArrayOp::Shift,
        [
            Some("nts_array_shift_optional"),
            Some("nts_array_shift_bool"),
            Some("nts_array_shift_ref"),
            Some("nts_array_shift_ref"),
            Some("nts_array_shift_value"),
        ],
    ),
    (
        ArrayOp::At,
        [
            Some("nts_array_at_optional"),
            Some("nts_array_at_bool"),
            Some("nts_array_at_ref"),
            Some("nts_array_at_foreign"),
            Some("nts_array_at_value"),
        ],
    ),
    (
        ArrayOp::IndexOf,
        [
            Some("nts_array_index_of"),
            Some("nts_array_index_of_bool"),
            Some("nts_array_index_of_ref"),
            Some("nts_array_index_of_ref"),
            Some("nts_array_index_of_value"),
        ],
    ),
    (
        ArrayOp::LastIndexOf,
        [
            Some("nts_array_last_index_of"),
            Some("nts_array_last_index_of_bool"),
            Some("nts_array_last_index_of_ref"),
            Some("nts_array_last_index_of_ref"),
            Some("nts_array_last_index_of_value"),
        ],
    ),
    (
        ArrayOp::Includes,
        [
            Some("nts_array_includes"),
            Some("nts_array_includes_bool"),
            Some("nts_array_includes_ref"),
            Some("nts_array_includes_ref"),
            Some("nts_array_includes_value"),
        ],
    ),
    (
        ArrayOp::Slice,
        [
            Some("nts_array_slice"),
            Some("nts_array_slice_bool"),
            Some("nts_array_slice_ref"),
            Some("nts_array_slice_foreign"),
            Some("nts_array_slice_value"),
        ],
    ),
    (
        ArrayOp::Concat,
        [
            Some("nts_array_concat"),
            Some("nts_array_concat_bool"),
            Some("nts_array_concat_ref"),
            Some("nts_array_concat_foreign"),
            Some("nts_array_concat_value"),
        ],
    ),
    (
        ArrayOp::Splice,
        [
            Some("nts_array_splice"),
            Some("nts_array_splice_bool"),
            Some("nts_array_splice_ref"),
            Some("nts_array_splice_ref"),
            Some("nts_array_splice_value"),
        ],
    ),
    (
        ArrayOp::Open,
        [
            Some("nts_array_open"),
            Some("nts_array_open_bool"),
            Some("nts_array_open_ref"),
            Some("nts_array_open_ref"),
            Some("nts_array_open_value"),
        ],
    ),
    (
        ArrayOp::Extend,
        [
            Some("nts_array_extend"),
            Some("nts_array_extend_bool"),
            Some("nts_array_extend_ref"),
            Some("nts_array_extend_foreign"),
            Some("nts_array_extend_value"),
        ],
    ),
    (
        ArrayOp::Fill,
        [
            Some("nts_array_fill"),
            Some("nts_array_fill_bool"),
            Some("nts_array_fill_ref"),
            Some("nts_array_fill_foreign"),
            Some("nts_array_fill_value"),
        ],
    ),
    (
        ArrayOp::Reverse,
        [
            Some("nts_array_reverse"),
            Some("nts_array_reverse_bool"),
            Some("nts_array_reverse_ref"),
            Some("nts_array_reverse_ref"),
            Some("nts_array_reverse_value"),
        ],
    ),
    (
        ArrayOp::SetLength,
        [
            Some("nts_array_set_length"),
            // A cut boolean gives nothing up, and the length is all it writes.
            Some("nts_array_set_length"),
            Some("nts_array_set_length_ref"),
            Some("nts_array_set_length_foreign"),
            Some("nts_array_set_length_value"),
        ],
    ),
    (
        ArrayOp::SortWriteback,
        [
            // An uncounted sort moves its elements and has none to commit.
            None,
            None,
            Some("nts_array_sort_writeback_ref"),
            None,
            Some("nts_array_sort_writeback_value"),
        ],
    ),
];

/// The helper that performs `op` on an array of `slots`; `None` where the
/// operation has no meaning there.
pub(crate) fn helper(op: ArrayOp, slots: Slots) -> Option<&'static str> {
    HELPERS
        .iter()
        .find(|(named, _)| *named == op)
        .and_then(|(_, names)| names[slots as usize])
}

/// What the helper named `name` does, and the first kind of slot it does it
/// to. The forms chosen by something other than the element -- a string's
/// search, a number's NaN-answering `pop` -- are not here: a caller names
/// them, and what they do is what their base form does ([`base`]).
pub(crate) fn operation(name: &str) -> Option<(ArrayOp, Slots)> {
    let name = base(name);
    HELPERS.iter().find_map(|(op, names)| {
        Slots::ALL
            .into_iter()
            .find(|slots| names[*slots as usize] == Some(name))
            .map(|slots| (*op, slots))
    })
}

/// The form in [`HELPERS`] that `name` is a variant of, or `name`.
fn base(name: &str) -> &str {
    match name {
        "nts_array_pop" => "nts_array_pop_optional",
        "nts_array_shift" => "nts_array_shift_optional",
        "nts_array_at" => "nts_array_at_optional",
        // The same read of a reference array, answered with its absence.
        "nts_array_at_element" => "nts_array_at_ref",
        "nts_array_fill_ref_fresh" => "nts_array_fill_ref",
        "nts_array_fill_value_fresh" => "nts_array_fill_value",
        "nts_array_index_of_str" | "nts_array_index_of_str_value" => "nts_array_index_of_ref",
        "nts_array_last_index_of_str" => "nts_array_last_index_of_ref",
        "nts_array_includes_str" | "nts_array_includes_str_value" => "nts_array_includes_ref",
        _ => name,
    }
}

/// Whether the helper named `name` answers the array it was handed.
pub(crate) fn hands_back(name: &str) -> bool {
    matches!(operation(name), Some((ArrayOp::Fill | ArrayOp::Reverse, _)))
        || name == "nts_array_sort_str"
}

/// Whether `op` on `element` answers an erased value whatever the element is:
/// a kind of slot with no bit pattern of its own for `undefined`.
pub(crate) fn absent_is_erased(slots: Slots) -> bool {
    matches!(slots, Slots::Numbers | Slots::Booleans | Slots::Values)
}

/// Whether elements of `element` are held by reference to a managed value
/// whose type is what a string search compares by content.
pub(crate) fn holds_text(element: &HirType) -> bool {
    matches!(element, HirType::Managed(ManagedType::String))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A kind's discriminant indexes its column.
    #[test]
    fn every_kind_is_its_own_column() {
        for (at, slots) in Slots::ALL.into_iter().enumerate() {
            assert_eq!(slots as usize, at);
        }
    }

    /// Every helper named here exists, and is found again by name.
    #[test]
    fn every_helper_is_declared_and_answers_its_operation() {
        let declared: Vec<&str> = super::super::runtime::helper_names().collect();
        for (op, names) in HELPERS {
            for name in names.iter().flatten() {
                assert!(declared.contains(name), "{name} is not declared");
                assert_eq!(operation(name).map(|(found, _)| found), Some(*op), "{name}");
            }
        }
    }
}
