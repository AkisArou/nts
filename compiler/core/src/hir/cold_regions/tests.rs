//! The doomed-block fact and the structural rules, on hand-built functions.

use super::{doomed_blocks, frame_leaks, outline_func};
use crate::hir::{Absent, Block, BlockId, Callee, Func, HirType, Op, OpKind, Terminator, ValueId};
use nts_diagnostics::{Location, SourceId, Span};
use nts_semantic_schema::Origin;
use rustc_hash::FxHashSet;

fn origin() -> Origin {
    Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    })
}

fn function(name: &str) -> Func {
    Func {
        name: name.to_owned(),
        params: Vec::new(),
        return_type: HirType::NUMBER,
        written_return: None,
        written_return_elements: Vec::new(),
        validation: None,
        result_absent: Absent::Impossible,
        values: Vec::new(),
        blocks: Vec::new(),
        origin: origin(),
        exported: true,
        raises: false,
        initializes_receiver: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: rustc_hash::FxHashMap::default(),
    }
}

fn value(func: &mut Func, kind: OpKind, ty: HirType) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).expect("fixture value index fits"));
    func.values.push(Op {
        kind,
        ty,
        origin: origin(),
    });
    id
}

fn call(func: &mut Func, name: &str, args: Vec<ValueId>) -> ValueId {
    value(
        func,
        OpKind::Call {
            callee: Callee::External(name.to_owned()),
            args,
            frame: None,
        },
        HirType::Void,
    )
}

fn block(ops: Vec<ValueId>, terminator: Terminator) -> Block {
    Block {
        params: Vec::new(),
        ops,
        terminator,
    }
}

fn branch(cond: ValueId, then_target: u32, else_target: u32) -> Terminator {
    Terminator::Branch {
        cond,
        then_target: BlockId(then_target),
        then_args: Vec::new(),
        else_target: BlockId(else_target),
        else_args: Vec::new(),
    }
}

fn jump(target: u32) -> Terminator {
    Terminator::Jump {
        target: BlockId(target),
        args: Vec::new(),
    }
}

/// `typedBatch`'s shape: a test, then message building that ends in one of
/// two throws. Blocks: 0 test, 1 return, 2 build, 3 build more, 4 throw A,
/// 5 throw B.
fn two_throws() -> Func {
    let mut func = function("finish");
    let input = value(&mut func, OpKind::Param(0), HirType::NUMBER);
    func.params.push(crate::hir::Param {
        name: "input".to_owned(),
        ty: HirType::NUMBER,
        origin: origin(),
        shape: crate::hir::ParamShape::Ordinary,
        known: crate::hir::facts::Facts::TOP,
        written: None,
    });
    let bad = value(&mut func, OpKind::ConstBool(true), HirType::Bool);
    func.blocks.push(block(vec![input, bad], branch(bad, 2, 1)));
    func.blocks
        .push(block(Vec::new(), Terminator::Return(Some(input))));
    let first = call(&mut func, "build_message", vec![input]);
    let which = value(&mut func, OpKind::ConstBool(false), HirType::Bool);
    func.blocks.push(block(vec![first, which], jump(3)));
    let second = call(&mut func, "build_more", vec![input]);
    func.blocks
        .push(block(vec![second, which], branch(which, 4, 5)));
    let throw_a = call(&mut func, "nts_uncaught", vec![input]);
    func.blocks
        .push(block(vec![throw_a], Terminator::Unreachable));
    let throw_b = call(&mut func, "nts_uncaught", vec![input]);
    func.blocks
        .push(block(vec![throw_b], Terminator::Unreachable));
    func
}

#[test]
fn blocks_that_reach_only_throws_are_doomed() {
    let func = two_throws();
    assert_eq!(
        doomed_blocks(&func),
        vec![false, false, true, true, true, true]
    );
}

#[test]
fn a_region_feeding_two_throws_moves_whole() {
    let mut func = two_throws();
    let mut taken: FxHashSet<String> = std::iter::once(func.name.clone()).collect();
    let made = outline_func(&mut func, &mut taken);
    assert_eq!(made.len(), 1, "one head, one function");
    let (into, outlining) = &made[0];
    assert_eq!(into.name, "@cold:finish");
    assert_eq!(outlining.from, "finish");
    // Entry, then the four doomed blocks; both throws are in it.
    assert_eq!(into.blocks.len(), 5);
    let throws = into
        .blocks
        .iter()
        .filter(|b| matches!(b.terminator, Terminator::Unreachable))
        .count();
    assert_eq!(throws, 2);
    assert_eq!(into.return_type, HirType::Void);
    // The one live-in is the caller's parameter, under its name.
    assert_eq!(into.params.len(), 1);
    assert_eq!(into.params[0].name, "input");
    // The caller keeps its test and its return, and calls the region.
    assert_eq!(func.blocks.len(), 3);
    let stub = &func.blocks[2];
    assert!(matches!(stub.terminator, Terminator::Unreachable));
    assert!(matches!(
        &func.value(stub.ops[0]).kind,
        OpKind::Call { callee: Callee::Direct(name), .. } if name == "@cold:finish"
    ));
    assert!(
        func.blocks.iter().flat_map(|b| &b.ops).all(|v| !matches!(
            &func.value(*v).kind,
            OpKind::Call { callee: Callee::External(name), .. } if name == "nts_uncaught"
        )),
        "no throw is left in the caller"
    );
}

#[test]
fn a_bare_throw_stays() {
    let mut func = function("check");
    let bad = value(&mut func, OpKind::ConstBool(true), HirType::Bool);
    let zero = value(&mut func, OpKind::ConstFloat(0.0), HirType::NUMBER);
    func.blocks.push(block(vec![bad, zero], branch(bad, 2, 1)));
    func.blocks
        .push(block(Vec::new(), Terminator::Return(Some(zero))));
    let throw = call(&mut func, "nts_uncaught", vec![zero]);
    func.blocks
        .push(block(vec![throw], Terminator::Unreachable));
    let mut taken = FxHashSet::default();
    assert!(outline_func(&mut func, &mut taken).is_empty());
    assert_eq!(func.blocks.len(), 3);
}

#[test]
fn a_throw_a_local_handler_catches_is_not_doomed() {
    // 0 test; 1 builds and "throws" by jumping to the handler 2, which
    // returns normally; 3 returns.
    let mut func = function("safe");
    let bad = value(&mut func, OpKind::ConstBool(true), HirType::Bool);
    let zero = value(&mut func, OpKind::ConstFloat(0.0), HirType::NUMBER);
    func.blocks.push(block(vec![bad, zero], branch(bad, 1, 3)));
    let first = call(&mut func, "build_message", vec![zero]);
    let second = call(&mut func, "build_more", vec![zero]);
    func.blocks.push(block(vec![first, second], jump(2)));
    func.blocks
        .push(block(Vec::new(), Terminator::Return(Some(zero))));
    func.blocks
        .push(block(Vec::new(), Terminator::Return(Some(zero))));
    assert!(doomed_blocks(&func).iter().all(|d| !d));
    let mut taken = FxHashSet::default();
    assert!(outline_func(&mut func, &mut taken).is_empty());
}

#[test]
fn a_region_reading_frame_storage_stays() {
    let mut func = two_throws();
    // The message reads an object the caller placed in its frame.
    let object = value(
        &mut func,
        OpKind::ObjectNew { frame: true },
        HirType::Managed(crate::hir::ManagedType::String),
    );
    func.blocks[0].ops.insert(0, object);
    let reads = call(&mut func, "describe", vec![object]);
    func.blocks[2].ops.insert(0, reads);
    let mut taken = FxHashSet::default();
    assert!(outline_func(&mut func, &mut taken).is_empty());
}

/// The message's number text placed in the frame moves with the message: it
/// is the new function's storage, and nothing it throws holds it.
#[test]
fn a_region_placing_its_own_frame_storage_moves() {
    let mut func = two_throws();
    let text = value(
        &mut func,
        OpKind::Call {
            callee: Callee::External("nts_number_to_string".to_owned()),
            args: vec![ValueId(0)],
            frame: Some(24),
        },
        HirType::Managed(crate::hir::ManagedType::String),
    );
    func.blocks[2].ops.insert(0, text);
    let reads = call(&mut func, "describe", vec![text]);
    func.blocks[2].ops.insert(1, reads);
    let mut taken = FxHashSet::default();
    let made = outline_func(&mut func, &mut taken);
    assert_eq!(made.len(), 1);
    let (into, _) = &made[0];
    assert!(
        into.blocks.iter().flat_map(|b| &b.ops).any(|v| matches!(
            into.value(*v).kind,
            OpKind::Call {
                frame: Some(24),
                ..
            }
        )),
        "the placement is the outlined function's"
    );
    assert_eq!(frame_leaks(into), Vec::<ValueId>::new());
}

#[test]
fn a_region_holding_an_operation_bound_to_its_frame_stays() {
    let mut func = two_throws();
    let bound = value(&mut func, OpKind::Return(None), HirType::Void);
    func.blocks[3].ops.insert(0, bound);
    let mut taken = FxHashSet::default();
    assert!(outline_func(&mut func, &mut taken).is_empty());
}

#[test]
fn a_function_whose_entry_is_doomed_stays_whole() {
    let mut func = function("fail");
    let zero = value(&mut func, OpKind::ConstFloat(0.0), HirType::NUMBER);
    let first = call(&mut func, "build_message", vec![zero]);
    let throw = call(&mut func, "nts_uncaught", vec![zero]);
    func.blocks
        .push(block(vec![zero, first, throw], Terminator::Unreachable));
    let mut taken = FxHashSet::default();
    assert!(outline_func(&mut func, &mut taken).is_empty());
}

/// Two entries into one shared throw block: the shared block is its own head,
/// moved once and called from each entry's function, never copied.
#[test]
fn a_shared_throw_is_moved_once() {
    // 0 goes to 1 (doomed) or 5 (live); 5 goes to 2 (doomed) or 4 (return).
    // 1 and 2 each build and jump to 3, which builds and throws.
    let mut func = function("shared");
    let bad = value(&mut func, OpKind::ConstBool(true), HirType::Bool);
    let which = value(&mut func, OpKind::ConstBool(false), HirType::Bool);
    let zero = value(&mut func, OpKind::ConstFloat(0.0), HirType::NUMBER);
    func.blocks
        .push(block(vec![bad, which, zero], branch(bad, 1, 5)));
    let a1 = call(&mut func, "build_a", vec![zero]);
    let a2 = call(&mut func, "build_a_more", vec![zero]);
    func.blocks.push(block(vec![a1, a2], jump(3)));
    let b1 = call(&mut func, "build_b", vec![zero]);
    let b2 = call(&mut func, "build_b_more", vec![zero]);
    func.blocks.push(block(vec![b1, b2], jump(3)));
    let s1 = call(&mut func, "build_shared", vec![zero]);
    let s2 = call(&mut func, "nts_uncaught", vec![zero]);
    func.blocks
        .push(block(vec![s1, s2], Terminator::Unreachable));
    func.blocks
        .push(block(Vec::new(), Terminator::Return(Some(zero))));
    func.blocks.push(block(Vec::new(), branch(which, 2, 4)));
    let mut taken = FxHashSet::default();
    let made = outline_func(&mut func, &mut taken);
    // Heads 3 (its dominator is the entry), 1 and 2.
    assert_eq!(made.len(), 3);
    let shared_copies: usize = made
        .iter()
        .map(|(into, _)| {
            into.blocks
                .iter()
                .flat_map(|b| &b.ops)
                .filter(|v| {
                    matches!(
                        &into.value(**v).kind,
                        OpKind::Call { callee: Callee::External(name), .. } if name == "build_shared"
                    )
                })
                .count()
        })
        .sum();
    assert_eq!(shared_copies, 1, "the shared throw is moved once");
    // The other two reach it through a call to its function.
    let shared = &made[0].0.name;
    let callers = made[1..]
        .iter()
        .filter(|(into, _)| {
            into.blocks.iter().flat_map(|b| &b.ops).any(|v| {
                matches!(
                    &into.value(*v).kind,
                    OpKind::Call { callee: Callee::Direct(name), .. } if name == shared
                )
            })
        })
        .count();
    assert_eq!(callers, 2);
}
