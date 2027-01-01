//! What a receiving class costs: a body for each class that answers
//! differently, a slot for each field written through a subclass, and nothing
//! for any other static.
//!
//! The programs run against node in `tests/programs`. A compiler that made
//! every copy and every slot would agree there as well, so this counts them.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir;

fn lowered(name: &str) -> hir::lower::Lowered {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(name)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{name} is checked in"));
    let snapshot = nts_frontend_ts::Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    hir::lower::lower(&snapshot)
}

/// The bodies made for a class that inherits them, a throwing body's second
/// form left out.
fn copies(lowered: &hir::lower::Lowered) -> Vec<&str> {
    let mut names: Vec<_> = lowered
        .program
        .funcs
        .iter()
        .map(|func| func.name.as_str())
        .filter(|name| {
            name.split_once('@')
                .is_some_and(|(member, _)| member.contains('.'))
                && !name.contains('$')
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The fields a class has of its own only once they are written.
fn late_slots(lowered: &hir::lower::Lowered) -> usize {
    lowered
        .program
        .globals
        .iter()
        .filter(|global| global.name.contains("#own"))
        .count()
}

#[test]
fn a_class_has_its_own_body_where_it_answers_differently() {
    let lowered = lowered("an-inherited-static-method-runs-with-its-subclass");
    let copies = copies(&lowered);
    for class in ["Derived", "Leaf"] {
        assert!(
            copies.contains(&format!("{class}.read@Base").as_str()),
            "{class} reads `Derived.value`: {copies:?}"
        );
    }
    assert!(
        copies.iter().all(|name| !name.starts_with("Plain.")),
        "`Plain` inherits everything, so `Base`'s bodies answer for it: {copies:?}"
    );
    assert_eq!(late_slots(&lowered), 0, "nothing writes a static there");
}

#[test]
fn a_method_called_through_its_own_class_has_one_body() {
    let lowered = lowered("an-inherited-static-method-runs-with-its-subclass-control");
    assert_eq!(copies(&lowered), Vec::<&str>::new());
    assert_eq!(late_slots(&lowered), 0);
}

#[test]
fn a_field_written_through_a_subclass_has_a_slot_there() {
    let lowered = lowered("a-static-field-written-through-a-subclass-is-its-own");
    // `count` and `total` in `Clicks` and in `Doubles`, `size` in `Page`, in
    // `Wide` and in `Early`, which reads the base's before its own definition,
    // and `scale` in `High`.
    assert_eq!(late_slots(&lowered), 8);
}
