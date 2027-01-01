//! One function for the arms of a keyed access that many sites repeat.
//!
//! `o[k]` is an arm for every name its key may be (`lower::keyed_fields`), and
//! each site has arms of its own. Where the fields are all of one type that
//! costs nothing: the arms differ in an offset alone, and the C compiler makes
//! one indexed load or store of them, as long for thirty names as for two.
//! Fields of several types stay apart, at 20 to 50 bytes a name and site. So
//! arms of more than one form, over more than [`FEW`] names, that two sites or
//! more repeat are one function here, which each of them calls with the
//! position it found.
//!
//! The function holds the arms as they were, ordinary field reads and writes,
//! so no analysis after this has anything new to know.

use rustc_hash::{FxHashMap, FxHashSet};

use super::simplify::{substitute, substitute_terminator};
use super::{
    Absent, BinOp, Block, BlockId, Callee, Func, HirType, Op, OpKind, Param, ParamShape, Program,
    Terminator, ValueId, dce, facts, verify,
};

/// The names whose arms cost no more in every site than a call to them does.
const FEW: usize = 8;

/// The arms of one access: from the test of the first name, which `head` ends
/// with, to where every arm goes on.
struct Arms {
    func: usize,
    head: BlockId,
    join: BlockId,
    /// What the arms read of the rest of the function, in the order the shared
    /// function takes it.
    inputs: Vec<ValueId>,
}

/// Share the arms that sites repeat. Returns how many functions that made.
pub(super) fn share(program: &mut Program) -> usize {
    let mut shared: Vec<(Func, Vec<Arms>)> = Vec::new();
    let mut known: FxHashMap<String, usize> = FxHashMap::default();
    for (at, func) in program.funcs.iter().enumerate() {
        for (head, count) in heads(func, FEW) {
            let Some((arms, body)) = arms_at(func, at, head, count) else {
                continue;
            };
            let same = *known.entry(content(&body)).or_insert_with(|| {
                shared.push((body, Vec::new()));
                shared.len() - 1
            });
            shared[same].1.push(arms);
        }
    }
    shared.retain(|(_, sites)| sites.len() > 1);
    if shared.is_empty() {
        return 0;
    }
    let made = shared.len();
    for (at, (mut body, sites)) in shared.into_iter().enumerate() {
        body.name = format!("keyed@{at}");
        for site in sites {
            call(&mut program.funcs[site.func], &site, &body);
        }
        program.funcs.push(body);
    }
    dce::prune_unreachable_blocks(program);
    made
}

/// What two bodies must agree in to be one: everything but where they are
/// written.
fn content(body: &Func) -> String {
    let values: Vec<_> = body.values.iter().map(|op| (&op.kind, &op.ty)).collect();
    format!("{:?} {values:?} {:?}", body.return_type, body.blocks)
}

/// The blocks that test a key's position against the first of a long list of
/// names, with the length of the list.
fn heads(func: &Func, minimum: usize) -> Vec<(BlockId, usize)> {
    let lists: FxHashMap<ValueId, usize> = placed(func)
        .filter_map(|id| match &func.value(id).kind {
            OpKind::KeyIndex { names, .. } if names.names().len() > minimum => {
                Some((id, names.names().len()))
            }
            _ => None,
        })
        .collect();
    if lists.is_empty() {
        return Vec::new();
    }
    func.blocks
        .iter()
        .enumerate()
        .filter_map(|(at, block)| {
            let (position, 0) = tested(func, block)? else {
                return None;
            };
            Some((BlockId(u32::try_from(at).ok()?), *lists.get(&position)?))
        })
        .collect()
}

fn placed(func: &Func) -> impl Iterator<Item = ValueId> + '_ {
    func.blocks.iter().flat_map(|block| &block.ops).copied()
}

/// The reads made by each dynamic key dispatch. An ordinary fixed-offset
/// read has no dispatch region. The key's miss path is outside this region.
pub(super) fn field_reads(func: &Func) -> impl Iterator<Item = (Vec<ValueId>, bool)> + '_ {
    heads(func, 1).into_iter().filter_map(|(head, _)| {
        let arms = compared_arms(func, head)?;
        let mut complete = true;
        let mut reads = Vec::new();
        for arm in arms {
            let start = reads.len();
            reads.extend(
                func.blocks[arm.0 as usize]
                    .ops
                    .iter()
                    .copied()
                    .filter(|&id| matches!(func.value(id).kind, OpKind::FieldGet { .. })),
            );
            complete &= reads.len() == start + 1;
        }
        Some((reads, complete))
    })
}

/// Open keys also index prototype names. Follow the stored-field tests,
/// which run only on the present-field path.
fn compared_arms(func: &Func, mut block: BlockId) -> Option<Vec<BlockId>> {
    let (position, _) = tested(func, &func.blocks[block.0 as usize])?;
    let mut arms = Vec::new();
    while tested(func, &func.blocks[block.0 as usize])
        == Some((position, i128::try_from(arms.len()).ok()?))
    {
        let Terminator::Branch {
            then_target,
            else_target,
            ..
        } = func.blocks[block.0 as usize].terminator
        else {
            return None;
        };
        arms.push(then_target);
        block = else_target;
    }
    arms.push(block);
    Some(arms)
}

/// The value a block ends by comparing with a constant, and the constant.
fn tested(func: &Func, block: &Block) -> Option<(ValueId, i128)> {
    let Terminator::Branch { cond, .. } = &block.terminator else {
        return None;
    };
    let OpKind::Binary {
        op: BinOp::Eq,
        lhs,
        rhs,
    } = func.value(*cond).kind
    else {
        return None;
    };
    match func.value(rhs).kind {
        OpKind::ConstInt(value) => Some((lhs, value)),
        _ => None,
    }
}

/// The arms `head` begins and the function they would be, where they are of
/// more than one form and nothing but a stop leaves them on the way to the
/// block they share.
fn arms_at(func: &Func, at: usize, head: BlockId, count: usize) -> Option<(Arms, Func)> {
    if func.validation.is_some() {
        return None;
    }
    let (join, region) = region_from(func, head, count)?;
    if !of_several_forms(func, head, join, count) {
        return None;
    }
    let (inputs, body) = body_of(func, head, join, &region)?;
    let arms = Arms {
        func: at,
        head,
        join,
        inputs,
    };
    Some((arms, body))
}

/// The blocks between `head` and the first block every way out of it meets.
fn region_from(func: &Func, head: BlockId, count: usize) -> Option<(BlockId, Vec<BlockId>)> {
    // Every arm meets there, so it is on the first arm's way.
    let mut at = head;
    let mut passed = FxHashSet::default();
    while passed.insert(at) {
        at = *func.blocks[at.0 as usize].terminator.successors().last()?;
        // The last name's arm follows the tests of all the others.
        if passed.len() < count {
            continue;
        }
        if let Some(region) = closed_by(func, head, at, count) {
            return Some((at, region));
        }
    }
    None
}

/// The blocks from `head` to `join`, where every one of them goes there or
/// stops the program.
fn closed_by(func: &Func, head: BlockId, join: BlockId, count: usize) -> Option<Vec<BlockId>> {
    let mut region = Vec::new();
    let mut seen = FxHashSet::from_iter([head, join]);
    let mut pending = func.blocks[head.0 as usize].terminator.successors();
    pending.reverse();
    while let Some(at) = pending.pop() {
        if !seen.insert(at) {
            continue;
        }
        let block = &func.blocks[at.0 as usize];
        let shareable = block.ops.iter().all(|id| may_move(&func.value(*id).kind));
        // An arm is a few blocks. More is a walk past the join.
        if !shareable || region.len() > count.saturating_mul(16) {
            return None;
        }
        region.push(at);
        match &block.terminator {
            Terminator::Return(_) | Terminator::FellThrough => return None,
            Terminator::Unreachable => {}
            next => pending.extend(next.successors().into_iter().rev()),
        }
    }
    Some(region)
}

/// The operations a field's read or write is made of, none of which means
/// something else in another function.
fn may_move(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::ConstInt(_)
            | OpKind::ConstFloat(_)
            | OpKind::ConstBool(_)
            | OpKind::ConstString(_)
            | OpKind::ConstNull
            | OpKind::ConstUndefined
            | OpKind::Unary { .. }
            | OpKind::Binary { .. }
            | OpKind::Convert(_)
            | OpKind::FieldGet { .. }
            | OpKind::FieldSet { .. }
            | OpKind::Erase { .. }
            | OpKind::Unerase { .. }
            | OpKind::TagOf { .. }
            | OpKind::Call { frame: None, .. }
    )
}

/// Whether two arms differ in more than the field they name.
fn of_several_forms(func: &Func, head: BlockId, join: BlockId, count: usize) -> bool {
    let mut first: Option<Vec<_>> = None;
    let mut test = head;
    for left in (1..count).rev() {
        let successors = func.blocks[test.0 as usize].terminator.successors();
        let &[arm, next] = successors.as_slice() else {
            return false;
        };
        let mut arms = vec![arm];
        if left == 1 {
            arms.push(next);
        }
        for arm in arms {
            let Some(blocks) = closed_by(func, arm, join, count) else {
                return false;
            };
            let form: Vec<_> = std::iter::once(arm)
                .chain(blocks)
                .flat_map(|at| &func.blocks[at.0 as usize].ops)
                .map(|id| func.value(*id))
                .map(|op| (std::mem::discriminant(&op.kind), &op.ty))
                .collect();
            if first.get_or_insert_with(|| form.clone()) != &form {
                return true;
            }
        }
        test = next;
    }
    false
}

/// One block of the arms, as it stands in the function it leaves.
struct Moved<'f> {
    params: &'f [ValueId],
    ops: Vec<ValueId>,
    terminator: &'f Terminator,
}

/// The blocks the shared function has: the first test, which is the comparison
/// `head` ends with and its constant, then the arms.
fn moved<'f>(func: &'f Func, head: BlockId, region: &[BlockId]) -> Option<Vec<Moved<'f>>> {
    let start = &func.blocks[head.0 as usize];
    let Terminator::Branch { cond, .. } = &start.terminator else {
        return None;
    };
    let mut first = verify::operands(&func.value(*cond).kind);
    first.retain(|id| matches!(func.value(*id).kind, OpKind::ConstInt(_)));
    first.push(*cond);
    let first = Moved {
        params: &[],
        ops: first,
        terminator: &start.terminator,
    };
    let arms = region.iter().map(|at| {
        let block = &func.blocks[at.0 as usize];
        Moved {
            params: &block.params,
            ops: block.ops.clone(),
            terminator: &block.terminator,
        }
    });
    Some(std::iter::once(first).chain(arms).collect())
}

/// What the blocks read that none of them makes, in the order they read it.
fn read_by(func: &Func, blocks: &[Moved<'_>]) -> Vec<ValueId> {
    let own: FxHashSet<ValueId> = blocks
        .iter()
        .flat_map(|block| block.params.iter().chain(&block.ops))
        .copied()
        .collect();
    let mut inputs = Vec::new();
    let mut taken = FxHashSet::default();
    for block in blocks {
        let used = block
            .ops
            .iter()
            .flat_map(|id| verify::operands(&func.value(*id).kind))
            .chain(super::operands_of_terminator(block.terminator));
        for id in used {
            if !own.contains(&id) && taken.insert(id) {
                inputs.push(id);
            }
        }
    }
    inputs
}

/// The function that is the arms between `head` and `join`: what it takes, and
/// it without a name.
fn body_of(
    func: &Func,
    head: BlockId,
    join: BlockId,
    region: &[BlockId],
) -> Option<(Vec<ValueId>, Func)> {
    let return_type = match func.blocks[join.0 as usize].params.as_slice() {
        [] => HirType::Void,
        [answer] => func.value(*answer).ty.clone(),
        _ => return None,
    };
    let moved = moved(func, head, region)?;
    let inputs = read_by(func, &moved);
    let origin = func.value(*moved[0].ops.last()?).origin.clone();

    let mut values = Vec::new();
    let mut renamed: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    let own = moved
        .iter()
        .flat_map(|block| block.params.iter().chain(&block.ops));
    for id in inputs.iter().chain(own) {
        renamed.insert(*id, ValueId(u32::try_from(values.len()).ok()?));
        values.push(func.value(*id).clone());
    }
    let of = |id: ValueId| renamed.get(&id).copied().unwrap_or(id);
    for (at, op) in values.iter_mut().enumerate() {
        if at < inputs.len() {
            op.kind = OpKind::Param(u32::try_from(at).ok()?);
        } else {
            substitute(&mut op.kind, of);
        }
    }

    let renumbered: FxHashMap<BlockId, BlockId> = region
        .iter()
        .enumerate()
        .filter_map(|(at, block)| Some((*block, BlockId(u32::try_from(at + 1).ok()?))))
        .collect();
    let mut blocks = Vec::with_capacity(moved.len());
    for block in &moved {
        blocks.push(Block {
            params: block.params.iter().map(|id| of(*id)).collect(),
            ops: block.ops.iter().map(|id| of(*id)).collect(),
            terminator: answering(block.terminator, join, &renumbered, of)?,
        });
    }
    // What a function takes is its first operations.
    let taken = inputs.iter().map(|id| of(*id));
    blocks[0].ops.splice(0..0, taken);
    let params = inputs.iter().enumerate().map(|(at, id)| Param {
        name: format!("a{at}"),
        ty: func.value(*id).ty.clone(),
        origin: origin.clone(),
        shape: ParamShape::Ordinary,
        known: facts::Facts::TOP,
        written: None,
    });
    let params = params.collect();
    let body = Func {
        name: String::new(),
        params,
        return_type,
        written_return: None,
        written_return_elements: Vec::new(),
        validation: None,
        result_absent: Absent::Impossible,
        values,
        blocks,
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
    Some((inputs, body))
}

/// A terminator of the arms in the function of their own: going to `join` is
/// returning. `None` where a branch goes there with one side only, which no arm
/// does.
fn answering(
    terminator: &Terminator,
    join: BlockId,
    renumbered: &FxHashMap<BlockId, BlockId>,
    of: impl Fn(ValueId) -> ValueId,
) -> Option<Terminator> {
    let mut made = match terminator {
        Terminator::Jump { target, args } if *target == join => {
            Terminator::Return(args.first().copied())
        }
        other => other.clone(),
    };
    match &mut made {
        Terminator::Jump { target, .. } => *target = *renumbered.get(target)?,
        Terminator::Branch {
            then_target,
            else_target,
            ..
        } => {
            *then_target = *renumbered.get(then_target)?;
            *else_target = *renumbered.get(else_target)?;
        }
        Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => {}
    }
    substitute_terminator(&mut made, of);
    Some(made)
}

/// Call the shared arms where a site had its own.
fn call(func: &mut Func, site: &Arms, body: &Func) {
    let origin = match &func.blocks[site.head.0 as usize].terminator {
        Terminator::Branch { cond, .. } => func.value(*cond).origin.clone(),
        _ => body.origin.clone(),
    };
    let answer = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind: OpKind::Call {
            callee: Callee::Direct(body.name.clone()),
            args: site.inputs.clone(),
            frame: None,
        },
        ty: body.return_type.clone(),
        origin,
    });
    let answers = body.return_type != HirType::Void;
    let head = &mut func.blocks[site.head.0 as usize];
    head.ops.push(answer);
    head.terminator = Terminator::Jump {
        target: site.join,
        args: if answers { vec![answer] } else { Vec::new() },
    };
}
