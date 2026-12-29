//! How each kind of object prints (`hir::Program::printed`): the one table
//! every backend reads, `runtime/c` and LLVM off a descriptor's `to_string`
//! and the JVM through a generated `nts$print`. The examples check the text
//! against node; this checks the decision, including the one an example
//! cannot -- a function's text, which differs from node's on purpose.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, Printed};
use nts_frontend_ts::Frontend;

fn lowered() -> hir::lower::Lowered {
    lower_project("tests/programs/printed/tsconfig.json")
}

fn lower_project(project: &str) -> hir::lower::Lowered {
    hir::lower::lower(&project_snapshot(project))
}

fn project_snapshot(project: &str) -> nts_semantic_schema::SemanticSnapshot {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(project)
        .canonicalize_utf8()
        .expect("the printed program is checked in");
    Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed")
}

fn calls(func: &hir::Func, helper: &str) -> usize {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter(|id| {
            matches!(&func.values[id.0 as usize].kind,
            hir::OpKind::Call { callee: hir::Callee::External(name), .. } if name == helper)
        })
        .count()
}

#[test]
fn a_printer_callback_raises_even_without_a_source_try() {
    let lowered = lower_project("tests/programs/printed-raises-no-try/tsconfig.json");
    // AggregateError's library signature mentions abstract iterator methods;
    // those have no program implementation. Every source callable must compile.
    assert!(
        lowered.program.refused_bodies().next().is_none(),
        "{:?}",
        lowered.program.uncompiled
    );
    let program = &lowered.program;
    assert_eq!(
        printed(program, "Printer"),
        &Printed::By("Printer#toString@raises".to_owned())
    );
    let selected = program
        .funcs
        .iter()
        .find(|func| func.name == "Printer#toString@raises")
        .expect("the descriptor's raising callback is a real Func");
    assert!(calls(selected, "nts_raise") > 0);
    for name in ["converted", "errorMessage", "aggregateMessage"] {
        let ordinary = program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .expect("ordinary exported conversion");
        assert_eq!(calls(ordinary, "nts_raising"), 1, "{name}");
        assert_eq!(calls(ordinary, "nts_raise_take"), 1, "{name}");
        // The printer's raise, and its text past the string limit, which an
        // error's printer would answer as the refused string: each throws.
        assert_eq!(
            calls(ordinary, "nts_uncaught"),
            2,
            "{name}: an ordinary caller must throw, never return the null placeholder"
        );
    }
    assert!(
        hir::verify::verify(program).is_ok(),
        "{:?}",
        hir::verify::verify(program)
    );
}

#[test]
fn primitive_and_nonthrowing_printers_add_no_pending_flag_test() {
    let lowered = lower_project("tests/programs/printed-raises-no-try/tsconfig.json");
    for name in ["primitive", "primitiveErased", "quiet"] {
        let func = lowered
            .program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .expect(name);
        assert_eq!(calls(func, "nts_raising"), 0, "{name}");
        assert_eq!(calls(func, "nts_raise_take"), 0, "{name}");
    }
    assert_eq!(
        printed(&lowered.program, "Quiet"),
        &Printed::By("Quiet#toString".to_owned())
    );
}

#[test]
fn an_unavailable_raising_printer_keeps_the_runtime_stop() {
    let lowered = lower_project("tests/programs/printed-raises-entries/tsconfig.json");
    assert!(
        lowered
            .program
            .uncompiled
            .iter()
            .map(|entry| (&entry.name, &entry.reason))
            .any(|(_, reason)| { reason.contains("a function returning the type parameter `T`") }),
        "{:?}",
        lowered.program.uncompiled
    );
    assert_eq!(printed(&lowered.program, "Unavailable"), &Printed::Refused);
    assert!(
        lowered
            .program
            .funcs
            .iter()
            .any(|func| func.name == "unavailable"),
        "the absent callback stops at run time, without a conversion refusal"
    );
    assert!(
        lowered
            .program
            .funcs
            .iter()
            .any(|func| func.name == "control")
    );
}

#[test]
fn a_refused_printer_keeps_unrelated_conversions() {
    let lowered = lower_project(
        "../../tests/programs/a-refused-printer-keeps-unrelated-conversions/tsconfig.json",
    );
    for name in [
        "text",
        "primitive",
        "primitiveControl",
        "quiet",
        "quietControl",
    ] {
        assert!(
            lowered.program.funcs.iter().any(|func| func.name == name),
            "{name}: {:?}",
            lowered.program.uncompiled
        );
    }
}

#[test]
fn settled_printer_checks_follow_the_parameter_entry_split() {
    let snapshot = project_snapshot("tests/programs/printed-raises-entries/tsconfig.json");
    let lowered = hir::lower::lower(&snapshot);
    let entries: Vec<_> = lowered
        .program
        .funcs
        .iter()
        .filter(|func| func.name.starts_with("initialized"))
        .collect();
    assert!(entries.iter().any(|func| func.name.contains("@bindings")));
    for func in entries {
        assert_eq!(calls(func, "nts_raising"), 0, "{}", func.name);
    }
    // The manufactured missing generic callee and the split's empty prefix
    // blocks are settled by preparation before verification.
    let prepared = hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("the settled program verifies");
    assert!(hir::verify::verify(&prepared.program).is_ok());
}

#[test]
fn a_printer_failure_arm_does_not_rebind_its_success_continuation() {
    let lowered = lower_project(
        "../../tests/programs/a-printer-failure-arm-keeps-success-bindings/tsconfig.json",
    );
    assert!(
        lowered.program.uncompiled.is_empty(),
        "{:?}",
        lowered.program.uncompiled
    );
    assert!(
        hir::verify::verify(&lowered.program).is_ok(),
        "{:?}",
        hir::verify::verify(&lowered.program)
    );
}

/// The answer for the layout named `name`.
fn printed<'p>(program: &'p hir::Program, name: &str) -> &'p Printed {
    program
        .printed
        .get(name)
        .unwrap_or_else(|| panic!("`{name}` has an answer: {:?}", program.printed))
}

#[test]
fn every_kind_of_object_prints_as_its_type_says() {
    let lowered = lowered();
    let program = &lowered.program;
    assert_eq!(printed(program, "Plain"), &Printed::Object);
    assert_eq!(
        printed(program, "Labelled"),
        &Printed::By("Labelled#toString".to_owned())
    );
    // The `Error` rule, written by the compiler for each error layout over
    // that layout's own fields: `Error`, `TypeError` and the rest can be
    // layouts with no base relation, so no one function can take them all.
    assert_eq!(
        printed(program, "Failure"),
        &Printed::By("Failure@toString".to_owned())
    );
    let failure = program
        .layouts
        .iter()
        .find(|layout| layout.name == "Failure")
        .and_then(|layout| layout.types.first().copied())
        .expect("Failure is laid out");
    let rule = program
        .funcs
        .iter()
        .find(|func| func.name == "Failure@toString")
        .expect("the rule a descriptor names is a function of the program");
    assert_eq!(
        rule.params.first().map(|param| &param.ty),
        Some(&hir::HirType::Managed(hir::ManagedType::Object(failure))),
        "and takes that layout, not a base it may not have"
    );
    // A closure: a function's text, which node would give as its source.
    let closures: Vec<&Printed> = program
        .layouts
        .iter()
        .filter(|layout| layout.types.iter().any(|ty| hir::is_closure_type(*ty)))
        .map(|layout| printed(program, &layout.name))
        .collect();
    assert!(!closures.is_empty(), "the program converts a closure");
    assert!(closures.iter().all(|answer| **answer == Printed::Function));
    // Refused by name: a tuple, and a literal whose own `toString` is a member
    // the runtime cannot name through a descriptor.
    let answers = |which: &dyn Fn(&hir::Layout) -> bool| -> Vec<&Printed> {
        program
            .layouts
            .iter()
            .filter(|layout| which(layout))
            .map(|layout| printed(program, &layout.name))
            .collect()
    };
    let tuples = answers(&|layout| hir::is_tuple_layout_name(&layout.name));
    let own = answers(&|layout| {
        layout
            .fields
            .iter()
            .any(|field| field.name == "toString".into())
    });
    for (what, found) in [("tuple", tuples), ("own toString member", own)] {
        assert!(!found.is_empty(), "the program converts a {what}");
        assert!(
            found.iter().all(|answer| **answer == Printed::Refused),
            "a {what} refuses: {found:?}"
        );
    }
}

/// Where the type settles how an object prints, the conversion is its direct
/// form (`printed::devirtualize`): a constant, a call of the one `toString`,
/// a typed join -- and never the runtime's descriptor dispatch, which every
/// answer would survive, so only this says the pass ran.
#[test]
fn a_conversion_the_type_settles_is_direct() {
    let lowered = lowered();
    let typed = lowered
        .program
        .funcs
        .iter()
        .find(|func| func.name == "typed")
        .expect("`typed` is lowered");
    let calls: Vec<String> = typed
        .values
        .iter()
        .filter_map(|op| match &op.kind {
            hir::OpKind::Call {
                callee: hir::Callee::Direct(name) | hir::Callee::External(name),
                ..
            } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let constant = typed
        .values
        .iter()
        .any(|op| matches!(&op.kind, hir::OpKind::ConstString(text) if text == "[object Object]"));
    assert!(
        constant,
        "a class with no `toString` is a constant: {calls:?}"
    );
    for direct in [
        "Labelled#toString",
        "Failure@toString",
        "nts_array_join_num_bounded",
        "nts_array_join_str_bounded",
    ] {
        assert!(
            calls.iter().any(|call| call == direct),
            "`{direct}` is called directly: {calls:?}"
        );
    }
    assert!(
        !calls.iter().any(|call| call == "nts_value_to_string"),
        "and nothing goes through the runtime: {calls:?}"
    );
}

/// A value that may be null is the runtime's to print, and one that a test has
/// settled is not: the checker's own narrowing, or a test the lowering made of
/// a value whose type still says `null`, as `normalize` does of its form.
#[test]
fn a_conversion_is_direct_where_a_test_has_settled_the_absence() {
    let through_the_runtime = |project: &str, name: &str| {
        let lowered = lower_project(&format!("../../tests/programs/{project}/tsconfig.json"));
        let func = lowered.program.funcs.iter().find(|func| func.name == name);
        calls(func.expect(name), "nts_value_to_string")
    };
    let absent = "an-array-or-null-written-as-text";
    assert!(through_the_runtime(absent, "strings") > 0);
    for (project, name) in [(absent, "tested"), ("normalize-absent-forms", "byNullable")] {
        assert_eq!(through_the_runtime(project, name), 0, "{name}");
    }
}
