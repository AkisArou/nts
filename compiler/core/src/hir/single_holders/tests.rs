//! The check alone, over functions written here: no program reaches it while
//! `lower::queued_generators` knows every way a generator gets a second holder.

use super::*;
use crate::hir::{Absent, Block, BlockId, Layout, Op, Param, Program};
use nts_diagnostics::{Location, SourceId, Span};
use nts_semantic_schema::Origin;

const GENERATOR: HirType = HirType::Managed(ManagedType::Object(TypeId(1)));
const SIGNATURE: HirType = HirType::Managed(ManagedType::Object(TypeId(2)));

fn origin() -> Origin {
    Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    })
}

fn func(
    name: &str,
    params: &[HirType],
    values: Vec<(OpKind, HirType)>,
    blocks: Vec<Block>,
) -> Func {
    Func {
        name: name.to_owned(),
        params: params
            .iter()
            .map(|ty| Param {
                name: "p".to_owned(),
                ty: ty.clone(),
                shape: crate::hir::ParamShape::default(),
                known: crate::hir::facts::Facts::TOP,
                written: None,
                origin: origin(),
            })
            .collect(),
        return_type: HirType::Void,
        written_return: None,
        written_return_elements: Vec::new(),
        validation: None,
        result_absent: Absent::Impossible,
        values: values
            .into_iter()
            .map(|(kind, ty)| Op {
                kind,
                ty,
                origin: origin(),
            })
            .collect(),
        blocks,
        origin: origin(),
        exported: false,
        raises: false,
        initializes_receiver: false,
        frame: None,
        abstract_declaration: false,
        async_result: None,
        obligations: Vec::new(),
        exact: FxHashMap::default(),
    }
}

fn call(name: &str, args: &[u32]) -> OpKind {
    OpKind::Call {
        callee: Callee::Direct(name.to_owned()),
        args: args.iter().copied().map(ValueId).collect(),
        frame: None,
    }
}

fn make() -> (OpKind, HirType) {
    (call("make", &[]), GENERATOR)
}

fn walk(generator: u32) -> (OpKind, HirType) {
    (call("walk", &[generator]), HirType::Void)
}

fn step(generator: u32) -> (OpKind, HirType) {
    (call("step", &[generator]), HirType::Void)
}

fn block(ops: &[u32], terminator: Terminator) -> Block {
    Block {
        params: Vec::new(),
        ops: ops.iter().copied().map(ValueId).collect(),
        terminator,
    }
}

fn jump(target: u32) -> Terminator {
    Terminator::Jump {
        target: BlockId(target),
        args: Vec::new(),
    }
}

fn branch(cond: u32, then_target: u32, else_target: u32) -> Terminator {
    Terminator::Branch {
        cond: ValueId(cond),
        then_target: BlockId(then_target),
        then_args: Vec::new(),
        else_target: BlockId(else_target),
        else_args: Vec::new(),
    }
}

const END: Terminator = Terminator::Return(None);

fn shared(values: Vec<(OpKind, HirType)>, blocks: Vec<Block>) -> bool {
    let mut program = Program::default();
    program
        .funcs
        .push(func("walk", &[GENERATOR], Vec::new(), Vec::new()));
    program
        .funcs
        .push(func("wide", &[HirType::Erased], Vec::new(), Vec::new()));
    let direct = Direct {
        types: std::iter::once(TypeId(1)).collect(),
        steps: std::iter::once("step".to_owned()).collect(),
        answered: std::iter::once(TypeId(2)).collect(),
    };
    direct
        .shared_in(&func("main", &[], values, blocks), &Callees::of(&program))
        .is_some()
}

#[test]
fn a_generator_is_handed_on_once() {
    assert!(!shared(
        vec![make(), step(0), walk(0)],
        vec![block(&[0, 1, 2], END)]
    ));
    assert!(shared(
        vec![make(), walk(0), walk(0)],
        vec![block(&[0, 1, 2], END)]
    ));
    assert!(shared(
        vec![make(), walk(0), step(0)],
        vec![block(&[0, 1, 2], END)]
    ));
}

#[test]
fn a_loop_hands_it_on_again() {
    let more = (OpKind::ConstBool(true), HirType::Bool);
    let values = || vec![make(), more.clone(), walk(0)];
    // Made before the loop, then inside it.
    let outside = vec![
        block(&[0], jump(1)),
        block(&[1], branch(1, 2, 3)),
        block(&[2], jump(1)),
        block(&[], END),
    ];
    let inside = vec![
        block(&[], jump(1)),
        block(&[1], branch(1, 2, 3)),
        block(&[0, 2], jump(1)),
        block(&[], END),
    ];
    assert!(shared(values(), outside));
    assert!(!shared(values(), inside));
}

#[test]
fn a_branch_that_handed_it_on_reaches_the_join() {
    let which = (OpKind::ConstBool(true), HirType::Bool);
    let values = || vec![make(), which.clone(), walk(0), walk(0)];
    let joined = vec![
        block(&[0, 1], branch(1, 1, 2)),
        block(&[2], jump(2)),
        block(&[3], END),
    ];
    let apart = vec![
        block(&[0, 1], branch(1, 1, 2)),
        block(&[2], END),
        block(&[3], END),
    ];
    assert!(shared(values(), joined));
    assert!(!shared(values(), apart));
}

#[test]
fn anything_but_a_call_that_takes_its_class_holds_it() {
    let erase = OpKind::Erase {
        value: ValueId(0),
        absent: Absent::Impossible,
        slots: Absent::Impossible,
    };
    let one = |kind| {
        shared(
            vec![make(), (kind, HirType::Void)],
            vec![block(&[0, 1], END)],
        )
    };
    assert!(one(OpKind::GlobalSet {
        global: 0,
        value: ValueId(0)
    }));
    assert!(one(erase));
    assert!(one(call("wide", &[0])));
    assert!(one(call("walk", &[0, 0])));
    assert!(!one(call("walk", &[0])));
}

#[test]
fn an_erased_answer_is_read_back_once() {
    let answer = (
        OpKind::Call {
            callee: Callee::Closure { slot: 0 },
            args: vec![ValueId(0)],
            frame: None,
        },
        HirType::Erased,
    );
    let maker = (OpKind::Param(0), SIGNATURE);
    let read = || (OpKind::unerase(ValueId(1)), GENERATOR);
    assert!(!shared(
        vec![maker.clone(), answer.clone(), read(), walk(2)],
        vec![block(&[0, 1, 2, 3], END)]
    ));
    assert!(shared(
        vec![
            maker.clone(),
            answer.clone(),
            read(),
            read(),
            walk(2),
            walk(3)
        ],
        vec![block(&[0, 1, 2, 3, 4, 5], END)]
    ));
    assert!(shared(
        vec![maker, answer, (call("wide", &[1]), HirType::Void)],
        vec![block(&[0, 1, 2], END)]
    ));
}

/// A call through a class reaches an override that takes something wider.
#[test]
fn an_override_that_takes_more_holds_it() {
    let class = |id: u32, method: &str, base: Option<u32>| Layout {
        types: vec![TypeId(id)],
        name: format!("C{id}"),
        interfaces: Vec::new(),
        fields: Vec::new(),
        methods: std::iter::once((0, method.to_owned())).collect(),
        base: base.map(TypeId),
    };
    let object = HirType::Managed(ManagedType::Object(TypeId(10)));
    let reached = |other: &str| {
        let mut program = Program::default();
        for (name, takes) in [("own", GENERATOR), ("wide", HirType::Erased)] {
            program
                .funcs
                .push(func(name, &[object.clone(), takes], Vec::new(), Vec::new()));
        }
        program.layouts = vec![class(10, "own", None), class(11, other, Some(10))];
        let direct = Direct {
            types: std::iter::once(TypeId(1)).collect(),
            steps: FxHashSet::default(),
            answered: FxHashSet::default(),
        };
        let send = OpKind::Call {
            callee: Callee::Virtual {
                slot: 0,
                declared: "own".to_owned(),
            },
            args: vec![ValueId(0), ValueId(1)],
            frame: None,
        };
        let main = func(
            "main",
            &[],
            vec![
                (OpKind::Param(0), object.clone()),
                make(),
                (send, HirType::Void),
            ],
            vec![block(&[0, 1, 2], END)],
        );
        direct.shared_in(&main, &Callees::of(&program)).is_some()
    };
    assert!(reached("wide"));
    assert!(!reached("own"));
}
