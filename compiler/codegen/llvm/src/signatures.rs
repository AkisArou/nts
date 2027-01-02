//! Every runtime function's signature, as clang reports it.
//!
//! # Why this is generated
//!
//! The first version of this backend read a helper's signature off the *call
//! site* -- the argument types the lowering chose and the result type the
//! operation carries. That is sound only where the two already agree, and they
//! do not: `nts_tag_name` takes a `uint32_t` and the lowering hands it a
//! double, because C converts implicitly at the call and the C backend never
//! had to think about it. LLVM has no implicit conversion, so the double went
//! into an SSE register and the callee read an integer one. `typeof v` answered
//! "undefined" for a number.
//!
//! So the signatures come from clang, which is the only thing that knows them.
//! `tests/signatures.rs` regenerates this from `nts_runtime.h` and fails if it
//! has drifted, which is what makes a generated file safe to check in.
//!
//! # The attributes are the point
//!
//! `NTS_READS_ONLY` is `__attribute__((pure))` on twenty-nine declarations, and
//! the header explains why it is not decoration: `text.indexOf("brown")` in a
//! loop is loop-invariant, and a compiler may only hoist it if it knows the
//! call has no side effects. C carries that fact and the *generated C* carries
//! it too, because the header is included. An LLVM module includes nothing --
//! so without these the second backend would be the only one that could not
//! hoist a search out of a loop.
//!
//! Taken from clang rather than restated: `pure` is `nounwind willreturn
//! memory(read)` and that mapping is clang's business, not a thing to look up
//! in a manual and get subtly wrong.

/// A runtime function: its name, its result, its parameters, and what the
/// runtime promises about it.
#[derive(Clone, Copy, Debug)]
pub struct Signature {
    pub name: &'static str,
    pub returns: &'static str,
    pub params: &'static [&'static str],
    /// Function attributes, in clang's spelling. Only the semantic ones: the
    /// target and stack-protector settings belong to whoever links, not to a
    /// declaration.
    pub attributes: &'static [&'static str],
}

/// A C `...` tail, spelled as LLVM's parameter list and clang's declarations
/// spell it: the last entry of `params`, after the fixed parameters.
pub const VARIADIC_TAIL: &str = "...";

impl Signature {
    /// The parameters every call passes in order, before any variadic tail.
    #[must_use]
    pub fn fixed(&self) -> &'static [&'static str] {
        match self.params.split_last() {
            Some((&VARIADIC_TAIL, fixed)) => fixed,
            _ => self.params,
        }
    }

    /// Whether arguments after the fixed parameters go through a C `...`.
    #[must_use]
    pub fn variadic(&self) -> bool {
        self.params.last() == Some(&VARIADIC_TAIL)
    }
}

/// Sorted by name for stable generation and readable diffs.
pub const SIGNATURES: &[Signature] = &[
    Signature {
        name: "fmod",
        returns: "double",
        params: &["double", "double"],
        attributes: &["nounwind"],
    },
    Signature {
        name: "llvm.floor.f64",
        returns: "double",
        params: &["double"],
        attributes: &[
            "nocallback",
            "nocreateundeforpoison",
            "nofree",
            "nosync",
            "nounwind",
            "speculatable",
            "willreturn",
            "memory(none)",
        ],
    },
    Signature {
        name: "llvm.is.fpclass.f64",
        returns: "i1",
        params: &["double", "i32 immarg"],
        attributes: &[
            "nocallback",
            "nocreateundeforpoison",
            "nofree",
            "nosync",
            "nounwind",
            "speculatable",
            "willreturn",
            "memory(none)",
        ],
    },
    Signature {
        name: "llvm.memcpy.p0.p0.i64",
        returns: "void",
        params: &[
            "ptr noalias writeonly captures(none)",
            "ptr noalias readonly captures(none)",
            "i64",
            "i1 immarg",
        ],
        attributes: &[
            "nocallback",
            "nofree",
            "nounwind",
            "willreturn",
            "memory(argmem: readwrite)",
        ],
    },
    Signature {
        name: "llvm.trunc.f64",
        returns: "double",
        params: &["double"],
        attributes: &[
            "nocallback",
            "nocreateundeforpoison",
            "nofree",
            "nosync",
            "nounwind",
            "speculatable",
            "willreturn",
            "memory(none)",
        ],
    },
    Signature {
        name: "nts_access_key_description",
        returns: "ptr",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_alloc",
        returns: "noalias nonnull ptr",
        params: &["i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_append_slot",
        returns: "i32",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_at",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_at_bool",
        returns: "{ i32, i64 }",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_at_element",
        returns: "{ i32, i64 }",
        params: &["ptr", "double", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_at_foreign",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_at_optional",
        returns: "{ i32, i64 }",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_at_ref",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_at_value",
        returns: "{ i32, i64 }",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_concat",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_concat_bool",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_concat_foreign",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_concat_ref",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_concat_value",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_dense",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_dense_value",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_element",
        returns: "{ i32, i64 }",
        params: &["i32", "i64", "double", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_extend",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_extend_bool",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_extend_foreign",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_extend_ref",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_extend_value",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill_bool",
        returns: "ptr",
        params: &["ptr", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill_foreign",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill_from_nsarray",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill_ref",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill_ref_fresh",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill_strings_from_nsarray",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill_value",
        returns: "ptr",
        params: &["ptr", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_fill_value_fresh",
        returns: "ptr",
        params: &["ptr", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_from_handles",
        returns: "ptr",
        params: &["ptr", "i32", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_handles",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_has_index_value",
        returns: "zeroext i1",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_hole_at_value",
        returns: "zeroext i1",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_hole_checked",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_hole_checked_value",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_hole_is",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_hole_put_value",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_hole_read",
        returns: "ptr",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_hole_read_value",
        returns: "{ i32, i64 }",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_holes_carried",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_holes_filled",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_holes_filled_value",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_holes_made_value",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_includes",
        returns: "zeroext i1",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_includes_bool",
        returns: "zeroext i1",
        params: &["ptr", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_includes_ref",
        returns: "zeroext i1",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_includes_str",
        returns: "zeroext i1",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_includes_str_value",
        returns: "zeroext i1",
        params: &["ptr", "i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_includes_value",
        returns: "zeroext i1",
        params: &["ptr", "i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_index_of",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_index_of_bool",
        returns: "double",
        params: &["ptr", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_index_of_ref",
        returns: "double",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_index_of_str",
        returns: "double",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_index_of_str_value",
        returns: "double",
        params: &["ptr", "i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_index_of_value",
        returns: "double",
        params: &["ptr", "i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_join_any",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_join_num",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_join_num_bounded",
        returns: "ptr",
        params: &["ptr", "ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_join_str",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_join_str_bounded",
        returns: "ptr",
        params: &["ptr", "ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_keep_first",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_last_index_of",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_last_index_of_bool",
        returns: "double",
        params: &["ptr", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_last_index_of_ref",
        returns: "double",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_last_index_of_str",
        returns: "double",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_last_index_of_value",
        returns: "double",
        params: &["ptr", "i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_length",
        returns: "i32",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_mark_family",
        returns: "void",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_mark_null_slots",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_new",
        returns: "noalias nonnull ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_new_in",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_new_uninitialized",
        returns: "noalias nonnull ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_new_uninitialized_in",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_of_numbers",
        returns: "noalias nonnull ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_open",
        returns: "double",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_open_bool",
        returns: "double",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_open_ref",
        returns: "double",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_open_value",
        returns: "double",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_pop",
        returns: "double",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_pop_bool",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_pop_optional",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_pop_ref",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_pop_value",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_present_from_value",
        returns: "double",
        params: &["ptr", "double", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_array_push",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_push_bool",
        returns: "double",
        params: &["ptr", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_push_in",
        returns: "double",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_push_ref",
        returns: "double",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_push_ref_in",
        returns: "double",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_push_value",
        returns: "double",
        params: &["ptr", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_push_value_in",
        returns: "double",
        params: &["ptr", "ptr", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_reverse",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_reverse_bool",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_reverse_ref",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_reverse_value",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_set_length",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_set_length_any",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_set_length_foreign",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_set_length_ref",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_set_length_value",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_shift",
        returns: "double",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_shift_bool",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_shift_optional",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_shift_ref",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_shift_value",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_slice",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_slice_bool",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_slice_foreign",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_slice_ref",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_slice_value",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_sort_str",
        returns: "ptr",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_sort_writeback_ref",
        returns: "void",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_sort_writeback_value",
        returns: "void",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_splice",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_splice_bool",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_splice_ref",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_splice_value",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_to_string",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_unlend",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_unset",
        returns: "noalias nonnull ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_array_unshift",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_unshift_bool",
        returns: "double",
        params: &["ptr", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_unshift_ref",
        returns: "double",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_unshift_value",
        returns: "double",
        params: &["ptr", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_with_family_slots",
        returns: "ptr",
        params: &["ptr", "i32", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_with_slots",
        returns: "ptr",
        params: &["ptr", "i32", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_array_writable",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_assertion_failed",
        returns: "void",
        params: &["ptr"],
        attributes: &["noreturn"],
    },
    Signature {
        name: "nts_bigint_as_intn",
        returns: "i128",
        params: &["double", "i128"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_as_uintn",
        returns: "i128",
        params: &["double", "i128"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_box",
        returns: "ptr",
        params: &["i128"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_compare_string",
        returns: "double",
        params: &["i128", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_bigint_from_number",
        returns: "i128",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_overflow",
        returns: "void",
        params: &[],
        attributes: &["noreturn"],
    },
    Signature {
        name: "nts_bigint_pow",
        returns: "i128",
        params: &["i128", "i128"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_shl",
        returns: "i128",
        params: &["i128", "i128"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_shr",
        returns: "i128",
        params: &["i128", "i128"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_to_string",
        returns: "ptr",
        params: &["i128"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_unbox",
        returns: "i128",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_bigint_view_copy",
        returns: "void",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_view_element",
        returns: "{ i32, i64 }",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_view_fill",
        returns: "void",
        params: &["ptr", "i64", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_view_join_bounded",
        returns: "ptr",
        params: &["ptr", "ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_view_new",
        returns: "noalias ptr",
        params: &["ptr", "double", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_view_sort_signed",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_view_sort_unsigned",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_bigint_view_to_string",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_block_carry",
        returns: "void",
        params: &["ptr", "ptr", "i64", "ptr", "i32", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_block_unlend",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_bool_to_string",
        returns: "ptr",
        params: &["i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_bound_function_to_string",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_bounds",
        returns: "void",
        params: &["double", "i32"],
        attributes: &["noreturn"],
    },
    Signature {
        name: "nts_boxed_new",
        returns: "ptr",
        params: &["ptr", "ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_boxed_unlend",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_buffer_byte_length",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_buffer_detached",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_buffer_has_detach_key",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_buffer_is_lent_to_c",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_buffer_is_marked_as_untransferable",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_buffer_mark_as_untransferable",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_buffer_max_byte_length",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_buffer_new",
        returns: "noalias ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_buffer_new_resizable",
        returns: "noalias ptr",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_buffer_resizable",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_buffer_resize",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_buffer_slice",
        returns: "noalias ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_buffer_transfer",
        returns: "noalias ptr",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_callback_enter",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_callback_leave",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_callback_task",
        returns: "void",
        params: &[
            "ptr dead_on_unwind writable sret(%struct.NtsTask) align 8",
            "ptr",
            "double",
            "i1 zeroext",
        ],
        attributes: &[],
    },
    Signature {
        name: "nts_callbacks_return_to_loop_when",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_cancel_delayed",
        returns: "void",
        params: &["i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_casing_of_host",
        returns: "double",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_casing_of_locale",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_cell_unready",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_census_frame",
        returns: "void",
        params: &["ptr", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_census_native_alloc",
        returns: "ptr",
        params: &["i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_census_native_free",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_census_site",
        returns: "i64",
        params: &["i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_check_fn",
        returns: "i32",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_check_or_grow_fn",
        returns: "i32",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_checkpoint",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_checkpoint_after_callbacks",
        returns: "void",
        params: &["i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_clear_timeout",
        returns: "void",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_closure_lend",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_closure_lend_once",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_closure_notify",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_closure_unlend",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_closure_unlend_once",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_closures_owed",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_coercing_object_to_string",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_collect_cycles",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_collection_epoch",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_command_line_argv",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_command_line_argv0",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_command_line_capture",
        returns: "void",
        params: &["i32", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_command_line_captured",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_command_line_exec_argv",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_concat",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_concat_into",
        returns: "ptr",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_console_write",
        returns: "void",
        params: &["ptr", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_count_release",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_counted_allocations",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_counted_fact_units",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_counted_peak_live",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_counted_releases",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_counted_retains",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_counted_typed_deaths",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_counting_reset",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_cstring_release",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_cstrings_release",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_cycle_candidates",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_buffer",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_byte_length",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_byte_offset",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_bigint64",
        returns: "i128",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_biguint64",
        returns: "i128",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_float32",
        returns: "double",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_float64",
        returns: "double",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_int16",
        returns: "double",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_int32",
        returns: "double",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_int8",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_uint16",
        returns: "double",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_uint32",
        returns: "double",
        params: &["ptr", "double", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_get_uint8",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_out_of_bounds",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_dataview_over",
        returns: "noalias ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_part",
        returns: "noalias ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_bigint64",
        returns: "void",
        params: &["ptr", "double", "i128", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_biguint64",
        returns: "void",
        params: &["ptr", "double", "i128", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_float32",
        returns: "void",
        params: &["ptr", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_float64",
        returns: "void",
        params: &["ptr", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_int16",
        returns: "void",
        params: &["ptr", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_int32",
        returns: "void",
        params: &["ptr", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_int8",
        returns: "void",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_uint16",
        returns: "void",
        params: &["ptr", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_uint32",
        returns: "void",
        params: &["ptr", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_dataview_set_uint8",
        returns: "void",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_date_new",
        returns: "noalias nonnull ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_date_value",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_decode_uri",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_delay",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_dictionary_fill_from_nsdictionary",
        returns: "void",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_dictionary_fill_strings_from_nsdictionary",
        returns: "void",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_encode_uri",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_enqueue_job",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_enqueue_microtask",
        returns: "void",
        params: &["ptr byval(%struct.NtsTask) align 8"],
        attributes: &[],
    },
    Signature {
        name: "nts_enqueue_tick",
        returns: "void",
        params: &["ptr byval(%struct.NtsTask) align 8"],
        attributes: &[],
    },
    Signature {
        name: "nts_enter",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_environment_create",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_environment_current",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_environment_destroy",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_environment_enter",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_environment_has_platform",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_environment_install_platform",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_environment_leave",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_environment_platform",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_function_name",
        returns: "ptr",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_function_to_string",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_gobject_boxed",
        returns: "ptr",
        params: &["ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_gobject_boxed_copy",
        returns: "ptr",
        params: &["ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_gobject_boxed_new",
        returns: "ptr",
        params: &["i64", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_gobject_is_boxed",
        returns: "zeroext i1",
        params: &["i32", "i64", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_gobject_made",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_gobject_state",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_handle_check",
        returns: "void",
        params: &["i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_handle_family_register",
        returns: "void",
        params: &["i32", "ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_has_pending_work",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_host_activate",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_host_checkpoint_end",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_host_install",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_host_loop",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_hresult_clear",
        returns: "void",
        params: &["i32", "ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_in_callback",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_index_fn",
        returns: "i32",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_inline_char_code_at_fn",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_inline_char_code_at_int_fn",
        returns: "double",
        params: &["ptr", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_inline_unit_fn",
        returns: "zeroext i16",
        params: &["ptr", "i32"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_array",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_bigint_view_kind",
        returns: "zeroext i1",
        params: &["i32", "i64", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_buffer",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_class",
        returns: "zeroext i1",
        params: &["i32", "i64", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_data_view",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_date",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_finite",
        returns: "zeroext i1",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_is_integer",
        returns: "zeroext i1",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_is_map",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_owner_thread",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_is_promise",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_regexp",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_safe_integer",
        returns: "zeroext i1",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_is_set",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_table",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_tagged_array",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_is_view_kind",
        returns: "zeroext i1",
        params: &["i32", "i64", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_json_first_escape",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_json_indent",
        returns: "ptr",
        params: &["ptr", "ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_json_key_index",
        returns: "double",
        params: &["ptr", "ptr", "double", "ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_json_mismatch",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr", "double", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_json_missing",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr", "double", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_json_number",
        returns: "double",
        params: &["ptr", "ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_json_quote",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_json_refused_key",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr", "double", "double", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_json_string",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_json_syntax_message",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_json_tape",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_key_index",
        returns: "i32",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_landing_detail",
        returns: "ptr",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_landing_pop",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_landing_push",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_landing_thrown",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_leave",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_literal_tree",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_live_bytes",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_live_count",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_map_clear",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_copy",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_delete",
        returns: "zeroext i1",
        params: &["ptr", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry",
        returns: "i64",
        params: &["ptr", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_get",
        returns: "{ i32, i64 }",
        params: &["ptr", "i64", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_get_f64",
        returns: "{ double, i8 }",
        params: &["ptr", "i64", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_get_substring",
        returns: "{ i32, i64 }",
        params: &["ptr", "i64", "ptr", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_get_substring_f64",
        returns: "{ double, i8 }",
        params: &["ptr", "i64", "ptr", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_set",
        returns: "ptr",
        params: &["ptr", "i64", "i32", "i64", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_set_f64",
        returns: "ptr",
        params: &["ptr", "i64", "i32", "i64", "double", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_set_substring",
        returns: "ptr",
        params: &["ptr", "i64", "ptr", "i64", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_set_substring_f64",
        returns: "ptr",
        params: &["ptr", "i64", "ptr", "i64", "double", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_entry_substring",
        returns: "i64",
        params: &["ptr", "ptr", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_extend",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_get",
        returns: "{ i32, i64 }",
        params: &["ptr", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_get_f64",
        returns: "{ double, i8 }",
        params: &["ptr", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_get_substring",
        returns: "{ i32, i64 }",
        params: &["ptr", "ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_get_substring_f64",
        returns: "{ double, i8 }",
        params: &["ptr", "ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_has",
        returns: "zeroext i1",
        params: &["ptr", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_has_substring",
        returns: "zeroext i1",
        params: &["ptr", "ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_key_at",
        returns: "{ i32, i64 }",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_keys_into",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_keys_str",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_new",
        returns: "noalias nonnull ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_new_f64",
        returns: "noalias nonnull ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_next",
        returns: "i32",
        params: &["ptr", "i32"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_map_set",
        returns: "ptr",
        params: &["ptr", "i32", "i64", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_set_f64",
        returns: "ptr",
        params: &["ptr", "i32", "i64", "double", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_value_at",
        returns: "{ i32, i64 }",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_map_value_at_f64",
        returns: "double",
        params: &["ptr", "i32"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_map_values_into",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_acos",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_asin",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_atan",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_atan2",
        returns: "double",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_cbrt",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_cos",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_cosh",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_exp",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_expm1",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_f16round",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_fround",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_hypot",
        returns: "double",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_imul",
        returns: "double",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_log",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_log10",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_log1p",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_log2",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_pow",
        returns: "double",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_sign",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_sin",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_sinh",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_tan",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_math_tanh",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_max_fn",
        returns: "double",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_min_fn",
        returns: "double",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_no_arm",
        returns: "void",
        params: &["ptr"],
        attributes: &["noreturn"],
    },
    Signature {
        name: "nts_no_arm_of",
        returns: "void",
        params: &["i32", "i64", "ptr"],
        attributes: &["noreturn"],
    },
    Signature {
        name: "nts_node_timer_arm",
        returns: "void",
        params: &["ptr", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_node_timer_disarm",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_node_timer_now",
        returns: "double",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_node_timer_refer",
        returns: "void",
        params: &["i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_nsarray_of_objects",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_nsarray_of_strings",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_nsdictionary_of_objects",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_nsdictionary_of_strings",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_nsset_of_objects",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_nsset_of_strings",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_nsstring_of",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_number_to_exponential",
        returns: "ptr",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_number_to_fixed",
        returns: "ptr",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_number_to_precision",
        returns: "ptr",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_number_to_string",
        returns: "ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_number_to_string_into",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_number_to_string_radix",
        returns: "ptr",
        params: &["double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_objc_adopt",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_objc_register_class",
        returns: "void",
        params: &["ptr", "ptr", "ptr", "i32", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_objc_state",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_object_new",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_object_new_in",
        returns: "noalias nonnull ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_object_reclaim",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_object_to_string",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_parse_float",
        returns: "double",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_parse_int",
        returns: "double",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_pending_begin",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_pending_count",
        returns: "i32",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_pending_end",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_permanent_count",
        returns: "i64",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_post_delayed",
        returns: "i64",
        params: &["ptr byval(%struct.NtsTask) align 8", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_post_from_any_thread",
        returns: "void",
        params: &["ptr byval(%struct.NtsTask) align 8"],
        attributes: &[],
    },
    Signature {
        name: "nts_post_task",
        returns: "void",
        params: &["ptr byval(%struct.NtsTask) align 8"],
        attributes: &[],
    },
    Signature {
        name: "nts_presence_clear_fn",
        returns: "void",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_presence_has_error_message",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_presence_has_fn",
        returns: "zeroext i1",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_presence_has_value",
        returns: "zeroext i1",
        params: &["i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_presence_init_fn",
        returns: "void",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_presence_set_error_message",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_presence_set_fn",
        returns: "void",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_primitive_equal",
        returns: "zeroext i1",
        params: &["i32", "i64", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_primitive_order",
        returns: "double",
        params: &["i32", "i64", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_process_start",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_program_start",
        returns: "void",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_adopt",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_all",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_boolean",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_claim",
        returns: "zeroext i1",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_fulfill_boolean",
        returns: "void",
        params: &["ptr", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_fulfill_number",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_fulfill_pointer",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_fulfill_reference",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_fulfill_tagged",
        returns: "void",
        params: &["ptr", "ptr", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_fulfill_value",
        returns: "void",
        params: &["ptr", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_fulfill_void",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_is_rejected",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_promise_join",
        returns: "i32",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_new",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_number",
        returns: "double",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_pair",
        returns: "i32",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_promise_pointer",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_race",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_reason",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_reference",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_reject",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_reject_error",
        returns: "void",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_reject_value",
        returns: "void",
        params: &["ptr", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_reject_with",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_resolve_value",
        returns: "void",
        params: &["ptr", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_state",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_promise_subscribe",
        returns: "void",
        params: &["ptr", "ptr byval(%struct.NtsTask) align 8"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_suspend",
        returns: "void",
        params: &["ptr", "ptr byval(%struct.NtsTask) align 8"],
        attributes: &[],
    },
    Signature {
        name: "nts_promise_value",
        returns: "{ i32, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_raise",
        returns: "void",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_raise_take",
        returns: "{ i32, i64 }",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_raising",
        returns: "i32",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_refused",
        returns: "void",
        params: &["ptr"],
        attributes: &["noreturn"],
    },
    Signature {
        name: "nts_refused_observed",
        returns: "void",
        params: &["ptr"],
        attributes: &["cold", "noreturn"],
    },
    Signature {
        name: "nts_regexp_advance_repeat",
        returns: "i32",
        params: &["ptr", "i32", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_backreference",
        returns: "i64",
        params: &["ptr", "i32", "ptr", "i32", "i32", "i32", "i32"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_regexp_backreference_folded",
        returns: "i64",
        params: &[
            "ptr", "i32", "ptr", "i32", "i32", "i32", "i32", "ptr", "i32",
        ],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_regexp_backtrack",
        returns: "i64",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_begin_repeat",
        returns: "void",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_capture",
        returns: "void",
        params: &["ptr", "i32", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_choice",
        returns: "void",
        params: &["ptr", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_clear_captures",
        returns: "void",
        params: &["ptr", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_find",
        returns: "i32",
        params: &["ptr", "i32", "i32", "i32", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_regexp_last_index",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_regexp_new",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_repeat",
        returns: "i32",
        params: &["ptr", "i32", "i32", "i32", "i64", "i32", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_set_last_index",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_regexp_test",
        returns: "zeroext i1",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_region_begin",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_region_cohort",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_region_detach",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_region_end_call",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_region_hold",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_region_keep",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_region_open",
        returns: "ptr",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_region_owns",
        returns: "zeroext i1",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_region_reset",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_region_suspend",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_register_holders",
        returns: "void",
        params: &["i32", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_release",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_release_foreign",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_release_inline_string",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_retain",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_round_fn",
        returns: "double",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_set_add",
        returns: "ptr",
        params: &["ptr", "i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_set_add_f64",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_set_delete_f64",
        returns: "zeroext i1",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_set_has_f64",
        returns: "zeroext i1",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_set_key_at_f64",
        returns: "double",
        params: &["ptr", "i32"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_set_new",
        returns: "noalias nonnull ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_set_new_f64",
        returns: "noalias nonnull ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_set_timeout",
        returns: "double",
        params: &["ptr", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_slot_or_grow_fn",
        returns: "i32",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_stack_check_or_exit",
        returns: "void",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_stack_exhausted",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_stderr_is_tty",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_stdout_is_tty",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_str_alloc",
        returns: "ptr",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_append",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_append_at",
        returns: "ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_append_char_at",
        returns: "ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_append_char_code",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_append_json_quoted",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_append_number",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_append_slice",
        returns: "ptr",
        params: &["ptr", "ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_at",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_at_into",
        returns: "ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_bigint_fragment",
        returns: "void",
        params: &["ptr", "i64", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_bool_fragment",
        returns: "void",
        params: &["ptr", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_char_at",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_char_at_into",
        returns: "ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_char_code_at_fn",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_char_code_at_int_fn",
        returns: "double",
        params: &["ptr", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_code_point_at",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_concat_alloc",
        returns: "noalias nonnull ptr",
        params: &["i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_at",
        returns: "ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_char_at",
        returns: "ptr",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_char_code",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_grown",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_json_quoted",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_number",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_slice",
        returns: "ptr",
        params: &["ptr", "ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_write_part",
        returns: "void",
        params: &["ptr", "i32", "ptr", "i32", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_concat_write_u32",
        returns: "void",
        params: &["ptr", "i32", "i32", "i32", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_ends_with",
        returns: "zeroext i1",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_ends_with_at",
        returns: "zeroext i1",
        params: &["ptr", "ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_includes",
        returns: "zeroext i1",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_includes_from",
        returns: "zeroext i1",
        params: &["ptr", "ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_index_of",
        returns: "double",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_index_of_from",
        returns: "double",
        params: &["ptr", "ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_is_well_formed",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_last_index_of",
        returns: "double",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_last_index_of_from",
        returns: "double",
        params: &["ptr", "ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_normalization_form",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_normalize",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_normalize_nfc",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_normalize_nfd",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_normalize_nfkc",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_normalize_nfkd",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_number_fragment",
        returns: "void",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_pad_end",
        returns: "ptr",
        params: &["ptr", "double", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_pad_start",
        returns: "ptr",
        params: &["ptr", "double", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_point_width",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_raw",
        returns: "ptr",
        params: &["i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_relative_at",
        returns: "noalias ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_repeat",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_replace",
        returns: "ptr",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_replace_all",
        returns: "ptr",
        params: &["ptr", "ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_scan_facts",
        returns: "i32",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_slice",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_slice_into",
        returns: "ptr",
        params: &["ptr", "ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_split",
        returns: "ptr",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_starts_with",
        returns: "zeroext i1",
        params: &["ptr", "ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_starts_with_at",
        returns: "zeroext i1",
        params: &["ptr", "ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_str_substring",
        returns: "ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_substring_general",
        returns: "ptr",
        params: &["ptr", "ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_substring_hash",
        returns: "i32",
        params: &["ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_substring_into_fn",
        returns: "ptr",
        params: &["ptr", "ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_substring_range",
        returns: "i64",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_to_locale_lower_case",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_to_locale_upper_case",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_to_lower_case",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_to_lower_case_changed",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_to_number",
        returns: "double",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_to_upper_case",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_to_upper_case_changed",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_to_well_formed",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_trim",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_trim_end",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_trim_start",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_str_u32_length",
        returns: "i32",
        params: &["i32", "i32", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_adopt_foreign",
        returns: "ptr",
        params: &["ptr"],
        attributes: &["cold"],
    },
    Signature {
        name: "nts_string_cmp",
        returns: "i32",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_cmp_storage",
        returns: "i32",
        params: &["ptr", "ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_eq",
        returns: "zeroext i1",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_eq_storage",
        returns: "zeroext i1",
        params: &["ptr", "ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_char_code",
        returns: "ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_char_code_into",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_code_point",
        returns: "ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_code_point_into",
        returns: "ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_cstring",
        returns: "noalias ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_required_cstring",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_required_view",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_utf8",
        returns: "ptr",
        params: &["ptr", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_from_view",
        returns: "noalias ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_of_nsstring",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_to_cstring",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_to_owned_cstring",
        returns: "noalias ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_to_utf16",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_truthy",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_string_unlend",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_string_view",
        returns: "{ ptr, i64 }",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_strings_from_cstrings",
        returns: "ptr",
        params: &["ptr", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_strings_to_cstrings",
        returns: "noalias ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_symbol_description",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_symbol_for",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_symbol_key_for",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_symbol_new",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_symbol_to_string",
        returns: "noalias nonnull ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_table_has_null_proto",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_table_membership",
        returns: "i32",
        params: &["i32", "i64", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_table_new",
        returns: "noalias nonnull ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_table_new_null_proto",
        returns: "noalias nonnull ptr",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_tag_name",
        returns: "ptr",
        params: &["i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_tag_of_reference",
        returns: "i32",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_task_run",
        returns: "void",
        params: &["ptr byval(%struct.NtsTask) align 8"],
        attributes: &[],
    },
    Signature {
        name: "nts_template_reflection",
        returns: "void",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_thrown_class",
        returns: "ptr",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_to_index",
        returns: "double",
        params: &["double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_to_int16_fn",
        returns: "signext i16",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_to_int32_fn",
        returns: "i32",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_to_int8_fn",
        returns: "signext i8",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_to_primitive",
        returns: "{ i32, i64 }",
        params: &["i32", "i64", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_to_uint16_fn",
        returns: "zeroext i16",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_to_uint32_fn",
        returns: "i32",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_to_uint8_clamped",
        returns: "zeroext i8",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_to_uint8_fn",
        returns: "zeroext i8",
        params: &["double"],
        attributes: &[],
    },
    Signature {
        name: "nts_uncaught",
        returns: "void",
        params: &["i32", "i64", "ptr"],
        attributes: &["noreturn"],
    },
    Signature {
        name: "nts_uncaught_reports_to_process",
        returns: "zeroext i1",
        params: &[],
        attributes: &[],
    },
    Signature {
        name: "nts_unit_fn",
        returns: "zeroext i16",
        params: &["ptr", "i32"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_units_at_fn",
        returns: "zeroext i16",
        params: &["ptr", "i32", "i32"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_units_char_code_at_fn",
        returns: "double",
        params: &["ptr", "i32", "i32", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_units_char_code_at_int_fn",
        returns: "double",
        params: &["ptr", "i32", "i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_utf16_release",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_eq_boolean_fn",
        returns: "zeroext i1",
        params: &["i32", "i64", "i1 zeroext"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_value_eq_number_fn",
        returns: "zeroext i1",
        params: &["i32", "i64", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_value_eq_reference",
        returns: "zeroext i1",
        params: &["i32", "i64", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_eq_string",
        returns: "zeroext i1",
        params: &["i32", "i64", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_inspect",
        returns: "ptr",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_is_view",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_value_number_or",
        returns: "double",
        params: &["i32", "i64", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_value_release",
        returns: "void",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_retain",
        returns: "void",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_strict_eq",
        returns: "zeroext i1",
        params: &["i32", "i64", "i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_to_implicit_string",
        returns: "ptr",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_to_number",
        returns: "double",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_to_number_explicit",
        returns: "double",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_value_to_string",
        returns: "ptr",
        params: &["i32", "i64"],
        attributes: &[],
    },
    Signature {
        name: "nts_value_truthy_fn",
        returns: "zeroext i1",
        params: &["i32", "i64"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_view_buffer",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_byte_length",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_view_byte_offset",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_view_bytes",
        returns: "ptr",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_view_check_fn",
        returns: "i32",
        params: &["ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_copy_within",
        returns: "void",
        params: &["ptr", "double", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_fill",
        returns: "void",
        params: &["ptr", "double", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_from_bytes",
        returns: "noalias ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_from_elements",
        returns: "noalias ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_get",
        returns: "double",
        params: &["ptr", "double"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_view_index_fn",
        returns: "i32",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_join_bounded",
        returns: "ptr",
        params: &["ptr", "ptr", "i32"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_lend_bytes",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_length",
        returns: "double",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_view_like",
        returns: "noalias ptr",
        params: &["ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_make_instance",
        returns: "void",
        params: &["ptr", "ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_new",
        returns: "noalias ptr",
        params: &["ptr", "double", "double", "double", "i1 zeroext"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_out_of_bounds",
        returns: "zeroext i1",
        params: &["ptr"],
        attributes: &["nounwind", "willreturn", "memory(read)"],
    },
    Signature {
        name: "nts_view_put",
        returns: "void",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_set",
        returns: "void",
        params: &["ptr", "ptr", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_slice",
        returns: "noalias ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_sort",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_subarray",
        returns: "noalias ptr",
        params: &["ptr", "double", "double"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_to_string",
        returns: "ptr",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_view_unlend",
        returns: "void",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_write_stderr",
        returns: "double",
        params: &["ptr"],
        attributes: &[],
    },
    Signature {
        name: "nts_write_stdout",
        returns: "double",
        params: &["ptr"],
        attributes: &[],
    },
];

/// The signature of a runtime function, if the runtime declares one.
///
/// System V's, which is also the one this backend's call sites are written
/// against: an erased argument is its two scalars there. [`signature_on`] is
/// the declaration a given platform links against.
#[must_use]
pub fn signature(name: &str) -> Option<&'static Signature> {
    signature_on(name, crate::Platform::SYSV_X86_64)
}

const TABLES: [&[Signature]; 5] = [
    SIGNATURES,
    super::signatures_win64::SIGNATURES_WIN64,
    super::signatures_arm64::SIGNATURES_ARM64,
    super::signatures_arm64_linux::SIGNATURES_ARM64_LINUX,
    super::signatures_arm64_windows::SIGNATURES_ARM64_WINDOWS,
];

fn table_index(platform: crate::Platform) -> usize {
    use crate::target_abi::RuntimeAbi;
    match RuntimeAbi::of(platform) {
        RuntimeAbi::SysVX86_64 => 0,
        RuntimeAbi::WindowsX86_64 => 1,
        RuntimeAbi::AppleArm64 => 2,
        RuntimeAbi::LinuxArm64 => 3,
        RuntimeAbi::WindowsArm64 => 4,
    }
}

/// The signature of a runtime function as `platform`'s C compiler declares it.
/// Each target's index is built once; call emission never scans the tables.
#[must_use]
pub fn signature_on(name: &str, platform: crate::Platform) -> Option<&'static Signature> {
    type Index = std::collections::HashMap<&'static str, &'static Signature>;
    static INDICES: [std::sync::OnceLock<Index>; TABLES.len()] =
        [const { std::sync::OnceLock::new() }; TABLES.len()];
    let at = table_index(platform);
    INDICES[at]
        .get_or_init(|| TABLES[at].iter().map(|known| (known.name, known)).collect())
        .get(name)
        .copied()
}

/// The table clang generated for `platform`: its data model, its arch, and on
/// arm64 whether it is Apple's, whose convention widens what AAPCS64 does not.
#[must_use]
pub fn table(platform: crate::Platform) -> &'static [Signature] {
    TABLES[table_index(platform)]
}

#[cfg(test)]
mod tests {
    use super::SIGNATURES;

    #[test]
    fn each_target_index_retains_every_declared_signature() {
        for platform in [
            crate::Platform::SYSV_X86_64,
            crate::Platform::WIN64_X86_64,
            crate::Platform::APPLE_ARM64,
            crate::Platform::LINUX_ARM64,
            crate::Platform::WINDOWS_ARM64,
        ] {
            for expected in super::table(platform) {
                let found =
                    super::signature_on(expected.name, platform).expect("indexed declaration");
                assert_eq!(found.name, expected.name);
                assert_eq!(found.returns, expected.returns);
                assert_eq!(found.params, expected.params);
                assert_eq!(found.attributes, expected.attributes);
            }
            assert!(super::signature_on("not_a_declared_helper", platform).is_none());
        }
    }

    /// A tail is only ever the last parameter, so `fixed` and `variadic` are
    /// the whole reading of a parameter list, for every table a call checks.
    #[test]
    fn a_variadic_tail_is_only_ever_the_last_parameter() {
        let mut variadic = 0;
        for known in super::TABLES
            .iter()
            .flat_map(|table| table.iter())
            .chain(crate::gobject::SUPPORT_SIGNATURES)
        {
            assert!(
                !known.fixed().contains(&super::VARIADIC_TAIL),
                "`{}` spells `...` before its last parameter",
                known.name
            );
            assert_eq!(
                known.fixed().len() + usize::from(known.variadic()),
                known.params.len()
            );
            variadic += usize::from(known.variadic());
        }
        assert!(variadic > 0, "the control row exercises the tail");
    }

    #[test]
    fn nonreturning_uncaught_still_has_an_exceptional_outcome() {
        assert!(nts_core::hir::runtime::has_exceptional_outcome(
            "nts_uncaught"
        ));
        for table in [
            SIGNATURES,
            super::super::signatures_win64::SIGNATURES_WIN64,
            super::super::signatures_arm64::SIGNATURES_ARM64,
            super::super::signatures_arm64_linux::SIGNATURES_ARM64_LINUX,
            super::super::signatures_arm64_windows::SIGNATURES_ARM64_WINDOWS,
        ] {
            let signature = table
                .iter()
                .find(|entry| entry.name == "nts_uncaught")
                .expect("uncaught ABI");
            assert!(signature.attributes.contains(&"noreturn"));
        }
    }

    #[test]
    fn every_native_helper_signature_has_a_shared_raising_contract() {
        for table in [
            SIGNATURES,
            super::super::signatures_win64::SIGNATURES_WIN64,
            super::super::signatures_arm64::SIGNATURES_ARM64,
            super::super::signatures_arm64_linux::SIGNATURES_ARM64_LINUX,
            super::super::signatures_arm64_windows::SIGNATURES_ARM64_WINDOWS,
        ] {
            for signature in table {
                if signature.name.starts_with("nts_") {
                    assert!(
                        nts_core::hir::runtime::raising(signature.name).is_some(),
                        "{} has no shared raising contract",
                        signature.name,
                    );
                }
            }
        }
    }

    /// Generated rows keep a deterministic order independently of the lookup
    /// index, so regeneration cannot hide a misplaced or duplicated helper.
    #[test]
    fn every_generated_table_has_a_deterministic_unique_order() {
        for table in super::TABLES {
            for pair in table.windows(2) {
                assert!(
                    pair[0].name < pair[1].name,
                    "signatures out of order: `{}` must come after `{}`",
                    pair[0].name,
                    pair[1].name
                );
            }
        }
    }
}
