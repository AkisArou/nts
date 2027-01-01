/// The storage a helper may overwrite before it returns. The array cases
/// also rule out entering authored code, which could write arbitrary slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::hir) enum Stores {
    Nothing,
    Elements,
    Extent,
    Every,
}

/// Define the lookup and the names it covers from the same rows.
macro_rules! array_contracts {
    ($($effect:ident => [$($name:literal),+ $(,)?]),+ $(,)?) => {
        pub(in crate::hir) fn array_stores(name: &str, foreign_counts: bool) -> Option<Stores> {
            use Stores::{Elements, Every, Extent, Nothing};

            let read_unless_foreign = if foreign_counts { Every } else { Nothing };
            let write_unless_foreign = if foreign_counts { Every } else { Elements };
            let resize_unless_foreign = if foreign_counts { Every } else { Extent };
            Some(match name {
                $($($name)|+ => array_contracts!(
                    $effect, read_unless_foreign, write_unless_foreign, resize_unless_foreign
                )),+,
                _ => return None,
            })
        }

        #[cfg(test)]
        const ARRAY_HELPERS: &[&str] = &[$($($name),+),+];
    };
    (ReadUnlessForeign, $read:ident, $write:ident, $resize:ident) => { $read };
    (WriteUnlessForeign, $read:ident, $write:ident, $resize:ident) => { $write };
    (ResizeUnlessForeign, $read:ident, $write:ident, $resize:ident) => { $resize };
    ($stores:ident, $read:ident, $write:ident, $resize:ident) => { $stores };
}

// The native array helper contract, independent of scalar ABI normalization,
// whether a call can be deleted, and the ownership of a returned value.
array_contracts! {
    // Tests and reads, or a fresh result. at_ref, slice_ref and concat_ref
    // use only the managed retain, which neither releases nor calls out.
    // Fixed-width searches compare scalars, identities or string units.
    // Typed joins format numbers or copy units, and return a sentinel at
    // the size limit. Allocation failure and failed shape checks stop.
    Nothing => [
        "nts_array_at",
        "nts_array_at_bool",
        "nts_array_at_optional",
        "nts_array_at_ref",
        "nts_array_at_element",
        "nts_array_length",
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
        "nts_array_slice",
        "nts_array_slice_bool",
        "nts_array_slice_ref",
        "nts_array_concat",
        "nts_array_concat_bool",
        "nts_array_concat_ref",
        "nts_array_new",
        "nts_array_new_in",
        "nts_array_new_uninitialized",
        "nts_array_new_uninitialized_in",
        "nts_array_unset",
        "nts_array_of_numbers",
        "nts_array_join_num",
        "nts_array_join_num_bounded",
        "nts_array_join_str",
        "nts_array_join_str_bounded",
        "nts_array_hole_is",
        "nts_array_hole_at_value",
        "nts_array_present_from_value",
        "nts_array_hole_read",
        "nts_array_hole_read_value",
        "nts_array_hole_checked",
        "nts_array_hole_checked_value",
        "nts_array_dense",
        "nts_array_dense_value",
        "nts_array_has_index_value",
        "nts_array_writable",
    ],

    // Tagged copies may retain a foreign handle through its family.
    ReadUnlessForeign => [
        "nts_array_at_value",
        "nts_array_element",
        "nts_array_slice_value",
        "nts_array_concat_value",
    ],

    // Reverse swaps slots and returns the same array borrowed. Fills
    // here write scalars or holes. The header flags affect how a slot
    // reads or which slot kinds a read may claim.
    // String sort only compares units and releases its own temporary.
    // A check of what an array holds returns the same array, or stops. It
    // gives an empty one of no kind yet its descriptor and null flag in
    // fill mode. The check for a recorded family can fall back to it.
    Elements => [
        "nts_array_reverse",
        "nts_array_reverse_bool",
        "nts_array_reverse_ref",
        "nts_array_reverse_value",
        "nts_array_fill",
        "nts_array_fill_bool",
        "nts_array_fill_ref_fresh",
        "nts_array_holes_carried",
        "nts_array_holes_filled",
        "nts_array_holes_filled_value",
        "nts_array_hole_put_value",
        "nts_array_holes_made_value",
        "nts_array_mark_family",
        "nts_array_mark_null_slots",
        "nts_array_with_family_slots",
        "nts_array_with_slots",
        "nts_array_read_as",
        "nts_array_sort_str",
    ],

    // Push writes a new slot and consumes the supplied count. Heap growth
    // copies bytes and frees raw storage, and region growth leaves the old
    // block to the region. Neither releases an element or invokes code,
    // even for tagged slots. Failure aborts. The other moves transfer
    // counts along with the slots and keep no old storage view valid.
    // Extend duplicates scalars or managed retains. keep_first drops the
    // unused tail of a fresh filter result.
    Extent => [
        "nts_array_push",
        "nts_array_push_ref",
        "nts_array_push_value",
        "nts_array_push_in",
        "nts_array_push_ref_in",
        "nts_array_push_value_in",
        "nts_array_push_bool",
        "nts_array_pop",
        "nts_array_pop_bool",
        "nts_array_pop_ref",
        "nts_array_pop_optional",
        "nts_array_pop_value",
        "nts_array_shift",
        "nts_array_shift_bool",
        "nts_array_shift_ref",
        "nts_array_shift_optional",
        "nts_array_shift_value",
        "nts_array_unshift",
        "nts_array_unshift_bool",
        "nts_array_unshift_ref",
        "nts_array_unshift_value",
        "nts_array_open",
        "nts_array_open_bool",
        "nts_array_open_ref",
        "nts_array_open_value",
        "nts_array_splice",
        "nts_array_splice_bool",
        "nts_array_splice_ref",
        "nts_array_splice_value",
        "nts_array_set_length",
        "nts_array_keep_first",
        "nts_array_extend",
        "nts_array_extend_bool",
        "nts_array_extend_ref",
    ],

    WriteUnlessForeign => [
        "nts_array_fill_ref",
        "nts_array_fill_value",
        "nts_array_fill_value_fresh",
    ],

    // A release of a managed object may release a foreign field during
    // destruction or collection. Tagged copies can also count handles
    // directly. Sort write-back can grow a target shortened by a callback.
    ResizeUnlessForeign => [
        "nts_array_set_length_ref",
        "nts_array_set_length_value",
        "nts_array_set_length_any",
        "nts_array_extend_value",
        "nts_array_sort_writeback_ref",
        "nts_array_sort_writeback_value",
    ],
    // Foreign retain/release and host array access can call out. C code
    // can also run while the element block is lent. Generic text
    // conversion can invoke an element's authored printer.
    Every => [
        "nts_array_at_foreign",
        "nts_array_concat_foreign",
        "nts_array_extend_foreign",
        "nts_array_set_length_foreign",
        "nts_array_slice_foreign",
        "nts_array_fill_foreign",
        "nts_array_fill_from_nsarray",
        "nts_array_fill_strings_from_nsarray",
        "nts_array_from_handles",
        "nts_array_handles",
        "nts_array_unlend",
        "nts_array_join_any",
        "nts_array_to_string",
        "nts_array_set_width",
    ],
}

pub(in crate::hir) fn helper_stores(name: &str, foreign_counts: bool) -> Stores {
    if let Some(stores) = array_stores(name, foreign_counts) {
        stores
    } else if super::super::runtime::leaves_slots_untouched(name, foreign_counts) {
        Stores::Nothing
    } else {
        Stores::Every
    }
}

#[cfg(test)]
mod tests {
    use super::{ARRAY_HELPERS, Stores, array_stores};

    #[test]
    fn every_array_helper_has_a_slot_contract() {
        let catalog: std::collections::BTreeSet<_> = crate::hir::runtime::helper_names()
            .filter(|name| name.starts_with("nts_array_"))
            .collect();
        let contracts = ARRAY_HELPERS.iter().copied().collect();
        let missing: Vec<_> = catalog.difference(&contracts).collect();
        let stale: Vec<_> = contracts.difference(&catalog).collect();
        assert!(
            missing.is_empty() && stale.is_empty(),
            "missing array slot contracts: {missing:?}; stale contracts: {stale:?}"
        );
    }

    #[test]
    fn foreign_reentry_and_array_storage_have_separate_effects() {
        for foreign_counts in [false, true] {
            for (name, stores) in [
                ("nts_array_at_ref", Stores::Nothing),
                ("nts_array_reverse_ref", Stores::Elements),
                ("nts_array_push_ref", Stores::Extent),
                ("nts_array_push_value_in", Stores::Extent),
                ("nts_array_join_any", Stores::Every),
                ("nts_array_extend_foreign", Stores::Every),
                ("nts_array_fill_ref_fresh", Stores::Elements),
                ("nts_array_pop_ref", Stores::Extent),
            ] {
                assert_eq!(array_stores(name, foreign_counts), Some(stores), "{name}");
            }
        }
        for (name, stores) in [
            ("nts_array_fill_ref", Stores::Elements),
            ("nts_array_fill_value", Stores::Elements),
            ("nts_array_fill_value_fresh", Stores::Elements),
            ("nts_array_slice_value", Stores::Nothing),
            ("nts_array_element", Stores::Nothing),
            ("nts_array_set_length_ref", Stores::Extent),
        ] {
            assert_eq!(array_stores(name, false), Some(stores), "{name}");
            assert_eq!(array_stores(name, true), Some(Stores::Every), "{name}");
        }
    }
}
