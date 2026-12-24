//! What survives a walk from the exports.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir;
use nts_diagnostics::{Location, SourceId, Span};
use nts_frontend_ts::Frontend;
use nts_semantic_schema::{Origin, TypeId};
use rustc_hash::FxHashMap;

fn prepared(fixture: &str) -> hir::Prepared {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(fixture)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{fixture} is checked in"));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("prepared HIR should verify")
}

#[test]
fn a_function_no_export_reaches_is_dropped() {
    let prepared = prepared("interprocedural");
    let names: Vec<&str> = prepared
        .program
        .funcs
        .iter()
        .map(|func| func.name.as_str())
        .collect();

    // Reachable: `pipeline` and `exposed` are exported, and they call these.
    for kept in ["pipeline", "exposed", "clamp", "twice"] {
        assert!(names.contains(&kept), "{kept} should survive: {names:?}");
    }

    // `neverCalled` is called only by `onlyCalledByTheUnreachable`, which
    // nothing calls at all. Reachability is from the exports, not from "is
    // called by something" — otherwise a cycle of dead functions keeps itself
    // alive.
    for dropped in ["neverCalled", "onlyCalledByTheUnreachable"] {
        assert!(!names.contains(&dropped), "{dropped} should be dropped");
    }
    assert_eq!(prepared.pruned, 2);
}

#[test]
fn pruning_happens_before_the_analysis_pays_for_it() {
    let prepared = prepared("interprocedural");
    // The point is not only a smaller output. Everything that survives is
    // analyzed interprocedurally, specialized, proven and emitted -- so a
    // function nothing can call must be gone before any of that, not after.
    // A dropped function contributes no bounds checks either way, so the
    // observable claim is simply that it is not in the program the later passes
    // were handed.
    assert!(
        prepared
            .program
            .funcs
            .iter()
            .all(|func| func.name != "neverCalled"),
        "the analysis should never have seen it",
    );
}

fn prune_methods(source: &str) -> hir::Program {
    let root = crate::scratch::ScratchDir::in_target("method-reachability");
    std::fs::write(root.join("main.ts"), source).unwrap();
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    let snapshot = Frontend::new(config.parent().unwrap())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let mut program = hir::lower::lower(&snapshot).program;
    hir::reachable::prune(&mut program, hir::reachable::Roots::EveryExport);
    program
}

const VIRTUAL_METHODS: &str = r"
    function baseAnswer(n: number): number { return n % 17 + 100; }
    class Shape { area(n: number): number { return baseAnswer(n); } }
    class Square extends Shape { override area(n: number): number { return n + 10; } }
    class Circle extends Shape { override area(n: number): number { return n - 10; } }
    function pick(n: number): Shape { return n > 0 ? new Square() : new Circle(); }
    export function area(n: number): number { return pick(n).area(n); }
";

#[test]
fn a_virtual_declaration_keeps_its_signature_without_its_callees() {
    let program = prune_methods(VIRTUAL_METHODS);
    let declaration = program
        .funcs
        .iter()
        .find(|func| func.name == "Shape#area")
        .unwrap();
    assert!(program.is_signature_only(&declaration.name));
    assert_eq!(declaration.params.len(), 2);
    assert_eq!(declaration.values.len(), declaration.params.len());
    assert!(matches!(
        declaration.blocks[0].terminator,
        hir::Terminator::Unreachable
    ));
    assert!(program.funcs.iter().all(|func| func.name != "baseAnswer"));
    assert!(program.native_funcs().all(|func| func.name != "Shape#area"));
}

#[test]
fn an_allocated_row_keeps_the_body_of_its_virtual_declaration() {
    let source = VIRTUAL_METHODS.replace("new Square()", "new Shape()");
    let program = prune_methods(&source);
    assert!(program.native_funcs().any(|func| func.name == "Shape#area"));
    assert!(program.funcs.iter().any(|func| func.name == "baseAnswer"));
}

#[test]
fn an_extracted_method_keeps_its_body() {
    let program = prune_methods(
        r"
        function baseAnswer(n: number): number { return n % 17 + 100; }
        class Shape { area(n: number): number { return baseAnswer(n); } }
        class Square extends Shape { override area(n: number): number { return n + 10; } }
        export function extract(): (n: number) => number { return new Shape().area; }
    ",
    );
    assert!(program.native_funcs().any(|func| func.name == "Shape#area"));
    assert!(program.funcs.iter().any(|func| func.name == "baseAnswer"));
}

#[test]
fn a_super_call_keeps_the_body_of_a_virtual_declaration() {
    let source = VIRTUAL_METHODS.replace("return n + 10;", "return super.area(n) + 10;");
    let program = prune_methods(&source);
    assert!(program.native_funcs().any(|func| func.name == "Shape#area"));
    assert!(program.funcs.iter().any(|func| func.name == "baseAnswer"));
}

fn callback_layout(name: &str, ty: TypeId, base: Option<TypeId>, methods: &[&str]) -> hir::Layout {
    hir::Layout {
        types: vec![ty],
        name: name.to_owned(),
        fields: Vec::new(),
        methods: methods
            .iter()
            .enumerate()
            .map(|(slot, name)| {
                (
                    u32::try_from(slot).expect("a test row fits u32 slots"),
                    (*name).to_owned(),
                )
            })
            .collect(),
        interfaces: Vec::new(),
        base,
    }
}

#[test]
fn callback_names_keep_first_exposure_order_across_calls_and_printers() {
    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 0),
    });
    let op = |kind, ty| hir::Op {
        kind,
        ty,
        origin: origin.clone(),
    };
    let object = |ty| hir::HirType::Managed(hir::ManagedType::Object(ty));
    let external = |name: &str, value| {
        op(
            hir::OpKind::Call {
                callee: hir::Callee::External(name.to_owned()),
                args: vec![hir::ValueId(value)],
                frame: None,
            },
            hir::HirType::Void,
        )
    };
    let base = TypeId(1);
    let derived = TypeId(2);
    let late = TypeId(3);
    let mut values = vec![
        op(hir::OpKind::ConstNull, object(base)),
        op(hir::OpKind::ConstUndefined, hir::HirType::Erased),
        op(hir::OpKind::ConstNull, object(late)),
    ];
    for _ in 0..64 {
        values.push(external("runtime_exposes_callback", 0));
        values.push(external("nts_value_to_string", 1));
    }
    values.push(external("runtime_exposes_callback", 2));
    let entry = hir::Func {
        name: "expose".to_owned(),
        params: Vec::new(),
        return_type: hir::HirType::Void,
        written_return: None,
        written_return_elements: Vec::new(),
        validation: None,
        result_absent: hir::Absent::Impossible,
        blocks: vec![hir::Block {
            params: Vec::new(),
            ops: (0..u32::try_from(values.len()).unwrap())
                .map(hir::ValueId)
                .collect(),
            terminator: hir::Terminator::Return(None),
        }],
        values,
        origin,
        exported: false,
        initializes_receiver: false,
        raises: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: FxHashMap::default(),
    };
    let program = hir::Program {
        funcs: vec![entry],
        layouts: vec![
            callback_layout("Base", base, None, &["z_base"]),
            callback_layout("Derived", derived, Some(base), &["z_base", "a_derived"]),
            callback_layout("Late", late, None, &["late_method"]),
        ],
        printed: [
            ("Base".to_owned(), hir::Printed::By("base_print".to_owned())),
            (
                "Derived".to_owned(),
                hir::Printed::By("shared_print".to_owned()),
            ),
            (
                "Late".to_owned(),
                hir::Printed::By("erased_print".to_owned()),
            ),
        ]
        .into(),
        ..hir::Program::default()
    };
    assert_eq!(
        hir::reachable::callback_names(&program),
        [
            "z_base",
            "base_print",
            "a_derived",
            "shared_print",
            "erased_print",
            "late_method"
        ],
    );
}

#[test]
fn an_executable_keeps_less_than_a_library() {
    let prepared = prepared("interprocedural");
    // The default is the library answer: every export is a root, because a
    // caller this compilation cannot see may call any of them.
    let library: Vec<&str> = prepared
        .program
        .funcs
        .iter()
        .map(|func| func.name.as_str())
        .collect();
    assert!(library.contains(&"exposed"));

    // An executable has no outside. `export` means only "visible to another
    // module of this program", so an exported function nothing calls is as dead
    // as a private one -- and keeping it is the difference between shipping a
    // program and shipping every module it happens to contain.
    let mut program = prepared.program.clone();
    let entry = vec!["pipeline".to_owned()];
    let dropped = hir::reachable::prune(&mut program, hir::reachable::Roots::Entry(&entry));
    let names: Vec<&str> = program.funcs.iter().map(|f| f.name.as_str()).collect();

    assert!(names.contains(&"pipeline"));
    // Still reachable: `pipeline` calls them.
    assert!(names.contains(&"clamp") && names.contains(&"twice"));
    // Exported, but nothing in the program calls it.
    assert!(
        !names.contains(&"exposed"),
        "an executable keeps only what its entry point reaches: {names:?}",
    );
    assert_eq!(dropped, 1);
}

#[test]
fn a_declared_surface_is_checked_against_the_source() {
    let prepared = prepared("interprocedural");
    // This is what `exports: [...]` in nts.config.ts is for: naming fewer than
    // the source exports shrinks the ABI *and* the binary. Naming something the
    // source does not export is a mistake in the manifest, and the worst way to
    // find out is a library that silently exports nothing.
    let declared = vec!["pipeline".to_owned(), "notAThing".to_owned()];
    assert_eq!(
        hir::reachable::undeclared(&prepared.program, &declared),
        vec!["notAThing"],
    );

    let good = vec!["pipeline".to_owned()];
    assert_eq!(
        hir::reachable::undeclared(&prepared.program, &good),
        [] as [&str; 0]
    );
}

#[test]
fn a_specialized_closure_does_not_keep_its_unallocated_template() {
    let prepared = prepared("a-structural-function-carrying-a-throw");
    let program = &prepared.program;
    let allocated: std::collections::HashSet<_> = program
        .funcs
        .iter()
        .flat_map(|func| &func.values)
        .filter(|op| {
            matches!(
                op.kind,
                hir::OpKind::ObjectNew { .. } | hir::OpKind::ClosureStatic
            )
        })
        .filter_map(|op| match op.ty {
            hir::HirType::Managed(hir::ManagedType::Object(owner))
                if hir::has_a_closure_body(owner) =>
            {
                Some(owner)
            }
            _ => None,
        })
        .collect();
    assert!(
        !allocated.is_empty(),
        "the specialized closure must still exist"
    );
    let mut entries = 0;
    for func in &program.funcs {
        if let Some(hir::Param {
            ty: hir::HirType::Managed(hir::ManagedType::Object(owner)),
            ..
        }) = func.params.first()
            && hir::has_a_closure_body(*owner)
        {
            entries += 1;
            assert!(
                allocated.contains(owner),
                "{} belongs to an unallocated template",
                func.name
            );
        }
    }
    assert!(entries > 0, "the allocated closure keeps callable entries");
    assert!(!program.funcs.iter().any(|func| func.name == "read"));
}

#[test]
fn reached_factories_public_callbacks_and_nested_runtime_reactions_keep_their_bodies() {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs/reachable-closure-controls/tsconfig.json");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .unwrap();
    let prepared = hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("the closure controls verify");
    assert!(
        prepared.diagnostics.is_empty(),
        "{:?}",
        prepared.diagnostics
    );
    let program = &prepared.program;
    for name in [
        "lateFactory",
        "suppliedCallback",
        "escapingCallback",
        "raisingCallback",
        "runtimeFactory",
    ] {
        assert!(program.funcs.iter().any(|func| func.name == name));
    }
    let mut callback_allocations = 0;
    for func in &program.funcs {
        if !func
            .values
            .iter()
            .any(|op| matches!(op.kind, hir::OpKind::PromiseSubscribe { .. }))
        {
            continue;
        }
        if !func.params.first().is_some_and(|param| {
            matches!(
                param.ty,
                hir::HirType::Managed(hir::ManagedType::Object(ty)) if hir::has_a_closure_body(ty)
            )
        }) {
            continue;
        }
        for op in &func.values {
            let hir::HirType::Managed(hir::ManagedType::Object(owner)) = op.ty else {
                continue;
            };
            if !hir::has_a_closure_body(owner)
                || !matches!(
                    op.kind,
                    hir::OpKind::ObjectNew { .. } | hir::OpKind::ClosureStatic
                )
            {
                continue;
            }
            callback_allocations += 1;
            let layout = program.layout(owner).unwrap();
            assert!(
                layout.methods.values().any(|name| {
                    program
                        .funcs
                        .iter()
                        .any(|body| &body.name == name && !body.blocks.is_empty())
                }),
                "the frame allocated by a runtime callback keeps a callable body"
            );
        }
    }
    assert!(
        callback_allocations > 0,
        "the control allocates a frame inside a runtime callback"
    );
    assert!(
        program
            .funcs
            .iter()
            .any(|func| func.name.ends_with("@raises")),
        "the throwing public callback keeps a raising entry"
    );
}
