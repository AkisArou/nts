use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use rustc_hash::FxHashMap;

use super::super::array_helpers::{self, ArrayOp, Slots};
use super::super::contents::{CollectionSlot, Tags, Unknown, ValueFact, presence::Presence};
use super::super::{
    BinOp, BlockId, Callee, Func, HirType, ManagedType, Memory, OpKind, Program, Terminator,
    TypeId, UnOp, ValueId, cfg, facts, liveness, own, reachable, regions, runtime, tables, verify,
};
use super::graph::{Graph, Instance, Node, OUTSIDE, Object, ObjectInfo, Slot, Watch};
use super::lifetime::{self, Bound, Exposure};
use super::outcomes;
use super::report::{
    CaptureWrite, Frontier, FunctionSummary, Holder, Outcome, Report, RetainedBytes, Retention,
    Root, Site, SlotFact, StoreVersion, Value,
};
use super::retention;
use super::roots;
use super::summary::Summary;
use super::{
    ArrayGrowth, ArrayGrowthFacts, ContentsAllocation, ContentsProjection, ContentsWriter, Home,
    Limits, Multiplicity, Reason, SiteId, Storage, ValueSite, WriterEvidence, WriterGroup,
    WriterGroups,
};

#[cfg(test)]
#[path = "build/outcome_tests.rs"]
mod outcome_tests;

#[cfg(test)]
#[path = "build/comparison_tests.rs"]
mod comparison_tests;

#[cfg(test)]
#[path = "build/runtime_effect_tests.rs"]
mod runtime_effect_tests;

#[path = "build/dispatch.rs"]
mod dispatch;
mod embedded;
pub(super) mod inspection;

#[path = "build/cohort.rs"]
mod cohort;

#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent monotone effect columns, not mutually exclusive states"
)]
struct Effects {
    writes: BTreeSet<String>,
    length: bool,
    suspension: bool,
    reentrant: bool,
    unknown: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{Absent, Block, Func, Layout, Op};
    use nts_diagnostics::{Location, SourceId, Span};

    /// The analysis under reference counting, the mode with a collector.
    pub(super) fn analyze(program: &Program, limits: Limits) -> Report {
        super::analyze(
            program,
            Memory::ReferenceCounting,
            limits,
            own::holds_foreign_counts(program),
        )
    }

    pub(super) fn origin() -> nts_semantic_schema::Origin {
        nts_semantic_schema::Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    pub(super) fn function(name: String, kinds: Vec<OpKind>) -> Func {
        let ops = (0..kinds.len())
            .map(|at| ValueId(u32::try_from(at).expect("test value")))
            .collect();
        Func {
            name,
            params: Vec::new(),
            return_type: HirType::Void,
            written_return: None,
            written_return_elements: Vec::new(),
            validation: None,
            result_absent: Absent::Impossible,
            values: kinds
                .into_iter()
                .map(|kind| Op {
                    kind,
                    ty: HirType::Void,
                    origin: origin(),
                })
                .collect(),
            blocks: vec![Block {
                params: Vec::new(),
                ops,
                terminator: Terminator::Return(None),
            }],
            origin: origin(),
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
        }
    }

    fn publish_holder(name: &str, ty: HirType, array: &HirType) -> Func {
        let allocate = || OpKind::ArrayNew {
            length: ValueId(0),
            fill: crate::hir::ArrayFill::Holes,
            region: None,
        };
        let store = |field, value| OpKind::FieldSet {
            object: ValueId(1),
            field,
            value: ValueId(value),
        };
        let mut func = function(
            name.to_owned(),
            vec![
                OpKind::ConstFloat(2.0),
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                allocate(),
                allocate(),
                store(0, 2),
                store(1, 3),
            ],
        );
        func.values[0].ty = HirType::NUMBER;
        func.values[1].ty = ty.clone();
        func.values[2].ty = array.clone();
        func.values[3].ty = array.clone();
        func.return_type = ty;
        func.blocks[0].terminator = Terminator::Return(Some(ValueId(1)));
        func.exported = true;
        func
    }

    fn outside_path_fixture() -> Program {
        let array = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        let holder = |id| HirType::Managed(ManagedType::Object(crate::hir::TypeId(id)));
        let field = |name: &str| crate::hir::Field {
            name: name.into(),
            ty: array.clone(),
            written: None,
            declared_by: None,
            readonly: false,
        };
        let layout = |id, name: &str| Layout {
            types: vec![crate::hir::TypeId(id)],
            name: name.to_owned(),
            fields: vec![field("items"), field("snapshot")],
            methods: BTreeMap::new(),
            interfaces: Vec::new(),
            base: None,
        };
        let mut resize = function(
            "resize_items".to_owned(),
            vec![
                OpKind::Param(0),
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
                OpKind::ConstFloat(1.0),
                OpKind::Call {
                    callee: Callee::External("nts_array_push".to_owned()),
                    args: vec![ValueId(1), ValueId(2)],
                    frame: None,
                },
            ],
        );
        let param = |ty| crate::hir::Param {
            name: "holder".to_owned(),
            ty,
            origin: origin(),
            shape: crate::hir::ParamShape::Ordinary,
            known: facts::Facts::TOP,
            written: None,
        };
        resize.params.push(param(holder(10)));
        resize.values[0].ty = holder(10);
        resize.values[1].ty = array.clone();
        resize.values[2].ty = HirType::NUMBER;
        resize.exported = true;
        let mut read = function(
            "read_unrelated".to_owned(),
            vec![
                OpKind::Param(0),
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
            ],
        );
        read.params.push(param(holder(20)));
        read.values[0].ty = holder(20);
        read.values[1].ty = array.clone();
        read.return_type = array.clone();
        read.blocks[0].terminator = Terminator::Return(Some(ValueId(1)));
        read.exported = true;
        Program {
            layouts: vec![layout(10, "Holder"), layout(20, "Unrelated")],
            funcs: vec![
                publish_holder("publish_holder", holder(10), &array),
                publish_holder("publish_unrelated", holder(20), &array),
                resize,
                read,
            ],
            ..Program::default()
        }
    }

    #[test]
    fn outside_resize_keeps_the_sibling_slot_fixed() {
        let growth = array_growth(&outside_path_fixture(), Limits::default());
        assert_eq!(growth.value(0, ValueId(2)), ArrayGrowth::Growable);
        assert_eq!(
            growth.value(0, ValueId(3)),
            ArrayGrowth::Fixed,
            "resize_items reaches Holder.items but never Holder.snapshot"
        );
    }

    #[test]
    fn outside_resize_keeps_an_unrelated_receivers_same_slot_fixed() {
        let growth = array_growth(&outside_path_fixture(), Limits::default());
        assert_eq!(growth.value(0, ValueId(2)), ArrayGrowth::Growable);
        assert_eq!(
            growth.value(1, ValueId(2)),
            ArrayGrowth::Fixed,
            "resize_items reaches Holder.items but never Unrelated.items"
        );
    }

    #[test]
    fn outside_resize_projects_the_same_fixed_field_to_its_getter() {
        let growth = array_growth(&outside_path_fixture(), Limits::default());
        assert_eq!(growth.value(1, ValueId(2)), ArrayGrowth::Fixed);
        assert_eq!(growth.field(1, 0), Some(ArrayGrowth::Fixed));
        assert_eq!(growth.value(3, ValueId(1)), ArrayGrowth::Fixed);
        assert_eq!(growth.returned(3), ArrayGrowth::Fixed);
    }

    #[test]
    fn outside_resize_budget_exhaustion_keeps_the_whole_legacy_projection() {
        let program = outside_path_fixture();
        let build = solved(&program, Limits::default(), Purpose::ArrayLayout);
        let legacy = project_array_growth(&build, None, VecDeque::pop_front);
        let complete = resized_objects(&build, Some(usize::MAX), VecDeque::pop_front)
            .outside
            .expect("the getter and resize paths must start a query")
            .expect("unbounded query must solve the getter and resize paths");
        let budget = Some(complete.work - 1);
        let capped_answer = resized_objects(&build, budget, VecDeque::pop_front);
        let Some(Err(reason)) = capped_answer.outside else {
            panic!("a late cap must name the reason for taking the legacy answer");
        };
        assert_eq!(reason, OutsideFallback::WorkBudget);
        eprintln!("outside array solve fell back with {reason:?}");
        let capped = project_array_growth(&build, budget, VecDeque::pop_front);
        assert_eq!(legacy.returned(3), ArrayGrowth::Growable);
        assert_eq!(legacy.field(1, 0), Some(ArrayGrowth::Growable));
        assert_eq!(capped.values, legacy.values);
        assert_eq!(capped.returns, legacy.returns);
        assert_eq!(capped.fields, legacy.fields);
        assert_eq!(capped.globals, legacy.globals);
    }

    #[test]
    fn outside_resize_projection_is_independent_of_worklist_order() {
        let program = outside_path_fixture();
        let build = solved(&program, Limits::default(), Purpose::ArrayLayout);
        let budget = Some(build.graph.work_limit - build.graph.work);
        let fifo = project_array_growth(&build, budget, VecDeque::pop_front);
        let lifo = project_array_growth(&build, budget, VecDeque::pop_back);
        assert_eq!(fifo.returned(3), ArrayGrowth::Fixed);
        assert_eq!(fifo.values, lifo.values);
        assert_eq!(fifo.returns, lifo.returns);
        assert_eq!(fifo.fields, lifo.fields);
        assert_eq!(fifo.globals, lifo.globals);
    }

    /// `wrap(xs)` stores `xs` into `kinds` objects of distinct layouts, each
    /// in a field of its own (`items0`, `items1`, ...), and those objects into
    /// one opaque `unknown[]` carrier, whose element cell then widens them
    /// into one class with `kinds` own types and `kinds` field slots.
    /// `grow(ys)` resizes a host array.
    fn many_owned_carrier(kinds: u32) -> Program {
        let numbers = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        let opaque = HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)));
        let object = |id| HirType::Managed(ManagedType::Object(crate::hir::TypeId(id)));
        let param = |name: &str, ty: HirType| crate::hir::Param {
            name: name.to_owned(),
            ty,
            origin: origin(),
            shape: crate::hir::ParamShape::Ordinary,
            known: facts::Facts::TOP,
            written: None,
        };
        // 0: xs, 1: length, 2: the carrier, then per kind an object, its
        // store of xs, and its store into the carrier.
        let mut kinds_ops = vec![
            OpKind::Param(0),
            OpKind::ConstFloat(1.0),
            OpKind::ArrayNew {
                length: ValueId(1),
                fill: crate::hir::ArrayFill::Holes,
                region: None,
            },
        ];
        for kind in 0..kinds {
            let object = ValueId(3 + 3 * kind);
            kinds_ops.extend([
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldSet {
                    object,
                    field: 0,
                    value: ValueId(0),
                },
                OpKind::ArraySet {
                    array: ValueId(2),
                    index: ValueId(1),
                    value: object,
                    checked: false,
                },
            ]);
        }
        let mut wrap = function("wrap".to_owned(), kinds_ops);
        wrap.params.push(param("xs", numbers.clone()));
        wrap.values[0].ty = numbers.clone();
        wrap.values[1].ty = HirType::NUMBER;
        wrap.values[2].ty = opaque.clone();
        for kind in 0..kinds {
            wrap.values[3 + 3 * kind as usize].ty = object(100 + kind);
        }
        wrap.return_type = opaque;
        wrap.blocks[0].terminator = Terminator::Return(Some(ValueId(2)));
        wrap.exported = true;
        let mut grow = function(
            "grow".to_owned(),
            vec![
                OpKind::Param(0),
                OpKind::ConstFloat(2.0),
                OpKind::Call {
                    callee: Callee::External("nts_array_push".to_owned()),
                    args: vec![ValueId(0), ValueId(1)],
                    frame: None,
                },
            ],
        );
        grow.params.push(param("ys", numbers.clone()));
        grow.values[0].ty = numbers.clone();
        grow.values[1].ty = HirType::NUMBER;
        grow.exported = true;
        Program {
            layouts: (0..kinds)
                .map(|kind| Layout {
                    types: vec![crate::hir::TypeId(100 + kind)],
                    name: format!("Kind{kind}"),
                    fields: vec![crate::hir::Field {
                        name: format!("items{kind}").into(),
                        ty: numbers.clone(),
                        written: None,
                        declared_by: None,
                        readonly: false,
                    }],
                    methods: BTreeMap::new(),
                    interfaces: Vec::new(),
                    base: None,
                })
                .collect(),
            funcs: vec![wrap, grow],
            ..Program::default()
        }
    }

    /// The JVM's storage families, by element representation.
    fn family(element: &HirType) -> Option<&'static str> {
        match element {
            HirType::Float { bits: 64 } | HirType::Int { .. } => Some("D"),
            HirType::Bool => Some("Z"),
            HirType::Erased | HirType::BigInt | HirType::Managed(_) => Some("L"),
            _ => None,
        }
    }

    #[test]
    fn a_class_with_many_own_types_publishes_its_cells_in_linear_work() {
        let solve = |kinds| {
            let program = many_owned_carrier(kinds);
            let mut build = solved(&program, Limits::default(), Purpose::ArrayLayout);
            build.array_element_family = Some(family);
            let wrap = build
                .contexts
                .iter()
                .position(|body| body.function == 0)
                .expect("wrap's context");
            let carrier = build.contexts[wrap].values[&ValueId(2)];
            let carrier = build.graph.values[carrier]
                .objects
                .iter()
                .copied()
                .find(|&object| object != OUTSIDE)
                .expect("the carrier allocation");
            let element = build.graph.slots[&(build.graph.representative(carrier), Slot::Elements)];
            let class = *build.graph.values[element]
                .objects
                .first()
                .expect("an element object");
            // Each kind's recent and older instances join the one class.
            assert_eq!(
                build.graph.class_members(class).len(),
                2 * kinds as usize,
                "the kinds must widen into one class"
            );
            // ... and the class holds every kind's own field, so a pass over
            // all its slots per own type would be quadratic in the kinds.
            let representative = build.graph.representative(class);
            let fields = build
                .graph
                .slots
                .keys()
                .filter(|(owner, slot)| *owner == representative && matches!(slot, Slot::Field(_)))
                .count();
            assert_eq!(fields, kinds as usize, "each kind keeps its own field slot");
            let answer = resized_objects(&build, Some(usize::MAX), VecDeque::pop_front)
                .outside
                .expect("an outside resize starts a query")
                .unwrap_or_else(|reason| panic!("{kinds} kinds fell back with {reason:?}"));
            let xs = build.contexts[wrap].values[&ValueId(0)];
            assert!(
                answer.resized_arrays.contains(&OutsideArray::Input(xs)),
                "the items cells keep xs's numeric route to grow"
            );
            answer.work
        };
        let works: Vec<_> = [16, 32, 64].into_iter().map(solve).collect();
        eprintln!("outside work for 16, 32 and 64 kinds: {works:?}");
        let (small, middle, large) = (works[0], works[1], works[2]);
        assert!(
            large - middle <= 2 * (middle - small) + 64,
            "own-type cells must stay linear in the kinds: {works:?}"
        );
    }

    /// A number boxed into an erased value, stored into an object's field and
    /// read back. Only the unboxed double lacks a reference.
    fn boxed_number_program() -> Program {
        let holder = HirType::Managed(ManagedType::Object(crate::hir::TypeId(0)));
        let mut main = function(
            "main".to_owned(),
            vec![
                OpKind::ConstFloat(2.0),
                OpKind::Erase {
                    value: ValueId(0),
                    absent: Absent::Impossible,
                    slots: Absent::Impossible,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldSet {
                    object: ValueId(2),
                    field: 0,
                    value: ValueId(1),
                },
                OpKind::FieldGet {
                    object: ValueId(2),
                    field: 0,
                },
            ],
        );
        main.values[0].ty = HirType::NUMBER;
        main.values[1].ty = HirType::Erased;
        main.values[2].ty = holder.clone();
        main.values[4].ty = HirType::Erased;
        main.return_type = holder;
        main.blocks[0].terminator = Terminator::Return(Some(ValueId(2)));
        main.exported = true;
        Program {
            layouts: vec![Layout {
                types: vec![crate::hir::TypeId(0)],
                name: "Holder".to_owned(),
                fields: vec![crate::hir::Field {
                    name: "value".into(),
                    ty: HirType::Erased,
                    written: None,
                    declared_by: None,
                    readonly: false,
                }],
                methods: BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            }],
            funcs: vec![main],
            ..Program::default()
        }
    }

    #[test]
    fn boxed_number_in_an_erased_slot_keeps_its_node() {
        let program = boxed_number_program();
        let build = solve_placement(&program, Limits::default(), false, false);
        assert!(build.graph.failure.is_none());
        let values = &build.contexts[0].values;
        let boxed = values[&ValueId(1)];
        let loaded = values[&ValueId(4)];
        assert!(
            !build.graph.is_inert(boxed),
            "number boxed into an erased value"
        );
        assert!(
            !build.graph.is_inert(loaded),
            "number read from an erased slot"
        );
        assert_ne!(boxed, loaded);
    }

    #[test]
    fn number_through_any_preserves_the_reference_store() {
        let program = boxed_number_program();
        let build = solve_placement(&program, Limits::default(), false, false);
        assert!(build.graph.failure.is_none());
        let values = &build.contexts[0].values;
        let store = build
            .graph
            .stores
            .iter()
            .find(|store| store.origin.value == ValueId(3) && store.base == values[&ValueId(2)])
            .expect("the erased field store");
        assert!(
            !build.graph.is_inert(store.version),
            "the erased store's version"
        );
    }

    #[test]
    fn the_frame_plan_omits_a_plain_f64_but_the_report_reads_its_payload() {
        let program = boxed_number_program();
        let plain = ValueId(0);
        let placement = solve_placement(&program, Limits::default(), false, false);
        let node = placement.contexts[0].values[&plain];
        assert!(placement.graph.is_inert(node));
        assert!(placement.graph.payload_fact(node).is_none());
        let report = solve_placement(&program, Limits::default(), false, true);
        let node = report.contexts[0].values[&plain];
        assert!(!report.graph.is_inert(node));
        assert_eq!(
            report.graph.payload_fact(node),
            Some(ValueFact::number(facts::Facts::constant(2.0)))
        );
    }

    fn context(effects: Effects) -> Context {
        Context {
            function: 0,
            key: String::new(),
            parent: None,
            call: None,
            ancestors: Vec::new(),
            values: BTreeMap::new(),
            result: 0,
            fallback: false,
            repeats: Repeats::default(),
            effects,
        }
    }

    #[test]
    fn many_empty_callees_do_not_snapshot_the_parents_large_write_set() {
        // A compile-time guard on the production type makes restoring either
        // whole-Effects snapshot fail, even if its copying were left uncharged.
        trait SnapshotForbidden<A> {
            fn check() {}
        }
        impl<T: ?Sized> SnapshotForbidden<()> for T {}
        struct Copying;
        impl<T: Clone> SnapshotForbidden<Copying> for T {}
        let _ = <Effects as SnapshotForbidden<_>>::check;

        let program = Program::default();
        for n in [16, 64, 256] {
            let mut build = Builder::new(&program, Limits::default(), Purpose::MemoryReport);
            let parent = Effects {
                writes: (0..n).map(|at| format!("own-{at}")).collect(),
                ..Effects::default()
            };
            build.contexts.push(context(parent));
            for _ in 0..n {
                build.contexts.push(context(Effects::default()));
                build.calls.push((0, build.contexts.len() - 1, ValueId(0)));
            }
            build.contexts[1].effects.writes.insert("late".to_owned());
            build.contexts[1].effects.suspension = true;
            let before = build.graph.work;
            build.effects();
            assert!(build.graph.failure.is_none());
            assert_eq!(build.contexts[0].effects.writes.len(), n + 1);
            assert!(build.contexts[0].effects.suspension);
            assert_eq!(build.graph.work - before, n + 1);
            println!(
                "memory-cost-control\teffects\tn={n}\twork={}",
                build.graph.work - before
            );
        }
    }

    #[test]
    fn unavailable_bodies_never_publish_pure_entry_summaries() {
        for abstract_declaration in [false, true] {
            for available in [false, true] {
                let mut entry = function("entry".to_owned(), Vec::new());
                entry.abstract_declaration = abstract_declaration;
                if !available {
                    entry.blocks.clear();
                }
                let program = Program {
                    funcs: vec![entry],
                    ..Program::default()
                };
                let report = analyze(&program, Limits::default());
                assert!(report.failure.is_none());
                let [summary] = report.functions.as_slice() else {
                    panic!("one entry summary")
                };
                let unknown = abstract_declaration || !available;
                assert_eq!(summary.unknown_effects, unknown);
                assert_eq!(summary.may_change_length, unknown);
                assert_eq!(summary.may_suspend, unknown);
                assert_eq!(summary.may_reenter, unknown);
            }
        }
    }

    fn caller_with_nonadjacent_raise_test(object: &HirType) -> Func {
        let mut caller = function(
            "caller#init".to_owned(),
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(1),
                },
                OpKind::Call {
                    callee: Callee::Direct("ordinary".to_owned()),
                    args: Vec::new(),
                    frame: None,
                },
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
                OpKind::Call {
                    callee: Callee::External("nts_raising".to_owned()),
                    args: Vec::new(),
                    frame: None,
                },
                OpKind::ConstInt(0),
                OpKind::Binary {
                    op: BinOp::Ne,
                    lhs: ValueId(5),
                    rhs: ValueId(6),
                },
            ],
        );
        for at in [0, 1, 4] {
            caller.values[at].ty = object.clone();
        }
        caller.values[5].ty = HirType::Int {
            bits: 32,
            signed: true,
        };
        caller.values[6].ty = caller.values[5].ty.clone();
        caller.values[7].ty = HirType::Bool;
        // The read between the call and the poll makes this unsuitable as
        // a raise edge for the call. It must still be fenced by live-before.
        caller.blocks[0].terminator = Terminator::Branch {
            cond: ValueId(7),
            then_target: BlockId(1),
            then_args: Vec::new(),
            else_target: BlockId(2),
            else_args: Vec::new(),
        };
        caller.blocks.extend((0..2).map(|_| Block {
            params: Vec::new(),
            ops: Vec::new(),
            terminator: Terminator::Return(None),
        }));
        caller
    }

    #[test]
    fn missing_outcomes_root_live_before_references_and_their_held_graph() {
        for may_raise in [false, true] {
            let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
            let caller = caller_with_nonadjacent_raise_test(&object);
            let kinds = if may_raise {
                vec![OpKind::Call {
                    callee: Callee::External("nts_raise".to_owned()),
                    args: Vec::new(),
                    frame: None,
                }]
            } else {
                Vec::new()
            };
            // Same ordinary name and void return type in both programs. Only
            // the actual placed body supplies (or defeats) NoRaise evidence.
            let ordinary = function("ordinary".to_owned(), kinds);
            let program = Program {
                funcs: vec![caller, ordinary],
                layouts: vec![Layout {
                    types: vec![super::super::super::TypeId(7)],
                    name: "held".to_owned(),
                    interfaces: Vec::new(),
                    base: None,
                    methods: BTreeMap::new(),
                    fields: vec![super::super::super::Field {
                        name: super::super::super::PropertyKey::from("child"),
                        ty: object,
                        readonly: false,
                        written: None,
                        declared_by: None,
                    }],
                }],
                ..Program::default()
            };
            let report = analyze(&program, Limits::default());
            assert!(report.failure.is_none(), "{:?}", report.failure);
            let sites: Vec<_> = report
                .sites
                .iter()
                .filter(|site| site.id.function == "caller#init")
                .collect();
            assert_eq!(sites.len(), 2);
            if may_raise {
                assert!(sites.iter().all(|site| {
                    site.obligations
                        .iter()
                        .any(|why| matches!(why, Reason::MissingOutcome(_)))
                }));
                let fence = report
                    .outcomes
                    .iter()
                    .find(|outcome| outcome.function == "caller#init" && outcome.value == 3)
                    .expect("the call without a recognized raise edge has an outcome fence");
                assert_eq!(fence.raised_target, None);
                assert!(fence.live.contains(&0));
                assert!(
                    !fence.live.contains(&1),
                    "held graph is rooted transitively, not by a last local use"
                );
                assert!(
                    report
                        .proofs
                        .iter()
                        .any(|proof| proof.object == fence.payload)
                );
            } else {
                assert!(sites.iter().all(|site| site.home == Home::Frame));
                assert!(report.outcomes.is_empty());
            }
        }
    }

    #[test]
    fn missing_outcomes_include_last_use_operands() {
        let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let mut caller = function(
            "caller#init".to_owned(),
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::Call {
                    callee: Callee::External("nts_raise".to_owned()),
                    args: vec![ValueId(0)],
                    frame: None,
                },
            ],
        );
        caller.values[0].ty = object;
        let report = analyze(
            &Program {
                funcs: vec![caller],
                ..Program::default()
            },
            Limits::default(),
        );
        assert!(report.failure.is_none());
        assert_eq!(report.outcomes.len(), 1);
        assert_eq!(report.outcomes[0].live, [0]);
        assert!(
            report.sites[0]
                .obligations
                .iter()
                .any(|why| matches!(why, Reason::MissingOutcome(_)))
        );
    }

    #[test]
    fn recursive_activations_keep_recent_and_older_instances() {
        let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let init = function(
            "root#init".to_owned(),
            vec![OpKind::Call {
                callee: Callee::Direct("recursive".to_owned()),
                args: Vec::new(),
                frame: None,
            }],
        );
        let mut recursive = function(
            "recursive".to_owned(),
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::Call {
                    callee: Callee::Direct("recursive".to_owned()),
                    args: Vec::new(),
                    frame: None,
                },
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
            ],
        );
        recursive.values[0].ty = object;
        let report = analyze(
            &Program {
                funcs: vec![init, recursive],
                ..Program::default()
            },
            Limits::default(),
        );
        assert!(report.failure.is_none());
        assert!(matches!(
            report.sites[0].multiplicity,
            Multiplicity::Unbounded { .. }
        ));
        let value = report
            .values
            .iter()
            .find(|value| value.function == "recursive" && value.value == 0)
            .expect("the recursive producer is in the complete inventory");
        assert!(value.aliases.iter().any(|alias| alias.ends_with(":recent")));
        assert!(value.aliases.iter().any(|alias| alias.ends_with(":older")));
    }

    #[test]
    fn a_loop_call_reexecutes_an_acyclic_callee_site() {
        let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let mut init = function(
            "root#init".to_owned(),
            vec![
                OpKind::ConstBool(true),
                OpKind::Call {
                    callee: Callee::Direct("factory".to_owned()),
                    args: Vec::new(),
                    frame: None,
                },
            ],
        );
        init.values[0].ty = HirType::Bool;
        init.values[1].ty = object.clone();
        init.blocks = vec![
            Block {
                params: Vec::new(),
                ops: vec![ValueId(0)],
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: vec![ValueId(1)],
                terminator: Terminator::Branch {
                    cond: ValueId(0),
                    then_target: BlockId(1),
                    then_args: Vec::new(),
                    else_target: BlockId(2),
                    else_args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: Vec::new(),
                terminator: Terminator::Return(Some(ValueId(1))),
            },
        ];
        let mut factory = function(
            "factory".to_owned(),
            vec![OpKind::ObjectNew {
                frame: false,
                region: None,
            }],
        );
        factory.values[0].ty = object.clone();
        factory.return_type = object;
        factory.blocks[0].terminator = Terminator::Return(Some(ValueId(0)));
        let report = analyze(
            &Program {
                funcs: vec![init, factory],
                ..Program::default()
            },
            Limits::default(),
        );
        assert!(report.failure.is_none());
        assert!(
            report
                .sites
                .iter()
                .all(|site| matches!(site.multiplicity, Multiplicity::Unbounded { .. }))
        );
        assert!(report.sites.iter().all(|site| site.home != Home::Frame));
    }

    /// A layout with one field. A numeric field holds no reference, so no
    /// collector root interferes when construction repeats the producer.
    fn boxed(field: HirType) -> (HirType, Layout) {
        let id = super::super::super::TypeId(7);
        (
            HirType::Managed(ManagedType::Object(id)),
            Layout {
                types: vec![id],
                name: "Box".to_owned(),
                fields: vec![super::super::super::Field {
                    name: "text".into(),
                    ty: field,
                    readonly: false,
                    written: None,
                    declared_by: None,
                }],
                methods: BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            },
        )
    }

    fn call(name: &str) -> OpKind {
        OpKind::Call {
            callee: Callee::Direct(name.to_owned()),
            args: Vec::new(),
            frame: None,
        }
    }

    /// `root#init` runs `body`'s ops in block 1, which loops to itself when
    /// `looped`, between an entry block and a returning exit.
    fn looping(name: &str, ops: Vec<OpKind>, looped: bool) -> Func {
        let mut kinds = vec![OpKind::ConstBool(true)];
        kinds.extend(ops);
        let count = kinds.len();
        let mut func = function(name.to_owned(), kinds);
        func.values[0].ty = HirType::Bool;
        let body = (1..count)
            .map(|at| ValueId(u32::try_from(at).expect("test value")))
            .collect();
        func.blocks = vec![
            Block {
                params: Vec::new(),
                ops: vec![ValueId(0)],
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: body,
                terminator: Terminator::Branch {
                    cond: ValueId(0),
                    then_target: BlockId(if looped { 1 } else { 2 }),
                    then_args: Vec::new(),
                    else_target: BlockId(2),
                    else_args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: Vec::new(),
                terminator: Terminator::Return(None),
            },
        ];
        func
    }

    /// A block that loops to itself receives the previous arrival's result
    /// as its own parameter, and the call's block dominates itself, so the
    /// hold ends alone cannot tell that arrival is still live when the call
    /// runs again; `Flow::live_before` can. Without the later read it is dead, and
    /// the call's own result is never live before it.
    #[test]
    fn an_earlier_arrival_read_after_the_call_is_live_at_it() {
        for (read_after, live) in [(true, true), (false, false)] {
            let mut kinds = vec![
                OpKind::ConstBool(true),
                call("make"),
                OpKind::BlockParam(0),
                call("make"),
            ];
            if read_after {
                kinds.push(OpKind::Call {
                    callee: Callee::Direct("read".to_owned()),
                    args: vec![ValueId(2)],
                    frame: None,
                });
            }
            let mut func = function("loops".to_owned(), kinds);
            func.blocks = vec![
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(0), ValueId(1)],
                    terminator: Terminator::Jump {
                        target: BlockId(1),
                        args: vec![ValueId(1)],
                    },
                },
                Block {
                    params: vec![ValueId(2)],
                    ops: if read_after {
                        vec![ValueId(3), ValueId(4)]
                    } else {
                        vec![ValueId(3)]
                    },
                    terminator: Terminator::Branch {
                        cond: ValueId(0),
                        then_target: BlockId(1),
                        then_args: vec![ValueId(3)],
                        else_target: BlockId(2),
                        else_args: Vec::new(),
                    },
                },
                Block {
                    params: Vec::new(),
                    ops: Vec::new(),
                    terminator: Terminator::Return(None),
                },
            ];
            let flow = regions::Flow::of(&func).expect("flow");
            assert_eq!(
                flow.live_before(&func, ValueId(3), &[ValueId(2), ValueId(3)]),
                live,
                "read after the call: {read_after}"
            );
            assert!(!flow.live_before(&func, ValueId(3), &[ValueId(3)]));
        }
    }

    fn site<'r>(report: &'r Report, function: &str) -> &'r Site {
        report
            .sites
            .iter()
            .find(|site| site.id.function == function && site.id.storage == Storage::Object)
            .expect("the object site")
    }

    /// A repeated activation above the frontier repeats whole frames, not
    /// instances within one: `parse` runs once per pass of the caller's loop,
    /// and its object dies in it.
    #[test]
    fn a_loop_above_the_frontier_leaves_one_instance_per_activation() {
        let (object, layout) = boxed(HirType::NUMBER);
        let root = looping("root#init", vec![call("parse")], true);
        let mut parse = function(
            "parse".to_owned(),
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
            ],
        );
        parse.values[0].ty = object;
        parse.values[1].ty = HirType::NUMBER;
        let report = analyze(
            &Program {
                funcs: vec![root, parse],
                layouts: vec![layout],
                ..Program::default()
            },
            Limits::default(),
        );
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let scanner = site(&report, "parse");
        assert!(
            matches!(&scanner.multiplicity, Multiplicity::One { .. }),
            "{:?}",
            scanner.multiplicity
        );
        assert_eq!(scanner.home, Home::Frame, "{:?}", scanner.obligations);
        assert_eq!(scanner.reached.edge, super::super::Edge::Scope);
    }

    /// The allocation is dead on the back edge within the same frame.
    #[test]
    fn a_loop_inside_the_frontier_can_prove_one_instance() {
        let (object, layout) = boxed(HirType::NUMBER);
        let root = function("root#init".to_owned(), vec![call("parse")]);
        let mut parse = looping(
            "parse",
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldGet {
                    object: ValueId(1),
                    field: 0,
                },
            ],
            true,
        );
        parse.values[1].ty = object;
        parse.values[2].ty = HirType::NUMBER;
        let report = analyze(
            &Program {
                funcs: vec![root, parse],
                layouts: vec![layout],
                ..Program::default()
            },
            Limits::default(),
        );
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let made = site(&report, "parse");
        assert_eq!(made.home, Home::Frame);
        let Multiplicity::One { witness } = &made.multiplicity else {
            panic!("{:?}", made.multiplicity)
        };
        assert!(
            witness.contains("live-before values at the producer in bb1 reach no older instance"),
            "{witness}"
        );
    }

    /// Recursion between the allocation and its frontier repeats instances:
    /// every activation of `make` returns one into the same `parse` frame.
    #[test]
    fn recursion_below_the_frontier_keeps_repeated_instances() {
        let (object, layout) = boxed(HirType::NUMBER);
        let root = function("root#init".to_owned(), vec![call("parse")]);
        let mut parse = function(
            "parse".to_owned(),
            vec![
                call("make"),
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
            ],
        );
        parse.values[0].ty = object.clone();
        parse.values[1].ty = HirType::NUMBER;
        let mut make = function(
            "make".to_owned(),
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                call("make"),
            ],
        );
        make.values[0].ty = object.clone();
        make.values[1].ty = object.clone();
        make.return_type = object;
        make.blocks[0].terminator = Terminator::Return(Some(ValueId(0)));
        let report = analyze(
            &Program {
                funcs: vec![root, parse, make],
                layouts: vec![layout],
                ..Program::default()
            },
            Limits::default(),
        );
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let produced = site(&report, "make");
        assert!(
            produced
                .retention_frontier
                .starts_with("interval root#init:entry/parse"),
            "{}",
            produced.retention_frontier
        );
        assert!(produced.obligations.contains(&Reason::RepeatedInstances));
        let Multiplicity::Unbounded { witness } = &produced.multiplicity else {
            panic!("{:?}", produced.multiplicity)
        };
        assert!(
            witness.contains("recursive, reentrant or merged"),
            "{witness}"
        );
    }

    /// Literals share one immortal summary, so nine of them beside a fresh
    /// string in one field widen nothing: the fresh string keeps the frame of
    /// the object holding it.
    #[test]
    fn literals_in_a_field_leave_a_fresh_string_its_own_lifetime() {
        let text = HirType::Managed(ManagedType::String);
        let (object, layout) = boxed(text.clone());
        let mut kinds = vec![OpKind::ObjectNew {
            frame: false,
            region: None,
        }];
        for at in 0..9 {
            kinds.push(OpKind::ConstString(format!("literal {at}").as_str().into()));
            kinds.push(OpKind::FieldSet {
                object: ValueId(0),
                field: 0,
                value: ValueId(u32::try_from(kinds.len() - 1).expect("test value")),
            });
        }
        let fresh = u32::try_from(kinds.len()).expect("test value");
        kinds.push(OpKind::Binary {
            op: BinOp::Concat,
            lhs: ValueId(1),
            rhs: ValueId(3),
        });
        kinds.push(OpKind::FieldSet {
            object: ValueId(0),
            field: 0,
            value: ValueId(fresh),
        });
        let mut root = function("root#init".to_owned(), kinds);
        root.values[0].ty = object;
        for op in &mut root.values {
            if matches!(op.kind, OpKind::ConstString(_) | OpKind::Binary { .. }) {
                op.ty = text.clone();
            }
        }
        let report = analyze(
            &Program {
                funcs: vec![root],
                layouts: vec![layout],
                ..Program::default()
            },
            Limits::default(),
        );
        assert!(report.failure.is_none(), "{:?}", report.failure);
        assert!(
            report.alias_classes.is_empty(),
            "{:?}",
            report.alias_classes
        );
        let holder = site(&report, "root#init");
        let made = report
            .sites
            .iter()
            .find(|site| site.id.storage == Storage::String)
            .expect("the fresh string");
        assert_eq!(made.retention_frontier, "frame root#init:entry");
        assert!(!made.obligations.contains(&Reason::WeakUnionBudget));
        let owner = super::super::Holder::Site {
            id: holder.id.clone(),
            context: holder.context_id,
        };
        assert!(
            made.holders.iter().any(|hold| hold.holder == owner),
            "{:?}",
            made.holders
        );
        assert_eq!(holder.home, Home::Frame, "{:?}", holder.obligations);
    }

    /// A function that allocates a `Box` and returns it, calling `calls` first.
    fn returning(name: &str, calls: &[&str]) -> Func {
        let (object, _) = boxed(HirType::NUMBER);
        let mut kinds = vec![OpKind::ObjectNew {
            frame: false,
            region: None,
        }];
        kinds.extend(calls.iter().map(|callee| call(callee)));
        let mut func = function(name.to_owned(), kinds);
        for op in &mut func.values {
            op.ty = object.clone();
        }
        func.return_type = object;
        func.blocks[0].terminator = Terminator::Return(Some(ValueId(0)));
        func
    }

    fn calling(name: &str, calls: &[&str]) -> Func {
        let (object, _) = boxed(HirType::NUMBER);
        let mut func = function(
            name.to_owned(),
            calls.iter().map(|callee| call(callee)).collect(),
        );
        for op in &mut func.values {
            op.ty = object.clone();
        }
        func
    }

    fn merging(funcs: Vec<Func>) -> Report {
        let (_, layout) = boxed(HirType::NUMBER);
        let report = analyze(
            &Program {
                funcs,
                layouts: vec![layout],
                ..Program::default()
            },
            Limits {
                contexts_per_function: 2,
                ..Limits::default()
            },
        );
        assert!(report.failure.is_none(), "{:?}", report.failure);
        report
    }

    fn frontier_in<'r>(report: &'r Report, function: &str, context: &str) -> &'r str {
        &report
            .sites
            .iter()
            .find(|site| site.id.function == function && site.context == context)
            .unwrap_or_else(|| {
                panic!(
                    "{function} in {context}: {:?}",
                    report
                        .sites
                        .iter()
                        .map(|site| &site.context)
                        .collect::<Vec<_>>()
                )
            })
            .retention_frontier
    }

    /// A merged context returns to whichever caller called it, so only the
    /// callers' common chain bounds what it returns: the root here, never
    /// `a` or `b`, and no one call's interval. Each caller-specific context's
    /// result is held for one arrival of its call in its caller.
    #[test]
    fn a_merged_context_returns_only_to_its_callers_common_chain() {
        let report = merging(vec![
            calling("root#init", &["a", "b"]),
            calling("a", &["helper", "helper", "helper"]),
            calling("b", &["helper"]),
            returning("helper", &[]),
        ]);
        assert_eq!(
            frontier_in(&report, "helper", "helper:merged"),
            "frame root#init:entry"
        );
        assert_eq!(
            frontier_in(&report, "helper", "root#init:entry/a:%0/helper:%0"),
            "interval root#init:entry/a:%0:%0"
        );
    }

    /// A merged context also called from its own subtree has no settled
    /// chain: it keeps the one it was built with, and its returns stay
    /// `ContextBudget`.
    #[test]
    fn a_merged_context_called_from_its_own_subtree_keeps_its_budget() {
        let report = merging(vec![
            calling("root#init", &["helper", "helper", "helper"]),
            returning("helper", &["inner"]),
            calling("inner", &["helper"]),
        ]);
        let merged = report
            .context_views()
            .find(|context| context.merged && context.function == "helper")
            .expect("helper's merged context")
            .id;
        assert!(
            report
                .context_arrivals()
                .any(|arrival| arrival.child == merged
                    && report
                        .context(arrival.parent)
                        .is_some_and(|parent| parent.function == "inner")),
            "the merged context is called from its own subtree"
        );
        assert_eq!(
            frontier_in(&report, "helper", "helper:merged"),
            "unknown frontier: ContextBudget"
        );
    }

    /// Each merged level here waits for the one above it, one pass each. A
    /// chain the passes settle publishes its common chains; one deeper than
    /// they reach publishes none anywhere, so every merged context keeps
    /// `ContextBudget`.
    #[test]
    fn merged_chains_deeper_than_the_passes_publish_nothing() {
        for (levels, settled) in [(3, true), (10, false)] {
            let names: Vec<String> = (0..levels).map(|at| format!("h{at}")).collect();
            let root: Vec<&str> = names.iter().flat_map(|name| [name.as_str(); 3]).collect();
            let mut funcs = vec![calling("root#init", &root)];
            for at in 0..levels {
                let below: Vec<&str> = if at == 0 {
                    Vec::new()
                } else {
                    vec![names[at - 1].as_str()]
                };
                funcs.push(returning(&names[at], &below));
            }
            let report = merging(funcs);
            for name in &names {
                let frontier = frontier_in(&report, name, &format!("{name}:merged"));
                if settled {
                    assert_eq!(frontier, "frame root#init:entry", "{levels}: {name}");
                } else {
                    assert_eq!(
                        frontier, "unknown frontier: ContextBudget",
                        "{levels}: {name}"
                    );
                }
            }
        }
    }

    /// An `unknown[]` the collector may walk, holding an object whose field
    /// holds a leaf, beside an unrelated leaf (value 7).
    fn collector_root_program() -> Program {
        let leaf_id = super::super::super::TypeId(8);
        let holder_id = super::super::super::TypeId(9);
        let leaf = HirType::Managed(ManagedType::Object(leaf_id));
        let holder = HirType::Managed(ManagedType::Object(holder_id));
        let field = |name: &str, ty| super::super::super::Field {
            name: name.into(),
            ty,
            readonly: false,
            written: None,
            declared_by: None,
        };
        let layout = |id, name: &str, fields| Layout {
            types: vec![id],
            name: name.to_owned(),
            fields,
            methods: BTreeMap::new(),
            interfaces: Vec::new(),
            base: None,
        };
        let mut root = function(
            "root#init".to_owned(),
            vec![
                OpKind::ConstInt(1),
                OpKind::ArrayNew {
                    length: ValueId(0),
                    fill: super::super::super::ArrayFill::Filled,
                    region: None,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldSet {
                    object: ValueId(2),
                    field: 0,
                    value: ValueId(3),
                },
                OpKind::ConstInt(0),
                OpKind::ArraySet {
                    array: ValueId(1),
                    index: ValueId(5),
                    value: ValueId(2),
                    checked: false,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
            ],
        );
        root.values[0].ty = HirType::NUMBER;
        root.values[1].ty = HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)));
        root.values[2].ty = holder;
        root.values[3].ty = leaf.clone();
        root.values[5].ty = HirType::NUMBER;
        root.values[7].ty = leaf.clone();
        Program {
            funcs: vec![root],
            layouts: vec![
                layout(leaf_id, "Leaf", vec![field("n", HirType::NUMBER)]),
                layout(holder_id, "Holder", vec![field("child", leaf)]),
            ],
            ..Program::default()
        }
    }

    fn collection_projection_work(width: u32) -> usize {
        let collection = HirType::Managed(ManagedType::Table(
            Box::new(HirType::Managed(ManagedType::String)),
            Box::new(HirType::Erased),
        ));
        let mut root = function(
            "projection#init".to_owned(),
            (0..=width)
                .map(|_| OpKind::Call {
                    callee: Callee::External("nts_table_new".to_owned()),
                    args: Vec::new(),
                    frame: None,
                })
                .chain((0..=width).map(|_| OpKind::Convert(ValueId(0))))
                .collect(),
        );
        for op in &mut root.values {
            op.ty = collection.clone();
        }
        let program = Program {
            funcs: vec![root],
            ..Program::default()
        };
        let mut build = solved(&program, Limits::default(), Purpose::Contents);
        let context = build.contexts_of[0][0];
        let join = build.graph.node();
        for site in 1..=width {
            let node = build.value(context, ValueId(site));
            build.graph.copy(node, join);
        }
        let payload = build.graph.node();
        build.graph.payload(payload, ValueFact::undefined());
        build.graph.event = Some(super::super::events::Origin {
            context,
            value: ValueId(0),
        });
        let first = build.value(context, ValueId(0));
        build.graph.store(first, Slot::Values, payload);
        let first_alias = width + 1;
        let ambiguous_alias = 2 * width + 1;
        for alias in first_alias..=ambiguous_alias {
            let node = build.graph.node();
            build.graph.copy(join, node);
            build.contexts[context].values.insert(ValueId(alias), node);
            build.graph.event = Some(super::super::events::Origin {
                context,
                value: ValueId(alias),
            });
            build.graph.store(node, Slot::Values, payload);
        }
        build.graph.event = None;
        let ambiguous = build.value(context, ValueId(ambiguous_alias));
        build.graph.insert(ambiguous, OUTSIDE);
        build.graph.solve();
        let representative = *build.graph.values[join]
            .objects
            .first()
            .expect("the joined values have an allocation class");
        let sites: BTreeSet<_> = build
            .graph
            .class_members(representative)
            .iter()
            .filter_map(|&object| build.collection_site(object))
            .collect();
        assert_eq!(sites.len(), width as usize);

        let before = build.graph.work;
        let facts = build.project_contents().expect("collection facts");
        assert_eq!(facts.allocations.len(), width as usize + 1);
        let writers = |site: usize| {
            facts.allocations[site]
                .writers(CollectionSlot::Value)
                .into_iter()
                .map(|writer| (writer.operation, writer.fact))
                .collect::<Vec<_>>()
        };
        let common: Vec<_> = (first_alias..=ambiguous_alias)
            .map(|value| (ValueId(value), ValueFact::undefined()))
            .collect();
        assert_eq!(writers(1), common);
        assert_eq!(writers(0), [(ValueId(0), ValueFact::undefined())]);
        for alias in first_alias..ambiguous_alias {
            assert_eq!(
                facts.slots[&(0, ValueId(alias), CollectionSlot::Value)],
                ValueFact::undefined()
            );
            assert!(facts.raw.contains(&(0, ValueId(alias))));
        }
        assert_eq!(
            facts.slots[&(0, ValueId(ambiguous_alias), CollectionSlot::Value)],
            ValueFact::Unknown(Unknown::AmbiguousIdentity)
        );
        assert!(!facts.raw.contains(&(0, ValueId(ambiguous_alias))));
        build.graph.work - before
    }

    #[test]
    fn collection_projection_shares_the_widened_sites_between_values() {
        let small = collection_projection_work(128);
        let large = collection_projection_work(256);
        assert!(
            large <= 2 * small + 32,
            "projection work: {small} → {large}"
        );
    }

    #[test]
    fn contents_stops_constructing_when_the_work_budget_expires() {
        let program = collector_root_program();
        let mut build = Builder::new(&program, Limits::default(), Purpose::Contents);
        let limit = build.graph.work + 1;
        build.graph.work_limit = limit;

        let mut build = solve(build);
        assert_eq!(build.graph.failure, Some(Reason::WorkBudget));
        assert_eq!(build.graph.work, limit);
        assert!(build.allocations.is_empty());
        assert!(build.project_contents().is_none());
    }

    /// The runtime's roots are an obligation column: an `unknown[]` the
    /// collector may walk, the object in its elements and that object's
    /// field child all carry `RuntimeRootContract` and stay off the frame; an
    /// unrelated object in the same frame does not.
    #[test]
    fn everything_a_collector_root_reaches_carries_the_runtime_obligation() {
        let report = analyze(&collector_root_program(), Limits::default());
        assert!(report.failure.is_none(), "{:?}", report.failure);
        let site = |value: u32| {
            report
                .sites
                .iter()
                .find(|site| site.id.value == value)
                .expect("the site")
        };
        for held in [1, 2, 3] {
            let held = site(held);
            assert!(
                held.obligations.contains(&Reason::RuntimeRootContract),
                "{held:?}"
            );
            assert_ne!(held.home, Home::Frame, "{held:?}");
            assert_eq!(held.retention_frontier, "frame root#init:entry");
        }
        let free = site(7);
        assert!(
            !free.obligations.contains(&Reason::RuntimeRootContract),
            "{free:?}"
        );
        assert_eq!(free.home, Home::Frame, "{free:?}");
    }

    /// The collector's roots are charged before the fail-closed point: a
    /// budget that covers every stage but the walk fails the whole analysis,
    /// so no completed frame proof, frontier or home is published beside the
    /// failure. With exactly enough budget the same program completes.
    #[test]
    fn a_budget_spent_at_the_collector_roots_publishes_no_completed_proof() {
        let program = collector_root_program();
        let run = |budget: Option<usize>| {
            let mut build = Builder::new(&program, Limits::default(), Purpose::MemoryReport);
            let context = build.context(0, None, None);
            build.body(context);
            build.graph.solve();
            let before = build.graph.work;
            if let Some(budget) = budget {
                build.graph.work_limit = before + budget;
            }
            (before, build.finish(Memory::ReferenceCounting))
        };
        let stage = |report: &Report, name: &str| {
            report
                .stages
                .iter()
                .find(|(stage, _)| stage == name)
                .map(|(_, work)| *work)
        };
        let (before, whole) = run(None);
        assert!(whole.failure.is_none(), "{:?}", whole.failure);
        let walk = stage(&whole, "collector-roots").expect("the roots stage");
        assert!(walk > 0, "{:?}", whole.stages);
        let needed = whole.work - before - stage(&whole, "store-order").unwrap_or(0);
        let (_, exact) = run(Some(needed));
        assert!(exact.failure.is_none(), "{:?}", exact.stages);
        assert!(exact.sites.iter().any(|site| site.home == Home::Frame));
        let (_, late) = run(Some(needed - 1));
        assert!(matches!(late.failure, Some(Reason::WorkBudget)));
        // Every stage before the walk completed; the walk's charge failed.
        assert_eq!(stage(&late, "report"), stage(&whole, "report"));
        assert_eq!(
            stage(&late, "collector-roots"),
            Some(0),
            "{:?}",
            late.stages
        );
        assert!(
            late.proofs
                .iter()
                .all(|proof| proof.bound.starts_with("outside ")),
            "{:?}",
            late.proofs
        );
        assert!(
            late.frontiers
                .iter()
                .all(|frontier| frontier.ends.is_err() && frontier.interval.is_err())
        );
        for site in &late.sites {
            assert_ne!(site.home, Home::Frame, "{site:?}");
            assert!(site.collector_root.is_some(), "{site:?}");
        }
    }

    #[test]
    fn retained_reactions_and_suspended_frames_publish_unbounded_multiplicity() {
        for suspension in [false, true] {
            let mut body = function(
                "root#init".to_owned(),
                vec![
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                    if suspension {
                        OpKind::Suspend {
                            promise: Some(ValueId(0)),
                            frame: ValueId(1),
                            resume: "resume".to_owned(),
                            shared: false,
                        }
                    } else {
                        OpKind::PromiseSubscribe {
                            promise: ValueId(0),
                            reaction: ValueId(1),
                            slot: 0,
                        }
                    },
                ],
            );
            for at in [0, 1] {
                body.values[at].ty =
                    HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
            }
            let report = analyze(
                &Program {
                    funcs: vec![body],
                    ..Program::default()
                },
                Limits::default(),
            );
            assert!(report.failure.is_none());
            assert_eq!(report.sites.len(), 2);
            assert!(
                report
                    .sites
                    .iter()
                    .all(|site| matches!(site.multiplicity, Multiplicity::Unbounded { .. }))
            );
            assert!(report.sites.iter().all(|site| site.home != Home::Frame));
            assert!(!report.outcomes.is_empty());
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one capture-order cross product over writes and retention"
    )]
    fn capture_order_reads_the_shared_writer_versions_and_keeps_retained_unknown() {
        let cell_id = super::super::super::TypeId(super::super::super::SYNTHETIC_CELLS);
        let env_id = super::super::super::TypeId(super::super::super::SYNTHETIC_CLOSURES);
        let cell = HirType::Managed(ManagedType::Object(cell_id));
        let environment = HirType::Managed(ManagedType::Object(env_id));
        for write_after in [false, true] {
            for retained in [false, true] {
                let mut body = function(
                    "root#init".to_owned(),
                    vec![
                        OpKind::ObjectNew {
                            frame: false,
                            region: None,
                        },
                        OpKind::ConstInt(1),
                        OpKind::FieldSet {
                            object: ValueId(0),
                            field: 0,
                            value: ValueId(1),
                        },
                        OpKind::ObjectNew {
                            frame: false,
                            region: None,
                        },
                        OpKind::FieldSet {
                            object: ValueId(3),
                            field: 0,
                            value: ValueId(0),
                        },
                        OpKind::ConstInt(3),
                        OpKind::FieldSet {
                            object: ValueId(0),
                            field: 0,
                            value: ValueId(5),
                        },
                    ],
                );
                body.values[0].ty = cell.clone();
                body.values[3].ty = environment.clone();
                body.values[1].ty = HirType::NUMBER;
                body.values[5].ty = HirType::NUMBER;
                if !write_after {
                    body.blocks[0].ops = vec![
                        ValueId(0),
                        ValueId(1),
                        ValueId(2),
                        ValueId(3),
                        ValueId(5),
                        ValueId(6),
                        ValueId(4),
                    ];
                }
                if retained {
                    body.blocks[0].terminator = Terminator::Return(Some(ValueId(3)));
                    body.return_type = environment.clone();
                }
                let field = |name: &str, ty, readonly| super::super::super::Field {
                    name: name.into(),
                    ty,
                    readonly,
                    written: None,
                    declared_by: None,
                };
                let program = Program {
                    funcs: vec![body],
                    layouts: vec![
                        Layout {
                            types: vec![cell_id],
                            name: "binding".to_owned(),
                            fields: vec![field("value", HirType::NUMBER, false)],
                            methods: BTreeMap::new(),
                            interfaces: Vec::new(),
                            base: None,
                        },
                        Layout {
                            types: vec![env_id],
                            name: "environment".to_owned(),
                            fields: vec![field("captured", cell.clone(), true)],
                            methods: BTreeMap::new(),
                            interfaces: Vec::new(),
                            base: None,
                        },
                    ],
                    ..Program::default()
                };
                let report = analyze(&program, Limits::default());
                assert!(report.failure.is_none(), "{:?}", report.failure);
                assert_eq!(report.store_versions.len(), 3);
                assert_eq!(report.captures.len(), 1);
                let answer = &report.captures[0].later_write;
                if write_after {
                    assert!(
                        matches!(answer, super::super::LaterWrite::MayWrite { .. }),
                        "{answer:?}"
                    );
                } else if retained {
                    assert!(
                        matches!(
                            answer,
                            super::super::LaterWrite::Unknown(Reason::RetainedEnvironment(_))
                        ),
                        "{answer:?}"
                    );
                } else {
                    assert!(
                        matches!(answer, super::super::LaterWrite::ProvedNone { .. }),
                        "{answer:?}"
                    );
                }
                assert!(
                    report
                        .event_changes
                        .iter()
                        .all(|changes| *changes <= report.state_change_limit)
                );
                assert!(
                    report
                        .store_versions
                        .iter()
                        .filter(|store| store.value != 4)
                        .all(|store| store.payload.has_only(Tags::NUMBER))
                );
            }
        }
    }

    fn review_await_program(ordinary_handler_edge: bool) -> Program {
        let mut body = function(
            "review#init".to_owned(),
            vec![
                OpKind::Call {
                    callee: Callee::External("nts_promise_new".to_owned()),
                    args: Vec::new(),
                    frame: None,
                },
                OpKind::Await {
                    promise: ValueId(0),
                    rejects_to: Some(super::super::super::Rejection {
                        handler: BlockId(2),
                        args: Vec::new(),
                        reason_at: 0,
                    }),
                },
                OpKind::BlockParam(0),
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::ConstInt(3),
                OpKind::FieldSet {
                    object: ValueId(3),
                    field: 0,
                    value: ValueId(4),
                },
                OpKind::ConstUndefined,
            ],
        );
        let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        body.values[0].ty = HirType::Managed(ManagedType::Promise(Box::new(HirType::NUMBER)));
        body.values[2].ty = HirType::Erased;
        body.values[3].ty = object;
        body.values[4].ty = HirType::NUMBER;
        body.values[6].ty = HirType::Erased;
        body.blocks = vec![
            Block {
                params: Vec::new(),
                ops: vec![ValueId(0), ValueId(6), ValueId(1)],
                terminator: Terminator::Jump {
                    target: if ordinary_handler_edge {
                        BlockId(2)
                    } else {
                        BlockId(1)
                    },
                    args: if ordinary_handler_edge {
                        vec![ValueId(6)]
                    } else {
                        Vec::new()
                    },
                },
            },
            Block {
                params: Vec::new(),
                ops: Vec::new(),
                terminator: Terminator::Return(None),
            },
            Block {
                params: vec![ValueId(2)],
                ops: vec![ValueId(3), ValueId(4), ValueId(5)],
                terminator: Terminator::Return(None),
            },
        ];
        Program {
            funcs: vec![body],
            layouts: vec![Layout {
                types: vec![super::super::super::TypeId(7)],
                name: "handler".to_owned(),
                fields: vec![super::super::super::Field {
                    name: "value".into(),
                    ty: HirType::NUMBER,
                    readonly: false,
                    written: None,
                    declared_by: None,
                }],
                methods: BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            }],
            ..Program::default()
        }
    }

    fn review_await_inventory(ordinary_handler_edge: bool) {
        let program = review_await_program(ordinary_handler_edge);
        let report =
            crate::hir::memory::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
                .into_report();
        println!(
            "review-await\tordinary={ordinary_handler_edge}\tsites={:?}\tstores={:?}\tfailure={:?}",
            report
                .sites
                .iter()
                .map(|site| site.id.value)
                .collect::<Vec<_>>(),
            report
                .store_versions
                .iter()
                .map(|store| store.value)
                .collect::<Vec<_>>(),
            report.failure
        );
        assert!(
            report
                .proofs
                .iter()
                .all(|proof| proof.bound.starts_with("outside ")),
            "failed input cannot publish a positive unfinished lifetime proof: {:?}",
            report.proofs
        );
        for site in &report.sites {
            for &at in &site.proofs {
                assert!(report.proofs[at].bound.starts_with("outside "));
            }
        }
        assert!(
            matches!(report.failure, Some(Reason::UnsupportedPhase(_))),
            "untransformed input must be named Unknown"
        );
        assert!(
            report
                .sites
                .iter()
                .all(|site| matches!(site.home, Home::Heap(Reason::UnsupportedPhase(_))))
        );
        assert!(
            report
                .sites
                .iter()
                .any(|site| site.id.function == "review#init" && site.id.value == 3),
            "the accepted public endpoint cannot omit a placed handler allocation"
        );
        assert!(
            report
                .store_versions
                .iter()
                .any(|store| store.function == "review#init" && store.value == 5),
            "the accepted public endpoint cannot omit its handler write"
        );
    }

    #[test]
    fn review_await_only_handler_subject_keeps_complete_inventory() {
        review_await_inventory(false);
    }

    #[test]
    fn review_ordinary_handler_edge_control_keeps_complete_inventory() {
        review_await_inventory(true);
    }

    #[test]
    fn review_invalid_placed_id_publishes_failure_without_panicking() {
        let mut body = function("invalid#init".to_owned(), Vec::new());
        body.blocks[0].ops.push(ValueId(99));
        let program = Program {
            funcs: vec![body],
            ..Program::default()
        };
        let report =
            crate::hir::memory::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
                .into_report();
        println!("review-invalid-placed\tfailure={:?}", report.failure);
        assert!(matches!(
            report.failure,
            Some(Reason::InvalidControlFlow(_))
        ));
        assert!(
            report
                .functions
                .iter()
                .all(|function| function.unknown_effects)
        );
    }

    fn review_operand_program(kind: &str, invalid: bool) -> Program {
        let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let mut body = function(
            "operand#init".to_owned(),
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(if invalid && kind == "store" { 99 } else { 1 }),
                },
            ],
        );
        body.values[0].ty = object.clone();
        body.values[1].ty = object.clone();
        match kind {
            "return" => {
                body.blocks[0].ops = vec![ValueId(0)];
                body.blocks[0].terminator =
                    Terminator::Return(Some(ValueId(if invalid { 99 } else { 0 })));
                body.return_type = object.clone();
            }
            "condition" => {
                body.values.push(Op {
                    kind: OpKind::ConstBool(true),
                    ty: HirType::Bool,
                    origin: origin(),
                });
                body.blocks = vec![
                    Block {
                        params: Vec::new(),
                        ops: vec![ValueId(0), ValueId(3)],
                        terminator: Terminator::Branch {
                            cond: ValueId(if invalid { 99 } else { 3 }),
                            then_target: BlockId(1),
                            then_args: Vec::new(),
                            else_target: BlockId(2),
                            else_args: Vec::new(),
                        },
                    },
                    Block {
                        params: Vec::new(),
                        ops: Vec::new(),
                        terminator: Terminator::Return(None),
                    },
                    Block {
                        params: Vec::new(),
                        ops: Vec::new(),
                        terminator: Terminator::Return(None),
                    },
                ];
            }
            "unplaced" if invalid => body.blocks[0].ops = vec![ValueId(0), ValueId(2)],
            "store" | "unplaced" => {}
            _ => panic!("unknown operand fixture"),
        }
        Program {
            funcs: vec![body],
            layouts: vec![Layout {
                types: vec![super::super::super::TypeId(7)],
                name: "operand-object".to_owned(),
                fields: vec![super::super::super::Field {
                    name: super::super::super::PropertyKey::from("child"),
                    ty: object,
                    readonly: false,
                    written: None,
                    declared_by: None,
                }],
                methods: BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            }],
            ..Program::default()
        }
    }

    fn review_operand(kind: &str, invalid: bool) {
        let program = review_operand_program(kind, invalid);
        let report = super::super::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
            .into_report();
        println!(
            "review-operand\tkind={kind}\tinvalid={invalid}\tfailure={:?}\tsites={}",
            report.failure,
            report.sites.len()
        );
        let expected = if kind == "store" || (kind == "unplaced" && !invalid) {
            2
        } else {
            1
        };
        assert_eq!(
            report.sites.len(),
            expected,
            "all actually placed allocations remain inventoried"
        );
        if invalid {
            assert!(matches!(
                report.failure,
                Some(Reason::InvalidControlFlow(_))
            ));
            assert!(
                report
                    .sites
                    .iter()
                    .all(|site| matches!(site.home, Home::Heap(Reason::InvalidControlFlow(_))))
            );
            assert!(
                report
                    .proofs
                    .iter()
                    .all(|proof| proof.bound.starts_with("outside "))
            );
            assert!(
                report
                    .functions
                    .iter()
                    .all(|function| function.unknown_effects)
            );
        } else {
            verify::verify(&program).expect("the one-difference operand control verifies");
            assert!(report.failure.is_none(), "{:?}", report.failure);
            if kind == "return" {
                assert_ne!(report.functions[0].returned, Vec::<String>::new());
            }
        }
    }

    #[test]
    fn review_operand_missing_store_value_is_unknown_not_a_panic() {
        review_operand("store", true);
    }
    #[test]
    fn review_operand_store_control_preserves_both_objects() {
        review_operand("store", false);
    }
    #[test]
    fn review_operand_missing_return_value_is_unknown_not_a_panic() {
        review_operand("return", true);
    }
    #[test]
    fn review_operand_return_control_keeps_the_alias() {
        review_operand("return", false);
    }
    #[test]
    fn review_operand_missing_condition_is_unknown_not_a_proof() {
        review_operand("condition", true);
    }
    #[test]
    fn review_operand_condition_control_keeps_its_allocation() {
        review_operand("condition", false);
    }
    #[test]
    fn review_operand_unplaced_definition_is_unknown_not_a_panic() {
        review_operand("unplaced", true);
    }
    #[test]
    fn review_operand_placed_definition_control_keeps_its_store() {
        review_operand("unplaced", false);
    }

    fn review_global_program(write: bool, invalid: bool) -> Program {
        let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let global = if invalid { 99 } else { 0 };
        let mut body = function(
            "global#init".to_owned(),
            vec![
                OpKind::Param(0),
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldSet {
                    object: ValueId(1),
                    field: 0,
                    value: ValueId(2),
                },
                OpKind::FieldSet {
                    object: ValueId(2),
                    field: 0,
                    value: ValueId(0),
                },
                OpKind::GlobalSet {
                    global: if write { global } else { 0 },
                    value: ValueId(1),
                },
                OpKind::GlobalGet(if write { 0 } else { global }),
            ],
        );
        for at in [0, 1, 2, 6] {
            body.values[at].ty = object.clone();
        }
        body.params.push(super::super::super::Param {
            name: "unplaced-abi".to_owned(),
            ty: object.clone(),
            origin: origin(),
            shape: super::super::super::ParamShape::Ordinary,
            known: facts::Facts::TOP,
            written: None,
        });
        body.blocks[0].ops.remove(0);
        body.blocks[0].terminator = Terminator::Return(Some(ValueId(6)));
        body.return_type = object.clone();
        Program {
            funcs: vec![body],
            globals: vec![super::super::super::Global {
                name: "slot".to_owned(),
                ty: object.clone(),
                written: None,
                constant: false,
                initial: 0.0,
                exported: false,
                deferred: true,
                origin: origin(),
            }],
            layouts: vec![Layout {
                types: vec![super::super::super::TypeId(7)],
                name: "global-object".to_owned(),
                fields: vec![super::super::super::Field {
                    name: "child".into(),
                    ty: object,
                    readonly: false,
                    written: None,
                    declared_by: None,
                }],
                methods: BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            }],
            ..Program::default()
        }
    }

    fn review_global(write: bool, invalid: bool) {
        let program = review_global_program(write, invalid);
        let report = super::super::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
            .into_report();
        println!(
            "review-global\twrite={write}\tinvalid={invalid}\tfailure={:?}\tsites={}\tvalues={}",
            report.failure,
            report.sites.len(),
            report.values.len()
        );
        assert_eq!(
            report.sites.len(),
            2,
            "both placed allocations remain inventoried"
        );
        assert!(
            report.values.iter().any(|value| value.value == 0),
            "the actual unplaced ABI definition remains inventoried"
        );
        if invalid {
            assert!(matches!(
                report.failure,
                Some(Reason::InvalidControlFlow(_))
            ));
            assert!(
                report
                    .sites
                    .iter()
                    .all(|site| matches!(site.home, Home::Heap(Reason::InvalidControlFlow(_))))
            );
            assert!(
                report
                    .proofs
                    .iter()
                    .all(|proof| proof.bound.starts_with("outside "))
            );
            assert!(
                report
                    .values
                    .iter()
                    .all(|value| matches!(value.payload, ValueFact::Unknown(_)))
            );
            assert!(
                report
                    .functions
                    .iter()
                    .all(|function| function.unknown_effects
                        && function.may_change_length
                        && function.may_suspend
                        && function.may_reenter)
            );
            assert!(report.captures.iter().all(|capture| matches!(
                capture.later_write,
                super::super::LaterWrite::Unknown(_)
            )));
            assert!(
                report
                    .frontiers
                    .iter()
                    .all(|frontier| frontier.ends.is_err())
            );
        } else {
            verify::verify(&program).expect("the one-difference global control verifies");
            assert!(report.failure.is_none(), "{:?}", report.failure);
            let stored = report
                .values
                .iter()
                .find(|value| value.value == 1)
                .expect("stored allocation");
            let loaded = report
                .values
                .iter()
                .find(|value| value.value == 6)
                .expect("loaded global");
            assert_ne!(stored.aliases, Vec::<String>::new());
            assert!(
                stored
                    .aliases
                    .iter()
                    .all(|alias| loaded.aliases.contains(alias)),
                "the actual global retains the stored alias"
            );
        }
    }

    #[test]
    fn review_global_missing_get_is_unknown_not_a_panic() {
        review_global(false, true);
    }
    #[test]
    fn review_global_get_control_keeps_the_actual_alias() {
        review_global(false, false);
    }
    #[test]
    fn review_global_missing_set_is_unknown_not_a_panic() {
        review_global(true, true);
    }
    #[test]
    fn review_global_set_control_keeps_the_actual_alias() {
        review_global(true, false);
    }
    #[test]
    fn review_global_verifier_rejects_missing_get_before_type_reads() {
        assert!(verify::verify(&review_global_program(false, true)).is_err());
    }
    #[test]
    fn review_global_verifier_rejects_missing_set_before_type_reads() {
        assert!(verify::verify(&review_global_program(true, true)).is_err());
    }
    #[test]
    fn review_global_orphan_metadata_is_not_a_live_operand() {
        let mut program = review_global_program(false, false);
        program.funcs[0].values.push(Op {
            kind: OpKind::GlobalGet(99),
            ty: HirType::Erased,
            origin: origin(),
        });
        let report = super::super::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
            .into_report();
        assert!(report.failure.is_none(), "{:?}", report.failure);
        assert_eq!(report.sites.len(), 2);
        assert_eq!(
            report.values.len(),
            7,
            "the orphan global read is not a fact"
        );
        verify::verify(&program).expect("unplaced metadata is not executed");
    }

    #[test]
    fn review_operand_domain_charges_actual_wide_call_operands_once() {
        for n in [16, 64, 256] {
            let mut kinds = vec![OpKind::ConstInt(0); n];
            kinds.push(OpKind::Call {
                callee: Callee::External("opaque".to_owned()),
                args: (0..n)
                    .map(|id| ValueId(u32::try_from(id).expect("test value")))
                    .collect(),
                frame: None,
            });
            let body = function("operand-cost".to_owned(), kinds);
            let (failure, work) = operand_domain(&Program::default(), &body);
            assert!(failure.is_none());
            assert_eq!(work, 5 * n + 4);
            println!("review-operand-domain\tn={n}\twork={work}");
        }
    }

    fn review_edge_program(args: Vec<ValueId>) -> Program {
        let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let mut body = function(
            "edge#init".to_owned(),
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::BlockParam(0),
                OpKind::ConstInt(7),
            ],
        );
        body.values[0].ty = object.clone();
        body.values[1].ty = object.clone();
        body.values[2].ty = HirType::NUMBER;
        body.return_type = object;
        body.blocks = vec![
            Block {
                params: Vec::new(),
                ops: vec![ValueId(0), ValueId(2)],
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    args,
                },
            },
            Block {
                params: vec![ValueId(1)],
                ops: Vec::new(),
                terminator: Terminator::Return(Some(ValueId(1))),
            },
        ];
        Program {
            funcs: vec![body],
            layouts: vec![Layout {
                types: vec![super::super::super::TypeId(7)],
                name: "edge-object".to_owned(),
                fields: Vec::new(),
                methods: BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            }],
            ..Program::default()
        }
    }

    fn review_invalid_edge(args: Vec<ValueId>) {
        let program = review_edge_program(args);
        assert!(
            verify::verify(&program).is_err(),
            "the verifier refuses the same invalid edge"
        );
        let report = super::super::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
            .into_report();
        println!(
            "review-edge\tfailure={:?}\thomes={:?}\tproofs={:?}",
            report.failure,
            report
                .sites
                .iter()
                .map(|site| &site.home)
                .collect::<Vec<_>>(),
            report.proofs
        );
        assert!(matches!(
            report.failure,
            Some(Reason::InvalidControlFlow(_))
        ));
        assert_eq!(
            report.sites.len(),
            1,
            "the actual allocation inventory stays complete"
        );
        assert!(
            report
                .sites
                .iter()
                .all(|site| matches!(site.home, Home::Heap(_)))
        );
        assert!(
            report
                .proofs
                .iter()
                .all(|proof| proof.bound.starts_with("outside "))
        );
    }

    #[test]
    fn review_edge_missing_argument_cannot_publish_frame_permission() {
        review_invalid_edge(Vec::new());
    }

    #[test]
    fn review_edge_excess_argument_is_not_silently_discarded() {
        review_invalid_edge(vec![ValueId(0), ValueId(0)]);
    }

    #[test]
    fn review_edge_missing_operand_publishes_unknown_without_panicking() {
        review_invalid_edge(vec![ValueId(99)]);
    }

    #[test]
    fn review_edge_incompatible_operand_uses_the_verifiers_type_authority() {
        review_invalid_edge(vec![ValueId(2)]);
    }

    #[test]
    fn review_edge_matching_argument_control_keeps_the_returned_alias() {
        let program = review_edge_program(vec![ValueId(0)]);
        verify::verify(&program).expect("the canonical matching edge verifies");
        let report = super::super::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
            .into_report();
        assert!(report.failure.is_none());
        let value = |id| {
            report
                .values
                .iter()
                .find(|v| v.function == "edge#init" && v.value == id)
                .expect("both definitions are in the complete inventory")
        };
        assert_ne!(value(0).aliases, Vec::<String>::new());
        assert_eq!(value(0).aliases, value(1).aliases);
    }

    #[test]
    fn review_edge_main_verifier_rejects_both_short_and_long_edges() {
        for args in [Vec::new(), vec![ValueId(0), ValueId(0)]] {
            let found = args.len();
            let program = review_edge_program(args);
            let errors =
                verify::verify(&program).expect_err("an edge must supply exactly one value");
            println!("main-edge-verifier\tfound={found}\terrors={errors:?}");
            assert!(errors.iter().any(|error| matches!(error,
                verify::Invalid::ArgumentCount { target: BlockId(1), expected: 1, found: actual, .. }
                    if *actual == found)));
        }
    }

    #[test]
    fn review_edge_verifier_names_source_block_branch_side_and_both_counts() {
        let mut program = review_edge_program(Vec::new());
        let body = &mut program.funcs[0];
        body.values.push(Op {
            kind: OpKind::ConstBool(true),
            ty: HirType::Bool,
            origin: origin(),
        });
        body.blocks[0].ops.push(ValueId(3));
        body.blocks[0].terminator = Terminator::Branch {
            cond: ValueId(3),
            then_target: BlockId(1),
            then_args: Vec::new(),
            else_target: BlockId(1),
            else_args: vec![ValueId(0), ValueId(0)],
        };
        let errors = verify::verify(&program).expect_err("both branch edges have the wrong arity");
        let edges: Vec<_> = errors
            .iter()
            .filter_map(|error| match error {
                verify::Invalid::ArgumentCount {
                    from,
                    edge,
                    target,
                    expected,
                    found,
                    ..
                } => Some((*from, *edge, *target, *expected, *found)),
                _ => None,
            })
            .collect();
        assert_eq!(
            edges,
            [
                (BlockId(0), "then", BlockId(1), 1, 0),
                (BlockId(0), "else", BlockId(1), 1, 2)
            ]
        );
    }

    fn review_dispatch_body(name: &str, writes: bool, raises: bool) -> Func {
        let receiver = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let child = HirType::Managed(ManagedType::Object(super::super::super::TypeId(9)));
        let mut body = function(
            name.to_owned(),
            vec![
                OpKind::Param(0),
                OpKind::Param(1),
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: u32::from(!writes),
                },
            ],
        );
        body.values[0].ty = receiver.clone();
        body.values[1].ty = child.clone();
        body.values[2].ty = child.clone();
        body.params = [receiver, child.clone()]
            .into_iter()
            .enumerate()
            .map(|(at, ty)| super::super::super::Param {
                name: format!("arg{at}"),
                ty,
                origin: origin(),
                shape: super::super::super::ParamShape::Ordinary,
                known: facts::Facts::TOP,
                written: None,
            })
            .collect();
        if writes {
            body.values.push(Op {
                kind: OpKind::FieldSet {
                    object: ValueId(0),
                    field: 2,
                    value: ValueId(1),
                },
                ty: HirType::Void,
                origin: origin(),
            });
            body.blocks[0].ops.push(ValueId(3));
        }
        if raises {
            let id =
                ValueId(u32::try_from(body.values.len()).expect("fixture value index fits HIR"));
            body.values.push(Op {
                kind: OpKind::Call {
                    callee: Callee::External("nts_raise".to_owned()),
                    args: Vec::new(),
                    frame: None,
                },
                ty: HirType::Void,
                origin: origin(),
            });
            body.blocks[0].ops.push(id);
        }
        body.return_type = child;
        body.blocks[0].terminator = Terminator::Return(Some(ValueId(2)));
        body
    }

    fn review_dispatch_program(explicit_row: bool, other_row: bool, raises: bool) -> Program {
        let receiver = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let child = HirType::Managed(ManagedType::Object(super::super::super::TypeId(9)));
        let mut root = function(
            "root#init".to_owned(),
            vec![
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                },
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(1),
                },
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 1,
                    value: ValueId(2),
                },
                OpKind::Call {
                    callee: Callee::Virtual {
                        slot: 0,
                        declared: "default".to_owned(),
                    },
                    args: vec![ValueId(0), ValueId(2)],
                    frame: None,
                },
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 2,
                },
            ],
        );
        root.values[0].ty = receiver;
        for at in [1, 2, 5, 6] {
            root.values[at].ty = child.clone();
        }
        root.return_type = child.clone();
        root.blocks[0].terminator = Terminator::Return(Some(ValueId(5)));
        let mut program = Program {
            funcs: vec![root, review_dispatch_body("default", true, raises)],
            layouts: vec![Layout {
                types: vec![super::super::super::TypeId(7)],
                name: "receiver".to_owned(),
                fields: ["left", "right", "stored"]
                    .into_iter()
                    .map(|name| super::super::super::Field {
                        name: name.into(),
                        ty: child.clone(),
                        readonly: false,
                        written: None,
                        declared_by: None,
                    })
                    .collect(),
                methods: explicit_row
                    .then(|| (0, "default".to_owned()))
                    .into_iter()
                    .collect(),
                interfaces: Vec::new(),
                base: None,
            }],
            ..Program::default()
        };
        if other_row {
            program
                .funcs
                .push(review_dispatch_body("concrete", false, false));
            program.layouts.push(Layout {
                types: vec![super::super::super::TypeId(8)],
                name: "other".to_owned(),
                fields: Vec::new(),
                methods: [(0, "concrete".to_owned())].into(),
                interfaces: Vec::new(),
                base: None,
            });
        }
        program
            .interface_access
            .note_default(0, "default".to_owned());
        program
    }

    fn review_dispatch_facts(explicit_row: bool, other_row: bool) {
        for raises in [false, true] {
            let program = review_dispatch_program(explicit_row, other_row, raises);
            let analysis =
                super::super::Analysis::of(&program, crate::hir::Memory::ReferenceCounting);
            let report = analysis.report();
            assert!(report.failure.is_none(), "{:?}", report.failure);
            let value = |id| {
                report
                    .values
                    .iter()
                    .find(|v| v.function == "root#init" && v.value == id)
                    .expect("the caller value is in the complete inventory")
            };
            println!(
                "dispatch-default\texplicit={explicit_row}\tother={other_row}\traises={raises}\tcall={:?}\tstored={:?}",
                value(5).aliases,
                value(6).aliases
            );
            assert!(
                value(5)
                    .aliases
                    .iter()
                    .any(|alias| value(1).aliases.contains(alias)),
                "actual default's returned child is missing"
            );
            assert!(
                value(6)
                    .aliases
                    .iter()
                    .any(|alias| value(2).aliases.contains(alias)),
                "actual default's stored child is missing"
            );
            assert!(
                report.functions.iter().any(|f| f.function == "root#init"
                    && f.writes.iter().any(|field| field.contains("stored"))),
                "actual default's writer effect is missing"
            );
            assert_eq!(
                report.outcomes.iter().any(|o| o.function == "default"),
                raises,
                "actual default's body outcomes are missing"
            );
            if raises {
                assert!(
                    report
                        .sites
                        .iter()
                        .filter(|site| site.id.function == "root#init")
                        .all(|site| matches!(site.home, Home::Heap(_))),
                    "the raised default must root the actual held graph"
                );
            }
        }
    }

    #[test]
    fn review_default_dispatch_subject_keeps_actual_body_facts() {
        review_dispatch_facts(false, true);
    }

    #[test]
    fn review_explicit_dispatch_row_control_keeps_actual_body_facts() {
        review_dispatch_facts(true, true);
    }

    #[test]
    fn review_default_dispatch_without_rows_keeps_actual_body_facts() {
        review_dispatch_facts(false, false);
    }

    #[test]
    fn review_unavailable_dispatch_entry_keeps_partial_set_unknown() {
        for closure in [false, true] {
            let mut program = review_dispatch_program(false, true, false);
            program.funcs.retain(|f| f.name != "default");
            if closure {
                let OpKind::Call { callee, .. } = &mut program.funcs[0].values[5].kind else {
                    panic!("the subject has a dispatch call")
                };
                *callee = Callee::Closure { slot: 0 };
            }
            let report =
                super::super::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
                    .into_report();
            assert!(report.failure.is_none());
            assert!(
                report
                    .functions
                    .iter()
                    .any(|f| f.function == "root#init" && f.unknown_effects),
                "one known row must not hide an unavailable default body"
            );
        }
    }

    fn review_abi_program(invalid_neighbor: bool) -> Program {
        let object = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let mut body = function(
            "abi-frame".to_owned(),
            vec![
                OpKind::Param(0),
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0,
                },
            ],
        );
        body.values[0].ty = object.clone();
        body.values[1].ty = HirType::NUMBER;
        body.params = vec![super::super::super::Param {
            name: "frame".to_owned(),
            ty: object,
            origin: origin(),
            shape: super::super::super::ParamShape::Ordinary,
            known: facts::Facts::TOP,
            written: None,
        }];
        body.blocks[0].ops = vec![ValueId(1)];
        body.blocks[0].terminator = Terminator::Return(Some(ValueId(1)));
        body.return_type = HirType::NUMBER;
        let mut funcs = vec![body];
        if invalid_neighbor {
            let mut invalid = function("invalid#init".to_owned(), Vec::new());
            invalid.blocks[0].ops.push(ValueId(99));
            funcs.push(invalid);
        }
        Program {
            funcs,
            layouts: vec![Layout {
                types: vec![super::super::super::TypeId(7)],
                name: "frame".to_owned(),
                fields: vec![super::super::super::Field {
                    name: "value".into(),
                    ty: HirType::NUMBER,
                    readonly: false,
                    written: None,
                    declared_by: None,
                }],
                methods: BTreeMap::new(),
                interfaces: Vec::new(),
                base: None,
            }],
            ..Program::default()
        }
    }

    #[test]
    fn review_valid_abi_parameter_control_is_published_without_placed_op() {
        let program = review_abi_program(false);
        let report =
            crate::hir::memory::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
                .into_report();
        assert!(report.failure.is_none());
        assert!(
            report
                .values
                .iter()
                .any(|value| value.function == "abi-frame" && value.value == 0)
        );
    }

    #[test]
    fn review_invalid_neighbor_preserves_valid_abi_inventory_without_panicking() {
        let program = review_abi_program(true);
        let report =
            crate::hir::memory::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
                .into_report();
        assert!(matches!(
            report.failure,
            Some(Reason::InvalidControlFlow(_))
        ));
        assert!(
            report
                .values
                .iter()
                .any(|value| value.function == "abi-frame" && value.value == 0)
        );
        assert!(
            report
                .proofs
                .iter()
                .all(|proof| proof.bound.starts_with("outside "))
        );
    }

    #[test]
    fn review_initial_metadata_scans_are_charged_but_orphans_are_not_facts() {
        let mut counts = Vec::new();
        for n in [0, 16, 64, 256] {
            let mut program = review_abi_program(false);
            for at in 0..n {
                program.funcs[0].values.push(Op {
                    kind: OpKind::ConstInt(7),
                    ty: HirType::NUMBER,
                    origin: origin(),
                });
                program.layouts[0].fields.push(super::super::super::Field {
                    name: format!("unused{at}").into(),
                    ty: HirType::NUMBER,
                    readonly: false,
                    written: None,
                    declared_by: None,
                });
            }
            let report =
                super::super::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
                    .into_report();
            if n == 256 {
                assert_eq!(report.failure, Some(Reason::WorkBudget));
            } else {
                assert!(report.failure.is_none(), "{:?}", report.failure);
            }
            assert_eq!(report.values.len(), 2, "orphan producers are not facts");
            let work = report
                .stages
                .iter()
                .find(|(stage, _)| stage == "call-and-cfg-index")
                .expect("initial scan has its own work column")
                .1;
            println!(
                "review-metadata\tn={n}\twork={work}\tvalues={}",
                report.values.len()
            );
            counts.push((n, work));
        }
        let base = counts[0].1;
        assert!(
            counts.into_iter().all(|(n, work)| work - base >= 5 * n),
            "both ABI arena scans, the bitmap initialization and both layout-field scans must be charged"
        );
    }

    #[test]
    fn review_unsealed_functions_visit_only_their_indexed_contexts() {
        let mut counts = Vec::new();
        for n in [16, 64, 256] {
            let program = Program {
                funcs: (0..n)
                    .map(|at| {
                        function(
                            format!("unsealed-{at}"),
                            vec![OpKind::Call {
                                callee: Callee::External("nts_raise".to_owned()),
                                args: Vec::new(),
                                frame: None,
                            }],
                        )
                    })
                    .collect(),
                ..Program::default()
            };
            let report =
                crate::hir::memory::Analysis::of(&program, crate::hir::Memory::ReferenceCounting)
                    .into_report();
            assert!(report.failure.is_none(), "n={n}: {:?}", report.failure);
            assert_eq!(report.contexts, n);
            println!(
                "review-fence-contexts\tn={n}\tvisits={}\twork={}",
                report.context_membership_visits, report.work
            );
            counts.push((n, report.context_membership_visits));
        }
        assert!(
            counts.iter().all(|(n, visits)| *visits <= 2 * n),
            "actual context visits must be linear: {counts:?}"
        );
    }

    #[test]
    fn review_late_budget_failure_cannot_publish_completed_frame_witnesses() {
        let mut body = function(
            "budget#init".to_owned(),
            vec![OpKind::ObjectNew {
                frame: false,
                region: None,
            }],
        );
        body.values[0].ty = HirType::Managed(ManagedType::Object(super::super::super::TypeId(7)));
        let program = Program {
            funcs: vec![body],
            ..Program::default()
        };
        let mut build = Builder::new(&program, Limits::default(), Purpose::MemoryReport);
        let context = build.context(0, None, None);
        build.body(context);
        build.graph.solve();
        // Enough to finish the merged chains, the frontiers and lifetime
        // propagation, not the final proof inventory and collector walk.
        build.graph.work_limit = build.graph.work + 6;
        let report = build.finish(Memory::ReferenceCounting);
        println!(
            "review-late-budget\tfailure={:?}\tstages={:?}\tproofs={:?}",
            report.failure, report.stages, report.proofs
        );
        assert!(matches!(report.failure, Some(Reason::WorkBudget)));
        assert!(
            report
                .stages
                .iter()
                .any(|(stage, work)| stage == "exposure" && *work > 0)
        );
        assert!(
            report
                .proofs
                .iter()
                .all(|proof| proof.bound.starts_with("outside "))
        );
    }

    #[test]
    fn disjoint_dispatch_selectors_charge_only_occupied_entries() {
        for copies in [1, 2, 4, 8, 16, 32] {
            let mut program = Program::default();
            for copy in 0..copies {
                let slot = 128 + copy * 32;
                let name = format!("closure-{copy}#call");
                program.funcs.push(function(name.clone(), Vec::new()));
                program.layouts.push(Layout {
                    types: Vec::new(),
                    name: format!("closure-{copy}"),
                    interfaces: Vec::new(),
                    fields: Vec::new(),
                    methods: [(slot, name)].into(),
                    base: None,
                });
            }
            let by_name = program
                .funcs
                .iter()
                .enumerate()
                .map(|(at, func)| (func.name.as_str(), at))
                .collect();
            let dispatch = outcomes::Targets::of(&program, &by_name);
            assert_eq!(dispatch.slots().count(), copies as usize);
            assert_eq!(dispatch.work, 2 * copies as usize);
        }
    }

    #[test]
    fn a_shared_dispatch_slot_has_one_target_index_and_preserves_first_seen_order() {
        for n in [16, 64, 256] {
            for closure in [false, true] {
                for cyclic in [false, true] {
                    let call = if closure {
                        Callee::Closure { slot: 0 }
                    } else {
                        Callee::Virtual {
                            slot: 0,
                            declared: "method".to_owned(),
                        }
                    };
                    let mut program = Program::default();
                    program.funcs.push(function(
                        "root".to_owned(),
                        (0..n)
                            .map(|_| OpKind::Call {
                                callee: call.clone(),
                                args: Vec::new(),
                                frame: None,
                            })
                            .collect(),
                    ));
                    for at in 0..n {
                        let kinds = if cyclic && at == 0 {
                            vec![OpKind::Call {
                                callee: Callee::Direct("root".to_owned()),
                                args: Vec::new(),
                                frame: None,
                            }]
                        } else {
                            Vec::new()
                        };
                        program.funcs.push(function(format!("impl-{at}"), kinds));
                    }
                    // Reverse implementation order and repeat each supplier.
                    // Membership acceleration must retain the existing order.
                    for at in (0..n).rev() {
                        for _ in 0..2 {
                            program.layouts.push(Layout {
                                types: Vec::new(),
                                name: format!("layout-{at}"),
                                interfaces: Vec::new(),
                                fields: Vec::new(),
                                methods: [(0, format!("impl-{at}"))].into(),
                                base: None,
                            });
                        }
                    }
                    assert_eq!(
                        program.slot_targets()[&0],
                        (1..=n).rev().collect::<Vec<_>>()
                    );
                    let calls = CallGraph::of(
                        &program,
                        Purpose::MemoryReport,
                        own::holds_foreign_counts(&program),
                    );
                    assert_eq!(calls.index_edges, n + 1 + usize::from(cyclic));
                    assert!(calls.work <= 20 * n + 32, "n={n}: {}", calls.work);
                    assert_eq!(calls.recursive.contains(&0), cyclic);
                    assert_eq!(calls.recursive.contains(&1), cyclic);
                    assert!(calls.recursive.iter().all(|at| *at <= 1));
                    println!(
                        "memory-cost-control\tcall-index\tn={n}\tclosure={closure}\tcyclic={cyclic}\tedges={}\twork={}",
                        calls.index_edges, calls.work
                    );
                    let mut build =
                        Builder::new(&program, Limits::default(), Purpose::MemoryReport);
                    let parent = build.context(0, None, None);
                    build.graph.work_limit = build.graph.work + n - 1;
                    for at in 0..n {
                        build.call(
                            parent,
                            ValueId(u32::try_from(at).expect("test call")),
                            &call,
                            &[],
                            false,
                        );
                    }
                    assert_eq!(build.graph.failure, Some(Reason::WorkBudget));
                    assert_eq!(
                        build.contexts.len(),
                        1,
                        "exhaustion cannot keep expanding dispatches"
                    );
                }
            }
        }
    }
}

impl Effects {
    /// Join only the incoming delta's entries. A snapshot of the parent would
    /// copy its accumulated writes once for every incoming call edge.
    fn absorb(&mut self, child: &Self, graph: &mut Graph) -> Option<bool> {
        let mut changed = false;
        for field in &child.writes {
            if !graph.charge() {
                return None;
            }
            changed |= self.writes.insert(field.clone());
        }
        changed |= child.length && !self.length;
        changed |= child.suspension && !self.suspension;
        changed |= child.reentrant && !self.reentrant;
        changed |= child.unknown && !self.unknown;
        self.length |= child.length;
        self.suspension |= child.suspension;
        self.reentrant |= child.reentrant;
        self.unknown |= child.unknown;
        Some(changed)
    }
}

#[derive(Debug)]
struct Context {
    function: usize,
    key: String,
    parent: Option<usize>,
    call: Option<ValueId>,
    ancestors: Vec<usize>,
    values: BTreeMap<ValueId, Node>,
    result: Node,
    fallback: bool,
    repeats: Repeats,
    effects: Effects,
}

/// How a context's activations repeat.
#[derive(Debug, Clone, Copy, Default)]
struct Repeats {
    /// Any activation between the program's entry and this context repeats.
    /// Construction keeps older instances apart by it; homes do not read it.
    cumulative: bool,
    /// One activation of this context can overlap or follow another of the
    /// same context: recursion, reentry, or a merged context.
    own: bool,
    /// One activation of the caller can arrive here more than once: the call
    /// is in a cyclic (or unknown) block, or an outside entry repeats it.
    arrival: bool,
}

#[derive(Debug)]
struct Allocation {
    id: SiteId,
    context: usize,
    object: Object,
    older: Option<Object>,
    repeated: bool,
    /// The producing block when it lies on a cycle of its own function (or
    /// its CFG is unknown): one activation can run it more than once.
    cyclic_block: Option<BlockId>,
    /// A cyclic producer proved to have no live older instance at this op.
    loop_nonoverlap: Option<LoopWitness>,
    /// Growth storage, reallocated as its owner grows.
    backing: bool,
    fallback: bool,
}

impl Allocation {
    fn activation_key(&self) -> (usize, ValueId, Storage) {
        (self.context, ValueId(self.id.value), self.id.storage)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Purpose {
    MemoryReport,
    ArrayLayout,
    Contents,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ContentsOpen {
    Export,
    ErasedField,
    Opaque,
}

impl ContentsOpen {
    const fn description(self) -> &'static str {
        match self {
            Self::Export => "exported value or module slot",
            Self::ErasedField => "any-typed field",
            Self::Opaque => "foreign or unresolved operation",
        }
    }
}

type FixedArrayArguments<'a> = dyn Fn(&Func, &Callee, &[ValueId]) -> Vec<usize> + 'a;

#[derive(Clone, Copy, Debug)]
enum LoopWitness {
    Producer(BlockId),
    Feedback,
}

type ActivationProofs = BTreeSet<(usize, ValueId, Storage)>;

fn runtime_call(kind: &OpKind) -> Option<&str> {
    match kind {
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => Some(name),
        OpKind::Call {
            callee: Callee::Native(target),
            ..
        } => Some(&target.name),
        _ => None,
    }
}

struct LifetimeInputs {
    fences: outcomes::Fences,
    outcomes: Vec<Outcome>,
    frontiers: Vec<Frontier>,
    intervals: Intervals,
    lifetimes: lifetime::Result,
}

enum ArrayResultElements {
    CopyInputs(usize),
    StringSlices { from: usize },
}

struct ArrayResultModel {
    elements: ArrayResultElements,
    fresh_in_all_purposes: bool,
}

impl ArrayResultModel {
    fn of(name: &str) -> Option<Self> {
        use ArrayResultElements::{CopyInputs, StringSlices};

        let (elements, fresh_in_all_purposes) = match array_helpers::operation(name) {
            Some((ArrayOp::Slice | ArrayOp::Splice, _)) => (CopyInputs(1), false),
            Some((ArrayOp::Concat, _)) => (CopyInputs(2), false),
            _ if name == "nts_str_split" => (StringSlices { from: 0 }, true),
            _ => return None,
        };
        Some(Self {
            elements,
            fresh_in_all_purposes,
        })
    }
}

struct SiteObligations {
    reasons: Vec<BTreeSet<Reason>>,
    repetitions: Vec<Option<String>>,
    string_frame_units: Vec<Option<u32>>,
    objects: Vec<Vec<Object>>,
}

struct Builder<'p> {
    program: &'p Program,
    limits: Limits,
    graph: Graph,
    contexts: Vec<Context>,
    counts: Vec<usize>,
    fallback_contexts: Vec<Option<usize>>,
    pending: VecDeque<usize>,
    by_name: BTreeMap<&'p str, usize>,
    targets: outcomes::Targets,
    layouts: BTreeMap<super::super::TypeId, usize>,
    field_slots: Vec<Vec<Slot>>,
    array_field_owners: Option<Vec<Vec<usize>>>,
    array_element_family: Option<fn(&HirType) -> Option<&'static str>>,
    fixed_array_arguments: Option<&'p FixedArrayArguments<'p>>,
    fixed_array_call_exposures: BTreeMap<super::events::Origin, Vec<Node>>,
    field_loads: BTreeMap<Node, Vec<(usize, usize)>>,
    components: Vec<usize>,
    recursive: BTreeSet<usize>,
    outcome_index: Option<outcomes::Index>,
    reenters: Vec<bool>,
    globals: Vec<Node>,
    globals_opened: bool,
    raised: Option<Node>,
    foreign_counts: ForeignCounts,
    parameters: Vec<Vec<(ValueId, u32)>>,
    allocations: Vec<Allocation>,
    roots: Vec<(Node, Exposure)>,
    outside_results: BTreeMap<Node, &'p HirType>,
    outside_inputs: BTreeMap<Node, (Object, Option<&'p HirType>)>,
    #[cfg(test)]
    outside_entries: BTreeSet<usize>,
    calls: Vec<(usize, usize, ValueId)>,
    /// Virtual and closure calls through a slot, past the context bound.
    dispatch: dispatch::Dispatch,
    operations: usize,
    stages: Vec<(String, usize)>,
    cycles: Vec<Result<cfg::CyclicBlocks<'p>, cfg::CfgError>>,
    value_blocks: Vec<BTreeMap<ValueId, BlockId>>,
    summaries: Vec<Option<Summary>>,
    summary_used: Vec<bool>,
    context_membership_visits: usize,
    contexts_of: Vec<Vec<usize>>,
    unsupported_phase: bool,
    invalid_input: bool,
    /// The block whose operations are being added, and whether it is cyclic.
    block: Option<(BlockId, bool)>,
    /// Every literal, template and static closure: never freed, no counted
    /// fields, so one object serves them all without costing alias precision.
    immortal: Option<Object>,
    purpose: Purpose,
    array_presence: Presence,
    collection_allocations: BTreeMap<ValueSite, &'p HirType>,
    collection_instances: Vec<Object>,
    contents_open: BTreeMap<ContentsOpen, BTreeSet<Node>>,
    raw_escapes: BTreeSet<Node>,
    raw_receivers: BTreeSet<ValueSite>,
    /// Creations and outside arrivals of each closure class. An outside
    /// entry or an entry reached through its slot runs on one of them.
    closure_instances: BTreeMap<super::super::TypeId, Node>,
}

pub(super) fn analyze(
    program: &Program,
    provider: Memory,
    limits: Limits,
    foreign_counts: bool,
) -> Report {
    let cycles = (provider == Memory::ReferenceCounting)
        .then(|| roots::descriptors(program))
        .flatten();
    let result = placement(
        program,
        provider,
        limits,
        foreign_counts,
        cycles.as_ref(),
        true,
    );
    let Some(report) = result.report else {
        unreachable!("the report was requested");
    };
    report
}

pub(in crate::hir) struct Placement {
    pub plan: super::placement::FramePlan,
    /// The cohorts proved over the same revision (`cohort`).
    pub cohorts: super::CohortPlan,
    pub embedded: embedded::Plan,
    pub work: usize,
    pub report: Option<Report>,
}

pub(super) fn placement(
    program: &Program,
    provider: Memory,
    limits: Limits,
    foreign_counts: bool,
    cycles: Option<&super::super::Cycles>,
    observe: bool,
) -> Placement {
    solve_placement(program, limits, foreign_counts, observe)
        .finish_placement(provider, cycles, observe)
}

fn solve_placement(
    program: &Program,
    limits: Limits,
    foreign_counts: bool,
    observe: bool,
) -> Builder<'_> {
    let mut build = Builder::with_foreign_counts(
        program,
        limits,
        Purpose::MemoryReport,
        foreign_counts.into(),
    );
    if !observe {
        build.graph.omit_scalar_payloads();
    }
    solve(build)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ForeignCounts {
    Absent,
    Present,
}

impl From<bool> for ForeignCounts {
    fn from(present: bool) -> Self {
        if present { Self::Present } else { Self::Absent }
    }
}

impl ForeignCounts {
    fn is_present(self) -> bool {
        self == Self::Present
    }
}

pub(super) fn contents(
    program: &Program,
    limits: Limits,
    foreign_counts: bool,
) -> ContentsProjection {
    let mut build =
        Builder::with_foreign_counts(program, limits, Purpose::Contents, foreign_counts.into());
    if !build.invalid_input && !build.unsupported_phase && !build.contents_failed() {
        build.array_presence = Presence::of(program);
    }
    let mut build = solve(build);
    match build.project_contents() {
        Some(mut projection) => {
            projection.work = build.graph.work;
            projection
        }
        None => ContentsProjection {
            work: build.graph.work,
            failed: Some(match build.graph.failure {
                Some(Reason::WorkBudget | Reason::EdgeBudget | Reason::WeakUnionBudget) => {
                    Unknown::Budget
                }
                _ => Unknown::NotAnalysed,
            }),
            ..ContentsProjection::default()
        },
    }
}

fn collection_slot(slot: CollectionSlot) -> Slot {
    match slot {
        CollectionSlot::Key => Slot::Keys,
        CollectionSlot::Value => Slot::Values,
    }
}

const COLLECTION_SLOTS: [CollectionSlot; 2] = [CollectionSlot::Key, CollectionSlot::Value];

/// Most receivers have one allocation site. Wide aliases name one shared,
/// sorted set, even when many values carry the same widened class.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum CollectionSites {
    #[default]
    Empty,
    Single(ValueSite),
    Shared(usize),
}

#[derive(Clone, Copy, Default)]
struct CollectionAliases {
    sites: CollectionSites,
    unknown: bool,
}

#[derive(Default)]
struct CollectionSets {
    shared: Vec<Rc<[ValueSite]>>,
    by_contents: FxHashMap<Rc<[ValueSite]>, CollectionSites>,
    unions: FxHashMap<(CollectionSites, CollectionSites), CollectionSites>,
}

impl CollectionSets {
    fn sites<'a>(&'a self, set: &'a CollectionSites) -> &'a [ValueSite] {
        match set {
            CollectionSites::Empty => &[],
            CollectionSites::Single(site) => std::slice::from_ref(site),
            CollectionSites::Shared(index) => &self.shared[*index],
        }
    }

    fn intern(&mut self, sites: Vec<ValueSite>) -> CollectionSites {
        match sites.as_slice() {
            [] => return CollectionSites::Empty,
            [site] => return CollectionSites::Single(*site),
            _ => {}
        }
        if let Some(&known) = self.by_contents.get(sites.as_slice()) {
            return known;
        }
        let sites: Rc<[ValueSite]> = sites.into();
        let answer = CollectionSites::Shared(self.shared.len());
        self.shared.push(Rc::clone(&sites));
        self.by_contents.insert(sites, answer);
        answer
    }

    fn union(
        &mut self,
        graph: &mut Graph,
        left: CollectionSites,
        right: CollectionSites,
    ) -> Option<CollectionSites> {
        if left == right || right == CollectionSites::Empty {
            return Some(left);
        }
        if left == CollectionSites::Empty {
            return Some(right);
        }
        let key = (left.min(right), left.max(right));
        if let Some(&known) = self.unions.get(&key) {
            return Some(known);
        }
        let left = self.sites(&key.0);
        let right = self.sites(&key.1);
        // A precise arrival into an already widened class can name one of
        // that class's sites. Membership needs no copy or traversal.
        if let [site] = left
            && right.binary_search(site).is_ok()
        {
            return Some(key.1);
        }
        if !graph.charge_many(left.len().saturating_add(right.len())) {
            return None;
        }
        let joined = merge_collection_sites(left, right);
        let answer = self.intern(joined);
        self.unions.insert(key, answer);
        Some(answer)
    }
}

fn merge_collection_sites(left: &[ValueSite], right: &[ValueSite]) -> Vec<ValueSite> {
    let mut joined = Vec::with_capacity(left.len().saturating_add(right.len()));
    let mut left = left.iter().copied().peekable();
    for &site in right {
        while let Some(other) = left.next_if(|&other| other < site) {
            joined.push(other);
        }
        left.next_if_eq(&site);
        joined.push(site);
    }
    joined.extend(left);
    joined
}

#[derive(Clone, Copy)]
struct ProjectedCollection {
    slots: [ValueFact; 2],
    raw: bool,
}

/// Allocation sites joined by the raw receivers they share.
#[derive(Default)]
struct RawGroups {
    parents: BTreeMap<ValueSite, ValueSite>,
}

impl RawGroups {
    fn len(&self) -> usize {
        self.parents.len()
    }

    fn root(&mut self, mut site: ValueSite) -> ValueSite {
        while let Some(&parent) = self.parents.get(&site) {
            if parent == site {
                break;
            }
            let grandparent = self.parents.get(&parent).copied().unwrap_or(parent);
            self.parents.insert(site, grandparent);
            site = grandparent;
        }
        site
    }

    fn join(&mut self, sites: &[ValueSite]) {
        let mut sites = sites.iter().copied();
        let Some(first) = sites.next() else {
            return;
        };
        self.parents.entry(first).or_insert(first);
        let root = self.root(first);
        for site in sites {
            self.parents.entry(site).or_insert(site);
            let other = self.root(site);
            if other != root {
                self.parents.insert(other, root);
            }
        }
    }

    /// Every site of a group with a blocked site.
    fn close(mut self, mut blocked: BTreeSet<ValueSite>) -> BTreeSet<ValueSite> {
        let blocked_roots: BTreeSet<_> = blocked
            .iter()
            .copied()
            .map(|site| self.root(site))
            .collect();
        let sites: Vec<_> = self.parents.keys().copied().collect();
        for site in sites {
            if blocked_roots.contains(&self.root(site)) {
                blocked.insert(site);
            }
        }
        blocked
    }
}

type CollectionSlotSite = (ValueSite, CollectionSlot);
type OpenCollections = BTreeMap<ValueSite, &'static str>;
type CollectionValues = BTreeMap<CollectionSlotSite, ValueFact>;
type CollectionMembers = BTreeMap<Object, WeakCollections>;
type InternedCollectionMembers = FxHashMap<Object, CollectionAliases>;

/// The collection sites a weak alias class absorbed, and whether it also
/// absorbed an object that is not one of them.
#[derive(Default)]
struct WeakCollections {
    sites: BTreeSet<ValueSite>,
    mixed: bool,
}

type WriterFacts = BTreeMap<(CollectionSites, CollectionSlot), BTreeMap<ValueSite, WriterEvidence>>;

impl Builder<'_> {
    fn collection_site(&self, object: Object) -> Option<ValueSite> {
        let allocation = self.allocations.get(self.graph.objects[object].site?)?;
        let site = (
            self.contexts[allocation.context].function,
            ValueId(allocation.id.value),
        );
        self.collection_allocations
            .contains_key(&site)
            .then_some(site)
    }

    fn intern_collection_members(
        &mut self,
        members: CollectionMembers,
        sets: &mut CollectionSets,
    ) -> Option<InternedCollectionMembers> {
        let mut interned =
            FxHashMap::with_capacity_and_hasher(members.len(), rustc_hash::FxBuildHasher);
        for (class, members) in members {
            if !self
                .graph
                .charge_many(members.sites.len().saturating_add(1))
            {
                return None;
            }
            interned.insert(
                class,
                CollectionAliases {
                    sites: sets.intern(members.sites.into_iter().collect()),
                    unknown: members.mixed,
                },
            );
        }
        Some(interned)
    }

    fn collection_aliases(
        &mut self,
        node: Node,
        members: &InternedCollectionMembers,
        sets: &mut CollectionSets,
        into: &mut CollectionAliases,
    ) -> Option<()> {
        if !self
            .graph
            .charge_many(self.graph.values[node].objects.len().saturating_add(1))
        {
            return None;
        }
        let objects = self.graph.values[node].objects.clone();
        into.unknown |= objects.is_empty();
        for &object in &objects {
            let alias = if self.graph.is_widened(object) {
                members.get(&self.graph.representative(object)).copied()
            } else {
                self.collection_site(object).map(|site| CollectionAliases {
                    sites: CollectionSites::Single(site),
                    unknown: false,
                })
            };
            if let Some(alias) = alias {
                into.unknown |= alias.unknown;
                into.sites = sets.union(&mut self.graph, into.sites, alias.sites)?;
            } else {
                into.unknown = true;
            }
        }
        Some(())
    }

    fn collection_writers(
        &mut self,
        members: &InternedCollectionMembers,
        sets: &mut CollectionSets,
    ) -> Option<WriterFacts> {
        let mut writers = WriterFacts::new();
        for at in 0..self.graph.stores.len() {
            if !self.graph.charge() {
                return None;
            }
            let store = &self.graph.stores[at];
            let slot = match store.slot {
                Slot::Keys => CollectionSlot::Key,
                Slot::Values => CollectionSlot::Value,
                _ => continue,
            };
            let writer = (
                self.contexts[store.origin.context].function,
                store.origin.value,
            );
            let fact = self
                .graph
                .payload_fact(store.version)
                .unwrap_or(ValueFact::Unknown(Unknown::RecursiveValue));
            let mut targets = CollectionAliases::default();
            self.collection_aliases(store.base, members, sets, &mut targets)?;
            if targets.sites == CollectionSites::Empty {
                continue;
            }
            let witness = WriterEvidence {
                writer: ContentsWriter {
                    function: writer.0,
                    operation: writer.1,
                    fact,
                },
                unresolved_at: matches!(fact, ValueFact::Unknown(_)).then_some(at),
            };
            writers
                .entry((targets.sites, slot))
                .or_default()
                .entry(writer)
                .and_modify(|previous| *previous = previous.join(witness))
                .or_insert(witness);
        }
        Some(writers)
    }

    fn project_writer_groups(
        &mut self,
        writers: WriterFacts,
        sets: &CollectionSets,
        slots: &mut CollectionValues,
    ) -> Option<BTreeMap<CollectionSlotSite, WriterGroups>> {
        let mut witnesses = BTreeMap::<_, WriterGroups>::new();
        let mut unresolved = BTreeMap::<_, WriterEvidence>::new();
        for ((set, slot), records) in writers {
            let sites = sets.sites(&set);
            if !self
                .graph
                .charge_many(sites.len().saturating_add(records.len()))
            {
                return None;
            }
            // An unresolved producer revokes the slot's proof. When several
            // groups name the same site, keep the first unresolved writer and
            // its earliest unresolved store just as in the witness list.
            let unknown = records
                .values()
                .find(|record| record.unresolved_at.is_some())
                .copied();
            let group: WriterGroup = records.into_values().collect();
            for &site in sites {
                witnesses.entry((site, slot)).or_default().push(&group);
                if let Some(record) = unknown {
                    unresolved
                        .entry((site, slot))
                        .and_modify(|previous| {
                            if (record.identity(), record.unresolved_at)
                                < (previous.identity(), previous.unresolved_at)
                            {
                                *previous = record;
                            }
                        })
                        .or_insert(record);
                }
            }
        }
        slots.extend(
            unresolved
                .into_iter()
                .map(|(slot, record)| (slot, record.writer.fact)),
        );
        Some(witnesses)
    }

    fn collection_slots(
        &mut self,
    ) -> Option<(OpenCollections, CollectionValues, CollectionMembers)> {
        let mut open_labels = BTreeMap::new();
        let mut open_instances = Vec::new();
        let mut slots: BTreeMap<_, ValueFact> = BTreeMap::new();
        let mut members = CollectionMembers::new();
        for &object in &self.collection_instances {
            if !self.graph.charge() {
                return None;
            }
            let Some(site) = self.collection_site(object) else {
                unreachable!("collection instance must name its allocation site");
            };
            let representative = self.graph.representative(object);
            if self.graph.is_widened(representative) {
                use std::collections::btree_map::Entry;

                let class = match members.entry(representative) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => {
                        let count = self.graph.class_members(representative).len();
                        if !self.graph.charge_many(count) {
                            return None;
                        }
                        let mixed = self
                            .graph
                            .class_members(representative)
                            .iter()
                            .copied()
                            .any(|member| self.collection_site(member).is_none());
                        entry.insert(WeakCollections {
                            sites: BTreeSet::new(),
                            mixed,
                        })
                    }
                };
                class.sites.insert(site);
            }
            let info = &self.graph.objects[representative];
            if info.open {
                open_labels.entry(info.label.clone()).or_insert(None);
                open_instances.push((site, representative));
            }
            for slot in COLLECTION_SLOTS {
                let payload = self
                    .graph
                    .slots
                    .get(&(representative, collection_slot(slot)))
                    .and_then(|&node| self.graph.payload_fact(node))
                    .unwrap_or_else(ValueFact::empty);
                slots
                    .entry((site, slot))
                    .and_modify(|previous| *previous = previous.join(payload))
                    .or_insert(payload);
            }
        }
        if !open_labels.is_empty() {
            for (&route, roots) in &self.contents_open {
                lifetime::walk_slots(
                    &mut self.graph,
                    roots.iter().copied(),
                    lifetime::Seeds::Included,
                    |graph, class| {
                        if let Some(witness) = open_labels.get_mut(&graph.objects[class].label) {
                            witness.get_or_insert(route);
                        }
                        Some(false)
                    },
                )?;
            }
        }
        let mut open = OpenCollections::new();
        for (site, representative) in open_instances {
            if !self.graph.charge() {
                return None;
            }
            let label = &self.graph.objects[representative].label;
            let route = open_labels[label].map_or(
                "unsealed receiver or containing slot",
                ContentsOpen::description,
            );
            open.insert(site, route);
        }
        Some((open, slots, members))
    }

    /// The allocation sites that keep their tagged layout.
    ///
    /// A raw column is chosen per receiver group: the sites any one raw
    /// receiver can hold share that receiver's code, so they take the raw
    /// column together or not at all. A site is blocked when it escapes to a
    /// view of another type; when a receiver that holds it has an unknown
    /// identity, or a site allocated at another type; and when a site it
    /// shares a receiver with is blocked, or holds a raw column that is not
    /// all numbers.
    fn raw_blocked_sites(
        &mut self,
        aliases: &BTreeMap<ValueSite, CollectionAliases>,
        members: &InternedCollectionMembers,
        sets: &mut CollectionSets,
        numeric: &BTreeSet<ValueSite>,
    ) -> Option<BTreeSet<ValueSite>> {
        let mut escaped_sets = BTreeSet::new();
        for node in std::mem::take(&mut self.raw_escapes) {
            let mut escaped = CollectionAliases::default();
            self.collection_aliases(node, members, sets, &mut escaped)?;
            escaped_sets.insert(escaped.sites);
        }
        let mut blocked = BTreeSet::new();
        for set in escaped_sets {
            let sites = sets.sites(&set);
            if !self.graph.charge_many(sites.len()) {
                return None;
            }
            blocked.extend(sites.iter().copied());
        }

        let mut receivers = BTreeMap::new();
        for &(function, id) in &self.raw_receivers {
            let Some(alias) = aliases.get(&(function, id)) else {
                continue;
            };
            if !self.graph.charge() {
                return None;
            }
            let ty = (!alias.unknown).then_some(&self.program.funcs[function].value(id).ty);
            receivers
                .entry(alias.sites)
                .and_modify(|previous| {
                    if *previous != ty {
                        *previous = None;
                    }
                })
                .or_insert(ty);
        }
        let mut groups = RawGroups::default();
        for (set, ty) in receivers {
            let sites = sets.sites(&set);
            if !self.graph.charge_many(sites.len().saturating_add(1)) {
                return None;
            }
            if ty.is_none_or(|ty| {
                sites
                    .iter()
                    .any(|site| self.collection_allocations[site] != ty)
            }) {
                blocked.extend(sites.iter().copied());
            } else if sites.len() > 1 {
                if sites.iter().any(|site| !numeric.contains(site)) {
                    blocked.extend(sites.iter().copied());
                }
                groups.join(sites);
            }
        }
        if !self.graph.charge_many(groups.len().saturating_mul(2)) {
            return None;
        }
        Some(groups.close(blocked))
    }

    fn aliases_by_value(
        &mut self,
        members: &InternedCollectionMembers,
        sets: &mut CollectionSets,
    ) -> Option<BTreeMap<ValueSite, CollectionAliases>> {
        let mut aliases = BTreeMap::new();
        for function in 0..self.contexts_of.len() {
            let Some(&first) = self.contexts_of[function].first() else {
                continue;
            };
            let count = self.contexts_of[function].len();
            // All contexts of a function share its placed value domain.
            // Join unknown arrivals before dropping values with no collection
            // site, so a known arrival cannot stand in for every caller.
            for (id, node) in std::mem::take(&mut self.contexts[first].values) {
                let mut alias = CollectionAliases::default();
                self.collection_aliases(node, members, sets, &mut alias)?;
                for position in 1..count {
                    let context = self.contexts_of[function][position];
                    let node = self.value(context, id);
                    self.collection_aliases(node, members, sets, &mut alias)?;
                }
                if alias.sites != CollectionSites::Empty {
                    aliases.insert((function, id), alias);
                }
            }
            for &context in &self.contexts_of[function][1..] {
                self.contexts[context].values.clear();
            }
        }
        Some(aliases)
    }

    fn project_collection_values(
        &mut self,
        aliases: BTreeMap<ValueSite, CollectionAliases>,
        sets: &CollectionSets,
        raw_blocked: &BTreeSet<ValueSite>,
        fact_at: impl Fn(ValueSite, CollectionSlot) -> ValueFact,
    ) -> Option<ContentsProjection> {
        let mut output = ContentsProjection::default();
        let mut shared = vec![None; sets.shared.len()];
        for ((function, value), alias) in aliases {
            if !self.graph.charge() {
                return None;
            }
            let answer = if alias.unknown {
                ProjectedCollection {
                    slots: [ValueFact::Unknown(Unknown::AmbiguousIdentity); 2],
                    raw: false,
                }
            } else {
                match alias.sites {
                    CollectionSites::Empty => unreachable!("an alias must name a collection site"),
                    CollectionSites::Single(site) => ProjectedCollection {
                        slots: COLLECTION_SLOTS.map(|slot| fact_at(site, slot)),
                        raw: !raw_blocked.contains(&site),
                    },
                    CollectionSites::Shared(index) => {
                        if let Some(answer) = shared[index] {
                            answer
                        } else {
                            let sites = sets.sites(&alias.sites);
                            if !self.graph.charge_many(sites.len().saturating_mul(3)) {
                                return None;
                            }
                            let answer = ProjectedCollection {
                                slots: COLLECTION_SLOTS.map(|slot| {
                                    sites.iter().fold(ValueFact::empty(), |fact, &site| {
                                        fact.join(fact_at(site, slot))
                                    })
                                }),
                                raw: sites.iter().all(|site| !raw_blocked.contains(site)),
                            };
                            shared[index] = Some(answer);
                            answer
                        }
                    }
                }
            };
            for (slot, fact) in COLLECTION_SLOTS.into_iter().zip(answer.slots) {
                output.slots.insert((function, value, slot), fact);
            }
            if answer.raw {
                output.raw.insert((function, value));
            }
        }
        Some(output)
    }

    fn project_contents(&mut self) -> Option<ContentsProjection> {
        if self.graph.failure.is_some() {
            return None;
        }
        let (open, mut slots, members) = self.collection_slots()?;
        let mut sets = CollectionSets::default();
        let members = self.intern_collection_members(members, &mut sets)?;
        let writers = self.collection_writers(&members, &mut sets)?;
        let mut witnesses = self.project_writer_groups(writers, &sets, &mut slots)?;

        let aliases = self.aliases_by_value(&members, &mut sets)?;
        let fact_at = |site, slot| {
            if open.contains_key(&site) {
                ValueFact::Unknown(Unknown::OpenWriterSet)
            } else {
                let fact = slots
                    .get(&(site, slot))
                    .copied()
                    .unwrap_or_else(ValueFact::empty);
                match slot {
                    CollectionSlot::Key => fact.same_value_zero_key(),
                    CollectionSlot::Value => fact,
                }
            }
        };
        let mut numeric = BTreeSet::new();
        for (&site, ty) in &self.collection_allocations {
            if !self.graph.charge() {
                return None;
            }
            if let Some(collection) = tables::Collection::of(ty)
                && fact_at(site, collection.raw_column()).numeric().is_some()
            {
                numeric.insert(site);
            }
        }
        let raw_blocked = self.raw_blocked_sites(&aliases, &members, &mut sets, &numeric)?;
        let mut output = self.project_collection_values(aliases, &sets, &raw_blocked, fact_at)?;
        for &(function, value) in self.collection_allocations.keys() {
            if !self.graph.charge() {
                return None;
            }
            let site = (function, value);
            let mut take_writers = |slot| witnesses.remove(&(site, slot)).unwrap_or_default();
            output.allocations.push(ContentsAllocation {
                function,
                value,
                key: fact_at(site, CollectionSlot::Key),
                value_slot: fact_at(site, CollectionSlot::Value),
                key_writers: take_writers(CollectionSlot::Key),
                value_writers: take_writers(CollectionSlot::Value),
                open_route: open.get(&site).map(ToString::to_string),
            });
        }
        Some(output)
    }
}

fn solved(program: &Program, limits: Limits, purpose: Purpose) -> Builder<'_> {
    solve(Builder::new(program, limits, purpose))
}

fn solve(mut build: Builder<'_>) -> Builder<'_> {
    let program = build.program;
    let purpose = build.purpose;
    let indexed_work = build
        .stages
        .iter()
        .fold(0usize, |total, (_, work)| total.saturating_add(*work));
    if build.contents_failed() {
        return build;
    }
    if purpose == Purpose::MemoryReport {
        build.graph.preserve_lifetime_scopes();
    }
    if purpose == Purpose::Contents {
        build.graph.require_collection_payloads();
    }
    if purpose != Purpose::MemoryReport {
        build.outcome_index = None;
        // A summary gives callers the relevant heap effects, but emission
        // also names the representation of the values inside its body.
        build.summaries.fill(None);
    }
    let outside = if build.invalid_input {
        // Invalid input cannot enter a root resolver that reads its operands.
        // The unseen-body walk below still inventories every actual function.
        rustc_hash::FxHashSet::default()
    } else {
        match purpose {
            Purpose::ArrayLayout => reachable::array_layout_entries(program),
            Purpose::Contents | Purpose::MemoryReport => reachable::outside_callers(program),
        }
    };
    for (at, function) in program.funcs.iter().enumerate() {
        if build.contents_failed() {
            break;
        }
        let outside_entry = outside.contains(function.name.as_str());
        if outside_entry || function.name.ends_with("#init") {
            let context = build.context(at, None, None);
            build.seed_entry_parameters(context);
            #[cfg(test)]
            if outside_entry {
                build.outside_entries.insert(context);
            }
            if purpose == Purpose::ArrayLayout
                && outside_entry
                && function.return_type.may_hold_a_reference()
            {
                // Add publication roots at the addon boundary when promise
                // settlements or callback arguments (#575), or host-caught
                // thrown references (#1316), can cross that boundary.
                build
                    .outside_results
                    .insert(build.contexts[context].result, &function.return_type);
            }
            if purpose == Purpose::Contents
                && outside_entry
                && function.return_type.may_hold_a_reference()
            {
                build.open_contents(build.contexts[context].result, ContentsOpen::Export);
            }
        }
    }
    // Any body left after pruning but reached only by an opaque protocol or
    // host route is a real external entry, never an empty-caller proof.
    let mut unseen = 0;
    'construction: loop {
        while let Some(context) = build.pending.pop_front() {
            if build.contents_failed() {
                break 'construction;
            }
            build.body(context);
        }
        if build.contents_failed() {
            break;
        }
        while unseen < build.counts.len()
            && (build.counts[unseen] != 0 || build.summary_used[unseen])
        {
            unseen += 1;
        }
        if unseen == build.counts.len() {
            break;
        }
        let context = build.context(unseen, None, None);
        build.seed_entry_parameters(context);
    }
    build
        .stages
        .push(("construction".to_owned(), build.graph.work - indexed_work));
    if build.contents_failed() {
        return build;
    }
    let start = build.graph.work;
    build.graph.solve();
    build
        .stages
        .push(("propagation".to_owned(), build.graph.work - start));
    if purpose == Purpose::MemoryReport {
        build.settle_dispatch_summaries();
    }
    build
}

pub(super) fn array_growth(program: &Program, limits: Limits) -> ArrayGrowthFacts {
    let build = solved(program, limits, Purpose::ArrayLayout);
    let budget = build.graph.work_limit.saturating_sub(build.graph.work);
    project_array_growth(&build, Some(budget), VecDeque::pop_front)
}

impl ArrayGrowthFacts {
    /// Analyse arrays with the backend's physical field ownership and element
    /// representation families. A missing family gives no compatibility proof.
    /// `fixed_array_arguments` identifies outer arrays passed through a native
    /// ABI that cannot resize them. Other arguments and the result stay opaque.
    #[must_use]
    pub fn with_storage(
        program: &Program,
        owner: impl Fn(usize, usize) -> usize,
        element_family: fn(&HirType) -> Option<&'static str>,
        fixed_array_arguments: &FixedArrayArguments<'_>,
    ) -> Self {
        if !program
            .funcs
            .iter()
            .flat_map(|func| &func.values)
            .any(|op| super::is_array(&op.ty))
        {
            return Self::default();
        }
        let mut build = Builder::new(program, Limits::default(), Purpose::ArrayLayout);
        build.fixed_array_arguments = Some(fixed_array_arguments);
        let mut build = solve(build);
        build.array_element_family = Some(element_family);
        build.array_field_owners = Some(
            program
                .layouts
                .iter()
                .enumerate()
                .map(|(layout, fields)| {
                    (0..fields.fields.len())
                        .map(|field| owner(layout, field))
                        .collect()
                })
                .collect(),
        );
        let budget = build.graph.work_limit.saturating_sub(build.graph.work);
        project_array_growth(&build, Some(budget), VecDeque::pop_front)
    }
}

fn project_array_growth(
    build: &Builder<'_>,
    outside_budget: Option<usize>,
    next: impl FnMut(&mut VecDeque<OutsideFact>) -> Option<OutsideFact>,
) -> ArrayGrowthFacts {
    let program = build.program;
    if build.graph.failure.is_some() {
        return ArrayGrowthFacts {
            failed: true,
            ..ArrayGrowthFacts::default()
        };
    }

    let graph = &build.graph;
    let ResizeAnswer {
        objects: resized,
        outside,
    } = resized_objects(build, outside_budget, next);
    let outside = outside.as_ref().and_then(|answer| answer.as_ref().ok());

    // Each emitted allocation instruction has one layout, including when
    // only one calling context reaches the resize.
    let mut sites = BTreeSet::new();
    for &object in &resized {
        for &member in graph.class_members(object) {
            if let Some(site) = graph.objects[member].site {
                let allocation = &build.allocations[site];
                sites.insert((
                    build.contexts[allocation.context].function,
                    allocation.id.value,
                ));
            }
        }
    }
    let classify_object = |object| {
        if resized.contains(&object) {
            return ArrayGrowth::Growable;
        }
        graph
            .class_members(object)
            .iter()
            .map(|&member| {
                if graph.objects[member].site.is_some_and(|site| {
                    let allocation = &build.allocations[site];
                    sites.contains(&(
                        build.contexts[allocation.context].function,
                        allocation.id.value,
                    ))
                }) {
                    ArrayGrowth::Growable
                } else {
                    ArrayGrowth::Fixed
                }
            })
            .reduce(ArrayGrowth::join)
            .unwrap_or_default()
    };
    let object_growth: BTreeMap<_, _> = (0..graph.objects.len())
        .filter(|&object| graph.representative(object) == object)
        .map(|object| (object, classify_object(object)))
        .collect();
    let growth = |node, fields| array_value_layout(build, node, &object_growth, outside, fields);
    let fields = array_fields(build, outside, |node| growth(node, None));
    let projected = |node| growth(node, Some(&fields));
    let mut facts = ArrayGrowthFacts {
        values: program
            .funcs
            .iter()
            .map(|func| vec![None; func.values.len()])
            .collect(),
        returns: vec![None; program.funcs.len()],
        globals: build.globals.iter().map(|&node| projected(node)).collect(),
        ..ArrayGrowthFacts::default()
    };
    for body in &build.contexts {
        for (&id, &node) in &body.values {
            let entry = &mut facts.values[body.function][id.0 as usize];
            let op = program.funcs[body.function].value(id);
            if matches!(op.kind, OpKind::ArrayNew { .. }) {
                *entry = Some(if sites.contains(&(body.function, id.0)) {
                    ArrayGrowth::Growable
                } else {
                    ArrayGrowth::Fixed
                });
            } else if super::is_array(&op.ty)
                && let Some(layout) = projected(node)
            {
                *entry = Some(entry.map_or(layout, |earlier| layout.join(earlier)));
            }
        }
        if let Some(layout) = projected(body.result) {
            let entry = &mut facts.returns[body.function];
            *entry = Some(entry.map_or(layout, |earlier| layout.join(earlier)));
        }
    }
    facts.fields = fields;
    facts
}

fn array_value_layout(
    build: &Builder<'_>,
    node: Node,
    object_growth: &BTreeMap<Object, ArrayGrowth>,
    outside: Option<&OutsideAnswer>,
    fields: Option<&BTreeMap<(usize, usize), ArrayGrowth>>,
) -> Option<ArrayGrowth> {
    // A field descriptor joins every instance of that field. The reader
    // still uses the classes and outside origins reaching this value.
    let ordinary = build.graph.values[node]
        .objects
        .iter()
        .copied()
        .filter(|&object| object != OUTSIDE || outside.is_none())
        .map(|object| object_growth[&object]);
    let boundary = outside.iter().flat_map(|answer| {
        answer
            .values
            .get(&OutsidePlace::Value(node))
            .into_iter()
            .flatten()
            .filter_map(|object| match object {
                OutsideObject::Published(object) => object_growth.get(object).copied(),
                OutsideObject::Array(origin) if answer.resized_arrays.contains(origin) => {
                    Some(ArrayGrowth::Growable)
                }
                OutsideObject::Array(origin) => match origin {
                    OutsideArray::Field(layout, at) if fields.is_some() => fields
                        .and_then(|fields| fields.get(&(*layout, *at)))
                        .copied(),
                    OutsideArray::Field(..) => None,
                    OutsideArray::Input(_) => Some(ArrayGrowth::Fixed),
                },
                OutsideObject::Unknown => Some(ArrayGrowth::Mixed),
                OutsideObject::Receiver(_) => None,
            })
    });
    ordinary.chain(boundary).reduce(ArrayGrowth::join)
}

fn array_fields(
    build: &Builder<'_>,
    outside: Option<&OutsideAnswer>,
    growth: impl Fn(Node) -> Option<ArrayGrowth>,
) -> BTreeMap<(usize, usize), ArrayGrowth> {
    let fields: Vec<Vec<_>> = build
        .program
        .layouts
        .iter()
        .map(|layout| {
            layout
                .fields
                .iter()
                .enumerate()
                .filter(|(_, field)| super::is_array(&field.ty))
                .map(|(index, _)| index)
                .collect()
        })
        .collect();
    let layout_of = |ty: &HirType| {
        let HirType::Managed(ManagedType::Object(ty)) = ty else {
            return None;
        };
        build
            .layouts
            .get(ty)
            .copied()
            .filter(|&at| !fields[at].is_empty())
    };
    // Project the fields of each actual allocation. Structural views can name
    // its fields without changing the class that holds them.
    let mut receivers: BTreeSet<_> = build
        .allocations
        .iter()
        .filter_map(|allocation| {
            if allocation.backing {
                return None;
            }
            let func = &build.program.funcs[build.contexts[allocation.context].function];
            let layout = layout_of(&func.value(ValueId(allocation.id.value)).ty)?;
            Some((layout, build.graph.representative(allocation.object)))
        })
        .collect();
    // Values supplied by an outside caller have no allocation site. The
    // layouts in which the graph observes them still own physical storage.
    let outside_receivers: BTreeSet<_> = build
        .graph
        .objects
        .iter()
        .enumerate()
        .filter(|(_, object)| object.site.is_none())
        .map(|(object, _)| build.graph.representative(object))
        .collect();
    for body in &build.contexts {
        let func = &build.program.funcs[body.function];
        for (&id, &node) in &body.values {
            if let Some(layout) = layout_of(&func.value(id).ty) {
                receivers.extend(
                    build.graph.values[node]
                        .objects
                        .iter()
                        .filter(|object| outside_receivers.contains(object))
                        .map(|&object| (layout, object)),
                );
            }
        }
    }
    let mut projected = BTreeMap::new();
    for &origin in outside
        .into_iter()
        .flat_map(|answer| &answer.resized_arrays)
    {
        if let OutsideArray::Field(layout, at) = origin {
            projected.insert((layout, at), ArrayGrowth::Growable);
        }
    }
    for (layout, object) in receivers {
        for &field in &fields[layout] {
            let slot = &build.field_slots[layout][field];
            if let Some(layout_growth) = build
                .graph
                .slots
                .get(&(object, slot.clone()))
                .and_then(|&node| growth(node))
            {
                projected
                    .entry(build.array_field_owner(layout, field))
                    .and_modify(|earlier: &mut ArrayGrowth| *earlier = earlier.join(layout_growth))
                    .or_insert(layout_growth);
            }
        }
    }
    fields
        .iter()
        .enumerate()
        .flat_map(|(layout, fields)| {
            let projected = &projected;
            fields.iter().filter_map(move |&field| {
                let owner = build.array_field_owner(layout, field);
                projected
                    .get(&owner)
                    .copied()
                    .map(|growth| ((layout, field), growth))
            })
        })
        .collect()
}

struct ResizeAnswer {
    objects: BTreeSet<Object>,
    outside: Option<Result<OutsideAnswer, OutsideFallback>>,
}

fn resized_objects(
    build: &Builder<'_>,
    outside_budget: Option<usize>,
    next: impl FnMut(&mut VecDeque<OutsideFact>) -> Option<OutsideFact>,
) -> ResizeAnswer {
    let graph = &build.graph;
    let program = build.program;
    let mut resized = BTreeSet::new();
    let mut subjects = BTreeSet::new();
    let mut opaque = BTreeSet::new();
    for (context, body) in build.contexts.iter().enumerate() {
        let func = &program.funcs[body.function];
        for (&id, &node) in &body.values {
            let op = &func.value(id).kind;
            if let Some(array) = super::super::resized_array(func, op) {
                let subject = build.value(context, array);
                subjects.insert(subject);
                resized.extend(graph.values[subject].objects.iter().copied());
            }
            let origin = super::events::Origin { context, value: id };
            if let OpKind::Call { callee, args, .. } = op
                && graph.unknown_events.contains_key(&origin)
                && !matches!(callee, Callee::External(name) if super::super::runtime::raising(name).is_some())
            {
                if let Some(exposures) = build.fixed_array_call_exposures.get(&origin) {
                    for &exposed in exposures {
                        opaque.extend(graph.values[exposed].objects.iter().copied());
                    }
                } else {
                    for &arg in args {
                        opaque.extend(
                            graph.values[build.value(context, arg)]
                                .objects
                                .iter()
                                .copied(),
                        );
                    }
                }
                opaque.extend(graph.values[node].objects.iter().copied());
            }
        }
    }
    let mut contained: BTreeMap<Object, Vec<Node>> = BTreeMap::new();
    for ((object, _), &node) in &graph.slots {
        contained
            .entry(graph.representative(*object))
            .or_default()
            .push(node);
    }
    include_contained(graph, &contained, &mut opaque);
    let opaque_outside = opaque.contains(&OUTSIDE);
    resized.extend(opaque);

    let outside = if !opaque_outside && resized.contains(&OUTSIDE) {
        outside_budget
            .map(|budget| OutsideAliases::solve(build, &contained, &subjects, budget, next))
    } else {
        None
    };
    if let Some(Ok(answer)) = &outside {
        resized.extend(answer.resized_objects.iter().copied());
        return ResizeAnswer {
            objects: resized,
            outside,
        };
    }

    // Unknown routes and exhausted queries take the whole publication set.
    // Do not publish a prefix of a capped walk.
    if resized.contains(&OUTSIDE) {
        let mut returned = result_publications(build);
        include_contained(graph, &contained, &mut returned);
        resized.extend(returned);
        for body in &build.contexts {
            let func = &program.funcs[body.function];
            for (&id, &node) in &body.values {
                if super::is_array(&func.value(id).ty) {
                    resized.extend(
                        graph.values[node]
                            .objects
                            .iter()
                            .copied()
                            .filter(|&object| graph.objects[object].open),
                    );
                }
            }
        }
    }

    ResizeAnswer {
        objects: resized,
        outside,
    }
}

fn result_publications(build: &Builder<'_>) -> BTreeSet<Object> {
    build
        .outside_results
        .keys()
        .flat_map(|&node| build.graph.values[node].objects.iter().copied())
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OutsideObject {
    Published(Object),
    /// Host-created instances of a concrete receiver layout. Different
    /// entries can receive the same instance and see one another's stores.
    Receiver(usize),
    Array(OutsideArray),
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OutsidePlace {
    Value(Node),
    Slot(usize),
    Publication(Option<usize>),
    ArrayPublication(Option<&'static str>),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum OutsideArray {
    Input(Node),
    Field(usize, usize),
}

type OutsideFact = (OutsidePlace, OutsideObject);

/// The payload publications of one carrier's own cells, by slot. `None` is an
/// opaque payload. A slot absent here has no declared payload and is opaque.
type OwnCells = BTreeMap<Slot, BTreeSet<Option<usize>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutsideFallback {
    WorkBudget,
    UnresolvedRoute,
}

struct OutsideAnswer {
    resized_objects: BTreeSet<Object>,
    resized_arrays: BTreeSet<OutsideArray>,
    values: BTreeMap<OutsidePlace, BTreeSet<OutsideObject>>,
    #[cfg(test)]
    work: usize,
}

/// Replay the part of the solved graph that can feed a resize. A fact is
/// one value or slot and one possible outside identity. The graph encodes
/// the slot paths, so cycles and aliases never enumerate paths as strings.
struct OutsideAliases<'a, 'p> {
    build: &'a Builder<'p>,
    remaining: usize,
    demanded: BTreeSet<Node>,
    publications: BTreeSet<Object>,
    arrays: BTreeMap<Option<&'static str>, BTreeSet<Object>>,
    inbound_array_families: rustc_hash::FxHashMap<Node, &'static str>,
    layouts_by_type: BTreeMap<super::super::TypeId, Vec<usize>>,
    published_layouts: Vec<BTreeSet<Object>>,
    receivers: Vec<Vec<usize>>,
    slots: BTreeMap<(OutsideObject, Slot), usize>,
    publication_types: Vec<&'p HirType>,
    type_ids: rustc_hash::FxHashMap<&'p HirType, usize>,
    carriers: BTreeMap<OutsideObject, BTreeSet<Option<usize>>>,
    array_objects: BTreeSet<Object>,
    own_types: BTreeMap<Object, Option<BTreeSet<usize>>>,
    own_cells: BTreeMap<OutsideObject, Option<OwnCells>>,
    own_published: BTreeSet<OutsideObject>,
    edges: BTreeMap<OutsidePlace, BTreeSet<OutsidePlace>>,
    facts: BTreeMap<OutsidePlace, BTreeSet<OutsideObject>>,
    forwarded: BTreeMap<OutsidePlace, BTreeSet<OutsideObject>>,
    pending: VecDeque<OutsideFact>,
}

impl<'a, 'p> OutsideAliases<'a, 'p> {
    fn solve(
        build: &'a Builder<'p>,
        contained: &BTreeMap<Object, Vec<Node>>,
        subjects: &BTreeSet<Node>,
        budget: usize,
        mut next: impl FnMut(&mut VecDeque<OutsideFact>) -> Option<OutsideFact>,
    ) -> Result<OutsideAnswer, OutsideFallback> {
        let graph = &build.graph;
        let mut walk = Self {
            build,
            remaining: budget,
            demanded: BTreeSet::new(),
            publications: result_publications(build),
            arrays: BTreeMap::new(),
            inbound_array_families: rustc_hash::FxHashMap::default(),
            layouts_by_type: BTreeMap::new(),
            published_layouts: vec![BTreeSet::new(); build.program.layouts.len()],
            receivers: vec![Vec::new(); build.program.layouts.len()],
            slots: BTreeMap::new(),
            publication_types: Vec::new(),
            type_ids: rustc_hash::FxHashMap::default(),
            carriers: BTreeMap::new(),
            array_objects: BTreeSet::new(),
            own_types: BTreeMap::new(),
            own_cells: BTreeMap::new(),
            own_published: BTreeSet::new(),
            edges: BTreeMap::new(),
            facts: BTreeMap::new(),
            forwarded: BTreeMap::new(),
            pending: VecDeque::new(),
        };
        walk.charge(graph.objects.len())?;
        walk.publications.extend(
            graph
                .escapes
                .iter()
                .flat_map(|&node| graph.values[node].objects.iter().copied()),
        );
        walk.publications.extend(
            graph
                .objects
                .iter()
                .enumerate()
                .filter(|(_, info)| info.open)
                .map(|(object, _)| graph.representative(object)),
        );
        include_contained(graph, contained, &mut walk.publications);
        walk.demand(subjects)?;
        walk.index_layouts()?;

        for (&node, &(_, ty)) in &build.outside_inputs {
            if walk.demanded.contains(&node) {
                walk.seed(node, ty)?;
            }
        }
        for (index, &node) in build.globals.iter().enumerate() {
            if walk.demanded.contains(&node) && graph.values[node].objects.contains(OUTSIDE) {
                let global = &build.program.globals[index];
                walk.seed(node, global.exported.then_some(&global.ty))?;
            }
        }
        walk.seed_loads()?;
        for (&node, &ty) in &build.outside_results {
            let publication = walk.publication(Some(ty));
            walk.connect(OutsidePlace::Value(node), publication)?;
        }
        let mut resized_objects = BTreeSet::new();
        let mut resized_arrays = BTreeSet::new();
        while let Some((place, object)) = next(&mut walk.pending) {
            let edges = walk.edges.get(&place).cloned().unwrap_or_default();
            for into in edges {
                walk.insert(into, object)?;
            }
            walk.forwarded.entry(place).or_default().insert(object);
            if let OutsidePlace::Value(node) = place {
                if subjects.contains(&node) {
                    match object {
                        OutsideObject::Unknown => return Err(OutsideFallback::UnresolvedRoute),
                        OutsideObject::Published(object) => {
                            resized_objects.insert(object);
                        }
                        OutsideObject::Array(origin) => {
                            resized_arrays.insert(origin);
                        }
                        OutsideObject::Receiver(_) => {}
                    }
                }
                walk.replay(node, object)?;
            }
            if let OutsidePlace::Publication(ty) = place {
                walk.publish(ty, object)?;
            }
        }
        Ok(OutsideAnswer {
            resized_objects,
            resized_arrays,
            values: walk.facts,
            #[cfg(test)]
            work: budget - walk.remaining,
        })
    }

    fn charge(&mut self, work: usize) -> Result<(), OutsideFallback> {
        self.remaining = self
            .remaining
            .checked_sub(work)
            .ok_or(OutsideFallback::WorkBudget)?;
        Ok(())
    }

    /// Slice through copies and loads. An outside base may add a new
    /// store-to-load edge, so a demanded load also asks for the stores
    /// to its slot. Replay still checks the receiver before joining them.
    fn demand(&mut self, subjects: &BTreeSet<Node>) -> Result<(), OutsideFallback> {
        let graph = &self.build.graph;
        self.charge(graph.values.len())?;
        let mut copies = vec![Vec::new(); graph.values.len()];
        let mut loads = BTreeMap::<Node, Vec<(Node, &Slot)>>::new();
        let mut stores = BTreeMap::<&Slot, Vec<(Node, Node)>>::new();
        let escaping: BTreeSet<_> = graph.escapes.iter().copied().collect();
        let mut pending: Vec<_> = subjects.iter().copied().collect();
        for node in 0..graph.values.len() {
            let (out, watches) = graph.flow_from(node);
            self.charge(out.len() + watches.len())?;
            for &into in out {
                copies[into].push(node);
            }
            for watch in watches {
                match watch {
                    Watch::Load { slot, into } => {
                        loads.entry(*into).or_default().push((node, slot));
                    }
                    Watch::Store { slot, from } => {
                        stores.entry(slot).or_default().push((node, *from));
                        if escaping.contains(from) && graph.values[*from].objects.contains(OUTSIDE)
                        {
                            pending.extend([node, *from]);
                        }
                    }
                }
            }
        }
        // The same closure also owns the layout of observable array values.
        // A getter on an outside receiver must agree with the code that
        // stores the array, even if the getter never changes its length.
        for body in &self.build.contexts {
            let func = &self.build.program.funcs[body.function];
            pending.extend(body.values.iter().filter_map(|(&value, &node)| {
                super::is_array(&func.value(value).ty).then_some(node)
            }));
            if super::is_array(&func.return_type) {
                pending.push(body.result);
            }
        }
        pending.extend(self.build.outside_results.iter().filter_map(|(&node, ty)| {
            (matches!(Self::payload_type(ty), HirType::Erased)
                || graph.values[node].objects.contains(OUTSIDE))
            .then_some(node)
        }));
        pending.extend(graph.slots.iter().filter_map(|((object, slot), &node)| {
            ((matches!(slot, Slot::Field(_)) || self.publications.contains(object))
                && graph.values[node].objects.contains(OUTSIDE))
            .then_some(node)
        }));
        while let Some(node) = pending.pop() {
            self.charge(1)?;
            if !self.demanded.insert(node) {
                continue;
            }
            pending.extend(&copies[node]);
            for &(base, slot) in loads.get(&node).into_iter().flatten() {
                pending.push(base);
                for (writer, source) in stores.remove(slot).into_iter().flatten() {
                    pending.extend([writer, source]);
                }
            }
        }
        Ok(())
    }

    fn index_layouts(&mut self) -> Result<(), OutsideFallback> {
        let build = self.build;
        let graph = &build.graph;
        // A type can name more than one layout on the published surface.
        // Keep all of them when choosing a receiver for an outside entry.
        for (at, layout) in build.program.layouts.iter().enumerate() {
            self.charge(layout.types.len())?;
            for &ty in &layout.types {
                self.layouts_by_type.entry(ty).or_default().push(at);
            }
        }
        for (at, layout) in build.program.layouts.iter().enumerate() {
            self.charge(1 + layout.interfaces.len())?;
            for ty in layout.base.iter().chain(&layout.interfaces) {
                let parents = self.layouts_by_type.get(ty).cloned().unwrap_or_default();
                self.charge(parents.len())?;
                for parent in parents {
                    self.receivers[parent].push(at);
                }
            }
            for &ty in &layout.types {
                let access = &build.program.interface_access;
                for receiver in access
                    .prefix_receivers(ty)
                    .into_iter()
                    .flatten()
                    .chain(access.other_receivers(ty).into_iter().flatten())
                {
                    let children = self
                        .layouts_by_type
                        .get(receiver)
                        .cloned()
                        .unwrap_or_default();
                    self.charge(1 + children.len())?;
                    self.receivers[at].extend(children);
                }
            }
        }
        for allocation in &build.allocations {
            self.charge(1)?;
            let object = graph.representative(allocation.object);
            let func = &build.program.funcs[build.contexts[allocation.context].function];
            let ty = (!allocation.backing).then(|| &func.value(ValueId(allocation.id.value)).ty);
            // An older instance is the same site's earlier activation.
            for instance in std::iter::once(allocation.object).chain(allocation.older) {
                self.own_type(instance, ty);
            }
            if let Some(ty) = ty {
                self.index_type(object, ty);
            }
        }
        for &(object, ty) in build.outside_inputs.values() {
            self.charge(1)?;
            self.own_type(object, ty);
            if let Some(ty) = ty {
                self.index_type(graph.representative(object), ty);
            }
        }
        Ok(())
    }

    /// Record one member object's own type: the type its allocation or
    /// outside input declares, which fixes the payload of its cells whatever
    /// type a publication later reaches it through. A member without one
    /// leaves its whole class opaque.
    fn own_type(&mut self, member: Object, ty: Option<&'p HirType>) {
        let own = ty.and_then(|ty| self.publication_id(ty));
        let entry = self
            .own_types
            .entry(member)
            .or_insert_with(|| Some(BTreeSet::new()));
        match (entry, own) {
            (Some(types), Some(own)) => {
                types.insert(own);
            }
            (entry, _) => *entry = None,
        }
    }

    fn index_type(&mut self, object: Object, ty: &HirType) {
        let published = self.publications.contains(&object);
        match Self::payload_type(ty) {
            HirType::Managed(ManagedType::Object(ty)) => {
                if published {
                    for &layout in self.layouts_by_type.get(ty).into_iter().flatten() {
                        self.published_layouts[layout].insert(object);
                    }
                }
            }
            HirType::Managed(ManagedType::Array(element)) if published => {
                self.array_objects.insert(object);
                let family = self
                    .build
                    .array_element_family
                    .and_then(|family| family(element));
                self.arrays.entry(family).or_default().insert(object);
            }
            HirType::Erased if published => {
                self.arrays.entry(None).or_default().insert(object);
            }
            _ => {}
        }
    }

    fn payload_type(mut ty: &HirType) -> &HirType {
        while let HirType::PossiblyUndefined(payload) = ty {
            ty = payload;
        }
        ty
    }

    // Parameters and exported globals seed their declared families here. The
    // global origin is the same through a direct return or a nested carrier.
    // Imports read their declaration's global node, so spellings shared across
    // modules do not share an origin. Private globals and static class fields
    // use the ordinary graph. An untyped outside value in either seeds Unknown.
    // Instance fields and declared closure capture slots use the owner's field
    // type. An unresolved capture seeds Unknown. Host results expose existing
    // origins and check their family against the result or carrier cell type.
    // A carrier cell's type comes from the carrier's own types, not from the
    // publication that reached it.
    fn seed(&mut self, node: Node, ty: Option<&HirType>) -> Result<(), OutsideFallback> {
        let place = OutsidePlace::Value(node);
        match ty.map(Self::payload_type) {
            Some(HirType::Managed(ManagedType::Object(ty))) => {
                let Some(mut pending) = self.layouts_by_type.get(ty).cloned() else {
                    return self.insert(place, OutsideObject::Unknown);
                };
                let mut seen = BTreeSet::new();
                while let Some(receiver) = pending.pop() {
                    self.charge(1)?;
                    if !seen.insert(receiver) {
                        continue;
                    }
                    self.insert(place, OutsideObject::Receiver(receiver))?;
                    for object in self.published_layouts[receiver].clone() {
                        self.insert(place, OutsideObject::Published(object))?;
                    }
                    pending.extend(&self.receivers[receiver]);
                }
            }
            Some(HirType::Managed(ManagedType::Array(element))) => {
                self.insert(place, OutsideObject::Array(OutsideArray::Input(node)))?;
                let classifier = self.build.array_element_family;
                let family = classifier.and_then(|classify| classify(element));
                self.connect(OutsidePlace::ArrayPublication(family), place)?;
                if let Some(family) = family {
                    self.inbound_array_families.insert(node, family);
                    self.connect(OutsidePlace::ArrayPublication(None), place)?;
                }
                if classifier.is_some() && (family.is_none() || self.arrays.contains_key(&None)) {
                    // This origin can reach an array of unknown representation.
                    // Widen the entire answer if it reaches any resize.
                    self.insert(place, OutsideObject::Unknown)?;
                }
                for object in self.arrays.get(&family).cloned().unwrap_or_default() {
                    self.insert(place, OutsideObject::Published(object))?;
                }
            }
            // Every other outside route is unresolved until it has a model.
            _ => self.insert(place, OutsideObject::Unknown)?,
        }
        Ok(())
    }

    fn publication(&mut self, ty: Option<&'p HirType>) -> OutsidePlace {
        OutsidePlace::Publication(ty.and_then(|ty| self.publication_id(ty)))
    }

    /// The interned payload type, or `None` for an opaque one.
    fn publication_id(&mut self, ty: &'p HirType) -> Option<usize> {
        let ty = Self::payload_type(ty);
        (*ty != HirType::Erased).then(|| {
            *self.type_ids.entry(ty).or_insert_with(|| {
                let id = self.publication_types.len();
                self.publication_types.push(ty);
                id
            })
        })
    }

    /// An outside result exposes its payload and the cells of any carrier it
    /// holds. A carrier's cells hold what its own types declare, whichever
    /// publication type reached it: a family-seeded input may alias a
    /// carrier of another type. A carrier with its own types publishes its
    /// cells once. One without them is visited once per publication type,
    /// even through a cycle.
    fn publish(&mut self, ty: Option<usize>, object: OutsideObject) -> Result<(), OutsideFallback> {
        let shape = ty.map(|id| self.publication_types[id]);
        match object {
            OutsideObject::Array(origin) => {
                let Some(HirType::Managed(ManagedType::Array(element))) = shape else {
                    return self.publish_unknown();
                };
                let classify = self.build.array_element_family;
                let family = classify.and_then(|classify| classify(element));
                if let Some(classify) = classify
                    && (family.is_none() || family != self.origin_family(origin, classify))
                {
                    return self.publish_unknown();
                }
                self.insert(OutsidePlace::ArrayPublication(family), object)?;
            }
            OutsideObject::Unknown if shape.is_none_or(Self::can_carry_arrays) => {
                return self.publish_unknown();
            }
            OutsideObject::Published(published) => {
                if shape.is_none() && self.array_objects.contains(&published) {
                    self.publish_unknown()?;
                }
            }
            OutsideObject::Receiver(_) | OutsideObject::Unknown => {}
        }
        self.carriers.entry(object).or_default().insert(ty);
        let own = self.own_cells(object)?;
        if own && !self.own_published.insert(object) {
            return Ok(());
        }
        let mut cells = Vec::new();
        if let OutsideObject::Published(published) = object {
            let graph = &self.build.graph;
            cells.extend(
                graph
                    .slots
                    .range(
                        (published, Slot::Field(String::new()))
                            ..(published + 1, Slot::Field(String::new())),
                    )
                    .map(|((_, slot), &node)| (slot.clone(), OutsidePlace::Value(node))),
            );
        }
        cells.extend(
            self.slots
                .range((object, Slot::Field(String::new()))..)
                .take_while(|((owner, _), _)| *owner == object)
                .map(|((_, slot), &cell)| (slot.clone(), OutsidePlace::Slot(cell))),
        );
        for (slot, cell) in cells {
            if own {
                self.publish_own_cell(cell, object, &slot)?;
            } else {
                self.publish_cell(cell, shape, &slot)?;
            }
        }
        Ok(())
    }

    /// Whether `object` has own types, deriving its cells' payloads once.
    /// The derivation is charged per declared cell of each own type, so a
    /// class with many own types stays linear in their declarations.
    fn own_cells(&mut self, object: OutsideObject) -> Result<bool, OutsideFallback> {
        let build = self.build;
        let key = self.own_key(object);
        if let Some(cells) = self.own_cells.get(&key) {
            return Ok(cells.is_some());
        }
        let mut cells = OwnCells::new();
        let derived = match key {
            OutsideObject::Published(class) => 'class: {
                let mut types = BTreeSet::<usize>::new();
                let members = build.graph.class_members(class);
                self.charge(members.len())?;
                for member in members {
                    let Some(Some(own)) = self.own_types.get(member) else {
                        break 'class None;
                    };
                    types.extend(own.iter().copied());
                }
                for id in types {
                    self.charge(1)?;
                    let own: &'p HirType = self.publication_types[id];
                    match own {
                        HirType::Managed(ManagedType::Array(element)) => {
                            let payload = self.publication_id(element);
                            cells.entry(Slot::Elements).or_default().insert(payload);
                        }
                        HirType::Managed(ManagedType::Object(ty)) => {
                            if let Some(&layout) = build.layouts.get(ty) {
                                self.own_layout_cells(&mut cells, layout)?;
                            }
                        }
                        // Other carriers declare no cell payloads, so their
                        // cells stay opaque.
                        _ => {}
                    }
                }
                Some(cells)
            }
            // An outside receiver is an object of exactly this layout.
            OutsideObject::Receiver(layout) => {
                self.own_layout_cells(&mut cells, layout)?;
                Some(cells)
            }
            OutsideObject::Array(_) | OutsideObject::Unknown => None,
        };
        let own = derived.is_some();
        self.own_cells.insert(key, derived);
        Ok(own)
    }

    /// A weak class is one carrier: its members share every cell.
    fn own_key(&self, object: OutsideObject) -> OutsideObject {
        match object {
            OutsideObject::Published(published) => {
                OutsideObject::Published(self.build.graph.representative(published))
            }
            object => object,
        }
    }

    fn own_layout_cells(
        &mut self,
        cells: &mut OwnCells,
        layout: usize,
    ) -> Result<(), OutsideFallback> {
        let build = self.build;
        let fields = &build.program.layouts[layout].fields;
        self.charge(1 + fields.len())?;
        for (field, slot) in fields.iter().zip(&build.field_slots[layout]) {
            let payload = self.publication_id(&field.ty);
            cells.entry(slot.clone()).or_default().insert(payload);
        }
        Ok(())
    }

    fn publish_own_cell(
        &mut self,
        cell: OutsidePlace,
        object: OutsideObject,
        slot: &Slot,
    ) -> Result<(), OutsideFallback> {
        let payloads = self
            .own_cells
            .get(&self.own_key(object))
            .and_then(Option::as_ref)
            .and_then(|cells| cells.get(slot))
            .cloned()
            .unwrap_or_else(|| BTreeSet::from([None]));
        for payload in payloads {
            self.connect(cell, OutsidePlace::Publication(payload))?;
        }
        Ok(())
    }

    fn publish_unknown(&mut self) -> Result<(), OutsideFallback> {
        // Every typed array entry also listens to the opaque publication.
        // If such an entry feeds a resize, the entire replay is discarded.
        self.insert(OutsidePlace::ArrayPublication(None), OutsideObject::Unknown)
    }

    fn origin_family(
        &self,
        origin: OutsideArray,
        classify: fn(&HirType) -> Option<&'static str>,
    ) -> Option<&'static str> {
        match origin {
            OutsideArray::Input(node) => self.inbound_array_families.get(&node).copied(),
            OutsideArray::Field(layout, field) => {
                let ty = &self.build.program.layouts[layout].fields[field].ty;
                match Self::payload_type(ty) {
                    HirType::Managed(ManagedType::Array(element)) => classify(element),
                    _ => None,
                }
            }
        }
    }

    fn can_carry_arrays(ty: &HirType) -> bool {
        ty.may_hold_a_reference()
            && !matches!(
                ty,
                HirType::Managed(
                    ManagedType::String
                        | ManagedType::BoxedBigInt
                        | ManagedType::Template
                        | ManagedType::Date
                        | ManagedType::RegExp
                        | ManagedType::Region
                        | ManagedType::Buffer
                        | ManagedType::View(_)
                        | ManagedType::AnyView
                        | ManagedType::DataView
                        | ManagedType::Symbol
                )
            )
    }

    fn publish_cell(
        &mut self,
        cell: OutsidePlace,
        carrier: Option<&'p HirType>,
        slot: &Slot,
    ) -> Result<(), OutsideFallback> {
        // Precision is opt-in. An unresolved carrier cell has an opaque
        // publication, so an array found there takes the whole fallback.
        let payload = match slot {
            Slot::Elements => match carrier {
                Some(HirType::Managed(ManagedType::Array(element))) => Some(element.as_ref()),
                _ => None,
            },
            Slot::Field(_) => match carrier {
                Some(HirType::Managed(ManagedType::Object(ty))) => {
                    self.publication_field(*ty, slot)?
                }
                _ => None,
            },
            Slot::Keys | Slot::Values | Slot::Backing | Slot::Raised => None,
        };
        let publication = self.publication(payload);
        self.connect(cell, publication)
    }

    fn publication_field(
        &mut self,
        ty: super::super::TypeId,
        slot: &Slot,
    ) -> Result<Option<&'p HirType>, OutsideFallback> {
        let Some(&layout) = self.build.layouts.get(&ty) else {
            return Ok(None);
        };
        let slots = &self.build.field_slots[layout];
        self.charge(slots.len())?;
        Ok(slots
            .iter()
            .position(|name| name == slot)
            .map(|field| &self.build.program.layouts[layout].fields[field].ty))
    }

    fn seed_loads(&mut self) -> Result<(), OutsideFallback> {
        let graph = &self.build.graph;
        // The graph uses OUTSIDE in open slots even when propagation knows
        // the receiver. Read the load's storage contract at that edge:
        // a weak receiver class may contain layouts that cannot serve it.
        for base in self.demanded.clone() {
            let (_, watches) = graph.flow_from(base);
            self.charge(watches.len())?;
            for watch in watches {
                if let Watch::Load { slot, into } = watch
                    && self.demanded.contains(into)
                    && graph.values[*into].objects.contains(OUTSIDE)
                {
                    self.seed_load(slot, *into)?;
                }
            }
        }
        Ok(())
    }

    fn seed_load(&mut self, slot: &Slot, into: Node) -> Result<(), OutsideFallback> {
        let Some(fields) = self.build.field_loads.get(&into) else {
            return self.insert(OutsidePlace::Value(into), OutsideObject::Unknown);
        };
        for &(layout, field) in fields {
            if &self.build.field_slots[layout][field] != slot {
                continue;
            }
            let ty = Self::payload_type(&self.build.program.layouts[layout].fields[field].ty);
            let alias = match ty {
                HirType::Managed(ManagedType::Object(ty)) => {
                    if let Some(receivers) = self.layouts_by_type.get(ty).cloned() {
                        for receiver in receivers {
                            self.insert(
                                OutsidePlace::Value(into),
                                OutsideObject::Receiver(receiver),
                            )?;
                        }
                        continue;
                    }
                    OutsideObject::Unknown
                }
                HirType::Managed(ManagedType::Array(_)) => {
                    let (owner, field) = self.build.array_field_owner(layout, field);
                    OutsideObject::Array(OutsideArray::Field(owner, field))
                }
                HirType::Erased
                | HirType::Managed(
                    ManagedType::Promise(_)
                    | ManagedType::Map(..)
                    | ManagedType::Table(..)
                    | ManagedType::Set(_),
                ) => OutsideObject::Unknown,
                ty if !Self::can_carry_arrays(ty) => continue,
                _ => OutsideObject::Unknown,
            };
            self.insert(OutsidePlace::Value(into), alias)?;
        }
        Ok(())
    }

    fn insert(
        &mut self,
        place: OutsidePlace,
        object: OutsideObject,
    ) -> Result<(), OutsideFallback> {
        self.charge(1)?;
        if self.facts.entry(place).or_default().insert(object) {
            self.pending.push_back((place, object));
        }
        Ok(())
    }

    fn connect(&mut self, from: OutsidePlace, into: OutsidePlace) -> Result<(), OutsideFallback> {
        self.charge(1)?;
        if self.edges.entry(from).or_default().insert(into) {
            if let OutsidePlace::Value(node) = from {
                for &object in &self.build.graph.values[node].objects {
                    if object != OUTSIDE {
                        self.insert(into, OutsideObject::Published(object))?;
                    }
                }
            }
            for object in self.forwarded.get(&from).cloned().unwrap_or_default() {
                self.insert(into, object)?;
            }
        }
        Ok(())
    }

    fn slot(
        &mut self,
        receiver: OutsideObject,
        slot: &Slot,
    ) -> Result<OutsidePlace, OutsideFallback> {
        let key = (receiver, slot.clone());
        if let Some(&index) = self.slots.get(&key) {
            return Ok(OutsidePlace::Slot(index));
        }
        let index = self.slots.len();
        self.slots.insert(key.clone(), index);
        let place = OutsidePlace::Slot(index);
        let graph = &self.build.graph;
        if let OutsideObject::Published(object) = receiver
            && let Some(&node) = graph.slots.get(&(object, key.1.clone()))
        {
            let value = OutsidePlace::Value(node);
            self.connect(value, place)?;
            self.connect(place, value)?;
        }
        if self.own_published.contains(&receiver) {
            self.publish_own_cell(place, receiver, &key.1)?;
        } else {
            for ty in self.carriers.get(&receiver).cloned().unwrap_or_default() {
                self.publish_cell(place, ty.map(|id| self.publication_types[id]), &key.1)?;
            }
        }
        Ok(place)
    }

    fn replay(&mut self, node: Node, object: OutsideObject) -> Result<(), OutsideFallback> {
        let (copies, watches) = self.build.graph.flow_from(node);
        self.charge(copies.len() + watches.len())?;
        for &into in copies {
            if self.demanded.contains(&into) {
                self.insert(OutsidePlace::Value(into), object)?;
            }
        }
        for watch in watches {
            match watch {
                Watch::Load { slot, into } if self.demanded.contains(into) => {
                    if object == OutsideObject::Unknown {
                        self.insert(OutsidePlace::Value(*into), object)?;
                    } else {
                        let source = self.slot(object, slot)?;
                        self.connect(source, OutsidePlace::Value(*into))?;
                        if !matches!(object, OutsideObject::Published(_)) {
                            self.seed_load(slot, *into)?;
                        }
                    }
                }
                Watch::Store { slot, from } if self.demanded.contains(from) => {
                    let slot = self.slot(object, slot)?;
                    self.connect(OutsidePlace::Value(*from), slot)?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn include_contained(
    graph: &Graph,
    contained: &BTreeMap<Object, Vec<Node>>,
    objects: &mut BTreeSet<Object>,
) {
    let mut pending: Vec<_> = objects.iter().copied().collect();
    while let Some(object) = pending.pop() {
        for &node in contained.get(&object).into_iter().flatten() {
            for &child in &graph.values[node].objects {
                if objects.insert(child) {
                    pending.push(child);
                }
            }
        }
    }
}

struct CallGraph<'p> {
    by_name: BTreeMap<&'p str, usize>,
    targets: outcomes::Targets,
    components: Vec<usize>,
    recursive: BTreeSet<usize>,
    outcome_index: outcomes::Index,
    reenters: Vec<bool>,
    work: usize,
    #[cfg(test)]
    index_edges: usize,
}

impl<'p> CallGraph<'p> {
    fn of(program: &'p Program, purpose: Purpose, foreign_counts: bool) -> Self {
        let by_name: BTreeMap<_, _> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(at, func)| (func.name.as_str(), at))
            .collect();
        let targets = outcomes::Targets::of(program, &by_name);
        // Each slot owns its target set once. Repeating that set at each call
        // site makes even the initial SCC index quadratic before budgets exist.
        let slots: BTreeMap<_, _> = targets
            .slots()
            .enumerate()
            .map(|(at, (slot, _))| (slot, program.funcs.len() + at))
            .collect();
        let mut edges: Vec<Vec<usize>> = program
            .funcs
            .iter()
            .map(|func| {
                func.blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .filter_map(|id| match &func.values.get(id.0 as usize)?.kind {
                        OpKind::Call {
                            callee: Callee::Direct(name),
                            ..
                        } => by_name.get(name.as_str()).copied(),
                        OpKind::Call {
                            callee: Callee::Virtual { slot, .. } | Callee::Closure { slot },
                            ..
                        } => slots.get(slot).copied(),
                        _ => None,
                    })
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            })
            .collect();
        edges.extend(targets.slots().map(|(_, bodies)| bodies.clone()));
        let index_edges = edges.iter().map(Vec::len).sum::<usize>();
        let work = program.funcs.len().saturating_mul(2)
            + targets.work
            + program
                .funcs
                .iter()
                .flat_map(|func| &func.blocks)
                .map(|block| block.ops.len())
                .sum::<usize>()
            + edges.len()
            + index_edges;
        let (_, reenters, outcome_work) = outcomes::escaping(
            program,
            &edges,
            &by_name,
            outcomes::Exit::of(program),
            purpose == Purpose::MemoryReport,
            foreign_counts,
        );
        let work = work.saturating_add(outcome_work);
        let components = super::super::strongly_connected(&edges);
        let recursive = edges
            .iter()
            .take(program.funcs.len())
            .enumerate()
            .filter_map(|(at, targets)| {
                targets
                    .iter()
                    .any(|to| components[at] == components[*to])
                    .then_some(at)
            })
            .collect();
        Self {
            by_name,
            targets,
            components,
            recursive,
            outcome_index: outcomes::Index {
                edges,
                slots,
                erased_summary_seeds: BTreeSet::new(),
                foreign_counts,
            },
            reenters,
            work,
            #[cfg(test)]
            index_edges,
        }
    }
}

/// The values each caller reads out of a call's result, keyed by the caller's
/// and the call's contexts.
type Reads = BTreeMap<(usize, usize), BTreeSet<ValueId>>;

/// Per context: the label of the interval its result is held for in its
/// caller, or why none is proved.
type Intervals = Vec<Result<String, String>>;

fn slot_names(program: &Program) -> Vec<Vec<Slot>> {
    program
        .layouts
        .iter()
        .map(|layout| layout.fields.iter().map(field_slot).collect())
        .collect()
}

fn field_slot(field: &super::super::Field) -> Slot {
    let (name, owner) = super::field_storage(field);
    Slot::Field(format!("{name:?}@{owner:?}"))
}

fn parameters(
    program: &Program,
    graph: &mut Graph,
    cycles: &[Result<cfg::CyclicBlocks<'_>, cfg::CfgError>],
) -> Vec<Vec<(ValueId, u32)>> {
    program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, function)| {
            if cycles[at].is_err() {
                return Vec::new();
            }
            // A coroutine's frame parameter belongs to its ABI even when it is
            // absent from block.ops. Use the same authority as forwarding/verifying.
            let Some(values) = function.parameter_values() else {
                graph.failure.get_or_insert(Reason::ProducerUnproved);
                return Vec::new();
            };
            values
                .into_iter()
                .enumerate()
                .filter_map(|(slot, value)| {
                    value.map(|id| (id, u32::try_from(slot).unwrap_or(u32::MAX)))
                })
                .collect()
        })
        .collect()
}

struct FunctionIndex<'p> {
    cycles: Vec<Result<cfg::CyclicBlocks<'p>, cfg::CfgError>>,
    failure: Option<Reason>,
    unsupported_phase: bool,
    invalid_input: bool,
    work: usize,
    value_blocks: Vec<BTreeMap<ValueId, BlockId>>,
}

fn metadata_work(program: &Program) -> usize {
    // parameter_values must scan the actual arena to find ABI definitions,
    // including unplaced parameters. Other orphan producers remain excluded
    // from facts. Reserve the complete scan before constructing that metadata.
    program
        .funcs
        .iter()
        .map(|function| function.values.len() + function.params.len())
        .sum::<usize>()
        + program
            .layouts
            .iter()
            .map(|layout| 2 * layout.fields.len() + layout.types.len())
            .sum::<usize>()
        + program.globals.len()
}

/// Validate the domain consumed by memory using the verifier's operand
/// enumeration, including terminators and actual unplaced ABI parameters.
/// A valid arena entry alone is not a definition after DCE removed its producer.
fn operand_domain(program: &Program, function: &super::super::Func) -> (Option<Reason>, usize) {
    // One arena scan for actual ABI definitions, and one dense bitmap initialization.
    let mut work = function
        .values
        .len()
        .saturating_mul(2)
        .saturating_add(function.params.len());
    let mut definitions = vec![false; function.values.len()];
    let mut failure = None;
    match function.parameter_values() {
        Some(values) => {
            for id in values.into_iter().flatten() {
                definitions[id.0 as usize] = true;
            }
        }
        None => {
            failure = Some(Reason::InvalidControlFlow(format!(
                "{}: invalid ABI parameter definitions",
                function.name
            )));
        }
    }
    for (at, block) in function.blocks.iter().enumerate() {
        for &id in block.params.iter().chain(&block.ops) {
            work += 1;
            if let Some(defined) = definitions.get_mut(id.0 as usize) {
                *defined = true;
            } else {
                failure.get_or_insert_with(|| {
                    Reason::InvalidControlFlow(format!(
                        "{}: block {at} places missing definition %{}",
                        function.name, id.0
                    ))
                });
            }
        }
    }
    for (at, block) in function.blocks.iter().enumerate() {
        let check = |value: ValueId,
                     user: Option<ValueId>,
                     failure: &mut Option<Reason>,
                     work: &mut usize| {
            *work += 1;
            if definitions.get(value.0 as usize) != Some(&true) {
                failure.get_or_insert_with(|| {
                    let user = user.map_or_else(
                        || "terminator".to_owned(),
                        |id| format!("operation %{}", id.0),
                    );
                    Reason::InvalidControlFlow(format!(
                        "{}: block {at} {user} reads %{} without a placed or ABI definition",
                        function.name, value.0
                    ))
                });
            }
        };
        for &id in &block.ops {
            // Charge the placed program-operand check even when no raw table
            // index is present. Valid metadata checks allocate nothing.
            work += 1;
            let Some(op) = function.values.get(id.0 as usize) else {
                continue;
            };
            if let Some(problem) = verify::check_program_operand(program, function, id, &op.kind) {
                failure.get_or_insert_with(|| Reason::InvalidControlFlow(format!("{problem:?}")));
            }
            for operand in verify::operands(&op.kind) {
                check(operand, Some(id), &mut failure, &mut work);
            }
        }
        for operand in verify::terminator_operands(&block.terminator) {
            check(operand, None, &mut failure, &mut work);
        }
    }
    (failure, work)
}

impl<'p> FunctionIndex<'p> {
    fn of(program: &'p Program) -> Self {
        let cycles: Vec<_> = program.funcs.iter().map(cfg::cyclic_blocks).collect();
        let domains: Vec<_> = program
            .funcs
            .iter()
            .map(|function| operand_domain(program, function))
            .collect();
        let domain_failure = domains.iter().find_map(|(failure, _)| failure.clone());
        let invalid_input = domain_failure.is_some();
        let domain_work = domains.iter().map(|(_, work)| work).sum::<usize>();
        let cfg_failure = cycles
            .iter()
            .find_map(|cycle| cycle.as_ref().err())
            .map(|error| Reason::InvalidControlFlow(error.to_string()));
        let phase_failure = program.funcs.iter().find_map(|function| {
            function
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .find_map(|id| {
                    function.values.get(id.0 as usize).and_then(|op| {
                        matches!(op.kind, OpKind::Await { .. } | OpKind::Yield { .. }).then(|| {
                            Reason::UnsupportedPhase(format!(
                                "{}:%{}: await/yield must be transformed before memory analysis",
                                function.name, id.0
                            ))
                        })
                    })
                })
        });
        let unsupported_phase = phase_failure.is_some();
        let cfg_work = program
            .funcs
            .iter()
            .map(|function| {
                4 * function.blocks.len()
                    + function
                        .blocks
                        .iter()
                        .map(|block| {
                            2 * block.ops.len()
                                + 3 * block.terminator.successors().len()
                                + 3 * block
                                    .ops
                                    .iter()
                                    .filter(|id| {
                                        matches!(
                                            function.values.get(id.0 as usize).map(|op| &op.kind),
                                            Some(OpKind::Await {
                                                rejects_to: Some(_),
                                                ..
                                            })
                                        )
                                    })
                                    .count()
                        })
                        .sum::<usize>()
            })
            .sum::<usize>();
        let value_blocks = program
            .funcs
            .iter()
            .map(|function| {
                function
                    .blocks
                    .iter()
                    .enumerate()
                    .flat_map(|(at, block)| {
                        block
                            .ops
                            .iter()
                            .map(move |id| (*id, BlockId(u32::try_from(at).unwrap_or(u32::MAX))))
                    })
                    .collect()
            })
            .collect();
        Self {
            cycles,
            failure: cfg_failure.or(domain_failure).or(phase_failure),
            unsupported_phase,
            invalid_input,
            work: cfg_work
                .saturating_add(domain_work)
                .saturating_add(metadata_work(program)),
            value_blocks,
        }
    }
}

impl<'p> Builder<'p> {
    fn contents_failed(&self) -> bool {
        self.purpose == Purpose::Contents && self.graph.failure.is_some()
    }

    fn new(program: &'p Program, limits: Limits, purpose: Purpose) -> Self {
        Self::with_foreign_counts(
            program,
            limits,
            purpose,
            own::holds_foreign_counts(program).into(),
        )
    }

    fn with_foreign_counts(
        program: &'p Program,
        limits: Limits,
        purpose: Purpose,
        foreign_counts: ForeignCounts,
    ) -> Self {
        let index = FunctionIndex::of(program);
        let calls = CallGraph::of(program, purpose, foreign_counts.is_present());
        let operations = program
            .funcs
            .iter()
            .flat_map(|func| &func.blocks)
            .map(|block| block.ops.len() + block.params.len())
            .sum::<usize>();
        let layouts = program
            .layouts
            .iter()
            .enumerate()
            .flat_map(|(at, layout)| layout.types.iter().map(move |ty| (*ty, at)))
            .collect();
        let field_slots = slot_names(program);
        let expansion = limits.contexts_per_function.saturating_add(1);
        let input = operations.max(1).saturating_mul(expansion);
        let mut graph = Graph::new(
            input.saturating_mul(limits.work_per_operation),
            input.saturating_mul(limits.edges_per_operation),
        );
        let index_work = calls.work.saturating_add(index.work);
        graph.work = index_work;
        graph.failure = index.failure;
        if graph.work > graph.work_limit {
            graph.failure.get_or_insert(Reason::WorkBudget);
        }
        graph.alias_limit = limits.aliases_per_value;
        let globals = program.globals.iter().map(|_| graph.node()).collect();
        let parameters = parameters(program, &mut graph, &index.cycles);
        let stages = vec![("call-and-cfg-index".to_owned(), index_work)];
        let mut build = Self {
            program,
            limits,
            graph,
            contexts: Vec::new(),
            counts: vec![0; program.funcs.len()],
            fallback_contexts: vec![None; program.funcs.len()],
            pending: VecDeque::new(),
            by_name: calls.by_name,
            targets: calls.targets,
            layouts,
            field_slots,
            array_field_owners: None,
            array_element_family: None,
            fixed_array_arguments: None,
            fixed_array_call_exposures: BTreeMap::new(),
            field_loads: BTreeMap::new(),
            components: calls.components,
            recursive: calls.recursive,
            outcome_index: Some(calls.outcome_index),
            reenters: calls.reenters,
            globals,
            globals_opened: false,
            raised: None,
            foreign_counts,
            parameters,
            allocations: Vec::new(),
            roots: Vec::new(),
            outside_results: BTreeMap::new(),
            outside_inputs: BTreeMap::new(),
            #[cfg(test)]
            outside_entries: BTreeSet::new(),
            calls: Vec::new(),
            dispatch: dispatch::Dispatch::new(program.funcs.len()),
            operations,
            stages,
            cycles: index.cycles,
            value_blocks: index.value_blocks,
            summaries: Vec::new(),
            summary_used: vec![false; program.funcs.len()],
            context_membership_visits: 0,
            contexts_of: vec![Vec::new(); program.funcs.len()],
            unsupported_phase: index.unsupported_phase,
            invalid_input: index.invalid_input,
            block: None,
            immortal: None,
            purpose,
            array_presence: Presence::default(),
            collection_allocations: BTreeMap::new(),
            collection_instances: Vec::new(),
            contents_open: BTreeMap::new(),
            raw_escapes: BTreeSet::new(),
            raw_receivers: BTreeSet::new(),
            closure_instances: BTreeMap::new(),
        };
        build.summaries = build.parametric_summaries();
        build
    }

    fn parametric_summaries(&self) -> Vec<Option<Summary>> {
        self.program
            .funcs
            .iter()
            .enumerate()
            .map(|(at, function)| {
                if self.cycles[at].is_err() || self.unsupported_phase || self.invalid_input {
                    None
                } else {
                    Summary::of(function, |ty, index| self.field(ty, index))
                }
            })
            .collect()
    }

    fn context_values(&mut self, function: usize) -> BTreeMap<ValueId, Node> {
        let live: BTreeSet<_> = self.program.funcs[function]
            .blocks
            .iter()
            .flat_map(|block| block.params.iter().chain(&block.ops))
            .chain(self.parameters[function].iter().map(|(id, _)| id))
            .copied()
            .collect();
        let func = &self.program.funcs[function];
        live.into_iter()
            .filter(|id| (id.0 as usize) < func.values.len())
            .map(|id| (id, self.graph.value_node(&func.value(id).ty)))
            .collect()
    }

    fn context(&mut self, function: usize, parent: Option<usize>, call: Option<ValueId>) -> usize {
        if let Some(parent) = parent {
            for &ancestor in self.contexts[parent].ancestors.iter().rev() {
                if self.contexts[ancestor].function == function
                    && self.components[self.contexts[parent].function] == self.components[function]
                {
                    return ancestor;
                }
            }
            if self.contexts[parent].function == function {
                return parent;
            }
        }
        let fallback = self.counts[function] >= self.limits.contexts_per_function;
        if fallback && let Some(at) = self.fallback_contexts[function] {
            return at;
        }
        let name = &self.program.funcs[function].name;
        let self_repeats =
            fallback || self.recursive.contains(&function) || self.reenters[function];
        let call_repeats = match (parent, call) {
            (Some(parent), Some(call)) => {
                let owner = &self.contexts[parent];
                self.value_blocks[owner.function]
                    .get(&call)
                    .and_then(|block| {
                        self.cycles[owner.function]
                            .as_ref()
                            .ok()
                            .and_then(|cycle| cycle.is_cyclic(*block))
                    })
                    != Some(false)
            }
            // An opaque or host entry has no bound on simultaneous
            // invocations. A module's initialization activation is unique.
            _ => !name.ends_with("#init"),
        };
        let repeated = self_repeats
            || call_repeats
            || parent.is_some_and(|parent| self.contexts[parent].repeats.cumulative);
        let key = if fallback {
            format!("{name}:merged")
        } else if let (Some(parent), Some(call)) = (parent, call) {
            format!("{}/{}:%{}", self.contexts[parent].key, name, call.0)
        } else {
            format!("{name}:entry")
        };
        let mut ancestors = parent.map_or_else(Vec::new, |parent| {
            let mut ancestors = self.contexts[parent].ancestors.clone();
            ancestors.push(parent);
            ancestors
        });
        // A merged context has no caller-specific lifetime promise.
        if fallback {
            ancestors.clear();
        }
        let values = self.context_values(function);
        let result = self.graph.node();
        let at = self.contexts.len();
        self.contexts.push(Context {
            function,
            key,
            parent,
            call,
            ancestors,
            values,
            result,
            fallback,
            repeats: Repeats {
                cumulative: repeated,
                own: self_repeats,
                arrival: call_repeats,
            },
            effects: Effects::default(),
        });
        self.contexts_of[function].push(at);
        self.context_membership_visits += 1;
        self.graph.charge();
        self.counts[function] += 1;
        if fallback {
            self.fallback_contexts[function] = Some(at);
        }
        self.pending.push_back(at);
        if at == 0 {
            for (index, global) in self.program.globals.iter().enumerate() {
                if global.exported && global.ty.may_hold_a_reference() {
                    self.graph.replaceable(self.globals[index]);
                    if self.purpose == Purpose::Contents {
                        self.open_contents(self.globals[index], ContentsOpen::Export);
                    }
                    self.roots.push((
                        self.globals[index],
                        Exposure::Outside(format!("exported module slot {index}")),
                    ));
                }
            }
        }
        // Context merging unions every known caller's actual arguments.
        // A return is bounded by at most their longest common chain
        // (`merged_chains`).
        at
    }

    fn value(&self, context: usize, value: ValueId) -> Node {
        *self.contexts[context]
            .values
            .get(&value)
            .unwrap_or_else(|| {
                panic!(
                    "memory input {} missing %{value:?}: {:?}",
                    self.contexts[context].key,
                    self.program.funcs[self.contexts[context].function]
                        .value(value)
                        .kind
                )
            })
    }

    /// Placement reads each write's edges and its lifetime effects. Write
    /// labels are only used by the detached report.
    fn record_write(&mut self, context: usize, label: impl FnOnce() -> String) {
        if self.graph.records_payload_facts() {
            self.contexts[context].effects.writes.insert(label());
        }
    }

    fn object_label(&self, label: impl FnOnce() -> String) -> String {
        if self.graph.records_payload_facts() {
            label()
        } else {
            String::new()
        }
    }

    fn outside(&mut self, context: usize, value: Node, label: String) {
        self.roots.push((value, Exposure::Outside(label.clone())));
        let object = self.graph.object(
            ObjectInfo {
                label,
                site: None,
                context,
                instance: Instance::Summary,
                open: true,
            },
            value,
        );
        if self.purpose == Purpose::ArrayLayout {
            // The entry summary owns slots. The sentinel carries its outside
            // provenance along dataflow, independently of weak class unions.
            self.graph.insert(value, OUTSIDE);
            self.outside_inputs.insert(value, (object, None));
        }
        self.graph
            .payload(value, ValueFact::Unknown(Unknown::ExternalValue));
    }

    fn open_contents(&mut self, value: Node, route: ContentsOpen) {
        if self.graph.charge() {
            self.contents_open.entry(route).or_default().insert(value);
            self.graph.open(value);
        }
    }

    /// The class node a closure instance flows into at creation or entry.
    fn closure_instances(&mut self, ty: super::super::TypeId) -> Node {
        if let Some(&node) = self.closure_instances.get(&ty) {
            return node;
        }
        let node = self.graph.node();
        self.closure_instances.insert(ty, node);
        node
    }

    fn record_closure_instance(&mut self, ty: &HirType, value: Node) {
        if self.purpose == Purpose::Contents
            && let HirType::Managed(ManagedType::Object(ty)) = ty
            && super::super::has_a_closure_body(*ty)
        {
            let instances = self.closure_instances(*ty);
            self.graph.copy(value, instances);
        }
    }

    /// Seed a body that no modelled call reaches: an outside entry, or one
    /// entered only through an opaque protocol or host route. Its parameters
    /// come from outside, except a closure entry's receiver in the contents
    /// proof. A closure's entries run only on an environment of their own
    /// class, and every creation or outside arrival flows into its class
    /// node, so the receiver is one of those. What the
    /// entry then does to the environment's captures is modelled like any
    /// other body; an environment the graph received from outside keeps its
    /// captures unknown.
    fn seed_entry_parameters(&mut self, context: usize) {
        let index = self.contexts[context].function;
        let function = &self.program.funcs[index];
        // A signature has no invocation of its own. Its receiver may have
        // been narrowed to one closure class, but it supplies no environment
        // to that class. Calls with no body are handled as opaque at the call.
        if self.purpose == Purpose::Contents
            && (function.abstract_declaration || function.blocks.is_empty())
        {
            return;
        }
        let receiver = self.closure_receiver(index);
        for (id, slot) in self.parameters[index].clone() {
            if let Some(ty) = receiver
                && slot == 0
            {
                let instances = self.closure_instances(ty);
                let value = self.value(context, id);
                self.graph.copy(instances, value);
                continue;
            }
            self.seed_parameter(context, function, id, slot);
        }
    }

    /// The node a dispatched entry's parameter `slot` reads in place of the
    /// call's argument. A dispatched call reaches every closure entry in its
    /// slot, and an entry runs only on a receiver of its own class, so that
    /// receiver is one of the class's instances, not every receiver the
    /// slot's calls carry.
    pub(super) fn dispatched_receiver(&mut self, target: usize, slot: u32) -> Option<Node> {
        if slot != 0 {
            return None;
        }
        let ty = self.closure_receiver(target)?;
        Some(self.closure_instances(ty))
    }

    /// The closure class whose entry `function` is, for the contents proof.
    fn closure_receiver(&self, function: usize) -> Option<super::super::TypeId> {
        if self.purpose != Purpose::Contents {
            return None;
        }
        let body = &self.program.funcs[function];
        let receiver = body.params.first()?;
        let HirType::Managed(ManagedType::Object(ty)) = receiver.ty else {
            return None;
        };
        if !super::super::has_a_closure_body(ty) {
            return None;
        }
        let layout = &self.program.layouts[*self.layouts.get(&ty)?];
        layout
            .methods
            .values()
            .any(|method| *method == body.name)
            .then_some(ty)
    }

    fn seed_parameter(&mut self, context: usize, function: &'p Func, id: ValueId, slot: u32) {
        let value = self.value(context, id);
        if function.value(id).ty.may_hold_a_reference() {
            self.outside(
                context,
                value,
                format!("{}:parameter:{slot}", self.contexts[context].key),
            );
            self.record_closure_instance(&function.value(id).ty, value);
            if self.purpose == Purpose::ArrayLayout {
                self.outside_inputs
                    .get_mut(&value)
                    .expect("outside parameter")
                    .1 = Some(&function.value(id).ty);
            }
        } else {
            let fact = if self.purpose == Purpose::Contents {
                super::super::contents::scalar(function, function.value(id))
            } else {
                None
            };
            self.graph.payload(
                value,
                fact.unwrap_or(ValueFact::Unknown(Unknown::ExternalValue)),
            );
        }
    }

    fn allocation(
        &mut self,
        context: usize,
        id: ValueId,
        storage: Storage,
        repeated: bool,
    ) -> Object {
        let function = &self.program.funcs[self.contexts[context].function];
        let site = self.allocations.len();
        let recent_label = self.object_label(|| {
            format!(
                "{}:%{}:{storage:?}:recent",
                self.contexts[context].key, id.0
            )
        });
        let value = self.value(context, id);
        let object = self.graph.object(
            ObjectInfo {
                label: recent_label,
                site: Some(site),
                context,
                instance: Instance::Recent,
                open: false,
            },
            value,
        );
        // An allocation outside a block walk has no acyclic witness.
        let cyclic_block = match self.block {
            Some((_, false)) => None,
            Some((block, true)) => Some(block),
            None => Some(BlockId(u32::MAX)),
        };
        let older = repeated.then(|| {
            let label = self.object_label(|| {
                format!("{}:%{}:{storage:?}:older", self.contexts[context].key, id.0)
            });
            let older_value = self.graph.node();
            let older = self.graph.object(
                ObjectInfo {
                    label,
                    site: Some(site),
                    context,
                    instance: Instance::Summary,
                    open: false,
                },
                older_value,
            );
            self.graph.join_instances(object, older);
            // Until non-overlap is proved, uses can name either instance.
            self.graph.copy(older_value, value);
            older
        });
        self.allocations.push(Allocation {
            id: SiteId {
                function: function.name.clone(),
                value: id.0,
                storage,
            },
            context,
            object,
            older,
            repeated,
            cyclic_block,
            loop_nonoverlap: None,
            backing: false,
            fallback: self.contexts[context].fallback,
        });
        object
    }

    fn field(&self, ty: &HirType, index: u32) -> Option<Slot> {
        let HirType::Managed(ManagedType::Object(id)) = ty else {
            return None;
        };
        self.field_slots
            .get(*self.layouts.get(id)?)?
            .get(index as usize)
            .cloned()
    }

    fn array_field_owner(&self, layout: usize, field: usize) -> (usize, usize) {
        if let Some(owners) = &self.array_field_owners {
            return (owners[layout][field], field);
        }
        let owner = self.program.layouts[layout].fields[field]
            .declared_by
            .and_then(|ty| self.layouts.get(&ty).copied())
            .filter(|&owner| {
                self.field_slots[owner].get(field) == self.field_slots[layout].get(field)
            })
            .unwrap_or(layout);
        (owner, field)
    }

    fn load_field(&mut self, base: Node, ty: &HirType, field: u32, into: Node) -> bool {
        let HirType::Managed(ManagedType::Object(ty)) = ty else {
            return false;
        };
        let field = field as usize;
        let Some(&layout) = self.layouts.get(ty) else {
            return false;
        };
        let Some(slot) = self.field_slots[layout].get(field) else {
            return false;
        };
        self.graph.load(base, slot.clone(), into);
        if self.purpose == Purpose::ArrayLayout {
            self.field_loads
                .entry(into)
                .or_default()
                .push((layout, field));
        }
        true
    }

    /// Loads every arm's field of `object` into `into`. Outside array layout
    /// selection, an arm the layouts cannot resolve makes the read opaque.
    fn load_arms(
        &mut self,
        context: usize,
        id: ValueId,
        object: ValueId,
        arms: &[(TypeId, u32)],
        into: Node,
    ) {
        let base = self.value(context, object);
        let mut resolved = true;
        for &(ty, field) in arms {
            resolved &= self.load_field(
                base,
                &HirType::Managed(ManagedType::Object(ty)),
                field,
                into,
            );
        }
        if !resolved && self.purpose != Purpose::ArrayLayout {
            self.opaque(context, id, &[object], "unresolved field read");
        }
    }

    fn opaque(&mut self, context: usize, id: ValueId, args: &[ValueId], label: &str) {
        let origin = super::events::Origin { context, value: id };
        self.graph.unknown_events.entry(origin).or_insert_with(|| {
            Reason::UnsealedWriter(format!("{}:%{}: {label}", self.contexts[context].key, id.0))
        });
        let func = &self.program.funcs[self.contexts[context].function];
        let op = func.value(id);
        let fixed = match (self.fixed_array_arguments, &op.kind) {
            (
                Some(classify),
                OpKind::Call {
                    callee,
                    args: operands,
                    ..
                },
            ) if operands == args => classify(func, callee, args),
            _ => Vec::new(),
        };
        let mut exposures = (!fixed.is_empty()).then(Vec::new);
        if matches!(op.kind, OpKind::Call { .. }) {
            if op.ty.is_counted() {
                self.allocation(context, id, Storage::CallResult, true);
            }
            self.backing(context, id, None);
        }
        self.contexts[context].effects.unknown = true;
        self.contexts[context].effects.length = true;
        self.contexts[context].effects.reentrant = true;
        for (index, &arg) in args.iter().enumerate() {
            let outer = self.value(context, arg);
            let value = if fixed.contains(&index)
                && let HirType::Managed(ManagedType::Array(element)) = &func.value(arg).ty
            {
                if !element.may_hold_a_reference() {
                    continue;
                }
                // Java can retain and replace these references. Track both
                // effects on the slots while the outer length stays fixed.
                let contents = self.graph.node();
                let writer = self.graph.node();
                self.graph.replaceable(writer);
                self.graph.store(outer, Slot::Elements, writer);
                self.graph.load(outer, Slot::Elements, contents);
                contents
            } else {
                outer
            };
            if let Some(exposures) = &mut exposures {
                exposures.push(value);
            }
            if self.purpose == Purpose::Contents {
                self.open_contents(value, ContentsOpen::Opaque);
            } else {
                self.graph.open(value);
            }
            self.roots.push((
                value,
                Exposure::Outside(format!(
                    "{label} at {}:%{}",
                    self.contexts[context].key, id.0
                )),
            ));
        }
        if let Some(exposures) = exposures {
            self.fixed_array_call_exposures.insert(origin, exposures);
        }
        if !self.globals_opened {
            self.globals_opened = true;
            for (index, global) in self.globals.iter().copied().enumerate() {
                self.graph.replaceable(global);
                self.roots.push((
                    global,
                    Exposure::Outside(format!("opaque module-slot writer {index}")),
                ));
            }
        }
        let value = self.value(context, id);
        if op.ty.may_hold_a_reference() {
            self.outside(
                context,
                value,
                format!("{}:%{}:outside", self.contexts[context].key, id.0),
            );
            self.record_closure_instance(&op.ty, value);
        } else {
            self.graph
                .payload(value, ValueFact::Unknown(Unknown::ExternalValue));
        }
    }

    fn body(&mut self, context: usize) {
        let function_index = self.contexts[context].function;
        let function = &self.program.funcs[function_index];
        // The detached entry row follows the same unavailable-body authority
        // as calls. No body is not a proof that the function has no effects.
        if function.abstract_declaration || function.blocks.is_empty() {
            self.contexts[context].effects = Effects {
                length: true,
                suspension: true,
                reentrant: true,
                unknown: true,
                ..Effects::default()
            };
            return;
        }
        if self.cycles[function_index].is_err() && !self.invalid_input {
            return;
        }
        if self.invalid_input {
            self.contexts[context].effects = Effects {
                length: true,
                suspension: true,
                reentrant: true,
                unknown: true,
                ..Effects::default()
            };
        }
        // Unsupported pre-suspend input still gets a complete placed-site
        // inventory. No liveness/alias/lifetime fact from that phase publishes
        // a proof; ordinary preparation observes only transformed input.
        let blocks = if self.unsupported_phase || self.invalid_input {
            (0..function.blocks.len())
                .map(|at| BlockId(u32::try_from(at).unwrap_or(u32::MAX)))
                .collect()
        } else {
            verify::reverse_postorder(function)
        };
        for block_id in blocks {
            if self.contents_failed() {
                return;
            }
            let cyclic = self.cycles[function_index]
                .as_ref()
                .ok()
                .and_then(|cycle| cycle.is_cyclic(block_id))
                != Some(false);
            self.block = Some((block_id, cyclic));
            let repeated = self.contexts[context].repeats.cumulative || cyclic;
            for &id in &function.blocks[block_id.0 as usize].ops {
                // The placement report still inventories after exhaustion so
                // every site has a Heap row. Contents publishes no partial
                // projection and has no site inventory to complete.
                if function.values.get(id.0 as usize).is_some() {
                    self.graph.charge();
                    if self.contents_failed() {
                        return;
                    }
                    self.operation(context, id, repeated);
                }
            }
            if self.contents_failed() {
                return;
            }
            if self.invalid_input {
                continue;
            }
            let block = &function.blocks[block_id.0 as usize];
            match &block.terminator {
                Terminator::Return(Some(id)) => {
                    let value = self.value(context, *id);
                    if self.purpose == Purpose::Contents && self.graph.charge() {
                        self.raw_escapes.insert(value);
                    }
                    self.graph.copy(value, self.contexts[context].result);
                    self.roots.push((value, Exposure::Returned(context)));
                }
                Terminator::Jump { target, args } => {
                    self.edge(context, block_id, "jump", *target, args);
                }
                Terminator::Branch {
                    then_target,
                    then_args,
                    else_target,
                    else_args,
                    ..
                } => {
                    self.edge(context, block_id, "then", *then_target, then_args);
                    self.edge(context, block_id, "else", *else_target, else_args);
                }
                _ => {}
            }
        }
    }

    fn edge(
        &mut self,
        context: usize,
        from: BlockId,
        edge: &'static str,
        target: BlockId,
        args: &[ValueId],
    ) {
        let function = &self.program.funcs[self.contexts[context].function];
        if !self.graph.charge_many(args.len().saturating_add(1)) {
            return;
        }
        let mut problems = Vec::new();
        if !verify::check_edge_arguments(function, from, edge, target, args, &mut problems) {
            self.graph
                .failure
                .get_or_insert_with(|| Reason::InvalidControlFlow(format!("{problems:?}")));
            return;
        }
        for (&arg, &parameter) in args.iter().zip(&function.blocks[target.0 as usize].params) {
            let values = &self.contexts[context].values;
            let Some((&argument, &parameter)) = values.get(&arg).zip(values.get(&parameter)) else {
                self.graph.failure.get_or_insert_with(|| {
                    Reason::InvalidControlFlow(format!(
                        "{}: block {} {edge} edge to {} uses an unplaced definition",
                        function.name, from.0, target.0
                    ))
                });
                return;
            };
            self.graph.copy(argument, parameter);
        }
    }

    #[allow(clippy::too_many_lines)]
    fn operation(&mut self, context: usize, id: ValueId, repeated: bool) {
        self.graph.event = Some(super::events::Origin { context, value: id });
        let function = &self.program.funcs[self.contexts[context].function];
        let op = function.value(id);
        let into = self.value(context, id);
        if self.invalid_input {
            match &op.kind {
                // These existing allocation arms need no operand values.
                OpKind::ObjectNew { .. }
                | OpKind::ArrayNew { .. }
                | OpKind::NativeMalloc { .. }
                | OpKind::Binary {
                    op: BinOp::Concat, ..
                }
                | OpKind::ConcatParts(_) => {}
                OpKind::Call { .. } => {
                    self.opaque(context, id, &[], "invalid input domain");
                    return;
                }
                _ => return,
            }
        }
        if self.purpose == Purpose::Contents {
            // A view can acquire an unknown alias from a weak slot or a
            // dispatch summary. It creates no instance of its class.
            if matches!(op.kind, OpKind::ObjectNew { .. } | OpKind::ClosureStatic) {
                self.record_closure_instance(&op.ty, into);
            }
            self.record_raw_uses(context, id);
            if self.contents_failed() {
                return;
            }
        }
        let known = |tags| ValueFact::Known {
            tags,
            numbers: facts::Facts::BOTTOM,
        };
        match &op.kind {
            OpKind::ObjectNew { .. } | OpKind::ArrayNew { .. } => {
                let storage = if matches!(op.kind, OpKind::ObjectNew { .. }) {
                    Storage::Object
                } else {
                    Storage::Array
                };
                self.allocation(context, id, storage, repeated);
                let tags = super::super::tags::of_prepared(self.program, &op.ty)
                    .and_then(Tags::from_runtime)
                    .unwrap_or(Tags::REFERENCE);
                // Whether the collector may walk it is `roots`', once homes
                // are known: only a heap object with a cyclic descriptor.
                self.graph.payload(into, known(tags));
            }
            OpKind::NativeMalloc { .. } => {
                self.allocation(context, id, Storage::Native, repeated);
            }
            OpKind::Binary {
                op: BinOp::Concat, ..
            }
            | OpKind::ConcatParts(_) => {
                self.allocation(context, id, Storage::String, repeated);
                self.graph.payload(into, known(Tags::STRING));
            }
            OpKind::Binary {
                op: binary,
                lhs,
                rhs,
            } => {
                // HIR operators are resolved primitive operations. Any
                // toString/valueOf/Symbol.toPrimitive work is a preceding
                // call edge; equality itself invokes no user code.
                let comparison = matches!(
                    binary,
                    BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
                );
                let scalar = !function.value(*lhs).ty.may_hold_a_reference()
                    && !function.value(*rhs).ty.may_hold_a_reference();
                let strings = matches!(
                    function.value(*lhs).ty,
                    HirType::Managed(ManagedType::String)
                ) && matches!(
                    function.value(*rhs).ty,
                    HirType::Managed(ManagedType::String)
                );
                if matches!(binary, BinOp::Eq | BinOp::Ne) || (comparison && (scalar || strings)) {
                    self.graph.payload(into, known(Tags::BOOLEAN));
                } else if scalar {
                    let fact = if op.ty == HirType::BigInt {
                        known(Tags::BIGINT)
                    } else if self.purpose == Purpose::Contents {
                        super::super::contents::scalar(function, op)
                            .unwrap_or(ValueFact::Unknown(Unknown::NotAnalysed))
                    } else {
                        ValueFact::number(facts::Facts::TOP)
                    };
                    self.graph.payload(into, fact);
                } else {
                    self.opaque(
                        context,
                        id,
                        &[*lhs, *rhs],
                        "unresolved primitive conversion",
                    );
                }
            }
            OpKind::Param(_) | OpKind::BlockParam(_) => {}
            OpKind::ConstInt(_)
                if self.purpose == Purpose::Contents && !op.ty.may_hold_a_reference() =>
            {
                if let Some(fact) = super::super::contents::scalar(function, op) {
                    self.graph.payload(into, fact);
                }
            }
            OpKind::ConstInt(n) if op.ty != HirType::BigInt => {
                #[allow(clippy::cast_precision_loss)]
                let number = if n.unsigned_abs() <= 9_007_199_254_740_991 {
                    facts::Facts::constant(*n as f64)
                } else {
                    facts::Facts::TOP
                };
                self.graph.payload(into, ValueFact::number(number));
            }
            OpKind::ConstFloat(_) if self.purpose == Purpose::Contents => {
                if let Some(fact) = super::super::contents::scalar(function, op) {
                    self.graph.payload(into, fact);
                }
            }
            OpKind::ConstFloat(n) => self
                .graph
                .payload(into, ValueFact::number(facts::Facts::constant(*n))),
            OpKind::ConstBool(_) => self.graph.payload(into, known(Tags::BOOLEAN)),
            OpKind::ConstInt(_) => self.graph.payload(into, known(Tags::BIGINT)),
            OpKind::ConstNull => self.graph.payload(into, known(Tags::NULL)),
            OpKind::ConstUndefined => self.graph.payload(into, ValueFact::undefined()),
            OpKind::ConstString(_)
            | OpKind::RefusedString
            | OpKind::ConstTemplate { .. }
            | OpKind::ClosureStatic => {
                if let Some(immortal) = self.immortal {
                    self.graph.insert(into, immortal);
                } else {
                    let immortal = self.graph.object(
                        ObjectInfo {
                            label: "immortal".to_owned(),
                            site: None,
                            context,
                            instance: Instance::Summary,
                            open: false,
                        },
                        into,
                    );
                    self.graph.sentinel(immortal);
                    self.immortal = Some(immortal);
                }
                let tags = match op.kind {
                    OpKind::ClosureStatic => Tags::FUNCTION,
                    OpKind::ConstTemplate { .. } => Tags::OBJECT,
                    _ => Tags::STRING,
                };
                self.graph.payload(into, known(tags));
            }
            // An unerasure to a double yields a number whatever the erased
            // value held: a checked one refuses the rest, an unchecked one
            // follows a tag test. Erasing a double also fixes the tag even
            // when the graph has lost precision about the operand.
            OpKind::Unerase { value, .. }
                if self.purpose == Purpose::Contents && op.ty == HirType::NUMBER =>
            {
                self.graph.number_view(self.value(context, *value), into);
            }
            // A claim's erasure stores the read itself: an unproved claim
            // gives it the tagged payload as it is (`hir::claims`), so the
            // writer stores what the read holds, not the view's number.
            OpKind::Erase { value, .. }
                if self.purpose == Purpose::Contents
                    && op.ty == HirType::Erased
                    && super::super::claims::claimed_read(function, *value).is_some() =>
            {
                let read = super::super::claims::claimed_read(function, *value).unwrap_or(*value);
                self.graph.copy(self.value(context, read), into);
            }
            OpKind::Erase { value, .. }
                if self.purpose == Purpose::Contents
                    && function.value(*value).ty == HirType::NUMBER =>
            {
                self.graph.number_view(self.value(context, *value), into);
            }
            OpKind::Erase { value, .. }
            | OpKind::Unerase { value, .. }
            | OpKind::FieldView { value, .. }
            | OpKind::NativeStringView { string: value }
            | OpKind::OptionalPayload(value) => self.graph.copy(self.value(context, *value), into),
            OpKind::Convert(value)
                if op.ty.may_hold_a_reference()
                    && function.value(*value).ty.may_hold_a_reference() =>
            {
                self.graph.copy(self.value(context, *value), into);
            }
            OpKind::Convert(value)
                if self.purpose == Purpose::Contents
                    && super::super::contents::scalar(function, op).is_none() =>
            {
                self.graph.copy(self.value(context, *value), into);
            }
            OpKind::Optional { payload, .. } => {
                self.graph.copy(self.value(context, *payload), into);
                self.graph.payload(into, ValueFact::undefined());
            }
            OpKind::GlobalGet(global) => self.graph.copy(self.globals[*global as usize], into),
            OpKind::GlobalSet { global, value } => {
                self.graph
                    .copy(self.value(context, *value), self.globals[*global as usize]);
                self.roots.push((
                    self.value(context, *value),
                    Exposure::Outside(format!("module slot {global}")),
                ));
                self.record_write(context, || format!("global:{global}"));
            }
            OpKind::FieldGet { object, field } => {
                if self.purpose == Purpose::Contents
                    && !op.ty.may_hold_a_reference()
                    && let Some(fact) = super::super::contents::scalar(function, op)
                {
                    self.graph.payload(into, fact);
                } else if !self.load_field(
                    self.value(context, *object),
                    &function.value(*object).ty,
                    *field,
                    into,
                ) {
                    self.opaque(context, id, &[*object], "unresolved field read");
                }
            }
            OpKind::FieldSet {
                object,
                field,
                value,
            } => {
                if let Some(slot) = self.field(&function.value(*object).ty, *field) {
                    if self.purpose == Purpose::Contents
                        && function.value(*value).ty == HirType::Erased
                    {
                        // Erased fields may expose aliases beyond the modeled array and Map slot flows.
                        self.open_contents(self.value(context, *value), ContentsOpen::ErasedField);
                    }
                    self.record_write(context, || format!("{slot:?}"));
                    self.graph.store(
                        self.value(context, *object),
                        slot,
                        self.value(context, *value),
                    );
                } else {
                    self.opaque(context, id, &[*object, *value], "unresolved field write");
                }
            }
            // A union's field read or write over several layouts is each
            // arm's own field access through the same erased value. Array
            // layout selection only gathers the loads it can resolve.
            OpKind::SharedFieldGet { value, arms, field } => {
                let arms: Vec<_> = arms.iter().map(|ty| (*ty, *field)).collect();
                self.load_arms(context, id, *value, &arms, into);
            }
            OpKind::OpenFieldGet { object, arms } => {
                let arms: Vec<_> = arms.iter().map(|arm| (arm.ty, arm.field)).collect();
                self.load_arms(context, id, *object, &arms, into);
            }
            OpKind::OpenFieldSet {
                object,
                arms,
                value,
            } => {
                let slots: Vec<_> = arms
                    .iter()
                    .map(|arm| {
                        self.field(&HirType::Managed(ManagedType::Object(arm.ty)), arm.field)
                    })
                    .collect();
                if self.purpose != Purpose::ArrayLayout && slots.iter().any(Option::is_none) {
                    self.opaque(context, id, &[*object, *value], "unresolved field write");
                } else {
                    if self.purpose == Purpose::Contents
                        && function.value(*value).ty == HirType::Erased
                    {
                        self.open_contents(self.value(context, *value), ContentsOpen::ErasedField);
                    }
                    for slot in slots.into_iter().flatten() {
                        self.record_write(context, || format!("{slot:?}"));
                        self.graph.store(
                            self.value(context, *object),
                            slot,
                            self.value(context, *value),
                        );
                    }
                }
            }
            OpKind::ArrayGet { array, .. } => {
                if self.purpose == Purpose::Contents
                    && !op.ty.may_hold_a_reference()
                    && let Some(fact) = super::super::contents::scalar(function, op)
                {
                    self.graph.payload(into, fact);
                } else {
                    self.graph
                        .load(self.value(context, *array), Slot::Elements, into);
                    // This is the absence alternative, separate from an
                    // undefined payload actually stored by a writer.
                    if !self
                        .array_presence
                        .holds(self.contexts[context].function, id)
                    {
                        self.graph.payload(into, ValueFact::undefined());
                    }
                }
            }
            OpKind::ArraySet { array, value, .. } => {
                self.graph.store(
                    self.value(context, *array),
                    Slot::Elements,
                    self.value(context, *value),
                );
                self.record_write(context, || "elements".to_owned());
                self.contexts[context].effects.length |=
                    super::super::array_write_may_grow(function, *array);
            }
            OpKind::Call { callee, args, .. } => self.call(context, id, callee, args, repeated),
            OpKind::Suspend { frame, resume, .. } if self.purpose == Purpose::ArrayLayout => {
                self.call(
                    context,
                    id,
                    &Callee::Direct(resume.clone()),
                    &[*frame],
                    repeated,
                );
            }
            OpKind::PromiseSubscribe { reaction, slot, .. }
                if self.purpose == Purpose::ArrayLayout
                    && let Some(target) =
                        self.reaction_target(&function.value(*reaction).ty, *slot) =>
            {
                self.call(
                    context,
                    id,
                    &Callee::Direct(target.to_owned()),
                    &[*reaction],
                    repeated,
                );
            }
            OpKind::Suspend { promise, frame, .. } => {
                self.contexts[context].effects.suspension = true;
                let held: Vec<ValueId> = promise.iter().copied().chain([*frame]).collect();
                self.opaque(context, id, &held, "suspended continuation");
            }
            OpKind::PromiseSubscribe {
                promise, reaction, ..
            } => {
                self.contexts[context].effects.suspension = true;
                self.opaque(
                    context,
                    id,
                    &[*promise, *reaction],
                    "promise reaction/thenable",
                );
            }
            OpKind::Unary {
                op: UnOp::Truthy,
                operand,
            } if self.purpose != Purpose::ArrayLayout
                && function.value(*operand).ty.may_hold_a_reference()
                && op.ty == HirType::Bool =>
            {
                // Truthiness only inspects the value (nts_runtime.h:984).
                self.graph.payload(into, known(Tags::BOOLEAN));
            }
            OpKind::Retain(_)
            | OpKind::Release(_)
            | OpKind::CellReady { .. }
            | OpKind::Length(_)
            | OpKind::KeyIndex { .. }
            | OpKind::StringUnitAt { .. }
            | OpKind::StringFragment { .. }
            | OpKind::InstanceOf { .. }
            | OpKind::TagOf { .. }
            | OpKind::OptionalDefined(_) => {
                let fact = if self.purpose == Purpose::Contents {
                    super::super::contents::scalar(function, op)
                } else {
                    None
                };
                self.graph.payload(
                    into,
                    fact.unwrap_or(ValueFact::Unknown(Unknown::NotAnalysed)),
                );
            }
            // Implicit calls must already be explicit HIR calls. Any operation
            // not covered here that can touch references is an opaque effect,
            // including a future implicit-call representation we do not know.
            _ => {
                let args: Vec<_> = verify::operands(&op.kind)
                    .into_iter()
                    .filter(|arg| function.value(*arg).ty.may_hold_a_reference())
                    .collect();
                if op.ty.may_hold_a_reference() || !args.is_empty() {
                    self.opaque(context, id, &args, "unsupported reference operation");
                } else if self.purpose == Purpose::Contents
                    && let Some(fact) = super::super::contents::scalar(function, op)
                {
                    self.graph.payload(into, fact);
                } else {
                    self.graph
                        .payload(into, ValueFact::Unknown(Unknown::NotAnalysed));
                }
            }
        }
        self.graph.event = None;
    }

    fn call(
        &mut self,
        context: usize,
        id: ValueId,
        callee: &Callee,
        args: &[ValueId],
        repeated: bool,
    ) {
        if let Callee::Virtual { slot, .. } | Callee::Closure { slot } = callee {
            let known = self
                .targets
                .get(*slot)
                .is_some_and(|targets| !targets.is_empty());
            // Once facts are invalidated, body inventory still runs, but a
            // known dispatch cannot keep expanding.
            if known && self.graph.failure.is_some() {
                return;
            }
            if !known || self.targets.unfinished(*slot) {
                self.opaque(context, id, args, "unresolved call target");
            }
            if known {
                self.dispatch_call(context, id, *slot, args);
            }
            return;
        }
        let target = match callee {
            Callee::Direct(name) => self.by_name.get(name.as_str()).copied(),
            Callee::External(name) => {
                self.helper(context, id, name, args, repeated);
                return;
            }
            Callee::Native(_) | Callee::Virtual { .. } | Callee::Closure { .. } => None,
        };
        let Some(target) = target else {
            self.opaque(context, id, args, "unresolved call target");
            return;
        };
        if self.graph.failure.is_some() || !self.graph.charge() {
            return;
        }
        let body = &self.program.funcs[target];
        if body.blocks.is_empty() || body.abstract_declaration {
            self.opaque(context, id, args, "call body unavailable");
            return;
        }
        if let Some(summary) = self.summaries[target].clone()
            && summary
                .parameters
                .iter()
                .all(|slot| args.get(*slot as usize).is_some())
        {
            self.summary_used[target] = true;
            self.apply_summary(context, id, args, &summary);
            return;
        }
        let child = self.context(target, Some(context), Some(id));
        self.link_call(context, id, args, child, false);
    }

    fn reaction_target(&self, ty: &HirType, slot: u32) -> Option<&str> {
        let HirType::Managed(ManagedType::Object(ty)) = ty else {
            return None;
        };
        let layout = self.layouts.get(ty)?;
        self.program.layouts[*layout]
            .methods
            .get(&slot)
            .map(String::as_str)
    }

    /// Raw helpers have a stricter ABI contract than the payload proof.
    /// Record the actual consumers during graph construction and resolve
    /// their aliases only after all arrivals have reached the graph.
    fn record_raw_uses(&mut self, context: usize, id: ValueId) {
        let function_index = self.contexts[context].function;
        let function = &self.program.funcs[function_index];
        let op = function.value(id);
        if matches!(
            op.kind,
            OpKind::Retain(_) | OpKind::Release(_) | OpKind::Length(_)
        ) {
            return;
        }
        if let Some(source) = super::super::carried_source(&op.kind) {
            let source_type = &function.value(source).ty;
            if source_type != &op.ty
                && tables::Collection::of(source_type).is_some()
                && self.graph.charge()
            {
                self.raw_escapes.insert(self.value(context, source));
            }
            return;
        }
        // A capture into a closure's environment is a modelled store: only
        // the closure's own body reads the field back, through a field load
        // whose aliases the graph resolves and whose uses are checked here
        // like any other. An environment that reaches code the graph cannot
        // see is opened, and opening walks its fields, so the collection's
        // contents become an open writer set and keep it tagged.
        if let OpKind::FieldSet { object, .. } = op.kind
            && matches!(
                &function.value(object).ty,
                HirType::Managed(ManagedType::Object(ty)) if super::super::has_a_closure_body(*ty)
            )
        {
            return;
        }
        // A key cache write does not affect the column ABI. The erased
        // receiver of nts_table_membership has no collection slot role. A
        // bulk copy of the raw column needs a destination that takes doubles,
        // and a probe of a raw key column a key that is a number.
        let receiver = match &op.kind {
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if tables::slot_role(name).is_some_and(|role| {
                let collection = args
                    .first()
                    .and_then(|&table| tables::Collection::of(&function.value(table).ty));
                match role {
                    tables::SlotRole::Allocate | tables::SlotRole::Copy => false,
                    tables::SlotRole::IntoArray(slot)
                        if collection.is_some_and(|table| table.copies_raw_column(slot)) =>
                    {
                        tables::accepts_raw_column(function, args)
                    }
                    tables::SlotRole::Observe if collection == Some(tables::Collection::Set) => {
                        tables::accepts_raw_probe(function, name, args)
                    }
                    _ => true,
                }
            }) =>
            {
                args.first().copied()
            }
            _ => None,
        };
        let arguments = match &op.kind {
            OpKind::Call { args, .. } => args.len(),
            _ => 0,
        };
        if !self.graph.charge_many(arguments.saturating_add(1)) {
            return;
        }
        if let Some(receiver) = receiver {
            self.raw_receivers.insert((function_index, receiver));
        }
        for (index, operand) in verify::operands(&op.kind).into_iter().enumerate() {
            if index == 0 && Some(operand) == receiver {
                continue;
            }
            if function.value(operand).ty.may_hold_a_reference() && self.graph.charge() {
                self.raw_escapes.insert(self.value(context, operand));
            }
        }
    }

    fn collection_helper(
        &mut self,
        context: usize,
        id: ValueId,
        name: &str,
        args: &[ValueId],
        repeated: bool,
    ) -> bool {
        use tables::SlotRole;
        let Some(role) = tables::slot_role(name) else {
            return false;
        };
        let function_index = self.contexts[context].function;
        let func = &self.program.funcs[function_index];
        let into = self.value(context, id);
        let receiver = args.first().map(|&id| self.value(context, id));
        match role {
            SlotRole::Allocate | SlotRole::Copy => {
                let object = self.allocation(context, id, Storage::CallResult, repeated);
                self.collection_instances.push(object);
                if let Some(older) = self
                    .allocations
                    .last()
                    .and_then(|allocation| allocation.older)
                {
                    self.collection_instances.push(older);
                }
                self.collection_allocations
                    .insert((function_index, id), &func.value(id).ty);
                self.graph.payload(
                    into,
                    ValueFact::Known {
                        tags: Tags::OBJECT,
                        numbers: facts::Facts::BOTTOM,
                    },
                );
                if role == SlotRole::Copy {
                    let Some(source) = receiver else {
                        self.open_contents(into, ContentsOpen::Opaque);
                        return true;
                    };
                    for slot in [Slot::Keys, Slot::Values] {
                        let copy = self.graph.node();
                        self.graph.load(source, slot.clone(), copy);
                        self.graph.store(into, slot, copy);
                    }
                }
            }
            SlotRole::Write { key, value }
                if let Some(receiver) = receiver
                    && key.is_none_or(|key| args.get(key).is_some())
                    && value.is_none_or(|value| args.get(value).is_some()) =>
            {
                let key =
                    self.table_written_key(context, key.and_then(|key| args.get(key).copied()));
                self.graph.store(receiver, Slot::Keys, key);
                if let Some(&value) = value.and_then(|value| args.get(value)) {
                    self.graph
                        .store(receiver, Slot::Values, self.value(context, value));
                }
                // set() and add() can also supply the receiver to a chain.
                if func.value(id).ty.may_hold_a_reference() {
                    self.graph.copy(receiver, into);
                }
            }
            SlotRole::Read { slot, optional } if let Some(receiver) = receiver => {
                self.graph.load(receiver, collection_slot(slot), into);
                if optional {
                    self.graph.payload(into, ValueFact::undefined());
                }
            }
            SlotRole::IntoArray(slot) if let [source, target] = args => {
                self.transfer_array_contents(
                    self.value(context, *source),
                    collection_slot(slot),
                    self.value(context, *target),
                );
            }
            SlotRole::Observe if receiver.is_some() => {
                if let Some(fact) = super::super::contents::scalar(func, func.value(id)) {
                    self.graph.payload(into, fact);
                }
            }
            _ => self.opaque(context, id, args, "collection helper arity"),
        }
        true
    }

    fn table_written_key(&mut self, context: usize, operand: Option<ValueId>) -> Node {
        if let Some(operand) = operand {
            return self.value(context, operand);
        }
        // A paired substring set can create a string key from the source's
        // borrowed units. Its key column receives that generated value.
        let key = self.graph.node();
        self.graph.payload(
            key,
            ValueFact::Known {
                tags: Tags::STRING,
                numbers: facts::Facts::BOTTOM,
            },
        );
        key
    }

    fn apply_summary(&mut self, context: usize, id: ValueId, args: &[ValueId], summary: &Summary) {
        let args: Vec<_> = args.iter().map(|arg| self.value(context, *arg)).collect();
        let into = self.value(context, id);
        let erased_seeds = self
            .outcome_index
            .as_mut()
            .map(|index| &mut index.erased_summary_seeds);
        summary.instantiate(&mut self.graph, &args, into, erased_seeds);
        if self.graph.records_payload_facts() {
            self.contexts[context]
                .effects
                .writes
                .extend(summary.writes.iter().cloned());
        }
    }

    #[allow(clippy::too_many_lines)]
    fn helper(
        &mut self,
        context: usize,
        id: ValueId,
        name: &str,
        args: &[ValueId],
        repeated: bool,
    ) {
        use regions::Helper;
        let into = self.value(context, id);
        let op = self.program.funcs[self.contexts[context].function].value(id);
        let argument = |slot: usize| args.get(slot).copied();
        let effect = runtime::memory_effect(name);
        if self.foreign_counts.is_present()
            && effect.is_some_and(runtime::MemoryEffect::may_call_host_key_methods)
        {
            self.opaque(context, id, args, "host table key lookup");
            return;
        }
        match (effect, args) {
            (Some(runtime::MemoryEffect::Raise), [payload]) => {
                let raised = self.raised();
                let payload = self.value(context, *payload);
                self.graph.store(raised, Slot::Raised, payload);
                // An ancestor may take the payload after this activation
                // unwinds. The pending slot can carry it beyond any one caller.
                self.roots
                    .push((payload, Exposure::Outside("pending exception".to_owned())));
                self.record_write(context, || "runtime:raised".to_owned());
                return;
            }
            (Some(runtime::MemoryEffect::TakeRaise), []) => {
                let raised = self.raised();
                self.graph.load(raised, Slot::Raised, into);
                let empty = self.graph.node();
                self.graph.payload(empty, ValueFact::undefined());
                self.graph.store(raised, Slot::Raised, empty);
                self.record_write(context, || "runtime:raised".to_owned());
                // Native code can produce a payload without a placed raise.
                // That opens the result's provenance, not any storage.
                self.outside(
                    context,
                    into,
                    format!("{}:%{}:exception", self.contexts[context].key, id.0),
                );
                return;
            }
            (Some(runtime::MemoryEffect::SortWriteback), [target, snapshot, order]) => {
                self.sort_writeback(context, id, *target, *snapshot, *order);
                return;
            }
            _ => {}
        }
        if self.purpose == Purpose::MemoryReport
            && ArrayResultModel::of(name).is_some_and(|model| model.fresh_in_all_purposes)
            && self.array_helper(context, id, name, args, repeated)
        {
            return;
        }
        if self.purpose == Purpose::ArrayLayout
            && (self.array_helper(context, id, name, args, repeated)
                || self.promise_helper(context, id, name, args, repeated)
                || self.table_array_contents(context, name, args))
        {
            return;
        }
        if self.purpose == Purpose::Contents
            && (self.collection_helper(context, id, name, args, repeated)
                || self.array_helper(context, id, name, args, repeated)
                || self.promise_helper(context, id, name, args, repeated))
        {
            return;
        }
        if self.purpose == Purpose::MemoryReport {
            match regions::presence_access(name, args.len(), &op.ty) {
                Some(regions::PresenceAccess::Write) => {
                    self.record_write(context, || "presence bits".to_owned());
                    return;
                }
                Some(regions::PresenceAccess::Read) => {
                    self.graph.payload(
                        into,
                        ValueFact::Known {
                            tags: Tags::BOOLEAN,
                            numbers: facts::Facts::BOTTOM,
                        },
                    );
                    return;
                }
                None => {}
            }
        }
        let table_use = tables::column_use(name);
        let table_access = table_use.map(|use_| use_.access);
        let projection = if let Some(tables::ColumnUse {
            column,
            access: tables::ColumnAccess::Read { .. },
        }) = table_use
        {
            Some(match column {
                CollectionSlot::Key => Slot::Keys,
                CollectionSlot::Value => Slot::Values,
            })
        } else {
            match name {
                "nts_map_key_at" => Some(Slot::Keys),
                "nts_array_element" => Some(Slot::Elements),
                _ => matches!(
                    array_helpers::operation(name),
                    Some((ArrayOp::At | ArrayOp::Pop | ArrayOp::Shift, slots))
                        if slots != Slots::Foreign
                )
                .then_some(Slot::Elements),
            }
        };
        if let (Some(slot), Some(base)) = (projection, argument(0)) {
            self.graph.load(self.value(context, base), slot, into);
            // The raw cursor only reads live f64 slots. Keep the tagged
            // accessor's conservative absence fact, as well as get's miss.
            if !matches!(
                table_access,
                Some(tables::ColumnAccess::Read { optional: false })
            ) || op.ty == HirType::Erased
            {
                self.graph.payload(into, ValueFact::undefined());
            }
            if name.contains("pop") || name.contains("shift") {
                self.contexts[context].effects.length = true;
            }
            return;
        }
        let helper = regions::helper(
            name,
            self.program.entry_unwind,
            self.foreign_counts.is_present(),
        );
        match helper {
            // A detach answers its argument or a heap copy of it, which is
            // the argument as far as what it holds is concerned.
            Some(
                Helper::Makes
                | Helper::MakesOrRetains { .. }
                | Helper::Copies { .. }
                | Helper::Detaches { .. },
            ) => {
                self.allocation(context, id, Storage::CallResult, repeated);
                if let Some(Helper::MakesOrRetains { from } | Helper::Detaches { from }) = helper
                    && let Some(arg) = argument(from)
                {
                    self.graph.copy(self.value(context, arg), into);
                }
                if let Some(Helper::Copies { from }) = helper
                    && let Some(arg) = argument(from)
                {
                    let read = self.graph.node();
                    self.graph
                        .load(self.value(context, arg), Slot::Elements, read);
                    self.graph.store(into, Slot::Elements, read);
                }
                // Helper freshness does not imply a particular returned tag.
                self.graph
                    .payload(into, ValueFact::Unknown(Unknown::NotAnalysed));
            }
            Some(Helper::Fills { into: owner }) => {
                let Some(base) = argument(owner) else {
                    self.opaque(context, id, args, "helper arity");
                    return;
                };
                if let Some(tables::ColumnAccess::Write { key_at, value_at }) = table_access
                    && key_at.is_none_or(|at| argument(at).is_some())
                    && value_at.is_none_or(|at| argument(at).is_some())
                {
                    let key = self.table_written_key(context, key_at.and_then(argument));
                    self.graph.store(self.value(context, base), Slot::Keys, key);
                    if let Some(value) = value_at.and_then(argument) {
                        self.graph.store(
                            self.value(context, base),
                            Slot::Values,
                            self.value(context, value),
                        );
                    }
                } else {
                    for (_, arg) in args.iter().enumerate().filter(|(slot, _)| *slot != owner) {
                        self.graph.store(
                            self.value(context, base),
                            Slot::Elements,
                            self.value(context, *arg),
                        );
                    }
                }
                self.record_write(context, || "elements".to_owned());
                self.contexts[context].effects.length = true;
                self.backing(context, id, Some(base));
                if op.ty.may_hold_a_reference() {
                    // Replacement-returning fillers need their full contract;
                    // returning only the old container would lose an origin.
                    self.graph.copy(self.value(context, base), into);
                    self.allocation(context, id, Storage::CallResult, repeated);
                }
            }
            Some(Helper::Grows { into: owner }) => {
                self.contexts[context].effects.length = true;
                self.record_write(context, || "length/backing".to_owned());
                if let Some(base) = argument(owner) {
                    if op.ty.may_hold_a_reference() {
                        self.graph.copy(self.value(context, base), into);
                        self.allocation(context, id, Storage::CallResult, repeated);
                    }
                    self.backing(context, id, Some(base));
                }
                self.graph
                    .payload(into, ValueFact::Unknown(Unknown::NotAnalysed));
            }
            Some(Helper::Reads) if !op.ty.may_hold_a_reference() => {
                self.graph
                    .payload(into, ValueFact::Unknown(Unknown::NotAnalysed));
            }
            Some(Helper::Raises) => self.opaque(context, id, args, "raised value"),
            _ => self.opaque(context, id, args, name),
        }
    }

    fn raised(&mut self) -> Node {
        *self.raised.get_or_insert_with(|| {
            let node = self.graph.node();
            self.graph.object(
                ObjectInfo {
                    label: "runtime:pending-exception".to_owned(),
                    site: None,
                    context: 0,
                    instance: Instance::Summary,
                    open: false,
                },
                node,
            );
            node
        })
    }

    fn sort_writeback(
        &mut self,
        context: usize,
        id: ValueId,
        target: ValueId,
        snapshot: ValueId,
        order: ValueId,
    ) {
        let target_node = self.value(context, target);
        let order_node = self.value(context, order);
        self.transfer_array_contents(self.value(context, snapshot), Slot::Elements, target_node);
        let index = self.graph.node();
        self.graph
            .payload(index, ValueFact::Unknown(Unknown::NotAnalysed));
        self.graph.store(order_node, Slot::Elements, index);
        self.record_write(context, || "elements".to_owned());
        if super::super::call_may_grow(
            &self.program.funcs[self.contexts[context].function]
                .value(id)
                .kind,
        ) {
            self.contexts[context].effects.length = true;
            if self.foreign_counts.is_present() {
                // Overwriting an old element releases it and can collect a
                // pending cycle. Foreign finalizers can run program code.
                self.opaque(
                    context,
                    id,
                    &[target, snapshot, order],
                    "sort element release",
                );
            } else {
                self.backing(context, id, Some(target));
            }
        }
    }

    /// Collection helpers' identity and element flow. These edges are needed
    /// when a later operation resizes an array obtained through a container.
    fn array_helper(
        &mut self,
        context: usize,
        id: ValueId,
        name: &str,
        args: &[ValueId],
        repeated: bool,
    ) -> bool {
        let into = self.value(context, id);
        if array_helpers::hands_back(name)
            && let Some((&base, rest)) = args.split_first()
        {
            let receiver = self.value(context, base);
            self.graph.copy(receiver, into);
            if name.starts_with("nts_array_fill")
                && let Some(&value) = rest.first()
            {
                self.graph
                    .store(receiver, Slot::Elements, self.value(context, value));
            }
            return true;
        }
        if matches!(array_helpers::operation(name), Some((ArrayOp::Extend, _)))
            && let [target, source] = args
        {
            self.transfer_array_contents(
                self.value(context, *source),
                Slot::Elements,
                self.value(context, *target),
            );
            return true;
        }
        let Some(model) = ArrayResultModel::of(name) else {
            return false;
        };
        self.allocation(context, id, Storage::CallResult, repeated);
        match model.elements {
            ArrayResultElements::CopyInputs(count) => {
                for &source in args.iter().take(count) {
                    self.transfer_array_contents(self.value(context, source), Slot::Elements, into);
                }
            }
            ArrayResultElements::StringSlices { from } => {
                // The runtime builds the pieces with nts_str_slice. Use its
                // existing contract to prove the pieces hold no source backing.
                if args.get(from).is_none()
                    || regions::helper(
                        "nts_str_slice",
                        self.program.entry_unwind,
                        self.foreign_counts.is_present(),
                    ) != Some(regions::Helper::Makes)
                {
                    self.graph.failure.get_or_insert(Reason::ProducerUnproved);
                    return true;
                }
                let elements = self.graph.node();
                // One context-local summary represents all pieces the
                // runtime returns, including its shared short strings.
                self.graph.object(
                    ObjectInfo {
                        label: format!("{}:%{}:split strings", self.contexts[context].key, id.0),
                        site: None,
                        context,
                        instance: Instance::Summary,
                        open: false,
                    },
                    elements,
                );
                self.graph.payload(
                    elements,
                    ValueFact::Known {
                        tags: Tags::STRING,
                        numbers: facts::Facts::BOTTOM,
                    },
                );
                self.graph.store(into, Slot::Elements, elements);
            }
        }
        true
    }

    /// The table fill writes the original keys or values into the destination.
    fn table_array_contents(&mut self, context: usize, name: &str, args: &[ValueId]) -> bool {
        let slot = match name {
            "nts_map_keys_into" => Slot::Keys,
            "nts_map_values_into" => Slot::Values,
            _ => return false,
        };
        let [table, array] = args else {
            return false;
        };
        self.transfer_array_contents(
            self.value(context, *table),
            slot,
            self.value(context, *array),
        );
        true
    }

    fn transfer_array_contents(&mut self, source: Node, slot: Slot, target: Node) {
        let contents = self.graph.node();
        self.graph.load(source, slot, contents);
        self.graph.store(target, Slot::Elements, contents);
    }

    /// A promise's settled value is an internal slot: reference fulfillment,
    /// adoption, and reading the result all preserve the payload's identity.
    fn promise_helper(
        &mut self,
        context: usize,
        id: ValueId,
        name: &str,
        args: &[ValueId],
        repeated: bool,
    ) -> bool {
        let into = self.value(context, id);
        match (name, args) {
            ("nts_promise_new", []) => {
                self.allocation(context, id, Storage::CallResult, repeated);
            }
            ("nts_promise_reference" | "nts_promise_value" | "nts_promise_reason", [source]) => {
                self.graph
                    .load(self.value(context, *source), Slot::Values, into);
            }
            (
                "nts_promise_fulfill_reference"
                | "nts_promise_fulfill_pointer"
                | "nts_promise_fulfill_tagged"
                | "nts_promise_fulfill_value"
                | "nts_promise_resolve_value"
                | "nts_promise_reject"
                | "nts_promise_reject_value",
                [promise, value, ..],
            ) => {
                let promise = self.value(context, *promise);
                let value = self.value(context, *value);
                self.graph.store(promise, Slot::Values, value);
                if name == "nts_promise_resolve_value" {
                    self.copy_promise_value(value, promise);
                }
            }
            ("nts_promise_adopt" | "nts_promise_reject_with", [into, from]) => {
                self.copy_promise_value(self.value(context, *from), self.value(context, *into));
            }
            ("nts_promise_all", [promises, values]) => {
                let payload = self.promise_array_payload(self.value(context, *promises));
                let values = self.value(context, *values);
                self.graph.store(values, Slot::Elements, payload);
                self.allocation(context, id, Storage::CallResult, repeated);
                self.graph.store(into, Slot::Values, values);
            }
            ("nts_promise_race", [promises]) => {
                let payload = self.promise_array_payload(self.value(context, *promises));
                self.allocation(context, id, Storage::CallResult, repeated);
                self.graph.store(into, Slot::Values, payload);
            }
            _ => return false,
        }
        true
    }

    fn promise_array_payload(&mut self, array: Node) -> Node {
        let promises = self.graph.node();
        let payload = self.graph.node();
        self.graph.load(array, Slot::Elements, promises);
        self.graph.load(promises, Slot::Values, payload);
        payload
    }

    fn copy_promise_value(&mut self, from: Node, into: Node) {
        let payload = self.graph.node();
        self.graph.load(from, Slot::Values, payload);
        self.graph.store(into, Slot::Values, payload);
    }

    fn backing(&mut self, context: usize, id: ValueId, base: Option<ValueId>) {
        let storage = self.graph.node();
        let site = self.allocations.len();
        let label =
            self.object_label(|| format!("{}:%{}:backing", self.contexts[context].key, id.0));
        let object = self.graph.object(
            ObjectInfo {
                label,
                site: Some(site),
                context,
                instance: Instance::Summary,
                open: false,
            },
            storage,
        );
        self.allocations.push(Allocation {
            id: SiteId {
                function: self.program.funcs[self.contexts[context].function]
                    .name
                    .clone(),
                value: id.0,
                storage: Storage::CallStorage,
            },
            context,
            object,
            older: None,
            repeated: true,
            cyclic_block: None,
            loop_nonoverlap: None,
            backing: true,
            fallback: self.contexts[context].fallback,
        });
        if let Some(base) = base {
            self.graph
                .store(self.value(context, base), Slot::Backing, storage);
        } else {
            self.roots.push((
                storage,
                Exposure::Outside("unproved call storage effects".to_owned()),
            ));
        }
    }

    fn effects(&mut self) {
        let mut callers = vec![BTreeSet::new(); self.contexts.len()];
        for &(caller, callee, _) in &self.calls {
            callers[callee].insert(caller);
        }
        let mut pending: BTreeSet<_> = (0..self.contexts.len()).collect();
        while let Some(child) = pending.pop_first() {
            for &parent in &callers[child] {
                if !self.graph.charge() {
                    return;
                }
                if parent == child {
                    continue;
                }
                let (parent_effects, child_effects) = if parent < child {
                    let (before, after) = self.contexts.split_at_mut(child);
                    (&mut before[parent].effects, &after[0].effects)
                } else {
                    let (before, after) = self.contexts.split_at_mut(parent);
                    (&mut after[0].effects, &before[child].effects)
                };
                let Some(changed) = parent_effects.absorb(child_effects, &mut self.graph) else {
                    return;
                };
                if changed {
                    pending.insert(parent);
                }
            }
        }
    }

    /// The shared liveness authority runs once per affected function, not
    /// once per call/context. Walk backward to preserve last-use operands
    /// for outcomes that may retain them. The output does not yet exist.
    fn outcome_fences(&mut self, fences: &outcomes::Fences) -> Vec<Outcome> {
        let mut reports = Vec::new();
        for (function_index, unsealed) in fences.iter().enumerate() {
            if self.graph.failure.is_some() {
                break;
            }
            if unsealed.is_empty() || self.cycles[function_index].is_err() {
                continue;
            }
            let function = &self.program.funcs[function_index];
            let live = match super::super::liveness::analyze_limited(function, &mut |units| {
                self.graph.charge_many(units)
            }) {
                Ok(live) => live,
                Err(failure) => {
                    let _ = failure.for_optional();
                    self.graph.failure.get_or_insert(Reason::WorkBudget);
                    break;
                }
            };
            let count = self.contexts_of[function_index].len();
            if !self.graph.charge_many(count) {
                break;
            }
            for position in 0..count {
                let context = self.contexts_of[function_index][position];
                self.context_membership_visits += 1;
                if !self.outcome_context(context, &live, unsealed, &mut reports) {
                    return reports;
                }
            }
        }
        self.graph.solve();
        reports.sort_by(|a, b| {
            (&a.function, &a.context, a.value).cmp(&(&b.function, &b.context, b.value))
        });
        reports
    }

    fn outcome_context(
        &mut self,
        context: usize,
        live: &super::super::liveness::Liveness,
        unsealed: &BTreeMap<ValueId, outcomes::Fence>,
        reports: &mut Vec<Outcome>,
    ) -> bool {
        let function = &self.program.funcs[self.contexts[context].function];
        for (block_index, block) in function.blocks.iter().enumerate() {
            let block_id = BlockId(u32::try_from(block_index).unwrap_or(u32::MAX));
            let operands = super::super::operands_of_terminator(&block.terminator);
            if !self.graph.charge_many(
                live.live_out(block_id)
                    .len()
                    .saturating_add(operands.len())
                    .saturating_add(1),
            ) {
                return false;
            }
            let mut before: BTreeSet<_> = live
                .live_out(block_id)
                .iter()
                .copied()
                .chain(operands)
                // Identity carriers can have an uncounted machine type.
                // The solved graph, not that type, owns their aliases.
                .filter(|id| {
                    !self.graph.values[self.value(context, *id)]
                        .objects
                        .is_empty()
                })
                .collect();
            for (position, &id) in block.ops.iter().enumerate().rev() {
                let operands = verify::operands(&function.value(id).kind);
                if !self.graph.charge_many(operands.len().saturating_add(1)) {
                    return false;
                }
                before.remove(&id);
                for &operand in &operands {
                    if !self.graph.values[self.value(context, operand)]
                        .objects
                        .is_empty()
                    {
                        before.insert(operand);
                    }
                }
                let Some(fence) = unsealed.get(&id) else {
                    continue;
                };
                let reason = &fence.reason;
                let raised = super::super::lower::raise_test(
                    function,
                    &block.ops[position..],
                    &block.terminator,
                );
                let raised_live = if let Some((target, args)) = raised {
                    let retained_operands = if fence.retains_arguments {
                        operands.as_slice()
                    } else {
                        &[]
                    };
                    let Some(retained) =
                        self.live_on_raise(live.live_in(target), args, retained_operands, &before)
                    else {
                        return false;
                    };
                    Some(retained)
                } else {
                    None
                };
                let retained = raised_live.as_ref().unwrap_or(&before);
                if !self.graph.charge_many(retained.len().saturating_add(1)) {
                    return false;
                }
                let root = self.graph.node();
                for &value in retained {
                    self.graph.copy(self.value(context, value), root);
                }
                let payload = self.graph.node();
                let payload_label = format!(
                    "{}:%{}:unknown-raised-payload",
                    self.contexts[context].key, id.0
                );
                self.outside(context, payload, payload_label.clone());
                self.graph.copy(payload, root);
                let witness = format!("{}:%{}: {reason}", self.contexts[context].key, id.0);
                self.roots
                    .push((root, Exposure::Unknown(Reason::MissingOutcome(witness))));
                reports.push(Outcome {
                    function: function.name.clone(),
                    context: self.contexts[context].key.clone(),
                    value: id.0,
                    reason: reason.clone(),
                    raised_target: raised.map(|(target, _)| target.0),
                    live: retained.iter().map(|value| value.0).collect(),
                    payload: payload_label,
                });
            }
        }
        true
    }

    fn live_on_raise(
        &mut self,
        entering: &rustc_hash::FxHashSet<ValueId>,
        args: &[ValueId],
        operands: &[ValueId],
        before: &BTreeSet<ValueId>,
    ) -> Option<BTreeSet<ValueId>> {
        if !self.graph.charge_many(
            entering
                .len()
                .saturating_add(args.len())
                .saturating_add(operands.len()),
        ) {
            return None;
        }
        // Include what the outcome can retain and what the raised continuation
        // needs, including values supplied to its block parameters. Intersect
        // with live-before references so the call's result cannot enter the fence.
        Some(
            entering
                .iter()
                .chain(args)
                .chain(operands)
                .copied()
                .filter(|value| before.contains(value))
                .collect(),
        )
    }

    /// Order the same writes recorded by `Graph::store`, including summary and
    /// helper stores. This constructs no second alias or writer analysis.
    #[expect(
        clippy::too_many_lines,
        reason = "one shared event-index construction and query detachment"
    )]
    fn store_order(
        &mut self,
        lifetimes: &lifetime::Result,
        fences: &outcomes::Fences,
    ) -> (Vec<CaptureWrite>, Vec<usize>, usize) {
        use super::events::{Events, LaterWrite, Origin};
        let program = self.program;
        let index_cost = self
            .contexts
            .iter()
            .map(|context| {
                let function = &program.funcs[context.function];
                3 * function.blocks.len()
                    + 3 * function
                        .blocks
                        .iter()
                        .map(|block| block.ops.len())
                        .sum::<usize>()
            })
            .sum::<usize>()
            .saturating_add(self.allocations.len())
            .saturating_add(self.calls.len())
            .saturating_add(3 * self.graph.stores.len());
        if !self.graph.charge_many(index_cost) {
            return (Vec::new(), Vec::new(), 0);
        }
        let mut allocation_origins: BTreeMap<Origin, Vec<Object>> = BTreeMap::new();
        for allocation in &self.allocations {
            if allocation.id.storage != Storage::CallStorage {
                allocation_origins
                    .entry(Origin {
                        context: allocation.context,
                        value: ValueId(allocation.id.value),
                    })
                    .or_default()
                    .push(allocation.object);
            }
        }
        let mut events = Events::default();
        let entries: Vec<Vec<_>> = self
            .contexts
            .iter()
            .map(|context| {
                program.funcs[context.function]
                    .blocks
                    .iter()
                    .map(|_| events.node())
                    .collect()
            })
            .collect();
        let exits: Vec<_> = self.contexts.iter().map(|_| events.node()).collect();
        let mut points = BTreeMap::new();
        let mut links: BTreeMap<Origin, BTreeSet<usize>> = BTreeMap::new();
        for &(parent, child, value) in &self.calls {
            links
                .entry(Origin {
                    context: parent,
                    value,
                })
                .or_default()
                .insert(child);
        }
        let store_origins: BTreeSet<_> =
            self.graph.stores.iter().map(|store| store.origin).collect();
        let mut context_unknown = BTreeMap::new();
        for (context, info) in self.contexts.iter().enumerate() {
            let function = &program.funcs[info.function];
            let Ok(cycle) = &self.cycles[info.function] else {
                continue;
            };
            for (block_index, block) in function.blocks.iter().enumerate() {
                let mut cursor = entries[context][block_index];
                for &id in &block.ops {
                    let op = function.value(id);
                    let origin = Origin { context, value: id };
                    let unsealed = fences
                        .get(info.function)
                        .and_then(|fences| fences.get(&id))
                        .map(|fence| Reason::MissingOutcome(fence.reason.clone()))
                        .or_else(|| self.graph.unknown_events.get(&origin).cloned());
                    if let Some(reason) = &unsealed {
                        context_unknown
                            .entry(context)
                            .or_insert_with(|| reason.clone());
                    }
                    let allocations: Vec<_> =
                        if matches!(op.kind, OpKind::ObjectNew { .. } | OpKind::ArrayNew { .. }) {
                            allocation_origins.get(&origin).cloned().unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                    if !store_origins.contains(&origin)
                        && unsealed.is_none()
                        && allocations.is_empty()
                        && !matches!(op.kind, OpKind::Call { .. })
                    {
                        continue;
                    }
                    if !self.graph.charge() {
                        break;
                    }
                    let at = events.node();
                    events.edge(cursor, at, &mut self.graph);
                    if let Some(reason) = unsealed {
                        events.unknown(at, reason);
                    }
                    for object in allocations {
                        events.fresh(at, object);
                    }
                    let after = if matches!(op.kind, OpKind::Call { .. }) {
                        let after = events.node();
                        if let Some(children) = links.get(&origin) {
                            for &child in children {
                                if let Some(entry) = entries[child].first() {
                                    events.edge(at, *entry, &mut self.graph);
                                    events.edge(exits[child], after, &mut self.graph);
                                } else {
                                    events.unknown(at, Reason::ProducerUnproved);
                                }
                            }
                        } else {
                            events.edge(at, after, &mut self.graph);
                        }
                        after
                    } else {
                        at
                    };
                    points.insert(origin, after);
                    cursor = after;
                }
                let block_id = BlockId(u32::try_from(block_index).unwrap_or(u32::MAX));
                if let Some(successors) = cycle.successors(block_id) {
                    for target in successors {
                        events.edge(cursor, entries[context][target.0 as usize], &mut self.graph);
                    }
                }
                if matches!(block.terminator, Terminator::Return(_)) {
                    events.edge(cursor, exits[context], &mut self.graph);
                }
            }
        }
        for store in &self.graph.stores {
            let Some(&at) = points.get(&store.origin) else {
                continue;
            };
            if self.graph.values[store.base].objects.is_empty() {
                events.unknown(
                    at,
                    Reason::BindingIdentityUnproved(
                        "store base has no proved allocation identity".to_owned(),
                    ),
                );
            }
            for &object in &self.graph.values[store.base].objects {
                events.write(at, (object, store.slot.clone()));
            }
        }
        events.solve(&mut self.graph);
        let mut captures = Vec::new();
        for store in &self.graph.stores {
            let info = &self.contexts[store.origin.context];
            let function = &program.funcs[info.function];
            let op = function.value(store.origin.value);
            let OpKind::FieldSet {
                object: environment,
                value: binding,
                ..
            } = &op.kind
            else {
                continue;
            };
            let HirType::Managed(ManagedType::Object(environment_ty)) =
                &function.value(*environment).ty
            else {
                continue;
            };
            if !super::super::is_closure_type(*environment_ty)
                && !super::super::is_member_environment(*environment_ty)
            {
                continue;
            }
            let HirType::Managed(ManagedType::Object(binding_ty)) = &function.value(*binding).ty
            else {
                continue;
            };
            if !(super::super::SYNTHETIC_CELLS..super::super::SYNTHETIC_MEMBER_ENVIRONMENTS)
                .contains(&binding_ty.0)
            {
                continue;
            }
            let Some(layout) = self.layouts.get(binding_ty).map(|at| &program.layouts[*at]) else {
                continue;
            };
            let Some(slot_index) = layout
                .fields
                .iter()
                .position(|field| field.name == super::super::PropertyKey::from("value"))
            else {
                continue;
            };
            let Some(slot) = self.field(
                &function.value(*binding).ty,
                u32::try_from(slot_index).unwrap_or(u32::MAX),
            ) else {
                continue;
            };
            let origin = store.origin;
            let Some(&event) = points.get(&origin) else {
                continue;
            };
            let direct = matches!(function.value(*binding).kind, OpKind::ObjectNew { .. });
            let object = allocation_origins
                .get(&Origin {
                    context: origin.context,
                    value: *binding,
                })
                .and_then(|objects| objects.first())
                .copied();
            let later_write = if let Some(failure) = &self.graph.failure {
                LaterWrite::Unknown(failure.clone())
            } else if let Some(reason) = context_unknown.get(&origin.context) {
                LaterWrite::Unknown(reason.clone())
            } else if !direct || info.fallback || object.is_none() {
                LaterWrite::Unknown(Reason::BindingIdentityUnproved(
                    "capture has no direct fresh binding instance".to_owned(),
                ))
            } else if let Some(object) = object {
                let ordered = events.query(event, &(object, slot.clone()), &self.graph);
                if matches!(ordered, LaterWrite::ProvedNone { .. }) {
                    let escapes = self.graph.values[store.base].objects.iter().any(|environment|
                        !matches!(lifetimes.bounds[*environment], Bound::Frame(owner) if owner == origin.context));
                    if self.graph.is_widened(object) || self.graph.objects[object].open {
                        LaterWrite::Unknown(Reason::BindingIdentityUnproved(
                            "binding has merged or open writers".to_owned(),
                        ))
                    } else if escapes {
                        LaterWrite::Unknown(Reason::RetainedEnvironment(
                            "retained callback entry writer authority is not sealed".to_owned(),
                        ))
                    } else {
                        ordered
                    }
                } else {
                    ordered
                }
            } else {
                unreachable!()
            };
            captures.push(CaptureWrite {
                function: function.name.clone(),
                context: info.key.clone(),
                capture: origin.value.0,
                binding: object.map_or_else(
                    || format!("%{}", binding.0),
                    |object| self.graph.label(object),
                ),
                slot: format!("{slot:?}"),
                later_write,
            });
        }
        captures.sort_by(|a, b| {
            (&a.function, &a.context, a.capture, &a.binding).cmp(&(
                &b.function,
                &b.context,
                b.capture,
                &b.binding,
            ))
        });
        (captures, events.changes().to_vec(), events.len())
    }

    /// The values each caller reads out of each call's result, by caller and
    /// call context. A charge that fails stops the scan; the failure is the
    /// graph's.
    ///
    /// A source's callers are walked through the lattice's own hierarchy
    /// (`chains`, from `merged_chains`), so a merged context's objects are
    /// read out of the call whose interval its stores can reach.
    fn frontier_reads(&mut self, chains: &[Option<Vec<usize>>]) -> Reads {
        let mut reads = Reads::new();
        'index: for (parent, context) in self.contexts.iter().enumerate() {
            let function = &self.program.funcs[context.function];
            // A result handed along an edge lives on in the block parameter
            // that receives it, and a recursive caller can receive an earlier
            // arrival's result as its own parameter: both are read out of it.
            for &value in function
                .blocks
                .iter()
                .flat_map(|block| block.params.iter().chain(&block.ops))
                .chain(self.parameters[context.function].iter().map(|(id, _)| id))
            {
                let Some(&node) = context.values.get(&value) else {
                    debug_assert!(self.invalid_input);
                    continue;
                };
                let objects: Vec<_> = self.graph.values[node].objects.iter().copied().collect();
                for object in objects {
                    let source = self.graph.objects[object].context;
                    let ancestors = chains[source]
                        .as_deref()
                        .unwrap_or(&self.contexts[source].ancestors);
                    for &owner in ancestors.iter().chain(std::iter::once(&source)) {
                        if !self.graph.charge() {
                            break 'index;
                        }
                        if self.contexts[owner].parent == Some(parent)
                            && !self.contexts[owner].fallback
                        {
                            // A weak class has one allocation context. Every
                            // read of it counts for that context's arrival.
                            reads.entry((parent, owner)).or_default().insert(value);
                        }
                    }
                }
            }
        }
        reads
    }

    /// Each call's frontier in its caller, and for each context whether the
    /// interval its result is held for is proved (`lifetime::Bound::Interval`):
    /// its label, or why not. An interval needs one non-merged call, a caller
    /// that cannot suspend, every value read out of the result followed,
    /// proved hold ends, and no earlier arrival's value still live when the
    /// call runs again.
    fn frontiers(&mut self, chains: &[Option<Vec<usize>>]) -> (Vec<(usize, Frontier)>, Intervals) {
        let mut intervals: Intervals = self
            .contexts
            .iter()
            .map(|context| {
                Err(if context.parent.is_none() {
                    "no caller".to_owned()
                } else if context.fallback {
                    "a merged context has more than one call".to_owned()
                } else {
                    "its caller reads nothing out of its result".to_owned()
                })
            })
            .collect();
        let reads = self.frontier_reads(chains);
        let mut flows = BTreeMap::new();
        let mut frontiers = Vec::new();
        for ((parent, child), values) in reads {
            let Some(call) = self.contexts[child].call else {
                continue;
            };
            let function_index = self.contexts[parent].function;
            let function = &self.program.funcs[function_index];
            let owner = format!("{}:%{}", self.contexts[parent].key, call.0);
            // Charge the worst scan the shared frontier query can perform
            // before invoking it; do not hide a calls-times-blocks blow-up.
            let cost = function
                .blocks
                .len()
                .saturating_mul(values.len().saturating_add(1));
            if cost > self.graph.work_limit.saturating_sub(self.graph.work) {
                self.graph.failure.get_or_insert(Reason::WorkBudget);
                frontiers.push((
                    child,
                    Frontier {
                        owner,
                        ends: Err("frontier work budget".to_owned()),
                        interval: Err("frontier work budget".to_owned()),
                    },
                ));
                break;
            }
            self.graph.work += cost;
            let flow = flows.entry(function_index).or_insert_with(|| {
                regions::Flow::of(function).map_err(|failure| failure.to_string())
            });
            let values: Vec<_> = values.into_iter().collect();
            let ends = flow.as_ref().map_err(Clone::clone).and_then(|flow| {
                flow.holds(call, &values)
                    .map(|holds| {
                        holds
                            .into_iter()
                            .map(|hold| match hold {
                                regions::Hold::After(block) => {
                                    format!("after last reference use in block {block}")
                                }
                                regions::Hold::OnEntry(block) => format!("entry of block {block}"),
                            })
                            .collect()
                    })
                    .map_err(str::to_owned)
            });
            // A suspending caller is refused outright: what it holds across
            // a suspension lives in a frame the program does not end.
            intervals[child] = match (&ends, &*flow) {
                _ if self.contexts[parent].effects.suspension => {
                    Err("its caller can suspend".to_owned())
                }
                (Err(why), _) | (_, Err(why)) => Err(why.clone()),
                (Ok(_), Ok(flow)) => {
                    if flow.live_before(function, call, &values) {
                        Err(
                            "an earlier arrival's result is live when the call runs again"
                                .to_owned(),
                        )
                    } else {
                        Ok(owner.clone())
                    }
                }
            };
            frontiers.push((
                child,
                Frontier {
                    owner,
                    ends,
                    interval: intervals[child].clone().map(|_| ()),
                },
            ));
        }
        frontiers.sort_by(|a, b| a.1.owner.cmp(&b.1.owner));
        (frontiers, intervals)
    }

    /// Why `object` (a representative) outlives an interval: its bound and the
    /// store that raised it, or for a weak class the slots that hold it.
    /// `None` when the budget runs out naming a class's holders.
    fn held_longer(&mut self, lifetimes: &lifetime::Result, object: Object) -> Option<String> {
        let witness = lifetimes.witnesses[object];
        let step = &lifetimes.steps[witness];
        if matches!(step, lifetime::Step::Joined(_))
            && !self.graph.charge_many(self.graph.slots.len())
        {
            return None;
        }
        if !self.graph.records_payload_facts() {
            return Some(String::new());
        }
        let proof = &lifetimes.proofs[witness];
        let how = match step {
            lifetime::Step::Stored { parent, slot } => {
                format!("stored in {slot:?} of {}", self.graph.label(*parent))
            }
            // A class's bound joins its members': name every slot that holds
            // the class, as `Report::class_holders` does.
            lifetime::Step::Joined(_) => {
                let holders: BTreeSet<String> = self
                    .graph
                    .slots
                    .iter()
                    .filter(|(_, node)| {
                        self.graph.values[**node]
                            .objects
                            .iter()
                            .any(|held| self.graph.representative(*held) == object)
                    })
                    .map(|((parent, slot), _)| format!("{slot:?} of {}", self.graph.label(*parent)))
                    .collect();
                format!(
                    "{}, stored in {}",
                    proof.edge,
                    holders.into_iter().collect::<Vec<_>>().join(", ")
                )
            }
            _ => proof.edge.clone(),
        };
        Some(format!(
            "{} is held for {}: {how}",
            proof.object, proof.bound
        ))
    }

    /// The frontier rows, with each proved interval checked against what the
    /// lifetime pass proved: an object the call's subtree allocated that is
    /// reachable from what the call returned, directly or through fields and
    /// elements, and is held past the call's interval (a store into a
    /// longer-lived holder raised it) leaves the row's result not held for
    /// one arrival, and the row names that holder. The walk is charged; an
    /// exhausted budget fails the analysis, which then publishes every row
    /// as unknown.
    fn held_past_their_interval(
        &mut self,
        frontiers: Vec<(usize, Frontier)>,
        lifetimes: &lifetime::Result,
        chains: &[Option<Vec<usize>>],
    ) -> Vec<Frontier> {
        let mut longer: BTreeMap<usize, String> = BTreeMap::new();
        let mut visited: BTreeMap<usize, BTreeSet<Object>> = BTreeMap::new();
        let returned: Vec<(Node, usize)> = self
            .roots
            .iter()
            .filter_map(|(node, exposure)| match exposure {
                Exposure::Returned(child) => Some((*node, *child)),
                _ => None,
            })
            .collect();
        'roots: for (node, child) in &returned {
            if longer.contains_key(child) {
                continue;
            }
            let seen = visited.entry(*child).or_default();
            let mut pending: VecDeque<Object> = self.graph.values[*node]
                .objects
                .iter()
                .map(|object| self.graph.representative(*object))
                .filter(|object| seen.insert(*object))
                .collect();
            while let Some(object) = pending.pop_front() {
                // A weak class's members share its bound, so the class is the
                // call's when any member was allocated in the call's subtree,
                // whichever member represents it.
                let size = self.graph.class_members(object).len();
                if !self.graph.charge_many(size.saturating_add(1)) {
                    break 'roots;
                }
                let members = self.graph.class_members(object);
                let within = members.iter().any(|&member| {
                    let info = &self.graph.objects[member];
                    info.site.is_some()
                        && (info.context == *child
                            || chains[info.context]
                                .as_deref()
                                .unwrap_or(&self.contexts[info.context].ancestors)
                                .contains(child))
                });
                if within && lifetimes.bounds[object] != Bound::Interval(*child) {
                    let Some(why) = self.held_longer(lifetimes, object) else {
                        break 'roots;
                    };
                    longer.insert(*child, why);
                    break;
                }
                let held: Vec<Object> = self
                    .graph
                    .slots
                    .range(
                        (object, Slot::Field(String::new()))
                            ..(object + 1, Slot::Field(String::new())),
                    )
                    .flat_map(|(_, slot)| self.graph.values[*slot].objects.iter().copied())
                    .collect();
                // Charge the slots and alias sets this object's walk reads.
                if !self.graph.charge_many(held.len()) {
                    break 'roots;
                }
                for held in held {
                    let held = self.graph.representative(held);
                    if seen.insert(held) {
                        pending.push_back(held);
                    }
                }
            }
        }
        frontiers
            .into_iter()
            .map(|(child, mut frontier)| {
                if frontier.interval.is_ok()
                    && let Some(why) = longer.get(&child)
                {
                    frontier.interval = Err(why.clone());
                }
                frontier
            })
            .collect()
    }

    /// Why one activation of the site's frontier can hold more than one of its
    /// instances, or `None` for one per activation. Only what lies between the
    /// allocation and its frontier counts: the frontier's own recursion,
    /// reentry or merging, every call below it that one activation of its
    /// caller can repeat, and a cycle in the producing block. An interval is
    /// one arrival of its call, so the arrival's own repetition is not
    /// counted. A frontier outside the program counts every activation from
    /// the entry. Every repetition found is named, innermost first.
    fn repetition(
        &self,
        allocation: &Allocation,
        bound: &Bound,
        activation_local: bool,
    ) -> Option<String> {
        if allocation.backing {
            return Some("growth storage, reallocated as its owner grows".to_owned());
        }
        let here = &self.contexts[allocation.context];
        let mut why = Vec::new();
        if let Some(block) = allocation.cyclic_block
            && allocation.loop_nonoverlap.is_none()
        {
            why.push(format!(
                "producing block bb{} is cyclic (or its CFG is unknown) in {}",
                block.0, here.key
            ));
        }
        let (Bound::Frame(frontier) | Bound::Interval(frontier)) = bound else {
            return allocation.repeated.then(|| {
                "loop, recursive/reentrant/suspended or externally repeated activation below an unknown frontier"
                    .to_owned()
            });
        };
        let mut at = allocation.context;
        loop {
            let context = &self.contexts[at];
            let local = activation_local && at == allocation.context && *bound == Bound::Frame(at);
            if context.repeats.own && !local {
                why.push(format!(
                    "{} is a recursive, reentrant or merged activation",
                    context.key
                ));
            }
            if at == *frontier {
                break;
            }
            if context.repeats.arrival {
                why.push(format!(
                    "{} is reached more than once in one activation of its caller",
                    context.key
                ));
            }
            let Some(parent) = context.parent else {
                why.push(format!(
                    "frontier {} is not an ancestor of {}",
                    self.contexts[*frontier].key, here.key
                ));
                break;
            };
            at = parent;
        }
        (!why.is_empty()).then(|| why.join("; "))
    }

    /// Every caller of a merged context runs inside their longest common
    /// chain of contexts, so its last context bounds what the merged context
    /// allocates and returns, and every context below it inherits that chain.
    /// `None` where no common context exists or a caller's chain is unknown
    /// (merged contexts calling each other); such a context keeps the chain it
    /// was built with. Parents precede children, so one pass settles a tree
    /// and each further pass only shortens merged chains. A refinement that
    /// does not settle within `PASSES`, or that the remaining work budget
    /// cannot pay for, publishes nothing: every context keeps its built chain.
    fn merged_chains(&mut self) -> Vec<Option<Vec<usize>>> {
        const PASSES: usize = 8;
        let count = self.contexts.len();
        let mut callers = vec![Vec::new(); count];
        for &(parent, child, _) in &self.calls {
            if self.contexts[child].fallback && parent != child {
                callers[child].push(parent);
            }
        }
        let mut chains: Vec<Option<Vec<usize>>> = vec![None; count];
        let pass_cost = self
            .contexts
            .iter()
            .map(|context| context.ancestors.len() + 1)
            .sum::<usize>()
            .saturating_add(self.calls.len());
        for _ in 0..PASSES {
            if pass_cost > self.graph.work_limit.saturating_sub(self.graph.work)
                || !self.graph.charge_many(pass_cost)
            {
                return vec![None; count];
            }
            let mut changed = false;
            for at in 0..count {
                let next = if self.contexts[at].fallback {
                    let mut common: Option<Vec<usize>> = None;
                    let mut known = !callers[at].is_empty();
                    for &caller in &callers[at] {
                        let Some(chain) = &chains[caller] else {
                            known = false;
                            break;
                        };
                        let mut through = chain.clone();
                        through.push(caller);
                        common = Some(match common {
                            None => through,
                            Some(common) => common
                                .iter()
                                .zip(&through)
                                .take_while(|(a, b)| a == b)
                                .map(|(a, _)| *a)
                                .collect(),
                        });
                    }
                    common.filter(|chain| known && !chain.is_empty() && !chain.contains(&at))
                } else {
                    match self.contexts[at].parent {
                        None => Some(Vec::new()),
                        Some(parent) => chains[parent].clone().map(|mut chain| {
                            chain.push(parent);
                            chain
                        }),
                    }
                };
                if next.is_some() && chains[at] != next {
                    chains[at] = next;
                    changed = true;
                }
            }
            if !changed {
                return chains;
            }
        }
        vec![None; count]
    }

    /// A slot's owner, by the representative object that holds it.
    fn holder(&self, object: Object) -> Holder {
        if self.graph.is_widened(object) {
            return Holder::Class(self.graph.label(object));
        }
        let info = &self.graph.objects[object];
        match info.site {
            Some(site) => Holder::Site {
                id: self.allocations[site].id.clone(),
                context: super::ContextId(self.allocations[site].context),
            },
            None => Holder::External(info.label.clone()),
        }
    }

    /// The collector's roots over each context's own reasons (`roots`).
    fn collector_roots(
        &self,
        provider: Memory,
        descriptor_buffers: impl Fn(usize, ValueId) -> bool,
        reasons: &[BTreeSet<Reason>],
        objects: &[Vec<Object>],
    ) -> (Vec<Option<roots::Held>>, roots::RootWork) {
        let mut site_of: BTreeMap<&SiteId, usize> = BTreeMap::new();
        let mut candidates = Vec::with_capacity(self.allocations.len());
        for (index, allocation) in self.allocations.iter().enumerate() {
            let next = site_of.len();
            let site = *site_of.entry(&allocation.id).or_insert(next);
            // Growth storage is its owner's backing, never a header the
            // collector buffers on its own.
            let buffered = self.graph.failure.is_none()
                && allocation.id.storage != Storage::CallStorage
                && descriptor_buffers(
                    self.contexts[allocation.context].function,
                    ValueId(allocation.id.value),
                );
            candidates.push(roots::Candidate {
                objects: &objects[index],
                site,
                buffered,
                heap: self.graph.failure.is_some() || !reasons[index].is_empty(),
            });
        }
        roots::obligate(&self.graph, provider, &candidates)
    }

    fn analyze_lifetimes(&mut self, supply: outcomes::Supply) -> LifetimeInputs {
        let start = self.graph.work;
        self.effects();
        self.stages
            .push(("effects".to_owned(), self.graph.work - start));
        let outcome_start = self.graph.work;
        let fences = self
            .outcome_index
            .take()
            .and_then(|index| {
                index.fences(
                    self.program,
                    &outcomes::FenceInputs {
                        by_name: &self.by_name,
                        targets: &self.targets,
                        supply,
                        components: &self.components,
                    },
                    &mut self.graph,
                    self.contexts.iter().map(|c| (c.function, &c.values)),
                )
            })
            .unwrap_or_default();
        let outcomes = self.outcome_fences(&fences);
        self.stages
            .push(("outcome-fences".to_owned(), self.graph.work - outcome_start));
        // The intervals a returned result can be held for are a lattice
        // input, so the frontiers are read before any lifetime, through the
        // same context hierarchy the lattice uses.
        let start = self.graph.work;
        let chains = self.merged_chains();
        self.stages
            .push(("merged-chains".to_owned(), self.graph.work - start));
        let start = self.graph.work;
        let (frontiers, intervals) = self.frontiers(&chains);
        self.stages
            .push(("frontiers".to_owned(), self.graph.work - start));
        let exposure_start = self.graph.work;
        let hierarchy: Vec<_> = self
            .contexts
            .iter()
            .zip(&chains)
            .zip(&intervals)
            .map(|((context, chain), interval)| {
                (context, chain, interval.as_deref().map_err(String::as_str))
            })
            .map(|(context, chain, interval)| match chain {
                Some(chain) if context.fallback => lifetime::Context {
                    parent: chain.last().copied(),
                    ancestors: chain,
                    key: &context.key,
                    fallback: false,
                    interval,
                },
                Some(chain) => lifetime::Context {
                    parent: context.parent,
                    ancestors: chain,
                    key: &context.key,
                    fallback: false,
                    interval,
                },
                None => lifetime::Context {
                    parent: context.parent,
                    ancestors: &context.ancestors,
                    key: &context.key,
                    fallback: context.fallback,
                    interval,
                },
            })
            .collect();
        // A value stored into the universal outside object is held by
        // storage the program cannot see (`Graph::escapes`).
        self.roots.extend(self.graph.escapes.iter().map(|node| {
            (
                *node,
                Exposure::Outside("stored into storage outside the program".to_owned()),
            )
        }));
        let lifetimes = lifetime::analyze(&mut self.graph, &hierarchy, &self.roots);
        self.stages
            .push(("exposure".to_owned(), self.graph.work - exposure_start));
        let frontiers = self.held_past_their_interval(frontiers, &lifetimes, &chains);
        LifetimeInputs {
            fences,
            outcomes,
            frontiers,
            intervals,
            lifetimes,
        }
    }

    #[cfg(test)]
    fn finish(self, provider: Memory) -> Report {
        let cycles = (provider == Memory::ReferenceCounting)
            .then(|| roots::descriptors(self.program))
            .flatten();
        let Some(report) = self
            .finish_placement(provider, cycles.as_ref(), true)
            .report
        else {
            unreachable!("the report was requested");
        };
        report
    }

    fn finish_placement(
        self,
        provider: Memory,
        cycles: Option<&super::super::Cycles>,
        observe: bool,
    ) -> Placement {
        let refused = if provider == Memory::ReferenceCounting && self.graph.failure.is_none() {
            super::placement::release_obligations(self.program)
        } else {
            Vec::new()
        };
        let mut build = self;
        let inputs = build.analyze_lifetimes(outcomes::Supply::of(provider));
        let start = build.graph.work;
        let activation = build.prove_activation_instances(&inputs.lifetimes.bounds);
        build.stages.push((
            "activation-instance-proof".to_owned(),
            build.graph.work - start,
        ));
        let start = build.graph.work;
        build.prove_loop_instances(&inputs.lifetimes.bounds, &activation);
        build
            .stages
            .push(("loop-instance-proof".to_owned(), build.graph.work - start));
        build.placement(provider, inputs, activation, cycles, &refused, observe)
    }

    fn prove_activation_instances(&mut self, bounds: &[Bound]) -> ActivationProofs {
        let mut proofs = ActivationProofs::new();
        if !self.graph.charge_many(self.allocations.len()) {
            return proofs;
        }
        let mut candidates = BTreeMap::<_, Vec<_>>::new();
        for (site, allocation) in self.allocations.iter().enumerate() {
            let context = allocation.context;
            let Some(older) = allocation.older else {
                continue;
            };
            if self.contexts[context].repeats.own
                && bounds[allocation.object] == Bound::Frame(context)
                && bounds[older] == Bound::Frame(context)
            {
                candidates.entry(context).or_default().push(site);
            }
        }
        for (at, sites) in candidates {
            let context = &self.contexts[at];
            let function = &self.program.funcs[context.function];
            if !self.graph.charge_many(function.params.len()) {
                break;
            }
            // A suspension can transfer ownership to a continuation. A
            // generator step can suspend by returning to its walker.
            if context.effects.suspension
                || function.async_result.is_some()
                || function.frame.is_some()
                || function.params.iter().any(|param| {
                    matches!(&param.ty, HirType::Managed(ManagedType::Object(ty))
                        if (super::super::SYNTHETIC_FRAMES..super::super::SYNTHETIC_CLOSURES)
                            .contains(&ty.0))
                })
            {
                continue;
            }
            // Closures and methods take their environment and receiver in
            // ABI slots alongside their ordinary parameters.
            let incoming = self.parameters[context.function]
                .iter()
                .map(|(value, _)| context.values[value]);
            let Some(held) = lifetime::sites_held_by_incoming(&mut self.graph, incoming, at) else {
                break;
            };
            proofs.extend(
                sites
                    .into_iter()
                    .filter(|site| !held.contains(site))
                    .map(|site| self.allocations[site].activation_key()),
            );
        }
        proofs
    }

    fn prove_loop_instances(&mut self, bounds: &[Bound], activation: &ActivationProofs) {
        if self.graph.failure.is_some() {
            return;
        }
        let mut candidates = BTreeMap::<_, BTreeMap<_, BTreeMap<_, _>>>::new();
        for (site, allocation) in self.allocations.iter().enumerate() {
            let (Some(block), Some(older)) = (allocation.cyclic_block, allocation.older) else {
                continue;
            };
            let context = &self.contexts[allocation.context];
            // Prove exclusions for overlapping activations and for another
            // pass through the loop independently, on the same alias graph.
            if (context.repeats.own && !activation.contains(&allocation.activation_key()))
                || bounds[allocation.object] != Bound::Frame(allocation.context)
                || bounds[older] != Bound::Frame(allocation.context)
                || self.cycles[context.function]
                    .as_ref()
                    .ok()
                    .and_then(|cfg| cfg.is_cyclic(block))
                    != Some(true)
            {
                continue;
            }
            if !self.graph.charge() {
                return;
            }
            candidates
                .entry(context.function)
                .or_default()
                .entry((allocation.context, block))
                .or_default()
                .insert(ValueId(allocation.id.value), (site, older));
        }
        for (function, blocks) in candidates {
            let function = &self.program.funcs[function];
            let live =
                liveness::analyze_limited(function, &mut |work| self.graph.charge_many(work));
            let live = match live {
                Ok(live) => live,
                Err(failure) => {
                    let _ = failure.for_optional();
                    self.graph.failure.get_or_insert(Reason::WorkBudget);
                    return;
                }
            };
            let mut feedback = BTreeMap::new();
            for ((context, block), sites) in blocks {
                if !self.prove_loop_block(context, block, live.live_out(block), &sites) {
                    return;
                }
                if self.contexts[context].effects.suspension
                    || sites
                        .values()
                        .all(|&(site, _)| self.allocations[site].loop_nonoverlap.is_some())
                {
                    continue;
                }
                let held = match feedback.entry(context) {
                    std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let Some(held) = self.sites_on_loop_feedback(context, &live) else {
                            return;
                        };
                        entry.insert(held)
                    }
                };
                for &(site, _) in sites.values() {
                    let witness = &mut self.allocations[site].loop_nonoverlap;
                    if witness.is_none() && !held.contains(&site) {
                        *witness = Some(LoopWitness::Feedback);
                    }
                }
            }
        }
    }

    fn prove_loop_block(
        &mut self,
        context_index: usize,
        block_id: BlockId,
        live_out: &rustc_hash::FxHashSet<ValueId>,
        sites: &BTreeMap<ValueId, (usize, Object)>,
    ) -> bool {
        let context = &self.contexts[context_index];
        let function = &self.program.funcs[context.function];
        let block = &function.blocks[block_id.0 as usize];
        // The lowered raise test is an ordinary branch in this CFG. Its
        // exceptional continuation contributes live-out and edge operands.
        let operands = super::super::operands_of_terminator(&block.terminator);
        if !self
            .graph
            .charge_many(live_out.len().saturating_add(operands.len()))
        {
            return false;
        }
        let mut before: BTreeSet<_> = live_out.iter().copied().chain(operands).collect();
        let mut remaining = sites.len();
        for &id in block.ops.iter().rev() {
            let operands = verify::operands(&function.value(id).kind);
            if !self.graph.charge_many(operands.len().saturating_add(1)) {
                return false;
            }
            before.remove(&id);
            before.extend(operands);
            if let Some(&(site, older)) = sites.get(&id) {
                let roots = before.iter().map(|value| context.values[value]);
                let recent = self.allocations[site].object;
                match lifetime::reaches_site(&mut self.graph, roots, recent, older) {
                    Some(false) => {
                        self.allocations[site].loop_nonoverlap =
                            Some(LoopWitness::Producer(block_id));
                    }
                    Some(true) => {}
                    None => return false,
                }
                remaining -= 1;
                if remaining == 0 {
                    break;
                }
            }
        }
        true
    }

    fn sites_on_loop_feedback(
        &mut self,
        at: usize,
        live: &liveness::Liveness,
    ) -> Option<BTreeSet<usize>> {
        let context = &self.contexts[at];
        let body = &self.program.funcs[context.function];
        let cfg = self.cycles[context.function].as_ref().ok()?;
        let mut roots = BTreeSet::new();
        for (index, block) in body.blocks.iter().enumerate() {
            let from = BlockId(u32::try_from(index).ok()?);
            let successors = cfg.successors(from)?;
            if !self.graph.charge_many(1 + successors.len()) {
                return None;
            }
            // Removing edges that don't advance the block number leaves
            // an acyclic CFG. Every path from one execution of a producer
            // to its next execution crosses at least one of these edges.
            if successors.iter().all(|target| target.0 > from.0) {
                continue;
            }
            let operands = super::super::operands_of_terminator(&block.terminator);
            let out = live.live_out(from);
            if !self.graph.charge_many(out.len() + operands.len()) {
                return None;
            }
            roots.extend(
                out.iter()
                    .copied()
                    .chain(operands)
                    .map(|id| context.values[&id]),
            );
        }
        lifetime::held_sites(&mut self.graph, roots)
    }

    fn one_instance(
        &self,
        allocation: &Allocation,
        frontier: &str,
        provider: Memory,
        activation_local: bool,
    ) -> Multiplicity {
        let collector = if provider == Memory::ReferenceCounting {
            " and no buffered collector root reaches the site"
        } else {
            ""
        };
        let mut cause = match allocation.loop_nonoverlap {
            None => "acyclic placed producer".to_owned(),
            Some(LoopWitness::Producer(block)) => format!(
                "live-before values at the producer in bb{} reach no older instance through points-to or slots{collector}",
                block.0
            ),
            Some(LoopWitness::Feedback) => format!(
                "live values on loop feedback edges reach no older instance through points-to or slots{collector}"
            ),
        };
        if activation_local {
            cause.push_str(", no incoming object reaches an instance through a holding slot");
            if provider == Memory::ReferenceCounting {
                cause.push_str(" and no buffered collector root reaches the site");
            }
        }
        Multiplicity::One {
            witness: format!(
                "{}:%{}: {cause}, one instance per activation of its frontier {frontier}",
                self.contexts[allocation.context].key, allocation.id.value
            ),
        }
    }

    /// The placement obligations that seed the collector's walk, shared by
    /// the conservative loop proof and the graph published in the report.
    fn site_obligations(
        &mut self,
        provider: Memory,
        bounds: &[Bound],
        intervals: &Intervals,
        activation: &ActivationProofs,
        refused: &[rustc_hash::FxHashSet<ValueId>],
    ) -> SiteObligations {
        let mut reasons = vec![BTreeSet::new(); self.allocations.len()];
        let mut objects = vec![Vec::new(); self.allocations.len()];
        for (object, info) in self.graph.objects.iter().enumerate() {
            let Some(site) = info.site else { continue };
            objects[site].push(object);
            if self.graph.is_widened(object) {
                reasons[site].insert(Reason::WeakUnionBudget);
            }
            let reason = match &bounds[object] {
                Bound::Frame(context) if *context == info.context => None,
                Bound::Frame(context) => {
                    Some(Reason::OutlivesFrame(self.contexts[*context].key.clone()))
                }
                Bound::Interval(child) => Some(Reason::OutlivesFrame(
                    intervals[*child].clone().unwrap_or_default(),
                )),
                Bound::Outside(reason) => Some(reason.clone()),
            };
            reasons[site].extend(reason);
        }
        let repetitions: Vec<_> = self
            .allocations
            .iter()
            .map(|allocation| {
                self.repetition(
                    allocation,
                    &bounds[allocation.object],
                    activation.contains(&allocation.activation_key()),
                )
            })
            .collect();
        let mut string_frame_units = Vec::with_capacity(self.allocations.len());
        for ((allocation, reasons), repetition) in
            self.allocations.iter().zip(&mut reasons).zip(&repetitions)
        {
            // A merged context can prove a frame without a caller-specific
            // lifetime promise. Its union must still prove activation
            // locality and, for a loop, that its instances do not overlap.
            if allocation.fallback
                && (repetition.is_some() || !activation.contains(&allocation.activation_key()))
            {
                reasons.insert(Reason::ContextBudget);
            }
            if repetition.is_some() {
                reasons.insert(Reason::RepeatedInstances);
            }
            // Widening loses singleton facts. Frame placement only needs a
            // bound on how many instances can be live in the owning frame.
            if repetition.is_none()
                && bounds[allocation.object] == Bound::Frame(allocation.context)
                && allocation
                    .older
                    .is_none_or(|older| bounds[older] == Bound::Frame(allocation.context))
            {
                reasons.remove(&Reason::WeakUnionBudget);
            }
            if allocation.id.storage == Storage::Object
                && refused
                    .get(self.contexts[allocation.context].function)
                    .is_some_and(|values| values.contains(&ValueId(allocation.id.value)))
            {
                reasons.insert(Reason::FrameReleaseUnproved(
                    "the allocation does not dominate every RC release name".to_owned(),
                ));
            }
            let units = if self.graph.failure.is_none() {
                super::storage::string_frame_units(
                    &self.program.funcs[self.contexts[allocation.context].function],
                    ValueId(allocation.id.value),
                    allocation.id.storage,
                )
            } else {
                None
            };
            string_frame_units.push(units);
            if allocation.id.storage != Storage::Object && units.is_none() {
                reasons.insert(Reason::StorageBoundUnproved);
            }
            if allocation.id.storage == Storage::Native {
                reasons.insert(Reason::ManualStorage);
            }
        }
        if provider == Memory::ReferenceCounting && self.graph.failure.is_none() {
            self.require_release_names(&mut reasons);
        }
        SiteObligations {
            reasons,
            repetitions,
            string_frame_units,
            objects,
        }
    }

    /// External calls can store or project a reference without an edge in
    /// RC's local name relation. Follow the actual store and result facts
    /// from this solve. Any reachable object whose fields require cleanup
    /// needs a heap header until RC can follow those names.
    fn require_release_names(&mut self, reasons: &mut [BTreeSet<Reason>]) {
        let counted_layouts: Vec<_> = self
            .program
            .layouts
            .iter()
            .map(|layout| layout.fields.iter().any(|field| field.ty.is_counted()))
            .collect();
        let needs_release = |site: usize| {
            let allocation = &self.allocations[site];
            let func = &self.program.funcs[self.contexts[allocation.context].function];
            allocation.id.storage == Storage::Object
                && matches!(&func.value(ValueId(allocation.id.value)).ty,
                    HirType::Managed(ManagedType::Object(ty))
                    if self.layouts.get(ty).is_some_and(|&layout| counted_layouts[layout]))
        };
        if !(0..reasons.len()).any(|site| reasons[site].is_empty() && needs_release(site)) {
            return;
        }
        let mut sources = Vec::new();
        for store in &self.graph.stores {
            let func = &self.program.funcs[self.contexts[store.origin.context].function];
            if runtime_call(&func.value(store.origin.value).kind).is_some() {
                sources.push((store.version, store.origin));
            }
        }
        for (index, context) in self.contexts.iter().enumerate() {
            let func = &self.program.funcs[context.function];
            for (&value, &node) in &context.values {
                let op = func.value(value);
                if op.ty.may_hold_a_reference() && runtime_call(&op.kind).is_some() {
                    sources.push((
                        node,
                        super::events::Origin {
                            context: index,
                            value,
                        },
                    ));
                }
            }
        }
        let mut seen = vec![false; self.graph.objects.len()];
        let mut pending = VecDeque::new();
        for (node, origin) in sources {
            if !self
                .graph
                .charge_many(1 + self.graph.values[node].objects.len())
            {
                return;
            }
            for &object in &self.graph.values[node].objects {
                let info = &self.graph.objects[object];
                // Creating a fresh container defines its first SSA name. Its
                // later direct stores are already visible to RC.
                if info.site.is_some_and(|site| {
                    info.context == origin.context
                        && self.allocations[site].id.value == origin.value.0
                }) {
                    continue;
                }
                pending.push_back((object, origin));
            }
        }
        while let Some((object, origin)) = pending.pop_front() {
            let class = self.graph.representative(object);
            if std::mem::replace(&mut seen[class], true) {
                continue;
            }
            let members = self.graph.class_members(class);
            let children: Vec<_> = self
                .graph
                .slots
                .range((class, Slot::Field(String::new()))..(class + 1, Slot::Field(String::new())))
                .flat_map(|(_, node)| self.graph.values[*node].objects.iter().copied())
                .collect();
            if !self.graph.charge_many(1 + members.len() + children.len()) {
                return;
            }
            for &member in self.graph.class_members(class) {
                if let Some(site) = self.graph.objects[member].site
                    && reasons[site].is_empty()
                    && needs_release(site)
                {
                    let func = &self.program.funcs[self.contexts[origin.context].function];
                    let Some(name) = runtime_call(&func.value(origin.value).kind) else {
                        unreachable!("only runtime and native calls seed unnameable aliases");
                    };
                    reasons[site].insert(Reason::FrameReleaseUnproved(format!(
                        "{name} at {}:%{}",
                        func.name, origin.value.0
                    )));
                }
            }
            pending.extend(children.into_iter().map(|child| (child, origin)));
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one detachment of the solved graph into canonical diagnostic tables"
    )]
    fn placement(
        mut self,
        provider: Memory,
        inputs: LifetimeInputs,
        mut activation: ActivationProofs,
        cycles: Option<&super::super::Cycles>,
        refused: &[rustc_hash::FxHashSet<ValueId>],
        observe: bool,
    ) -> Placement {
        let LifetimeInputs {
            fences,
            outcomes,
            mut frontiers,
            intervals,
            mut lifetimes,
        } = inputs;
        // Charge optional detachment before cloning aliases and symbolic
        // rows. Top inventories remain mandatory after a failed analysis.
        let report_start = self.graph.work;
        let report_cost = self
            .allocations
            .len()
            .saturating_mul(3)
            .saturating_add(
                self.graph
                    .slots
                    .len()
                    .saturating_mul(self.graph.alias_limit.max(1) + 2),
            )
            .saturating_add(
                self.contexts
                    .iter()
                    .map(|context| {
                        context
                            .values
                            .len()
                            .saturating_mul(self.graph.alias_limit.max(1) + 2)
                    })
                    .sum::<usize>(),
            )
            .saturating_add(self.graph.report_alias_cost())
            .saturating_add(lifetimes.steps.len())
            .saturating_add(self.contexts.len())
            .saturating_add(self.calls.len());
        self.graph.charge_many(report_cost);
        self.stages
            .push(("report".to_owned(), self.graph.work - report_start));
        // The collector's roots walk each object at most once (`roots`): its
        // whole bound is charged here, before the fail-closed point below, so
        // a budget that cannot cover it publishes no completed proof.
        let roots_start = self.graph.work;
        if provider == Memory::ReferenceCounting {
            self.graph.charge_many(self.graph.objects.len());
        }
        self.stages
            .push(("collector-roots".to_owned(), self.graph.work - roots_start));
        let SiteObligations {
            reasons: mut site_reasons,
            mut repetitions,
            string_frame_units,
            objects: site_objects,
        } = self.site_obligations(
            provider,
            &lifetimes.bounds,
            &intervals,
            &activation,
            refused,
        );
        if let Some(reason) = &self.graph.failure {
            lifetimes = lifetime::failed(&self.graph, reason);
            for frontier in &mut frontiers {
                frontier.ends = Err(format!("unknown: {reason:?}"));
                frontier.interval = Err(format!("unknown: {reason:?}"));
            }
        }
        let (mut held, mut root_work) = self.collector_roots(
            provider,
            |function, value| {
                roots::buffered(provider, cycles, &self.program.funcs[function], value)
            },
            &site_reasons,
            &site_objects,
        );
        // The provisional frame set has no independent buffering root.
        // If a real heap root reaches a site, every context of that site
        // becomes heap. The collector worklist follows any new roots too,
        // using the original graph which still contains both instances.
        for (index, held) in held.iter().enumerate() {
            if held.is_none() {
                continue;
            }
            let allocation = &mut self.allocations[index];
            allocation.loop_nonoverlap = None;
            activation.remove(&allocation.activation_key());
            let allocation = &self.allocations[index];
            repetitions[index] =
                self.repetition(allocation, &lifetimes.bounds[allocation.object], false);
            let reasons = &mut site_reasons[index];
            reasons.insert(Reason::RuntimeRootContract);
            if repetitions[index].is_some() {
                reasons.insert(Reason::RepeatedInstances);
            }
        }
        // The cohorts read the homes just sealed: a site joins one only
        // where its frame proof failed for its repetition or its storage
        // bound alone (`cohort`).
        let cohort_start = self.graph.work;
        let cohort::Cohorts {
            plan: cohorts,
            verdicts: cohort_verdicts,
        } = self.cohorts(
            provider,
            &fences,
            &lifetimes.bounds,
            &site_reasons,
            &held,
            &site_objects,
        );
        self.stages
            .push(("cohorts".to_owned(), self.graph.work - cohort_start));
        let mut plan = super::placement::FramePlan::default();
        if self.graph.failure.is_none() {
            use super::placement::FrameStorage;

            for (index, allocation) in self.allocations.iter().enumerate() {
                let storage = match allocation.id.storage {
                    Storage::Object => Some(FrameStorage::Object),
                    Storage::CallResult => {
                        string_frame_units[index].map(|units| FrameStorage::String { units })
                    }
                    _ => continue,
                };
                plan.observe(
                    self.contexts[allocation.context].function,
                    ValueId(allocation.id.value),
                    storage.filter(|_| site_reasons[index].is_empty()),
                );
            }
        }
        let embedded = if provider == Memory::ReferenceCounting && cohorts.cohorts.is_empty() {
            embedded::plan(&mut self)
        } else {
            embedded::Plan::default()
        };
        let work = self.graph.work;
        if !observe {
            return Placement {
                plan,
                cohorts,
                embedded,
                work,
                report: None,
            };
        }
        // Placement used the original descriptors as its safety bound. In the
        // report, seed the same graph with the headers the embedded layout
        // actually leaves. Counting and frame placement still use the
        // original conservative proof.
        let emitted = (!embedded.is_empty()).then(|| {
            let mut projected = self.program.clone();
            embedded.clone().apply(&mut projected);
            projected
        });
        let placed = emitted.as_ref().map(|program| {
            program
                .funcs
                .iter()
                .map(|function| {
                    function
                        .blocks
                        .iter()
                        .flat_map(|block| block.ops.iter().copied())
                        .collect::<BTreeSet<_>>()
                })
                .collect::<Vec<_>>()
        });
        if let (Some(program), Some(placed)) = (&emitted, &placed) {
            let cycles = roots::descriptors(program);
            (held, root_work) = self.collector_roots(
                provider,
                |function, value| {
                    placed[function].contains(&value)
                        && roots::buffered(
                            provider,
                            cycles.as_ref(),
                            &program.funcs[function],
                            value,
                        )
                },
                &site_reasons,
                &site_objects,
            );
        }
        // Store order is a diagnostic about later capture writes. Its work
        // cannot change the already sealed home, even if its query exhausts
        // the remaining observation budget.
        let (captures, event_changes, memory_events) = if self.graph.failure.is_none() {
            let (mut captures, changes, events) = self.store_order(&lifetimes, &fences);
            self.stages
                .push(("store-order".to_owned(), self.graph.work - work));
            if let Some(reason) = self.graph.failure.take() {
                for capture in &mut captures {
                    capture.later_write = super::LaterWrite::Unknown(reason.clone());
                }
            }
            (captures, changes, events)
        } else {
            (Vec::new(), Vec::new(), 0)
        };
        let unknown = ValueFact::Unknown(Unknown::NotAnalysed);
        let payload = |node: Node| {
            if self.graph.failure.is_some() {
                ValueFact::Unknown(
                    if matches!(
                        self.graph.failure,
                        Some(Reason::WorkBudget | Reason::EdgeBudget)
                    ) {
                        Unknown::Budget
                    } else {
                        Unknown::NotAnalysed
                    },
                )
            } else {
                self.graph.payload_fact(node).unwrap_or(unknown)
            }
        };
        let aliases = |node: Node| {
            if self.graph.failure.is_some() {
                return vec![if matches!(
                    self.graph.failure,
                    Some(Reason::WorkBudget | Reason::EdgeBudget)
                ) {
                    "unknown:budget".to_owned()
                } else {
                    format!("unknown:{:?}", self.graph.failure)
                }];
            }
            let mut aliases: Vec<_> = self.graph.values[node]
                .objects
                .iter()
                .map(|&object| {
                    let info = &self.graph.objects[object];
                    let canonical = info
                        .site
                        .filter(|&site| {
                            info.instance == Instance::Summary
                                && self.allocations[site].loop_nonoverlap.is_some()
                        })
                        .map_or(object, |site| self.allocations[site].object);
                    self.graph.label(canonical)
                })
                .collect();
            aliases.sort();
            aliases.dedup();
            aliases
        };
        let holder = |object: Object| self.holder(object);
        let context_key = |at: usize| self.contexts[at].key.clone();
        let retention = retention::of(&self.graph, &lifetimes, &self.roots, &context_key, &holder);
        let mut sites = Vec::new();
        let mut retention_sites: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (index, allocation) in self.allocations.iter().enumerate() {
            let context = &self.contexts[allocation.context];
            if placed.as_ref().is_some_and(|placed| {
                !placed[context.function].contains(&ValueId(allocation.id.value))
            }) {
                continue;
            }
            let mut reasons = site_reasons[index].clone();
            let proofs = site_objects[index]
                .iter()
                .map(|&object| lifetimes.witnesses[object])
                .collect();
            debug_assert_eq!(self.graph.objects[allocation.object].site, Some(index));
            let repetition = &repetitions[index];
            let cohort = cohort_verdicts[index].clone();
            let home = if let Some(failure) = &self.graph.failure {
                Home::Heap(failure.clone())
            } else if let Some(Ok(witness)) = &cohort {
                Home::Cohort {
                    owner: witness.owner.clone(),
                }
            } else {
                reasons.first().cloned().map_or(Home::Frame, Home::Heap)
            };
            if placed.is_some() && held[index].is_none() {
                reasons.remove(&Reason::RuntimeRootContract);
            }
            let candidate_owner = context
                .parent
                .zip(context.call)
                .filter(|_| !context.fallback)
                .map(|(parent, call)| format!("{}:%{}", self.contexts[parent].key, call.0));
            let retention_frontier = match &lifetimes.bounds[allocation.object] {
                Bound::Frame(owner) => format!("frame {}", self.contexts[*owner].key),
                Bound::Interval(child) => {
                    format!("interval {}", intervals[*child].as_deref().unwrap_or("?"))
                }
                Bound::Outside(reason) => format!("unknown frontier: {reason:?}"),
            };
            retention_sites
                .entry(retention_frontier.clone())
                .or_default()
                .insert(format!(
                    "{}:%{}:{:?}",
                    context.key, allocation.id.value, allocation.id.storage
                ));
            let bytes_held_to_frontier = RetainedBytes::Unknown {
                witness: if repetition.is_some() {
                    "no finite live-instance bound; backing and held heap graphs remain included"
                        .to_owned()
                } else {
                    "no sealed target/runtime allocation-footprint witness at this HIR boundary; backing and held heap graphs remain included".to_owned()
                },
            };
            sites.push(Site {
                id: allocation.id.clone(),
                origin: self.program.funcs[context.function]
                    .value(ValueId(allocation.id.value))
                    .origin
                    .clone(),
                context: context.key.clone(),
                context_id: super::ContextId(allocation.context),
                multiplicity: if let Some(failure) = &self.graph.failure {
                    Multiplicity::Unbounded {
                        witness: format!("no finite-instance proof: {failure:?}"),
                    }
                } else if let Some(why) = repetition {
                    Multiplicity::Unbounded {
                        witness: format!(
                            "{}:%{}: {why}; older instance retained",
                            context.key, allocation.id.value
                        ),
                    }
                } else {
                    self.one_instance(
                        allocation,
                        &retention_frontier,
                        provider,
                        activation.contains(&allocation.activation_key()),
                    )
                },
                retention_frontier,
                bytes_held_to_frontier,
                home,
                string_frame_units: string_frame_units[index],
                obligations: reasons.into_iter().collect(),
                candidate_owner,
                proofs,
                legacy: Vec::new(),
                legacy_variants: Vec::new(),
                legacy_unknown: None,
                cohort,
                reached: if let Some(failure) = &self.graph.failure {
                    super::Reached {
                        edge: super::Edge::Scope,
                        root: Root::Unknown(failure.clone()),
                    }
                } else {
                    retention.reached(&self.graph, &lifetimes, allocation.object, &holder)
                },
                holders: if self.graph.failure.is_some() {
                    Vec::new()
                } else {
                    retention.holders(&self.graph, &site_objects[index])
                },
                collector_root: held[index].as_ref().map(|held| {
                    let name = |root: usize| {
                        let root = &self.allocations[root];
                        format!(
                            "{}:%{}:{:?} in {}",
                            root.id.function,
                            root.id.value,
                            root.id.storage,
                            self.contexts[root.context].key
                        )
                    };
                    match held {
                        roots::Held::Root { reached: None } => "root".to_owned(),
                        roots::Held::Root {
                            reached: Some(root),
                        } => format!("root, reached from {}", name(*root)),
                        roots::Held::By(root) => format!("reached from {}", name(*root)),
                        roots::Held::Unproved => "unproved: the graph failed".to_owned(),
                    }
                }),
            });
        }
        sites.sort_by(|a, b| (&a.id, &a.context).cmp(&(&b.id, &b.context)));
        let mut values = Vec::new();
        let mut functions = Vec::new();
        for context in &self.contexts {
            let function = &self.program.funcs[context.function];
            for (&id, &node) in &context.values {
                values.push(Value {
                    function: function.name.clone(),
                    context: context.key.clone(),
                    value: id.0,
                    aliases: aliases(node),
                    payload: payload(node),
                });
            }
            functions.push(FunctionSummary {
                function: function.name.clone(),
                context: context.key.clone(),
                returned: aliases(context.result),
                writes: context.effects.writes.iter().cloned().collect(),
                stores: Vec::new(),
                may_change_length: context.effects.length || self.graph.failure.is_some(),
                may_suspend: context.effects.suspension || self.graph.failure.is_some(),
                may_reenter: context.effects.reentrant || self.graph.failure.is_some(),
                unknown_effects: context.effects.unknown || self.graph.failure.is_some(),
            });
        }
        for (at, summary) in self
            .summaries
            .iter()
            .enumerate()
            .filter_map(|(at, summary)| {
                summary
                    .as_ref()
                    .filter(|_| self.summary_used[at])
                    .map(|summary| (at, summary))
            })
        {
            functions.push(FunctionSummary {
                function: self.program.funcs[at].name.clone(),
                context: "parametric".to_owned(),
                returned: if self.graph.failure.is_some() {
                    vec![format!("unknown:{:?}", self.graph.failure)]
                } else {
                    summary.result.clone()
                },
                writes: summary.writes.clone(),
                stores: if self.graph.failure.is_some() {
                    vec!["unknown writer summary".to_owned()]
                } else {
                    summary.stores.clone()
                },
                may_change_length: self.graph.failure.is_some(),
                may_suspend: self.graph.failure.is_some(),
                may_reenter: self.graph.failure.is_some(),
                unknown_effects: self.graph.failure.is_some(),
            });
        }
        values.sort_by(|a, b| {
            (&a.function, &a.context, a.value).cmp(&(&b.function, &b.context, b.value))
        });
        functions.sort_by(|a, b| (&a.function, &a.context).cmp(&(&b.function, &b.context)));
        let mut slots: Vec<_> = self
            .graph
            .slots
            .iter()
            .map(|((object, slot), node)| SlotFact {
                owner: self.graph.label(*object),
                context: self.contexts[self.graph.objects[*object].context]
                    .key
                    .clone(),
                instance: format!("{:?}", self.graph.objects[*object].instance),
                slot: format!("{slot:?}"),
                aliases: aliases(*node),
                payload: payload(*node),
            })
            .collect();
        slots.sort_by(|a, b| (&a.owner, &a.slot).cmp(&(&b.owner, &b.slot)));
        let store_versions = self
            .graph
            .stores
            .iter()
            .map(|store| {
                let context = &self.contexts[store.origin.context];
                StoreVersion {
                    function: self.program.funcs[context.function].name.clone(),
                    context: context.key.clone(),
                    value: store.origin.value.0,
                    version: store.version,
                    aliases: aliases(store.version),
                    payload: payload(store.version),
                    slot: format!("{:?}", store.slot),
                }
            })
            .collect();
        let retentions = retention_sites.into_iter().map(|(frontier,sites)| Retention {
            frontier, sites: sites.into_iter().collect(),
            bytes: RetainedBytes::Unknown { witness: "complete target footprint, live-instance and held-graph bound is not sealed".to_owned() },
        }).collect();
        let comparison_inputs = super::comparison::Inputs {
            contexts: self
                .contexts
                .iter()
                .map(|context| super::comparison::Context {
                    function: self.program.funcs[context.function].name.clone(),
                    key: context.key.clone(),
                    root: context.parent.is_none(),
                    merged: context.fallback,
                })
                .collect(),
            calls: self
                .calls
                .iter()
                .map(|&(parent, child, operation)| super::comparison::Call {
                    parent,
                    child,
                    operation,
                })
                .collect(),
            complete: self.graph.failure.is_none(),
        };
        let report = Report {
            mode: provider,
            root_work,
            comparison_inputs,
            comparison_work: 0,
            comparison_failure: None,
            legacy_clones: Vec::new(),
            sites,
            values,
            slots,
            functions,
            frontiers,
            outcomes,
            captures,
            store_versions,
            retentions,
            event_changes,
            memory_events,
            context_membership_visits: self.context_membership_visits,
            proofs: lifetimes.proofs,
            alias_classes: self.graph.classes(),
            class_holders: if self.graph.failure.is_some() {
                Vec::new()
            } else {
                retention.class_holders(&self.graph)
            },
            operations: self.operations,
            contexts: self.contexts.len(),
            nodes: self.graph.values.len(),
            work: self.graph.work,
            work_limit: self.graph.work_limit,
            edges: self.graph.edges,
            edge_limit: self.graph.edge_limit,
            stages: self.stages,
            state_changes: self
                .graph
                .values
                .iter()
                .map(|value| value.changes)
                .collect(),
            state_change_limit: self.graph.state_change_limit(),
            failure: self.graph.failure,
        };
        Placement {
            plan,
            cohorts,
            embedded,
            work,
            report: Some(report),
        }
    }
}
