//! A method read selects the declaration's callable. Its body takes the
//! invocation's receiver and checks presence where the source uses it.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, Callee, ClassTest, HirType, ManagedType, OpKind};
use nts_frontend_ts::Frontend;

fn lowered() -> hir::lower::Lowered {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs/method-value-this/tsconfig.json")
        .canonicalize_utf8()
        .expect("the method-value-this program is checked in");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    hir::lower::lower(&snapshot)
}

/// The body taking the call's `this` of the method value that calls `method`.
fn wrapper_calling<'a>(program: &'a hir::Program, method: &str) -> &'a hir::Func {
    let entry = format!("@methodValue:{method}");
    program
        .funcs
        .iter()
        .filter(|func| func.name.ends_with("#call_this"))
        .find(|func| {
            func.values.iter().any(|op| match &op.kind {
                OpKind::Call {
                    callee: Callee::Direct(name),
                    ..
                } => name == &entry,
                _ => false,
            })
        })
        .unwrap_or_else(|| panic!("a method value calling `{method}` takes its `this`"))
}

#[test]
fn method_reads_select_a_callable_without_capturing_the_receiver() {
    let lowered = lowered();
    let program = &lowered.program;

    for method in ["Plain#get", "Base#area", "Derived#area"] {
        let wrapper = wrapper_calling(program, method);
        let HirType::Managed(ManagedType::Object(closure)) = wrapper.params[0].ty else {
            panic!("`{method}` has a callable object");
        };
        assert!(
            program
                .layouts
                .iter()
                .any(|layout| { layout.types.contains(&closure) && layout.fields.is_empty() }),
            "`{method}`'s callable has no captured receiver"
        );
        assert!(
            wrapper
                .values
                .iter()
                .any(|op| matches!(op.kind, OpKind::TagOf { .. }))
                && wrapper
                    .values
                    .iter()
                    .any(|op| matches!(op.kind, OpKind::ConstNull)),
            "`{method}`'s callable handles an undefined invocation receiver"
        );
    }

    let overridden = program
        .funcs
        .iter()
        .find(|func| func.name == "overridden")
        .unwrap();
    assert!(
        overridden.values.iter().any(|op| matches!(
            op.kind,
            OpKind::InstanceOf {
                test: ClassTest::Class,
                ..
            }
        )) && overridden
            .values
            .iter()
            .filter(|op| matches!(op.kind, OpKind::ClosureStatic))
            .count()
            == 2,
        "the read selects the base or override callable using the object's class"
    );
}
