//! Which typed-array kinds own their buffers (`hir::views`). One case per way a

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, builtin::ElementKind};
use nts_frontend_ts::Frontend;

#[test]
fn a_kind_is_owned_until_something_reaches_its_bytes() {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs/owned-view-kinds/tsconfig.json")
        .canonicalize_utf8()
        .expect("the program is checked in");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    let program = hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("valid HIR")
    .program;
    let owned = hir::views::owned_view_kinds(&program);
    // Allocated by its constructor, read through a `subarray` window, and
    // handed to a parameter of its own type.
    assert!(owned.contains(&ElementKind::Float64), "{owned:?}");
    // Over an ArrayBuffer nothing else touches.
    assert!(owned.contains(&ElementKind::Int32), "{owned:?}");
    // `.buffer` read.
    assert!(!owned.contains(&ElementKind::Uint16), "{owned:?}");
    // Two kinds over one buffer.
    assert!(!owned.contains(&ElementKind::Float32), "{owned:?}");
    assert!(!owned.contains(&ElementKind::Uint8), "{owned:?}");
    // Erased.
    assert!(!owned.contains(&ElementKind::Uint32), "{owned:?}");
    // Passed where an ArrayBufferView is wanted.
    assert!(!owned.contains(&ElementKind::Int8), "{owned:?}");
}
