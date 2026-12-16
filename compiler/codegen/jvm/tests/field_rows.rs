#![allow(clippy::unwrap_used, clippy::expect_used)]
use camino::Utf8Path;
use nts_frontend_ts::Frontend;

use crate::common;

#[test]
fn accessor_rows_preserve_record_inheritance_and_real_methods_still_block_it() {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/field-rows/tsconfig.json");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    let mut program = common::prepare(&snapshot).expect("valid HIR").program;
    let child = program
        .layouts
        .iter()
        .position(|layout| layout.name == "Child")
        .expect("Child");
    let parent = program
        .record_parents
        .iter()
        .find_map(|(ty, base)| program.layouts[child].types.contains(ty).then_some(*base))
        .expect("declared record parent");
    let parent = program
        .layouts
        .iter()
        .position(|layout| layout.types.contains(&parent))
        .unwrap();
    assert!(!program.layouts[child].methods.is_empty());
    assert_eq!(
        nts_codegen_jvm::hierarchy::jvm_base(
            &nts_codegen_jvm::JvmProgram::new(&program),
            &program.layouts[child]
        ),
        Some(parent)
    );
    let emitted = nts_codegen_jvm::emit(&program);
    assert!(
        !emitted.diagnostics.iter().any(|d| d.code == "NTS4009"),
        "{:?}",
        emitted.diagnostics
    );
    assert!(
        !emitted
            .diagnostics
            .iter()
            .any(|d| d.message.contains("distinct dispatch bodies")),
        "Native field families must not manufacture JVM dispatch conflicts: {:?}",
        emitted.diagnostics
    );
    // A fresh slot past every row, which no interface field family reads.
    let span = program
        .layouts
        .iter()
        .map(nts_core::hir::Layout::raw_method_span)
        .max()
        .unwrap_or(0);
    let at = (u32::try_from(span).unwrap()..=u32::MAX)
        .find(|slot| !program.interface_access.contains_selector(*slot))
        .unwrap();
    program.layouts[child]
        .methods
        .insert(at, "real_method".to_owned());
    assert_eq!(
        nts_codegen_jvm::hierarchy::jvm_base(
            &nts_codegen_jvm::JvmProgram::new(&program),
            &program.layouts[child]
        ),
        None
    );
}
