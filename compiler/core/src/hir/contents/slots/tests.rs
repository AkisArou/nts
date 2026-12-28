use super::{Aliases, Fresh, Inputs, Returned, Slot, freshness};
use crate::hir::{self, ForeignReleases, Func, OpKind, ValueId};
use crate::hir::{Absent, Block, Callee, HirType, Op, Param, Terminator};
use nts_diagnostics::{Location, SourceId, Span};
use nts_semantic_schema::{Origin, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

pub(super) fn fixture() -> Func {
    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let object = HirType::Managed(hir::ManagedType::Object(TypeId(1)));
    let mut func = Func {
        name: "slots".to_owned(),
        params: Vec::new(),
        return_type: object.clone(),
        written_return: None,
        validation: None,
        written_return_elements: Vec::new(),
        result_absent: Absent::Impossible,
        values: Vec::new(),
        blocks: Vec::new(),
        origin: origin.clone(),
        exported: false,
        raises: false,
        initializes_receiver: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: FxHashMap::default(),
    };
    for (kind, ty) in [
        (OpKind::Param(0), object.clone()),
        (OpKind::Param(1), object.clone()),
        (OpKind::ConstNull, object.clone()),
        (
            OpKind::FieldSet {
                object: ValueId(0),
                field: 0,
                value: ValueId(2),
            },
            HirType::Void,
        ),
        (
            OpKind::FieldSet {
                object: ValueId(1),
                field: 0,
                value: ValueId(1),
            },
            HirType::Void,
        ),
        (OpKind::BlockParam(0), object.clone()),
        (OpKind::ConstBool(true), HirType::Bool),
        (
            OpKind::Call {
                callee: Callee::External("unknown".to_owned()),
                args: Vec::new(),
                frame: None,
            },
            HirType::Void,
        ),
    ] {
        func.values.push(Op {
            kind,
            ty,
            origin: origin.clone(),
        });
    }
    func.params = vec![
        Param {
            name: "a".into(),
            ty: object.clone(),
            origin: origin.clone(),
            shape: hir::ParamShape::Ordinary,
            known: hir::facts::Facts::TOP,
            written: None,
        },
        Param {
            name: "b".into(),
            ty: object,
            origin,
            shape: hir::ParamShape::Ordinary,
            known: hir::facts::Facts::TOP,
            written: None,
        },
    ];
    func
}

/// An object on the heap: neither in the frame nor in a cohort's region.
fn heap_object() -> OpKind {
    OpKind::ObjectNew {
        frame: false,
        region: None,
    }
}

fn observe(state: &mut Fresh, func: &Func, id: u32) {
    let id = ValueId(id);
    state.observe(
        func,
        id,
        &func.value(id).kind,
        &FxHashSet::default(),
        &Returned::default(),
        &Inputs::of(func, &[], &[], &ForeignReleases::default()),
    );
}

#[test]
fn explicit_null_is_killed_by_a_write_through_an_unknown_alias() {
    let func = fixture();
    let mut state = Fresh::default();
    observe(&mut state, &func, 3);
    assert!(state.known_zero(ValueId(0), Slot::Field(0)));
    observe(&mut state, &func, 4);
    assert!(!state.known_zero(ValueId(0), Slot::Field(0)));
}

#[test]
fn a_confined_allocation_write_keeps_a_parameters_null_field() {
    let mut func = fixture();
    func.values[1].kind = heap_object();
    let mut state = Fresh::default();
    observe(&mut state, &func, 1);
    observe(&mut state, &func, 3);
    observe(&mut state, &func, 4);
    assert!(
        state.known_zero(ValueId(0), Slot::Field(0)),
        "the allocation happened after the parameter arrived"
    );
}

fn an_alias_of_a_confined_allocation_loses_its_null(phi: bool) {
    let mut func = fixture();
    func.values[1].kind = heap_object();
    if phi {
        func.blocks = vec![
            Block {
                params: vec![],
                ops: vec![],
                terminator: Terminator::Jump {
                    target: hir::BlockId(1),
                    args: vec![ValueId(1)],
                },
            },
            Block {
                params: vec![ValueId(5)],
                ops: vec![],
                terminator: Terminator::Return(None),
            },
        ];
    } else {
        func.values[5].kind = OpKind::Convert(ValueId(1));
    }
    func.values.push(Op {
        kind: OpKind::FieldSet {
            object: ValueId(5),
            field: 0,
            value: ValueId(2),
        },
        ty: HirType::Void,
        origin: func.origin.clone(),
    });
    let mut state = Fresh::default();
    observe(&mut state, &func, 1);
    if phi {
        state = state.across(&[ValueId(5)], &[ValueId(1)], &Aliases::of(&func));
    }
    observe(&mut state, &func, 8);
    assert!(state.known_zero(ValueId(5), Slot::Field(0)));
    observe(&mut state, &func, 4);
    assert!(
        !state.known_zero(ValueId(5), Slot::Field(0)),
        "an alias ceiling destroys facts even for a confined writer"
    );
}

#[test]
fn a_converted_alias_of_a_confined_allocation_loses_its_null() {
    an_alias_of_a_confined_allocation_loses_its_null(false);
}

#[test]
fn a_phi_alias_of_a_confined_allocation_loses_its_null() {
    an_alias_of_a_confined_allocation_loses_its_null(true);
}

#[test]
fn storing_an_allocation_into_a_parameter_ends_its_confinement() {
    let mut func = fixture();
    func.values[1].kind = heap_object();
    for kind in [
        OpKind::FieldSet {
            object: ValueId(0),
            field: 1,
            value: ValueId(2),
        },
        OpKind::FieldSet {
            object: ValueId(0),
            field: 0,
            value: ValueId(1),
        },
        OpKind::FieldSet {
            object: ValueId(1),
            field: 1,
            value: ValueId(1),
        },
    ] {
        func.values.push(Op {
            kind,
            ty: HirType::Void,
            origin: func.origin.clone(),
        });
    }
    let mut state = Fresh::default();
    observe(&mut state, &func, 1);
    observe(&mut state, &func, 8);
    observe(&mut state, &func, 9);
    assert!(
        !state.known_zero(ValueId(0), Slot::Field(0)),
        "out.first is now occupied"
    );
    assert!(
        state.known_zero(ValueId(0), Slot::Field(1)),
        "the outer store leaves out.second null"
    );
    assert!(
        state.escaped.contains(&ValueId(1)),
        "the stored entry is escaped immediately"
    );
    observe(&mut state, &func, 10);
    assert!(
        !state.known_zero(ValueId(0), Slot::Field(1)),
        "a later escaped write must blanket-invalidate out.second too"
    );
}

#[test]
fn an_open_call_without_arguments_can_still_mutate_an_aliased_field() {
    let func = fixture();
    let mut state = Fresh::default();
    observe(&mut state, &func, 3);
    observe(&mut state, &func, 7);
    assert!(!state.known_zero(ValueId(0), Slot::Field(0)));
}

#[test]
fn a_catalogued_string_append_preserves_explicit_null_fields() {
    assert!(hir::runtime::stores_nothing("nts_str_append_number"));
    let mut func = fixture();
    func.values.push(Op {
        kind: OpKind::ConstString("prefix".into()),
        ty: HirType::Managed(hir::ManagedType::String),
        origin: func.origin.clone(),
    });
    func.values.push(Op {
        kind: OpKind::ConstFloat(3.0),
        ty: HirType::Float { bits: 64 },
        origin: func.origin.clone(),
    });
    func.values[7].kind = OpKind::Call {
        callee: Callee::External("nts_str_append_number".into()),
        args: vec![ValueId(8), ValueId(9)],
        frame: None,
    };
    func.values[7].ty = HirType::Managed(hir::ManagedType::String);
    let mut state = Fresh::default();
    observe(&mut state, &func, 3);
    observe(&mut state, &func, 7);
    assert!(state.known_zero(ValueId(0), Slot::Field(0)));
    assert!(state.initializing(&func, &func.values[3].kind));
}

#[test]
fn a_callback_or_an_external_writer_keeps_its_old_value_release() {
    for (name, args) in [
        ("nts_checkpoint", vec![]),
        ("external_slot_writer", vec![ValueId(0)]),
    ] {
        assert!(
            !hir::runtime::stores_nothing(name),
            "a callback may reach a previously published holder, and a writer can reach its argument"
        );
        let mut func = fixture();
        func.values[7].kind = OpKind::Call {
            callee: Callee::External(name.into()),
            args,
            frame: None,
        };
        let mut state = Fresh::default();
        observe(&mut state, &func, 3);
        assert!(state.known_zero(ValueId(0), Slot::Field(0)));
        observe(&mut state, &func, 7);
        assert!(
            !state.initializing(&func, &func.values[3].kind),
            "{name} must keep the old-slot load/release"
        );
    }
}

#[test]
fn fields_and_array_elements_have_separate_slot_keys() {
    let mut state = Fresh::default();
    state.zero.insert(ValueId(0), Slot::Field(0));
    assert!(state.known_zero(ValueId(0), Slot::Field(0)));
    assert!(!state.known_zero(ValueId(0), Slot::Element(0)));
}

#[test]
fn a_phi_rebinds_the_fact_and_drops_the_previous_iterations_value() {
    let func = fixture();
    let mut state = Fresh::default();
    observe(&mut state, &func, 3);
    let carried = state.across(&[ValueId(5)], &[ValueId(0)], &Aliases::of(&func));
    assert!(carried.known_zero(ValueId(5), Slot::Field(0)));
    let rebound = carried.across(&[ValueId(5)], &[ValueId(1)], &Aliases::of(&func));
    assert!(!rebound.known_zero(ValueId(5), Slot::Field(0)));
}

fn forwarded_fresh_fixture() -> Func {
    let mut func = fixture();
    func.values[0].kind = heap_object();
    func.values[4].kind = OpKind::FieldSet {
        object: ValueId(5),
        field: 0,
        value: ValueId(1),
    };
    func.blocks = vec![
        Block {
            params: Vec::new(),
            ops: vec![ValueId(0), ValueId(1)],
            terminator: Terminator::Jump {
                target: hir::BlockId(1),
                args: vec![ValueId(0)],
            },
        },
        Block {
            params: vec![ValueId(5)],
            ops: vec![ValueId(5), ValueId(4)],
            terminator: Terminator::Return(Some(ValueId(0))),
        },
    ];
    func
}

#[test]
fn a_store_through_a_forwarded_fresh_base_invalidates_its_original_name() {
    let func = forwarded_fresh_fixture();
    let mut state = Fresh::default();
    observe(&mut state, &func, 0);
    let mut carried = state.across(&[ValueId(5)], &[ValueId(0)], &Aliases::of(&func));
    assert!(carried.known_zero(ValueId(0), Slot::Field(0)));
    assert!(carried.known_zero(ValueId(5), Slot::Field(0)));
    observe(&mut carried, &func, 4);
    assert!(
        !carried.known_zero(ValueId(0), Slot::Field(0)),
        "the original allocation and its phi name can alias"
    );
}

#[test]
fn allocating_again_separates_the_new_value_from_the_previous_phi_identity() {
    let func = forwarded_fresh_fixture();
    let mut state = Fresh::default();
    observe(&mut state, &func, 0);
    let mut carried = state.across(&[ValueId(5)], &[ValueId(0)], &Aliases::of(&func));
    // The allocation executes again in the next loop iteration. The phi still
    // names the previous object; it cannot name the object just allocated.
    observe(&mut carried, &func, 0);
    observe(&mut carried, &func, 4);
    assert!(
        carried.known_zero(ValueId(0), Slot::Field(0)),
        "a write to the previous iteration's object cannot populate the new allocation"
    );
}

fn two_phi_fixture() -> Func {
    let mut func = forwarded_fresh_fixture();
    func.values.push(Op {
        kind: OpKind::BlockParam(1),
        ty: func.value(ValueId(0)).ty.clone(),
        origin: func.origin.clone(),
    });
    func.blocks[0].terminator = Terminator::Jump {
        target: hir::BlockId(1),
        args: vec![ValueId(0), ValueId(1)],
    };
    func.blocks[1].params = vec![ValueId(5), ValueId(8)];
    func.blocks[1].terminator = Terminator::Jump {
        target: hir::BlockId(1),
        args: vec![ValueId(8), ValueId(5)],
    };
    func
}

fn field_write(object: u32) -> OpKind {
    OpKind::FieldSet {
        object: ValueId(object),
        field: 0,
        value: ValueId(1),
    }
}

#[test]
fn simultaneous_phi_swap_carries_the_old_identities_before_rebinding() {
    let mut func = two_phi_fixture();
    func.values[1].kind = heap_object();
    let ceiling = Aliases::of(&func);
    let mut state = Fresh::default();
    observe(&mut state, &func, 0);
    observe(&mut state, &func, 1);
    let state = state.across(
        &[ValueId(5), ValueId(8)],
        &[ValueId(0), ValueId(1)],
        &ceiling,
    );
    let mut swapped = state.across(
        &[ValueId(5), ValueId(8)],
        &[ValueId(8), ValueId(5)],
        &ceiling,
    );
    observe(&mut swapped, &func, 4);
    assert!(
        swapped.initializing(&func, &field_write(0)),
        "the other allocation's slot stays null"
    );
    assert!(
        !swapped.initializing(&func, &field_write(1)),
        "the written original must release its old value"
    );
}

#[test]
fn reallocating_one_view_preserves_the_other_views_old_identity() {
    let mut func = two_phi_fixture();
    if let Terminator::Jump { args, .. } = &mut func.blocks[0].terminator {
        *args = vec![ValueId(0), ValueId(0)];
    }
    let ceiling = Aliases::of(&func);
    let mut state = Fresh::default();
    observe(&mut state, &func, 0);
    let mut state = state.across(
        &[ValueId(5), ValueId(8)],
        &[ValueId(0), ValueId(0)],
        &ceiling,
    );
    observe(&mut state, &func, 0);
    observe(&mut state, &func, 4);
    assert!(
        state.initializing(&func, &field_write(0)),
        "the allocation creates a new null slot"
    );
    assert!(
        !state.initializing(&func, &field_write(8)),
        "the surviving old view keeps its release"
    );
}

#[test]
fn a_branch_allocation_meeting_an_occupied_older_alias_keeps_its_release() {
    let mut func = two_phi_fixture();
    func.values[1].kind = heap_object();
    // The join's first parameter can be either allocation.
    func.blocks[0].terminator = Terminator::Branch {
        cond: ValueId(6),
        then_target: hir::BlockId(1),
        then_args: vec![ValueId(0), ValueId(1)],
        else_target: hir::BlockId(1),
        else_args: vec![ValueId(1), ValueId(0)],
    };
    let ceiling = Aliases::of(&func);
    let mut older = Fresh::default();
    observe(&mut older, &func, 0);
    older.observe(
        &func,
        ValueId(4),
        &field_write(0),
        &FxHashSet::default(),
        &Returned::default(),
        &Inputs::of(&func, &[], &[], &ForeignReleases::default()),
    );
    let mut allocated = older.clone();
    observe(&mut allocated, &func, 1);
    let new_path = allocated.across(&[ValueId(5)], &[ValueId(1)], &ceiling);
    let old_path = older.across(&[ValueId(5)], &[ValueId(0)], &ceiling);
    let joined = new_path.both(&old_path);
    assert!(
        !joined.initializing(&func, &field_write(5)),
        "the older occupied path must keep its old-value release"
    );
}

#[test]
fn escaping_a_forwarded_fresh_base_gives_up_its_whole_component() {
    let mut func = forwarded_fresh_fixture();
    func.values[7].kind = OpKind::Call {
        callee: Callee::External("unknown".into()),
        args: vec![ValueId(5)],
        frame: None,
    };
    let mut state = Fresh::default();
    observe(&mut state, &func, 0);
    let mut carried = state.across(&[ValueId(5)], &[ValueId(0)], &Aliases::of(&func));
    observe(&mut carried, &func, 7);
    assert!(!carried.known_zero(ValueId(0), Slot::Field(0)));
}

#[test]
fn an_indexed_write_invalidates_forwarded_fresh_slots_too() {
    let mut func = forwarded_fresh_fixture();
    func.values[6].kind = OpKind::ConstInt(0);
    func.values[4].kind = OpKind::ArraySet {
        array: ValueId(5),
        index: ValueId(6),
        value: ValueId(1),
        checked: true,
    };
    let mut state = Fresh::default();
    observe(&mut state, &func, 0);
    let mut carried = state.across(&[ValueId(5)], &[ValueId(0)], &Aliases::of(&func));
    assert!(carried.known_zero(ValueId(0), Slot::Element(0)));
    observe(&mut carried, &func, 4);
    assert!(!carried.known_zero(ValueId(0), Slot::Element(0)));
    // One difference: an unnameable index destroys authority for every slot.
    func.values[6].kind = OpKind::Param(2);
    observe(&mut carried, &func, 4);
    assert!(!carried.known_zero(ValueId(0), Slot::Element(1)));
}

fn advancing_array() -> Func {
    let mut func = fixture();
    let entry = func.return_type.clone();
    let array = HirType::Managed(hir::ManagedType::Array(Box::new(entry.clone())));
    let number = HirType::NUMBER;
    let origin = func.origin.clone();
    let slot = ValueId(3);
    func.params.clear();
    func.return_type = array.clone();
    func.values = [
        (OpKind::ConstFloat(4.0), number.clone()),
        (
            OpKind::ArrayNew {
                length: ValueId(0),
                fill: hir::ArrayFill::Holes,
                region: None,
            },
            array,
        ),
        (OpKind::ConstFloat(0.0), number.clone()),
        (OpKind::BlockParam(0), number.clone()),
        (OpKind::Length(ValueId(1)), number.clone()),
        (
            OpKind::Binary {
                op: hir::BinOp::Lt,
                lhs: slot,
                rhs: ValueId(4),
            },
            HirType::Bool,
        ),
        (heap_object(), entry),
        (
            OpKind::ArraySet {
                array: ValueId(1),
                index: slot,
                value: ValueId(6),
                checked: true,
            },
            HirType::Void,
        ),
        (OpKind::ConstFloat(1.0), number.clone()),
        (
            OpKind::Binary {
                op: hir::BinOp::Add,
                lhs: slot,
                rhs: ValueId(8),
            },
            number,
        ),
        (OpKind::ConstBool(true), HirType::Bool),
    ]
    .into_iter()
    .map(|(kind, ty)| Op {
        kind,
        ty,
        origin: origin.clone(),
    })
    .collect();
    let branch = |condition, target| Terminator::Branch {
        cond: ValueId(condition),
        then_target: hir::BlockId(target),
        then_args: vec![],
        else_target: hir::BlockId(4),
        else_args: vec![],
    };
    func.blocks = vec![
        Block {
            params: vec![],
            ops: vec![ValueId(0), ValueId(1), ValueId(2)],
            terminator: Terminator::Jump {
                target: hir::BlockId(1),
                args: vec![ValueId(2)],
            },
        },
        Block {
            params: vec![slot],
            ops: vec![ValueId(4), ValueId(5)],
            terminator: branch(5, 2),
        },
        Block {
            params: vec![],
            ops: vec![ValueId(6), ValueId(7), ValueId(10)],
            terminator: branch(10, 3),
        },
        Block {
            params: vec![],
            ops: vec![ValueId(8), ValueId(9)],
            terminator: Terminator::Jump {
                target: hir::BlockId(1),
                args: vec![ValueId(9)],
            },
        },
        Block {
            params: vec![],
            ops: vec![],
            terminator: Terminator::Return(Some(ValueId(1))),
        },
    ];
    func
}

fn initializes_index(func: &Func) -> bool {
    let inputs = Inputs::of(func, &[], &[], &ForeignReleases::default());
    let harmless = FxHashSet::default();
    let returned = Returned::default();
    let analysis = freshness(
        func,
        &[],
        &harmless,
        &FxHashSet::default(),
        &returned,
        &inputs,
    );
    let mut state = analysis.entering[2].clone();
    for &id in &func.blocks[2].ops {
        state.before(id, &inputs);
        if id == ValueId(7) {
            return state.initializing_at(func, id, &inputs);
        }
        state.observe(
            func,
            id,
            &func.value(id).kind,
            &harmless,
            &returned,
            &inputs,
        );
    }
    panic!("the store is in block 2");
}

#[test]
fn a_float_index_advances_exactly_under_the_array_length_bound() {
    let mut func = advancing_array();
    assert!(
        initializes_index(&func),
        "an early return never retries the store"
    );
    func.values[4].kind = OpKind::ConstFloat(9_007_199_254_740_994.0);
    assert!(
        !initializes_index(&func),
        "at 2^53 a double can stop advancing"
    );
}

#[test]
fn a_retry_edge_keeps_the_release() {
    let mut func = advancing_array();
    // The failed path originally left the loop. Its handler now retries with
    // the same counter; only the successful path goes through the increment.
    func.blocks[2].terminator = Terminator::Branch {
        cond: ValueId(10),
        then_target: hir::BlockId(3),
        then_args: vec![],
        else_target: hir::BlockId(1),
        else_args: vec![ValueId(3)],
    };
    assert!(!initializes_index(&func));
}

fn append_op(func: &mut Func, kind: OpKind, ty: HirType) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind,
        ty,
        origin: func.origin.clone(),
    });
    id
}

#[test]
fn an_advance_from_a_captured_counter_keeps_the_release() {
    let mut func = advancing_array();
    let update = append_op(
        &mut func,
        OpKind::Call {
            callee: Callee::Direct("update_counter_cell".into()),
            args: vec![ValueId(6)],
            frame: None,
        },
        HirType::Void,
    );
    let captured = append_op(
        &mut func,
        OpKind::FieldGet {
            object: ValueId(6),
            field: 0,
        },
        HirType::NUMBER,
    );
    func.blocks[3].ops.splice(0..0, [update, captured]);
    func.values[9].kind = OpKind::Binary {
        op: hir::BinOp::Add,
        lhs: captured,
        rhs: ValueId(8),
    };
    assert!(!initializes_index(&func));
}

#[test]
fn a_length_writer_keeps_the_release() {
    let mut func = advancing_array();
    let length = append_op(
        &mut func,
        OpKind::Call {
            callee: Callee::External("nts_array_set_length_ref".into()),
            args: vec![ValueId(1), ValueId(2)],
            frame: None,
        },
        HirType::Void,
    );
    func.blocks[3].ops.insert(0, length);
    assert!(!initializes_index(&func));
}

#[test]
fn a_published_array_keeps_the_release() {
    let mut func = advancing_array();
    let publish = append_op(
        &mut func,
        OpKind::GlobalSet {
            global: 0,
            value: ValueId(1),
        },
        HirType::Void,
    );
    func.blocks[0].ops.push(publish);
    assert!(!initializes_index(&func));
}

#[test]
fn a_prefilled_slot_keeps_the_release() {
    let mut func = advancing_array();
    let put = append_op(
        &mut func,
        OpKind::ArraySet {
            array: ValueId(1),
            index: ValueId(2),
            value: ValueId(6),
            checked: true,
        },
        HirType::Void,
    );
    func.blocks[0].ops.extend([ValueId(6), put]);
    func.blocks[2].ops.remove(0);
    assert!(!initializes_index(&func));
}

#[test]
fn every_predecessor_must_establish_the_null_before_a_join() {
    let func = fixture();
    let mut cleared = Fresh::default();
    observe(&mut cleared, &func, 3);
    let unknown = Fresh::default();
    assert!(
        !cleared
            .both(&unknown)
            .known_zero(ValueId(0), Slot::Field(0))
    );
    assert!(
        cleared
            .both(&cleared)
            .known_zero(ValueId(0), Slot::Field(0))
    );
}

#[test]
fn block_storage_order_does_not_make_a_conditional_store_dominate_a_return() {
    let mut func = fixture();
    // Block 2 clears a; block 1 can be reached with or without that clear.
    // The physical block scan used by the old return summary saw the clear.
    func.blocks = vec![
        Block {
            params: Vec::new(),
            ops: vec![ValueId(0), ValueId(1), ValueId(2), ValueId(6)],
            terminator: Terminator::Branch {
                cond: ValueId(6),
                then_target: hir::BlockId(2),
                then_args: Vec::new(),
                else_target: hir::BlockId(1),
                else_args: vec![ValueId(0)],
            },
        },
        Block {
            params: vec![ValueId(5)],
            ops: vec![ValueId(5)],
            terminator: Terminator::Return(Some(ValueId(5))),
        },
        Block {
            params: Vec::new(),
            ops: vec![ValueId(3)],
            terminator: Terminator::Jump {
                target: hir::BlockId(1),
                args: vec![ValueId(0)],
            },
        },
    ];
    let analysis = freshness(
        &func,
        &[],
        &FxHashSet::default(),
        &FxHashSet::default(),
        &Returned::default(),
        &Inputs::of(&func, &[], &[], &ForeignReleases::default()),
    );
    assert!(!analysis.entering[1].known_zero(ValueId(5), Slot::Field(0)));
    // One difference: both paths run the clear before joining.
    if let Terminator::Branch {
        else_target,
        else_args,
        ..
    } = &mut func.blocks[0].terminator
    {
        *else_target = hir::BlockId(2);
        else_args.clear();
    }
    let analysis = freshness(
        &func,
        &[],
        &FxHashSet::default(),
        &FxHashSet::default(),
        &Returned::default(),
        &Inputs::of(&func, &[], &[], &ForeignReleases::default()),
    );
    assert!(analysis.entering[1].known_zero(ValueId(5), Slot::Field(0)));
}

#[test]
fn only_closed_roots_prune_a_new_borrowed_adapter_before_counting() {
    use camino::Utf8Path;
    use hir::reachable::OwnedRoots;
    use nts_frontend_ts::Frontend;

    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs/a-direct-call-hands-an-argument-to-a-published-method/tsconfig.json")
        .canonicalize_utf8()
        .expect("the publication controls are checked in");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("the publication snapshot captures");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let mut base = hir::prepare_with(
        &snapshot,
        &hir::Options::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal),
    )
    .expect("the publication controls prepare before counting")
    .program;
    // Entry materialization runs before native dispatch planning. The NoGC
    // preparation supplies its producer graph; discard that later cache before
    // exercising the pre-count root boundary directly. The native string
    // storage proofs and the loop views are the same kind of later cache.
    base.native_dispatch = None;
    base.inline_strings = hir::string_storage::Proofs::default();
    base.string_views = hir::string_units::Views::default();
    base.array_views = hir::array_storage::Views::default();
    let options = hir::PreparationOptions {
        provider: hir::Memory::ReferenceCounting,
        ..hir::PreparationOptions::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal)
    };
    let entries = vec!["direct".to_owned(), "module#init".to_owned()];
    for (label, roots) in [
        ("unknown", None),
        ("every-export", Some(OwnedRoots::EveryExport)),
        ("open", Some(OwnedRoots::Declared(entries.clone()))),
        ("entry", Some(OwnedRoots::Entry(entries))),
    ] {
        let mut program = base.clone();
        program.roots = roots;
        let foreign_counts = hir::own::holds_foreign_counts(&program);
        let provided = hir::provide(
            &mut program,
            &options,
            false,
            foreign_counts,
            &mut Vec::new(),
            None,
        )
        .expect("counting accepts the chosen root contract");
        program.provider = hir::Memory::ReferenceCounting;
        assert!(provided.entry_decisions.iter().any(|decision| {
            decision.kind == hir::own::EntryDecisionKind::Implementation
                && hir::own::source_name(&decision.function) == "publish"
        }));
        // --nocapture makes the real program bytes available for the committed
        // prune-isolation control; ordinary test runs retain captured output.
        println!("ROOT-PROOF-BEGIN {label}\n{program:#?}\nROOT-PROOF-END {label}");
        let names: FxHashSet<_> = program
            .funcs
            .iter()
            .map(|func| func.name.as_str())
            .collect();
        if label == "entry" {
            assert!(names.contains("direct"));
            assert!(names.contains("@consuming:publish"));
            assert!(
                !names.contains("publish"),
                "a closed caller reaches only the private body"
            );
        } else {
            for func in &base.funcs {
                assert!(
                    names.contains(func.name.as_str()),
                    "{label} must retain source entry {}",
                    func.name
                );
            }
        }
    }
}

fn an_unattributable_writer_kills_the_null(kind: OpKind) {
    let mut func = fixture();
    let id = ValueId(u32::try_from(func.values.len()).expect("small fixture"));
    func.values.push(Op {
        kind,
        ty: HirType::Void,
        origin: func.origin.clone(),
    });
    let mut state = Fresh::default();
    observe(&mut state, &func, 3);
    assert!(state.known_zero(ValueId(0), Slot::Field(0)));
    state.observe(
        &func,
        id,
        &func.value(id).kind,
        &FxHashSet::default(),
        &Returned::default(),
        &Inputs::of(&func, &[], &[], &ForeignReleases::default()),
    );
    assert!(!state.known_zero(ValueId(0), Slot::Field(0)));
}

#[test]
fn an_open_field_store_kills_the_null() {
    an_unattributable_writer_kills_the_null(OpKind::OpenFieldSet {
        object: ValueId(1),
        arms: vec![hir::FieldArm {
            ty: TypeId(1),
            field: 0,
        }],
        value: ValueId(1),
    });
}

#[test]
fn a_native_store_kills_the_null() {
    an_unattributable_writer_kills_the_null(OpKind::NativeStore {
        pointer: ValueId(1),
        index: ValueId(6),
        value: ValueId(1),
    });
}

#[test]
fn a_native_bit_store_kills_the_null() {
    an_unattributable_writer_kills_the_null(OpKind::NativeBitStore {
        pointer: ValueId(1),
        field: 0,
        value: ValueId(1),
    });
}

#[test]
fn a_native_copy_kills_the_null() {
    an_unattributable_writer_kills_the_null(OpKind::NativeCopy {
        destination: ValueId(1),
        source: ValueId(0),
    });
}

fn foreign_type() -> HirType {
    HirType::NativePointer(hir::native::Pointee::Opaque(hir::native::Handle {
        tag: "ReentrantObject".into(),
        ancestors: Vec::new(),
        family: hir::native::Family::GObject,
        interface: false,
        spelling: hir::native::Spelling::Tag,
    }))
}

#[test]
fn foreign_field_cleanup_keeps_a_later_old_value_release() {
    for foreign in [false, true] {
        let mut func = fixture();
        let mut null = func.values[2].clone();
        if foreign {
            null.ty = foreign_type();
        }
        func.values.push(null);
        func.values.push(Op {
            kind: OpKind::FieldSet {
                object: ValueId(1),
                field: 1,
                value: ValueId(8),
            },
            ty: HirType::Void,
            origin: func.origin.clone(),
        });
        let mut state = Fresh::default();
        observe(&mut state, &func, 3);
        assert!(state.initializing(&func, &func.values[3].kind));
        observe(&mut state, &func, 9);
        assert_eq!(
            state.initializing(&func, &func.values[3].kind),
            !foreign,
            "field 0's later store must release its old value after foreign field 1 cleanup can re-enter"
        );
    }
}

#[test]
fn a_foreign_retain_before_store_invalidates_its_old_null_proof() {
    let mut func = fixture();
    func.values[1].ty = foreign_type();
    func.values[4].kind = OpKind::FieldSet {
        object: ValueId(0),
        field: 0,
        value: ValueId(1),
    };
    let mut state = Fresh::default();
    observe(&mut state, &func, 3);
    assert!(state.initializing(&func, &func.values[4].kind));
    state.before(
        ValueId(4),
        &Inputs::of(&func, &[], &[], &ForeignReleases::default()),
    );
    assert!(!state.initializing(&func, &func.values[4].kind));
}

#[test]
fn explicit_native_counts_destroy_null_authority() {
    an_unattributable_writer_kills_the_null(OpKind::Retain(ValueId(1)));
    an_unattributable_writer_kills_the_null(OpKind::Release(ValueId(1)));
}

#[test]
fn an_erased_globals_old_type_can_reenter_when_the_new_value_is_managed() {
    let mut func = fixture();
    func.values.push(Op {
        kind: OpKind::GlobalSet {
            global: 0,
            value: ValueId(1),
        },
        ty: HirType::Void,
        origin: func.origin.clone(),
    });
    let globals = [hir::Global {
        name: "hostValue".into(),
        ty: HirType::Erased,
        written: None,
        constant: false,
        initial: 0.0,
        exported: false,
        deferred: true,
        origin: func.origin.clone(),
    }];
    let inputs = Inputs::of(&func, &[], &globals, &ForeignReleases::default());
    assert!(!inputs.before(ValueId(8)));
    assert!(inputs.cleanup(ValueId(8)));
    let mut state = Fresh::default();
    observe(&mut state, &func, 3);
    state.observe(
        &func,
        ValueId(8),
        &func.values[8].kind,
        &FxHashSet::default(),
        &Returned::default(),
        &inputs,
    );
    assert!(!state.initializing(&func, &func.values[3].kind));
}

#[test]
fn an_identity_preserving_view_cannot_leave_original_freshness_authoritative() {
    let mut func = fixture();
    func.values[0].kind = heap_object();
    func.values[5].kind = OpKind::Convert(ValueId(0));
    func.values[4].kind = field_write(5);
    let mut state = Fresh::default();
    observe(&mut state, &func, 0);
    observe(&mut state, &func, 5);
    observe(&mut state, &func, 4);
    assert!(
        !state.initializing(&func, &field_write(0)),
        "a store through Convert's identity must keep the original field's release"
    );
}

#[test]
fn post_call_foreign_cleanup_invalidates_the_new_return_fact() {
    for foreign in [false, true] {
        let mut func = fixture();
        func.values[1].ty = if foreign {
            foreign_type()
        } else {
            func.values[0].ty.clone()
        };
        func.values[7].kind = OpKind::Call {
            callee: Callee::Direct("clear".into()),
            args: vec![ValueId(1)],
            frame: None,
        };
        func.values[7].ty = func.values[0].ty.clone();
        let inputs = Inputs::of(&func, &[], &[], &ForeignReleases::default());
        let returned = FxHashMap::from_iter([("clear".into(), FxHashSet::from_iter([0]))]);
        let mut state = Fresh::default();
        state.observe(
            &func,
            ValueId(7),
            &func.values[7].kind,
            &FxHashSet::default(),
            &returned,
            &inputs,
        );
        assert_eq!(
            state.known_zero(ValueId(7), Slot::Field(0)),
            !foreign,
            "returned field 0 must lose its promise after caller-side native argument cleanup"
        );
    }
}

#[test]
fn delayed_foreign_cleanup_survives_a_writer_and_a_cfg_join() {
    for foreign in [false, true] {
        let mut func = fixture();
        func.values.push(Op {
            kind: OpKind::Call {
                callee: Callee::External("make".into()),
                args: Vec::new(),
                frame: None,
            },
            ty: if foreign {
                foreign_type()
            } else {
                func.values[0].ty.clone()
            },
            origin: func.origin.clone(),
        });
        func.values.push(Op {
            kind: OpKind::NativeCopy {
                destination: ValueId(0),
                source: ValueId(1),
            },
            ty: HirType::Void,
            origin: func.origin.clone(),
        });
        func.blocks = vec![
            Block {
                params: vec![],
                ops: vec![ValueId(0), ValueId(1), ValueId(2), ValueId(6)],
                terminator: Terminator::Branch {
                    cond: ValueId(6),
                    then_target: hir::BlockId(1),
                    then_args: vec![],
                    else_target: hir::BlockId(2),
                    else_args: vec![],
                },
            },
            Block {
                params: vec![],
                ops: vec![ValueId(8), ValueId(9)],
                terminator: Terminator::Jump {
                    target: hir::BlockId(3),
                    args: vec![],
                },
            },
            Block {
                params: vec![],
                ops: vec![],
                terminator: Terminator::Jump {
                    target: hir::BlockId(3),
                    args: vec![],
                },
            },
            Block {
                params: vec![],
                ops: vec![ValueId(3)],
                terminator: Terminator::Return(Some(ValueId(0))),
            },
        ];
        let inputs = Inputs::of(&func, &[], &[], &ForeignReleases::default());
        let analysis = freshness(
            &func,
            &[],
            &FxHashSet::default(),
            &FxHashSet::default(),
            &Returned::default(),
            &inputs,
        );
        let after = analysis.leaving[3].as_ref().expect("reachable return");
        assert_eq!(
            after.known_zero(ValueId(0), Slot::Field(0)),
            !foreign,
            "returned field 0 must consume native exit cleanup from either predecessor, including across a writer"
        );
    }
}

/// A managed value that leads to a handle is given up after its last read in
/// a block, never before a later one, so only that read ends the block's slot
/// facts. A terminator's read is no operation: the last operation before it
/// still charges the release, and its delayed cleanup ends the block. The
/// control's layout holds no handle, so no read of it charges one.
#[test]
fn only_the_last_read_in_a_block_can_give_up_a_foreign_holder() {
    for foreign in [false, true] {
        let mut func = fixture();
        let holder = HirType::Managed(hir::ManagedType::Object(TypeId(7)));
        let layouts = vec![hir::Layout {
            types: vec![TypeId(7)],
            name: "Holder".to_owned(),
            interfaces: Vec::new(),
            fields: vec![hir::Field {
                name: "h".to_owned().into(),
                ty: if foreign {
                    foreign_type()
                } else {
                    HirType::Bool
                },
                readonly: false,
                declared_by: None,
                written: None,
            }],
            methods: std::collections::BTreeMap::new(),
            base: None,
        }];
        let releases = hir::Program {
            layouts: layouts.clone(),
            ..hir::Program::default()
        }
        .foreign_releases();
        func.values = vec![
            Op {
                kind: OpKind::Param(0),
                ty: holder,
                origin: func.origin.clone(),
            },
            Op {
                kind: OpKind::Convert(ValueId(0)),
                ty: HirType::Bool,
                origin: func.origin.clone(),
            },
            Op {
                kind: OpKind::Convert(ValueId(0)),
                ty: HirType::Bool,
                origin: func.origin.clone(),
            },
        ];
        func.blocks = vec![Block {
            params: Vec::new(),
            ops: vec![ValueId(0), ValueId(1), ValueId(2)],
            terminator: Terminator::Return(Some(ValueId(0))),
        }];
        let inputs = Inputs::of(&func, &layouts, &[], &releases);
        assert!(
            !inputs.after(ValueId(0)),
            "read later: not given up at its definition"
        );
        // A parameter no block reads is never stored, so its caller's
        // reference is the one given up, after the call.
        let mut unread = func.clone();
        unread.blocks[0].ops = Vec::new();
        unread.blocks[0].terminator = Terminator::Return(None);
        let unread = Inputs::of(&unread, &layouts, &[], &releases);
        assert!(!unread.after(ValueId(0)), "an unread parameter");
        assert!(!unread.reenters(), "nothing in the body can re-enter");
        assert!(!inputs.after(ValueId(1)), "read again later in the block");
        assert_eq!(
            inputs.after(ValueId(2)),
            foreign,
            "the last operation that reads it, though the terminator reads it too"
        );
    }
}

/// rc releases a value after the last operation that reads anything leaning
/// on it, and which values lean depends on ownership the model does not know
/// yet. `s = h.s; n = s.length`: `n` reads `h` if `s` is a borrowed load, and
/// reads nothing of it if `s` took a count, so the release can follow either
/// operation, and both are charged. Through an operand rather than the value
/// itself, it can also follow the retain rc puts before the operation, so that
/// one is charged before too. The control's layout holds no handle.
#[test]
fn every_read_that_can_be_a_holders_last_is_charged() {
    for foreign in [false, true] {
        let mut func = fixture();
        let holder = HirType::Managed(hir::ManagedType::Object(TypeId(7)));
        let string = HirType::Managed(hir::ManagedType::String);
        let field = |name: &str, ty: HirType| hir::Field {
            name: name.to_owned().into(),
            ty,
            readonly: false,
            declared_by: None,
            written: None,
        };
        let layouts = vec![hir::Layout {
            types: vec![TypeId(7)],
            name: "Holder".to_owned(),
            interfaces: Vec::new(),
            fields: vec![
                field(
                    "h",
                    if foreign {
                        foreign_type()
                    } else {
                        HirType::Bool
                    },
                ),
                field("s", string.clone()),
            ],
            methods: std::collections::BTreeMap::new(),
            base: None,
        }];
        let releases = hir::Program {
            layouts: layouts.clone(),
            ..hir::Program::default()
        }
        .foreign_releases();
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: func.origin.clone(),
        };
        func.values = vec![
            op(OpKind::Param(0), holder),
            op(
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 1,
                },
                string,
            ),
            op(OpKind::Length(ValueId(1)), HirType::Float { bits: 64 }),
            op(OpKind::Convert(ValueId(2)), HirType::Bool),
        ];
        func.blocks = vec![Block {
            params: Vec::new(),
            ops: vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)],
            terminator: Terminator::Return(None),
        }];
        let inputs = Inputs::of(&func, &layouts, &[], &releases);
        assert!(
            !inputs.after(ValueId(0)),
            "named again later: not given up at its definition"
        );
        assert_eq!(inputs.after(ValueId(1)), foreign, "its last direct read");
        assert!(!inputs.before(ValueId(1)), "it names the holder itself");
        assert_eq!(
            inputs.after(ValueId(2)),
            foreign,
            "a read of a load out of it"
        );
        assert_eq!(
            inputs.before(ValueId(2)),
            foreign,
            "a read of something made from it can follow that thing's retain"
        );
        assert!(
            !inputs.after(ValueId(3)) && !inputs.before(ValueId(3)),
            "a number leans on nothing"
        );
    }
}

fn index(at: usize) -> u32 {
    u32::try_from(at).expect("a test-sized function")
}

fn id(at: usize) -> ValueId {
    ValueId(index(at))
}

/// `function f(h: Holder, ...hs: Holder[], t: string)`: `t` concatenated with
/// itself `chain` times, then `h.s` read once at the end; `holders` more
/// holders, each one's `s` folded into the chain at its own step when
/// `holders` is not zero. Every holder's layout leads to a handle.
fn holder_chain(chain: usize, holders: usize) -> (Func, Vec<hir::Layout>, ForeignReleases) {
    let mut func = fixture();
    let holder = HirType::Managed(hir::ManagedType::Object(TypeId(7)));
    let string = HirType::Managed(hir::ManagedType::String);
    let field = |name: &str, ty: HirType| hir::Field {
        name: name.to_owned().into(),
        ty,
        readonly: false,
        declared_by: None,
        written: None,
    };
    let layouts = vec![hir::Layout {
        types: vec![TypeId(7)],
        name: "Holder".to_owned(),
        interfaces: Vec::new(),
        fields: vec![field("h", foreign_type()), field("s", string.clone())],
        methods: std::collections::BTreeMap::new(),
        base: None,
    }];
    let releases = hir::Program {
        layouts: layouts.clone(),
        ..hir::Program::default()
    }
    .foreign_releases();
    let origin = func.origin.clone();
    let mut values: Vec<Op> = Vec::new();
    let mut push = |kind, ty| {
        values.push(Op {
            kind,
            ty,
            origin: origin.clone(),
        });
        id(values.len() - 1)
    };
    let first = push(OpKind::Param(0), holder.clone());
    let more: Vec<ValueId> = (1..=holders)
        .map(|at| push(OpKind::Param(index(at)), holder.clone()))
        .collect();
    let mut s = push(OpKind::Param(index(holders + 1)), string.clone());
    for step in 0..chain {
        let rhs = match more.get(step) {
            Some(&other) => push(
                OpKind::FieldGet {
                    object: other,
                    field: 1,
                },
                string.clone(),
            ),
            None => s,
        };
        s = push(
            OpKind::Binary {
                op: hir::BinOp::Concat,
                lhs: s,
                rhs,
            },
            string.clone(),
        );
    }
    push(
        OpKind::FieldGet {
            object: first,
            field: 1,
        },
        string,
    );
    func.blocks = vec![Block {
        params: Vec::new(),
        ops: (0..values.len()).map(id).collect(),
        terminator: Terminator::Return(None),
    }];
    func.values = values;
    (func, layouts, releases)
}

/// Ownership unsettled, every string leans on what it was made from, so each
/// link of a long chain leans on the whole chain before it. Asked afresh at
/// every operation that was quadratic beside a single handle holder, though
/// no link reaches the holder (#916's review: 16,000 links took 11 s and
/// 1.2 GB). Answered once per function and shared, the chain spends nothing
/// beyond the holder's own answer, and the only operation charged is the one
/// that reads the holder.
#[test]
fn a_long_derivation_beside_a_handle_holder_costs_no_reads() {
    let (func, layouts, releases) = holder_chain(20_000, 0);
    let frame_names =
        crate::hir::rc::last_use::frame_names(&func, &|_| None).expect("within liveness's budget");
    let mut marked = vec![false; func.values.len()];
    marked[0] = true;
    let mut budget = usize::MAX;
    assert!(
        crate::hir::rc::last_use::Reaching::of(&func, &frame_names, &marked, &mut budget).is_some()
    );
    assert_eq!(usize::MAX - budget, 1, "the holder's own answer, once");
    let inputs = Inputs::of(&func, &layouts, &[], &releases);
    let last = id(func.values.len() - 1);
    assert!(inputs.after(last), "the read of the holder");
    assert!(
        (1..func.values.len() - 1)
            .map(id)
            .all(|link| !inputs.after(link) && !inputs.before(link)),
        "no link of the chain reads the holder"
    );
}

/// The bound's control: each link folds in another holder, so link `i`
/// reaches `i` holders and any exact answer is quadratic. A few fit the
/// budget and are told apart; thousands exhaust it, and then every operation
/// is charged rather than the work growing with the product.
#[test]
fn many_handle_holders_meeting_many_readers_charge_every_operation() {
    for (holders, exact) in [(20, true), (3_000, false)] {
        let (func, layouts, releases) = holder_chain(holders, holders);
        let inputs = Inputs::of(&func, &layouts, &[], &releases);
        let before_first_read = id(holders + 1);
        assert_eq!(
            !inputs.after(before_first_read),
            exact,
            "{holders} holders: the string parameter is charged only past the budget"
        );
        if !exact {
            assert!(
                func.blocks[0]
                    .ops
                    .iter()
                    .all(|&op| inputs.before(op) && inputs.after(op))
            );
        }
    }
}

#[test]
fn indexed_invalidation_visits_affected_facts_and_blanket_twin_clears_all() {
    for count in [128, 4096] {
        let mut func = fixture();
        func.blocks.clear();
        func.values = (0..=count)
            .map(|_| Op {
                kind: OpKind::ConstNull,
                ty: func.return_type.clone(),
                origin: func.origin.clone(),
            })
            .collect();
        let aliases = std::sync::Arc::new(Aliases::of(&func));
        let mut zero = super::Written::default();
        let mut visits = 0;
        for at in 0..count {
            let base = ValueId(at);
            visits += zero.invalidate(Slot::Field(0), Some(base), &aliases);
            zero.insert(base, Slot::Field(0));
            zero.insert(base, Slot::Element(0));
        }
        assert_eq!(visits, 0, "unrelated allocations must not visit old facts");
        assert_eq!(zero.facts.len(), count as usize);
        assert_eq!(
            zero.invalidate(Slot::Field(0), Some(ValueId(0)), &aliases),
            1
        );
        assert_eq!(
            zero.invalidate(Slot::Field(0), None, &aliases),
            count as usize - 1
        );
        for at in 0..count {
            assert!(!zero.contains(ValueId(at), Slot::Field(0)));
            assert!(zero.contains(ValueId(at), Slot::Element(0)));
        }
        assert_eq!(
            zero.invalidate(Slot::Element(0), None, &aliases),
            count as usize
        );
        assert!(zero.facts.is_empty());

        // Same-component twin: every Convert can name the writer, so all of
        // its facts must be visited, even with the confinement proof.
        for op in func.values.iter_mut().skip(1) {
            op.kind = OpKind::Convert(ValueId(0));
        }
        let aliases = std::sync::Arc::new(Aliases::of(&func));
        for at in 0..count {
            zero.insert(ValueId(at), Slot::Field(0));
        }
        assert_eq!(
            zero.invalidate(Slot::Field(0), Some(ValueId(count)), &aliases),
            count as usize
        );
        assert!(zero.facts.is_empty());
    }
}

#[test]
fn indexed_facts_follow_phi_rebinding_intersections_and_removal() {
    let func = fixture();
    let aliases = std::sync::Arc::new(Aliases::of(&func));
    let mut original = super::Written::default();
    original.insert(ValueId(0), Slot::Field(0));
    original.insert(ValueId(0), Slot::Field(1));
    original.bind(&aliases);
    let mut carried = original.clone();
    carried.forget(ValueId(0));
    carried.carry(&original, ValueId(0), ValueId(1));
    carried.remove(ValueId(1), Slot::Field(1));
    let mut merged = carried.union(&original).intersection(&carried);
    assert_eq!(merged, carried);
    assert_eq!(
        merged.invalidate(Slot::Field(0), Some(ValueId(0)), &aliases),
        0
    );
    assert_eq!(
        merged.invalidate(Slot::Field(0), Some(ValueId(1)), &aliases),
        1
    );
    assert!(merged.facts.is_empty());
    carried.retain_bases(|base| *base != ValueId(1));
    assert_eq!(carried.invalidate(Slot::Field(0), None, &aliases), 0);
    carried.insert(ValueId(0), Slot::Field(1));
    carried.retain(|_, slot| slot != Slot::Field(1));
    assert_eq!(carried.invalidate(Slot::Field(1), None, &aliases), 0);
}
