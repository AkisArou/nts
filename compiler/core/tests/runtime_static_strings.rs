//! How many static strings the runtime owns, which is one fact in two
//! languages.
//!
//! `hir::layout::RUNTIME_STATIC_STRINGS` is where both emitters start a
//! program's literals in the static-string hash table, and
//! `NTS_RUNTIME_STATIC_STRINGS` is how many of the table's first words the
//! runtime's own static strings index. The C backend also asserts the two
//! equal in every program it emits; the LLVM backend has no such assertion,
//! so this is what holds it. Apart, a literal shares a word with one of the
//! runtime's one-unit strings and reads that string's hash as its own.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use nts_core::hir::layout;

#[test]
fn the_emitters_and_the_runtime_agree_on_the_runtime_static_strings() {
    let header = crate::repo_input::file("runtime/c/nts_runtime.h");
    let text = std::fs::read_to_string(header).expect("runtime/c/nts_runtime.h is checked in");
    let line = text
        .lines()
        .find(|line| line.starts_with("#define NTS_RUNTIME_STATIC_STRINGS "))
        .expect("the header defines `NTS_RUNTIME_STATIC_STRINGS`");
    let theirs: u32 = line
        .split_whitespace()
        .nth(2)
        .and_then(|value| value.trim_end_matches('u').parse().ok())
        .unwrap_or_else(|| panic!("`{line}` does not end in a number"));
    assert_eq!(
        theirs,
        layout::RUNTIME_STATIC_STRINGS,
        "the runtime owns {theirs} static-string hash words and the emitters \
         start literals at {}",
        layout::RUNTIME_STATIC_STRINGS
    );
}
