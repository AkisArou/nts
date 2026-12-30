use super::*;
use crate::hir::{Absent, Block, Callee, Func, Op, Program, reachable::Roots};
use nts_diagnostics::{Location, SourceId, Span};
use nts_semantic_schema::Origin;
use rustc_hash::FxHashSet;

fn body(name: String, kind: OpKind) -> Func {
    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    let number = HirType::Float { bits: 64 };
    Func {
        name,
        params: Vec::new(),
        return_type: number.clone(),
        values: vec![Op {
            kind,
            ty: number,
            origin: origin.clone(),
        }],
        blocks: vec![Block {
            params: Vec::new(),
            ops: vec![ValueId(0)],
            terminator: Terminator::Return(Some(ValueId(0))),
        }],
        origin,
        exported: true,
        raises: false,
        initializes_receiver: false,
        async_result: None,
        frame: None,
        abstract_declaration: false,
        obligations: Vec::new(),
        exact: FxHashMap::default(),
        written_return: None,
        result_absent: Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    }
}

fn program(size: usize, chained: bool) -> Program {
    let mut funcs = vec![body("relay0".into(), OpKind::ConstFloat(7.0))];
    for index in 1..size {
        let target = if chained { index - 1 } else { 0 };
        funcs.push(body(
            format!("relay{index}"),
            OpKind::Call {
                callee: Callee::Direct(format!("relay{target}")),
                args: Vec::new(),
                frame: None,
            },
        ));
    }
    for index in 0..size {
        funcs.push(body(format!("independent{index}"), OpKind::ConstFloat(1.0)));
    }
    Program {
        funcs,
        ..Program::default()
    }
}

fn visits(size: usize, chained: bool) -> (usize, usize, u32) {
    let program = program(size, chained);
    let storage = crate::hir::fields::StorageGroups::build(&program);
    let outward = FxHashSet::default();
    let exposed = crate::hir::exposure::analyze(&storage, &outward);
    let inputs = Inputs {
        storage: &storage,
        exposed: &exposed,
        in_slot: &program.slot_targets(),
        outward: &outward,
        written: &flow::Written::of(&program),
        shaped: &super::super::Shaped::of(&program, false),
        feedback: 0,
    };
    let plan = Inventory::build(&inputs);
    let caps = vec![FxHashMap::default(); program.funcs.len()];
    let mut solve = Solve::new(&inputs, &plan);
    let mut oracle = super::super::rounds::Sweeps::new(&inputs);
    let mut local = 0;
    for epoch in 0..ROUND_CAP {
        local += solve.queue.entries.len();
        solve.analyze(&inputs, &caps, false);
        let settled = !solve.barrier();
        let expected = oracle.step(&caps);
        solve.check(&oracle, &expected, settled, 0, epoch, "forward");
        if settled {
            assert_eq!(
                solve.analyses[size - 1].get(ValueId(0)),
                Facts::constant(7.0)
            );
            let rounds = epoch + 1;
            return (local, rounds as usize * program.funcs.len(), rounds);
        }
    }
    panic!("the scaling probe must settle below the cap");
}

#[test]
fn a_longer_chain_requeues_only_the_readers_of_its_returns() {
    for size in [6, 12, 24] {
        let (sparse, full, rounds) = visits(size, true);
        let (control, control_full, control_rounds) = visits(size, false);
        assert_eq!(sparse, 3 * size - 1);
        assert_eq!(control, sparse);
        assert_eq!(full, 2 * size * (size + 1));
        assert_eq!(control_full, 6 * size);
        assert!(rounds > control_rounds);
    }
}

#[test]
fn a_chain_over_the_epoch_cap_uses_the_conservative_answer() {
    let size = ROUND_CAP as usize + 2;
    let chained = super::super::analyze_assuming(&program(size, true), Roots::EveryExport, false);
    let control = super::super::analyze_assuming(&program(size, false), Roots::EveryExport, false);
    assert_eq!(chained[size - 1].get(ValueId(0)), Facts::TOP);
    assert_eq!(control[size - 1].get(ValueId(0)), Facts::constant(7.0));
}

#[test]
fn replacing_a_writer_can_narrow_a_shared_join() {
    let mut joins = Joins::default();
    let shared = joins.node(Facts::BOTTOM);
    let downstream = joins.node(Facts::BOTTOM);
    joins.connect(shared, downstream);
    let leaves: Vec<_> = (0..17).map(|_| joins.leaf(shared)).collect();
    let mut state = State::new(&joins);
    state.replace(leaves[0], Facts::constant(1.0));
    state.replace(leaves[16], Facts::TOP);
    state.flush(|_| {});
    assert_eq!(state.raw(downstream), Facts::TOP);
    state.replace(leaves[16], Facts::BOTTOM);
    state.flush(|_| {});
    assert_eq!(state.raw(downstream), Facts::constant(1.0));
}
