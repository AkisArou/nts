//! The build script's guards, run on synthetic UCD data: the vendored files
//! pass every guard, so a guard is only seen to fail here.

#[path = "../build/ucd_text.rs"]
mod ucd_text;

#[allow(
    dead_code,
    reason = "the build script emits the model; these tests exercise its guards"
)]
#[path = "../build/normalization.rs"]
mod normalization;

use std::collections::BTreeMap;

use normalization::{MAX_COMPATIBILITY_CODE_POINTS, Ucd, compatibility_pool};
use ucd_text::{parse_cp, parse_mapping};

/// A code point whose compatibility mapping is two code points, each of
/// which maps on: `head` and `tail` letters once fully expanded.
fn recursive(head: usize, tail: usize) -> Ucd {
    let mut compatibility = BTreeMap::new();
    compatibility.insert(0xE000, vec![0xE001, 0xE002]);
    compatibility.insert(0xE001, vec![u32::from('a'); head]);
    compatibility.insert(0xE002, vec![u32::from('b'); tail]);
    Ucd {
        ccc: BTreeMap::new(),
        canonical: BTreeMap::new(),
        compatibility,
    }
}

#[test]
fn a_recursive_expansion_at_the_bound_builds() {
    assert_eq!(MAX_COMPATIBILITY_CODE_POINTS, 18);
    let (_, values, units) = compatibility_pool(&recursive(10, 8));
    assert!(values.contains_key(&0xE000));
    assert_eq!(units, 18);
}

/// Nineteen one-unit code points are well inside 36 UTF-16 units: the
/// bound is on code points, after recursion, not on units or on the
/// mapping as UnicodeData.txt lists it.
#[test]
#[should_panic(
    expected = "the full compatibility decomposition of U+E000 is 19 code points; the runtime is \
                built for at most 18"
)]
fn a_recursive_expansion_past_the_bound_fails_the_build() {
    let _ = compatibility_pool(&recursive(10, 9));
}
