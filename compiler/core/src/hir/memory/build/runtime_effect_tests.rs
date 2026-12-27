use super::tests::{function, origin};
use super::*;
use crate::hir::{Absent, ArrayFill, Block, Field, Global, Layout, Param, ParamShape, TypeId};

fn array(element: HirType) -> HirType {
    HirType::Managed(ManagedType::Array(Box::new(element)))
}

fn allocate() -> OpKind {
    OpKind::ArrayNew {
        length: ValueId(0),
        fill: ArrayFill::Holes,
        region: None,
    }
}

fn external(name: &str, args: &[u32]) -> OpKind {
    OpKind::Call {
        callee: Callee::External(name.to_owned()),
        args: args.iter().copied().map(ValueId).collect(),
        frame: None,
    }
}

#[test]
fn a_foreign_key_keeps_a_table_lookup_reentrant() {
    use crate::hir::native::{Family, Handle, Pointee, Spelling};

    let objc = HirType::NativePointer(Pointee::Opaque(Handle {
        tag: "Key".into(),
        ancestors: Vec::new(),
        family: Family::Objc,
        interface: false,
        spelling: Spelling::Tag,
    }));
    for (key, kind, reenters) in [
        (HirType::Managed(ManagedType::String), tables::STRING, false),
        (objc, tables::OBJC, true),
    ] {
        let table = HirType::Managed(ManagedType::Map(
            Box::new(key.clone()),
            Box::new(HirType::NUMBER),
        ));
        let ops = [
            (OpKind::Param(0), table.clone()),
            (OpKind::Param(1), key.clone()),
            (erase(1), HirType::Erased),
            (OpKind::ConstInt(i128::from(kind)), tables::KIND_TYPE),
            (external("nts_map_has", &[0, 2, 3]), HirType::Bool),
        ];
        let (kinds, types): (Vec<_>, Vec<_>) = ops.into_iter().unzip();
        let mut lookup = function("lookup".into(), kinds);
        lookup.params = vec![parameter("table", table), parameter("key", key)];
        for (op, ty) in lookup.values.iter_mut().zip(types) {
            op.ty = ty;
        }
        let program = Program {
            funcs: vec![lookup],
            ..Program::default()
        };
        let foreign_counts = own::holds_foreign_counts(&program);
        let calls = CallGraph::of(&program, Purpose::MemoryReport, foreign_counts);
        assert_eq!(calls.reenters, [reenters]);
    }
}

fn erase(value: u32) -> OpKind {
    OpKind::Erase {
        value: ValueId(value),
        absent: Absent::Impossible,
        slots: Absent::Impossible,
    }
}

fn fixture(ops: impl IntoIterator<Item = (OpKind, HirType)>) -> Program {
    let numbers = array(HirType::NUMBER);
    let prefix = [
        (OpKind::ConstFloat(2.0), HirType::NUMBER),
        (allocate(), numbers.clone()),
        (
            OpKind::GlobalSet {
                global: 0,
                value: ValueId(1),
            },
            HirType::Void,
        ),
    ];
    let (kinds, types): (Vec<_>, Vec<_>) = prefix.into_iter().chain(ops).unzip();
    let mut entry = function("module#init".to_owned(), kinds);
    for (op, ty) in entry.values.iter_mut().zip(types) {
        op.ty = ty;
    }
    Program {
        funcs: vec![entry],
        globals: vec![Global {
            name: "private".to_owned(),
            ty: numbers,
            written: None,
            constant: true,
            initial: 0.0,
            exported: false,
            deferred: true,
            origin: origin(),
        }],
        ..Program::default()
    }
}

#[test]
fn scalar_helpers_leave_module_storage_closed_and_preserve_a_real_push() {
    for (helper, args) in [
        ("nts_math_pow", &[0, 0][..]),
        ("nts_value_to_number", &[6][..]),
    ] {
        let numbers = array(HirType::NUMBER);
        let mut program = fixture([
            (allocate(), numbers.clone()),
            (
                OpKind::GlobalSet {
                    global: 1,
                    value: ValueId(3),
                },
                HirType::Void,
            ),
            (OpKind::GlobalGet(1), numbers.clone()),
            (erase(5), HirType::Erased),
            (external(helper, args), HirType::NUMBER),
            (external("nts_array_push", &[5, 7]), HirType::Void),
        ]);
        program.globals.push(Global {
            name: "mutated".to_owned(),
            ..program.globals[0].clone()
        });
        program.funcs.push(outside_resize(numbers));
        let growth = array_growth(&program, Limits::default());
        assert_eq!(growth.global(0), ArrayGrowth::Fixed, "{helper}");
        assert_eq!(growth.global(1), ArrayGrowth::Growable, "{helper}");
        assert_eq!(
            growth.value(1, ValueId(0)),
            ArrayGrowth::Growable,
            "{helper}"
        );
        let solved = solved(&program, Limits::default(), Purpose::ArrayLayout);
        assert!(!solved.globals_opened, "{helper}");
        assert!(!solved.contexts[0].effects.unknown, "{helper}");
    }
}

#[test]
fn resizing_a_caught_array_reaches_the_raise_payload() {
    let numbers = array(HirType::NUMBER);
    let program = fixture([
        (allocate(), numbers.clone()),
        (erase(3), HirType::Erased),
        (external("nts_raise", &[4]), HirType::Void),
        (external("nts_raise_take", &[]), HirType::Erased),
        (OpKind::unerase(ValueId(6)), numbers),
        (external("nts_array_push", &[7, 0]), HirType::Void),
    ]);
    let growth = array_growth(&program, Limits::default());
    assert_eq!(growth.global(0), ArrayGrowth::Fixed);
    assert_eq!(growth.value(0, ValueId(3)), ArrayGrowth::Growable);
    let solved = solved(&program, Limits::default(), Purpose::ArrayLayout);
    assert!(!solved.globals_opened);
    assert!(
        solved
            .graph
            .stores
            .iter()
            .any(|store| store.origin.value == ValueId(5))
    );
}

#[test]
fn sort_restores_the_receiver_and_writes_the_snapshot_references() {
    let numbers = array(HirType::NUMBER);
    let nested = array(numbers.clone());
    let program = fixture([
        (allocate(), numbers.clone()),
        (allocate(), nested.clone()),
        (
            OpKind::ArraySet {
                array: ValueId(4),
                index: ValueId(0),
                value: ValueId(3),
                checked: false,
            },
            HirType::Void,
        ),
        (allocate(), nested),
        (
            allocate(),
            array(HirType::Int {
                bits: 32,
                signed: false,
            }),
        ),
        (
            external("nts_array_sort_writeback_ref", &[6, 4, 7]),
            HirType::Void,
        ),
        (
            OpKind::ArrayGet {
                array: ValueId(6),
                index: ValueId(0),
                checked: true,
            },
            numbers,
        ),
        (external("nts_array_push", &[9, 0]), HirType::Void),
    ]);
    let growth = array_growth(&program, Limits::default());
    assert_eq!(growth.global(0), ArrayGrowth::Fixed);
    assert_eq!(growth.value(0, ValueId(3)), ArrayGrowth::Growable);
    assert_eq!(growth.value(0, ValueId(6)), ArrayGrowth::Growable);
    assert_eq!(growth.value(0, ValueId(7)), ArrayGrowth::Fixed);
}

#[test]
fn sort_only_skips_growth_for_the_same_operand() {
    let strings = array(HirType::Managed(ManagedType::String));
    let order = array(HirType::Int {
        bits: 32,
        signed: false,
    });
    for (snapshot, expected) in [(3, ArrayGrowth::Fixed), (4, ArrayGrowth::Growable)] {
        let program = fixture([
            (allocate(), strings.clone()),
            (OpKind::Convert(ValueId(3)), strings.clone()),
            (allocate(), order.clone()),
            (
                external("nts_array_sort_writeback_ref", &[3, snapshot, 5]),
                HirType::Void,
            ),
        ]);
        let growth = array_growth(&program, Limits::default());
        assert_eq!(growth.value(0, ValueId(3)), expected);
        assert_eq!(growth.value(0, ValueId(5)), ArrayGrowth::Fixed);
        let solved = solved(&program, Limits::default(), Purpose::ArrayLayout);
        assert_eq!(solved.contexts[0].effects.length, snapshot != 3);
        assert_eq!(crate::hir::arrays_can_grow(&program), snapshot != 3);
    }
}

fn host_publication() -> Program {
    let numbers = array(HirType::NUMBER);
    let nested = array(numbers.clone());
    let mut program = fixture([]);
    // Store an allocation where the host can read it and pass it to a later
    // callback. The init allocation is only reachable through a private slot.
    let mut publish = function(
        "publish".to_owned(),
        vec![
            OpKind::ConstFloat(0.0),
            OpKind::Param(0),
            allocate(),
            OpKind::ArraySet {
                array: ValueId(1),
                index: ValueId(0),
                value: ValueId(2),
                checked: false,
            },
        ],
    );
    publish.exported = true;
    publish.params.push(parameter("host", nested.clone()));
    publish.values[0].ty = HirType::NUMBER;
    publish.values[1].ty = nested;
    publish.values[2].ty = numbers.clone();
    program.funcs.push(publish);
    program
}

fn outside_resize(numbers: HirType) -> crate::hir::Func {
    let mut callback = function(
        "callback".to_owned(),
        vec![
            OpKind::Param(0),
            OpKind::ConstFloat(1.0),
            external("nts_array_push", &[0, 1]),
        ],
    );
    callback.exported = true;
    callback.params.push(parameter("values", numbers.clone()));
    callback.values[0].ty = numbers;
    callback.values[1].ty = HirType::NUMBER;
    callback
}

#[test]
fn a_host_callback_can_still_resize_an_exposed_allocation() {
    let mut program = host_publication();
    program.funcs.push(outside_resize(array(HirType::NUMBER)));
    let growth = array_growth(&program, Limits::default());
    assert_eq!(growth.global(0), ArrayGrowth::Fixed);
    assert_eq!(growth.value(1, ValueId(2)), ArrayGrowth::Growable);
    assert_eq!(growth.value(2, ValueId(0)), ArrayGrowth::Growable);
}

#[test]
fn an_opaque_host_call_exposes_its_array_argument() {
    let numbers = array(HirType::NUMBER);
    let mut program = fixture([
        (allocate(), numbers.clone()),
        (allocate(), numbers.clone()),
        (external("host_callback", &[3]), HirType::Void),
    ]);
    program.funcs.push(outside_resize(numbers));
    let growth = array_growth(&program, Limits::default());
    assert_eq!(growth.value(0, ValueId(3)), ArrayGrowth::Growable);
    assert_eq!(growth.value(0, ValueId(4)), ArrayGrowth::Fixed);
}

fn module_arrays() -> Program {
    let mut program = fixture([
        (allocate(), array(HirType::NUMBER)),
        (
            OpKind::GlobalSet {
                global: 1,
                value: ValueId(3),
            },
            HirType::Void,
        ),
    ]);
    program.globals.push(Global {
        name: "shared".to_owned(),
        ..program.globals[0].clone()
    });
    program
}

fn returning(name: &str, ops: Vec<(OpKind, HirType)>, result: ValueId) -> crate::hir::Func {
    let (kinds, types): (Vec<_>, Vec<_>) = ops.into_iter().unzip();
    let mut body = function(name.to_owned(), kinds);
    for (op, ty) in body.values.iter_mut().zip(types) {
        op.ty = ty;
    }
    body.exported = true;
    body.return_type = body.value(result).ty.clone();
    body.blocks[0].terminator = Terminator::Return(Some(result));
    body
}

#[test]
fn only_a_host_visible_return_with_an_outside_resize_grows_the_array() {
    for (published, resize) in [(true, true), (true, false), (false, true)] {
        let numbers = array(HirType::NUMBER);
        let mut program = module_arrays();
        program.funcs.push(returning(
            "read",
            vec![(OpKind::GlobalGet(1), numbers.clone())],
            ValueId(0),
        ));
        let mut surface = Vec::new();
        if published {
            surface.push("read".to_owned());
        }
        if resize {
            program.funcs.push(outside_resize(numbers));
            surface.push("callback".to_owned());
        }
        program.roots = Some(reachable::OwnedRoots::Declared(surface));
        let growth = array_growth(&program, Limits::default());
        let expected = if published && resize {
            ArrayGrowth::Growable
        } else {
            ArrayGrowth::Fixed
        };
        assert_eq!(growth.global(0), ArrayGrowth::Fixed);
        assert_eq!(
            growth.global(1),
            expected,
            "published={published} resize={resize}"
        );
        assert_eq!(growth.value(1, ValueId(0)), expected);
    }
}

#[test]
fn array_layout_seeds_the_published_jvm_entries() {
    assert_published_jvm_entries("tsconfig.json", 3);
    assert_published_jvm_entries("tsconfig.nested.json", 8);
    assert_published_jvm_entries("tsconfig.concrete.json", 12);
}

fn assert_published_jvm_entries(config: &str, closures: usize) {
    let config = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/interop/java-published-closure-array")
        .join(config);
    let snapshot = nts_frontend_ts::Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap_or_else(|error| panic!("snapshot: {error:?}"));
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let program = crate::hir::prepare_with(
        &snapshot,
        &crate::hir::Options {
            roots: reachable::Roots::EntrySurface,
            ..crate::hir::Options::new(
                crate::hir::backend::Backend::Jvm,
                crate::hir::EntryUnwind::Terminal,
            )
        },
    )
    .unwrap_or_else(|error| panic!("prepare: {error:?}"))
    .program;
    let published: BTreeSet<_> = reachable::published_names(&program).into_iter().collect();
    let concrete: Vec<_> = program
        .layouts
        .iter()
        .filter(|layout| {
            layout
                .types
                .iter()
                .copied()
                .any(crate::hir::has_a_closure_body)
        })
        .collect();
    assert_eq!(concrete.len(), closures, "{config}");
    for layout in concrete {
        for slot in [program.closure_slot, program.erased_call_slot] {
            let name = slot
                .and_then(|slot| layout.methods.get(&slot))
                .unwrap_or_else(|| panic!("missing Java entry for {}", layout.name));
            assert!(
                published.contains(name.as_str()),
                "{config}: {name} must reach the host"
            );
        }
    }
    let layout = solved(&program, Limits::default(), Purpose::ArrayLayout);
    let seeded: BTreeSet<_> = layout
        .outside_entries
        .iter()
        .map(|&context| {
            program.funcs[layout.contexts[context].function]
                .name
                .as_str()
        })
        .collect();
    assert_eq!(
        seeded,
        published
            .iter()
            .copied()
            .chain(reachable::callback_names(&program))
            .collect()
    );
    for &context in &layout.outside_entries {
        let body = &layout.contexts[context];
        let function = &program.funcs[body.function];
        assert_eq!(
            layout.outside_results.get(&body.result).copied(),
            function
                .return_type
                .may_hold_a_reference()
                .then_some(&function.return_type),
            "{}",
            function.name
        );
    }
}

#[test]
fn return_publication_reaches_an_array_inside_an_object_inside_an_array() {
    let numbers = array(HirType::NUMBER);
    let mut program = module_arrays();
    let object = HirType::Managed(ManagedType::Object(TypeId(7)));
    program.layouts.push(Layout {
        types: vec![TypeId(7)],
        name: "Carrier".to_owned(),
        fields: vec![Field {
            name: "values".into(),
            ty: numbers.clone(),
            written: None,
            declared_by: None,
            readonly: true,
        }],
        methods: std::collections::BTreeMap::new(),
        interfaces: Vec::new(),
        base: None,
    });
    program.funcs.push(returning(
        "read",
        vec![
            (OpKind::ConstFloat(1.0), HirType::NUMBER),
            (OpKind::ConstFloat(0.0), HirType::NUMBER),
            (OpKind::GlobalGet(1), numbers.clone()),
            (
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                object.clone(),
            ),
            (
                OpKind::FieldSet {
                    object: ValueId(3),
                    field: 0,
                    value: ValueId(2),
                },
                HirType::Void,
            ),
            (allocate(), array(object)),
            (
                OpKind::ArraySet {
                    array: ValueId(5),
                    index: ValueId(1),
                    value: ValueId(3),
                    checked: false,
                },
                HirType::Void,
            ),
        ],
        ValueId(5),
    ));
    program.funcs.push(outside_resize(numbers));
    let growth = array_growth(&program, Limits::default());
    assert_eq!(growth.global(0), ArrayGrowth::Fixed);
    assert_eq!(growth.global(1), ArrayGrowth::Growable);
    assert_eq!(growth.value(1, ValueId(2)), ArrayGrowth::Growable);
}

#[test]
fn a_host_can_resize_arrays_from_a_binding_or_a_promise_settlement() {
    let numbers = array(HirType::NUMBER);
    let mut program = module_arrays();
    program.globals[1].exported = true;
    program.funcs.push(outside_resize(numbers.clone()));
    let growth = array_growth(&program, Limits::default());
    assert_eq!(growth.global(0), ArrayGrowth::Fixed);
    assert_eq!(growth.global(1), ArrayGrowth::Growable);

    program.globals[1].exported = false;
    let promise = HirType::Managed(ManagedType::Promise(Box::new(numbers.clone())));
    for settlement in ["nts_promise_fulfill_reference", "nts_promise_reject"] {
        program.funcs.truncate(2);
        program.funcs.push(returning(
            "promise",
            vec![
                (external("nts_promise_new", &[]), promise.clone()),
                (OpKind::GlobalGet(1), numbers.clone()),
                (external(settlement, &[0, 1]), HirType::Void),
            ],
            ValueId(0),
        ));
        let growth = array_growth(&program, Limits::default());
        assert_eq!(growth.global(0), ArrayGrowth::Fixed, "{settlement}");
        assert_eq!(growth.global(1), ArrayGrowth::Growable, "{settlement}");
    }
}

#[test]
fn an_outside_input_keeps_its_provenance_after_a_weak_join() {
    let numbers = array(HirType::NUMBER);
    let mut program = host_publication();
    // Two local alternatives suffice to force a weak class at this limit.
    // Process them before the host alternative so the local class represents
    // the join before the outside input arrives.
    let mut callback = function(
        "wide_callback".to_owned(),
        vec![
            OpKind::ConstFloat(2.0),
            OpKind::Param(0),
            OpKind::Param(1),
            allocate(),
            allocate(),
            OpKind::BlockParam(0),
            OpKind::BlockParam(0),
            external("nts_array_push", &[6, 0]),
        ],
    );
    callback.exported = true;
    callback.params = vec![
        parameter("outside", numbers.clone()),
        parameter("choose", HirType::Bool),
    ];
    callback.values[0].ty = HirType::NUMBER;
    callback.values[2].ty = HirType::Bool;
    for at in [1, 3, 4, 5, 6] {
        callback.values[at].ty = numbers.clone();
    }
    callback.blocks = vec![
        Block {
            params: Vec::new(),
            ops: vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3), ValueId(4)],
            terminator: Terminator::Branch {
                cond: ValueId(2),
                then_target: BlockId(1),
                then_args: Vec::new(),
                else_target: BlockId(2),
                else_args: Vec::new(),
            },
        },
        Block {
            params: Vec::new(),
            ops: Vec::new(),
            terminator: Terminator::Jump {
                target: BlockId(4),
                args: vec![ValueId(1)],
            },
        },
        Block {
            params: Vec::new(),
            ops: Vec::new(),
            terminator: Terminator::Branch {
                cond: ValueId(2),
                then_target: BlockId(3),
                then_args: vec![ValueId(3)],
                else_target: BlockId(3),
                else_args: vec![ValueId(4)],
            },
        },
        Block {
            params: vec![ValueId(5)],
            ops: Vec::new(),
            terminator: Terminator::Jump {
                target: BlockId(4),
                args: vec![ValueId(5)],
            },
        },
        Block {
            params: vec![ValueId(6)],
            ops: vec![ValueId(7)],
            terminator: Terminator::Return(None),
        },
    ];
    program.funcs.push(callback);
    let limits = Limits {
        aliases_per_value: 1,
        ..Limits::default()
    };
    let solved = solved(&program, limits, Purpose::ArrayLayout);
    let join = solved.value(2, ValueId(6));
    assert!(
        solved.graph.values[join].objects.iter().any(|&object| {
            solved.graph.objects[object].site.is_some()
                && solved
                    .graph
                    .class_members(object)
                    .iter()
                    .any(|&member| solved.graph.objects[member].site.is_none())
        }),
        "a local representative must absorb the actual host input"
    );
    let growth = array_growth(&program, limits);
    assert_eq!(growth.global(0), ArrayGrowth::Fixed);
    assert_eq!(growth.value(1, ValueId(2)), ArrayGrowth::Growable);
}

fn parameter(name: &str, ty: HirType) -> Param {
    Param {
        name: name.to_owned(),
        ty,
        origin: origin(),
        shape: ParamShape::Ordinary,
        known: facts::Facts::TOP,
        written: None,
    }
}
