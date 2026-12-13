//! Keep a producer's inline result visible to nearby reads and releases.

use std::ops::Range;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{STRING, edges};
use crate::hir::{
    BinOp, Block, BlockId, Callee, Func, HirType, Op, OpKind, Terminator, ValueId, native,
    simplify, tags, verify,
};

/// Each copy contains only scalar definitions and the original string release.
/// The rest of the caller keeps its original allocation sites and CFG.
const MAX_COPIED_OPS: usize = 16;
const MAX_SITES: usize = 8;

const TAG_TYPE: HirType = HirType::Int {
    bits: 32,
    signed: false,
};

#[derive(Clone, Copy)]
enum Producer {
    Erased,
    Case,
}

fn producer(op: &Op) -> Option<(Producer, ValueId)> {
    let OpKind::Call {
        callee: Callee::External(name),
        args,
        frame: None,
    } = &op.kind
    else {
        return None;
    };
    let &[input] = args.as_slice() else {
        return None;
    };
    match name.as_str() {
        "nts_value_to_string" => Some((Producer::Erased, input)),
        "nts_str_to_lower_case" | "nts_str_to_upper_case" => Some((Producer::Case, input)),
        _ => None,
    }
}

pub(super) fn specialize(func: &mut Func, proved: &mut FxHashSet<ValueId>) {
    let sites: Vec<_> = func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter_map(|&result| producer(func.value(result)).map(|site| (result, site)))
        .take(MAX_SITES)
        .collect();
    for (result, (producer, input)) in sites {
        let Some((block, at)) = position(func, result) else {
            continue;
        };
        match producer {
            Producer::Erased => {
                if let Some(text) = version_erased(func, block, at, result, input) {
                    proved.insert(text);
                }
            }
            Producer::Case if !proved.contains(&result) => {
                if let Some(alias) = version_case(func, block, at, result, input) {
                    proved.insert(alias);
                }
            }
            Producer::Case => {}
        }
    }
}

fn position(func: &Func, value: ValueId) -> Option<(usize, usize)> {
    func.blocks.iter().enumerate().find_map(|(block, body)| {
        body.ops
            .iter()
            .position(|&id| id == value)
            .map(|at| (block, at))
    })
}

fn uses_storage(func: &Func, id: ValueId, result: ValueId) -> bool {
    matches!(
        func.value(id).kind,
        OpKind::StringUnitAt { string, .. } | OpKind::Release(string) if string == result
    )
}

/// Copy a short straight-line prefix around the string's address-sensitive
/// uses. Other operations run once and retain their original ordering.
fn local_region(
    func: &Func,
    block: usize,
    start: usize,
    result: ValueId,
    include_prefix: bool,
) -> Option<Range<usize>> {
    let ops = &func.blocks[block].ops;
    let start = if include_prefix {
        start
    } else {
        start
            + ops[start..]
                .iter()
                .position(|&id| uses_storage(func, id, result))?
    };
    let end = start
        + ops[start..]
            .iter()
            .rposition(|&id| uses_storage(func, id, result))?
        + 1;
    if end - start > MAX_COPIED_OPS {
        return None;
    }
    ops[start..end]
        .iter()
        .all(|&id| match &func.value(id).kind {
            OpKind::Release(value) => *value == result,
            OpKind::ConstInt(_)
            | OpKind::ConstFloat(_)
            | OpKind::ConstBool(_)
            | OpKind::Length(_)
            | OpKind::StringUnitAt { .. } => true,
            OpKind::Binary { op, .. } => !matches!(op, BinOp::Concat),
            OpKind::Unary { .. } | OpKind::Convert(_) => func.value(id).ty.is_scalar(),
            _ => false,
        })
        .then_some(start..end)
}

struct Arms {
    general: BlockId,
    inline: BlockId,
}

fn split_region(
    func: &mut Func,
    block: usize,
    region: Range<usize>,
    result: ValueId,
    inline: ValueId,
    inline_prefix: Vec<ValueId>,
) -> Arms {
    let after = func.blocks[block].ops.split_off(region.end);
    let original = func.blocks[block].ops.split_off(region.start);
    let terminator = std::mem::replace(&mut func.blocks[block].terminator, Terminator::Unreachable);
    let escaping = escaping_definitions(func, &original, &after, &terminator);
    let mut general_values = FxHashMap::default();
    let mut inline_values = FxHashMap::from_iter([(result, inline)]);
    let mut general_ops = Vec::with_capacity(original.len());
    let mut inline_ops = inline_prefix;
    let mut general_args = Vec::new();
    let mut inline_args = Vec::new();
    let mut params = Vec::new();
    for id in original {
        let mut copy = func.value(id).clone();
        simplify::substitute(&mut copy.kind, |value| {
            inline_values.get(&value).copied().unwrap_or(value)
        });
        let inline_id = push(func, copy);
        inline_values.insert(id, inline_id);
        inline_ops.push(inline_id);

        let mut original = func.value(id).clone();
        simplify::substitute(&mut original.kind, |value| {
            general_values.get(&value).copied().unwrap_or(value)
        });
        if escaping.contains(&id) {
            let general_id = push(func, original);
            general_values.insert(id, general_id);
            general_ops.push(general_id);
            let param = u32::try_from(params.len()).expect("local continuation fits u32");
            func.values[id.0 as usize].kind = OpKind::BlockParam(param);
            params.push(id);
            general_args.push(general_id);
            inline_args.push(inline_id);
        } else {
            func.values[id.0 as usize] = original;
            general_ops.push(id);
        }
    }
    let join = push_block(func, params, after, terminator);
    Arms {
        general: push_block(
            func,
            Vec::new(),
            general_ops,
            Terminator::Jump {
                target: join,
                args: general_args,
            },
        ),
        inline: push_block(
            func,
            Vec::new(),
            inline_ops,
            Terminator::Jump {
                target: join,
                args: inline_args,
            },
        ),
    }
}

fn escaping_definitions(
    func: &Func,
    region: &[ValueId],
    after: &[ValueId],
    terminator: &Terminator,
) -> FxHashSet<ValueId> {
    let defined: FxHashSet<_> = region.iter().copied().collect();
    let mut escaping = FxHashSet::default();
    for block in &func.blocks {
        escaping.extend(
            verify::terminator_operands(&block.terminator)
                .into_iter()
                .filter(|id| defined.contains(id)),
        );
    }
    escaping.extend(
        verify::terminator_operands(terminator)
            .into_iter()
            .filter(|id| defined.contains(id)),
    );
    for &id in func.blocks.iter().flat_map(|block| &block.ops).chain(after) {
        verify::reads(&func.value(id).kind).each(|id| {
            if defined.contains(&id) {
                escaping.insert(id);
            }
        });
    }
    escaping
}

fn push(func: &mut Func, op: Op) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).expect("function values fit u32"));
    func.values.push(op);
    id
}

fn push_block(
    func: &mut Func,
    params: Vec<ValueId>,
    ops: Vec<ValueId>,
    terminator: Terminator,
) -> BlockId {
    let id = BlockId(u32::try_from(func.blocks.len()).expect("function blocks fit u32"));
    func.blocks.push(Block {
        params,
        ops,
        terminator,
    });
    id
}

fn branch(cond: ValueId, then_target: BlockId, else_target: BlockId) -> Terminator {
    Terminator::Branch {
        cond,
        then_target,
        then_args: Vec::new(),
        else_target,
        else_args: Vec::new(),
    }
}

struct CaseUses {
    region: Vec<ValueId>,
    input_release: Option<ValueId>,
}

fn case_uses(
    func: &Func,
    block: usize,
    at: usize,
    result: ValueId,
    input: ValueId,
) -> Option<CaseUses> {
    let tail = &func.blocks[block].ops[at + 1..];
    let mut reads_and_release = Vec::new();
    let mut indices = Vec::new();
    for (use_block, body) in func.blocks.iter().enumerate() {
        if verify::terminator_operands(&body.terminator).contains(&result) {
            return None;
        }
        for &id in &body.ops {
            let kind = &func.value(id).kind;
            if !verify::reads(kind).contains(result) {
                continue;
            }
            if use_block != block
                || !tail.contains(&id)
                || reads_and_release.len() == MAX_COPIED_OPS
            {
                return None;
            }
            match *kind {
                OpKind::Length(string) | OpKind::Release(string) if string == result => {}
                OpKind::StringUnitAt { string, index, .. } if string == result => {
                    indices.push(index);
                }
                _ => return None,
            }
            reads_and_release.push(id);
        }
    }
    let (&release, reads) = reads_and_release.split_last()?;
    if func.value(release).kind != OpKind::Release(result)
        || reads
            .iter()
            .any(|&id| func.value(id).kind == OpKind::Release(result))
        || indices.is_empty()
    {
        return None;
    }

    // An index can read the selected string's length, as in length - 1.
    // Move only scalar arithmetic and its operands into the bounded region.
    let mut selected: FxHashSet<_> = reads_and_release.into_iter().collect();
    while let Some(index) = indices.pop() {
        if !tail.contains(&index) || !selected.insert(index) {
            continue;
        }
        let op = func.value(index);
        let arithmetic = match op.kind {
            OpKind::ConstInt(_) | OpKind::ConstFloat(_) => true,
            OpKind::Convert(value) => func.value(value).ty.is_scalar(),
            OpKind::Binary {
                op: BinOp::Add | BinOp::Sub,
                lhs,
                rhs,
            } => func.value(lhs).ty.is_scalar() && func.value(rhs).ty.is_scalar(),
            _ => false,
        };
        if !arithmetic || !op.ty.is_scalar() || selected.len() > MAX_COPIED_OPS {
            return None;
        }
        verify::reads(&op.kind).each(|operand| indices.push(operand));
    }
    let input_release = tail
        .first()
        .copied()
        .filter(|&id| func.value(id).kind == OpKind::Release(input));
    Some(CaseUses {
        region: tail
            .iter()
            .copied()
            .filter(|id| selected.contains(id))
            .collect(),
        input_release,
    })
}

fn version_case(
    func: &mut Func,
    block: usize,
    at: usize,
    result: ValueId,
    input: ValueId,
) -> Option<ValueId> {
    let CaseUses {
        region,
        input_release,
    } = case_uses(func, block, at, result, input)?;
    let OpKind::Call {
        callee: Callee::External(name),
        ..
    } = &mut func.values[result.0 as usize].kind
    else {
        unreachable!("case producer was matched")
    };
    name.push_str("_changed");

    let origin = func.value(result).origin.clone();
    let pointer = native::Encoding::View.c_type().representation();
    let mut new_value = |kind, ty| {
        push(
            func,
            Op {
                kind,
                ty,
                origin: origin.clone(),
            },
        )
    };
    let answer = new_value(OpKind::NativeStringView { string: result }, pointer.clone());
    let absent = new_value(OpKind::ConstNull, pointer);
    let changed = new_value(
        OpKind::Binary {
            op: BinOp::Ne,
            lhs: answer,
            rhs: absent,
        },
        HirType::Bool,
    );
    let inline = new_value(OpKind::Convert(result), STRING);

    // All result users are local and observe only this immutable string.
    // Read it at the production site, so the two arms join with scalars.
    let condition = [answer, absent, changed];
    let region_start = at + 1 + condition.len();
    let region_end = region_start + region.len();
    let ops = &mut func.blocks[block].ops;
    ops.retain(|id| Some(*id) != input_release && !region.contains(id));
    let after = at + 1;
    ops.splice(after..after, condition.into_iter().chain(region));

    let mut inline_prefix = vec![inline];
    if let Some(release) = input_release {
        inline_prefix.push(push(func, func.value(release).clone()));
    }
    let arms = split_region(
        func,
        block,
        region_start..region_end,
        result,
        inline,
        inline_prefix,
    );
    let general = &mut func.blocks[arms.general.0 as usize].ops;
    // The unchanged entry returned no owner. Either give back the original
    // adjacent input reference here, or read the still-live input as a borrow.
    general.pop().expect("case continuation ends in a release");
    general.extend(input_release);
    for &read in general.iter() {
        simplify::substitute(&mut func.values[read.0 as usize].kind, |value| {
            if value == result { input } else { value }
        });
    }
    func.blocks[block].terminator = branch(changed, arms.inline, arms.general);
    Some(inline)
}

fn print_tail(func: &Func, ops: &[ValueId], input: ValueId, cond: ValueId) -> bool {
    let tail = match ops {
        [release, tail @ ..] if func.value(*release).kind == OpKind::Release(input) => tail,
        _ => ops,
    };
    let [poll, zero, compare] = tail else {
        return false;
    };
    *compare == cond
        && matches!(&func.value(*poll).kind, OpKind::Call { callee: Callee::External(name), args, .. }
            if name == "nts_raising" && args.is_empty())
        && matches!(func.value(*zero).kind, OpKind::ConstInt(0))
        && matches!(func.value(*compare).kind, OpKind::Binary { op: BinOp::Ne, lhs, rhs }
            if lhs == *poll && rhs == *zero)
}

fn single_entry(func: &Func, target: BlockId) -> bool {
    target != BlockId(0)
        && func
            .blocks
            .iter()
            .flat_map(|block| edges(&block.terminator))
            .filter(|(candidate, _)| *candidate == target)
            .count()
            == 1
        && !func.blocks.iter().flat_map(|block| &block.ops).any(|&id| {
            matches!(&func.value(id).kind, OpKind::Await { rejects_to: Some(rejection), .. }
                if rejection.handler == target)
        })
}

fn version_erased(
    func: &mut Func,
    block: usize,
    at: usize,
    result: ValueId,
    input: ValueId,
) -> Option<ValueId> {
    let body = &func.blocks[block];
    let Terminator::Branch {
        cond,
        then_target,
        else_target,
        else_args,
        ..
    } = &body.terminator
    else {
        return None;
    };
    let success = else_target.0 as usize;
    let failure = then_target.0 as usize;
    if !else_args.is_empty()
        || !func.blocks[success].params.is_empty()
        || !single_entry(func, *else_target)
        || !single_entry(func, *then_target)
        || !print_tail(func, &body.ops[at + 1..], input, *cond)
    {
        return None;
    }
    let region = local_region(func, success, 0, result, true)?;
    let tail = &body.ops[at + 1..];
    // The fallback still owns the result and its failure cleanup. Nothing
    // shared by the number arm may use a definition from the fallback.
    for (i, other) in func.blocks.iter().enumerate() {
        if i == block {
            continue;
        }
        if verify::terminator_operands(&other.terminator)
            .into_iter()
            .any(|id| id == result || tail.contains(&id))
        {
            return None;
        }
        for (index, &id) in other.ops.iter().enumerate() {
            let op = &func.value(id).kind;
            let reads = verify::reads(op);
            if tail.iter().any(|&value| verify::reads(op).contains(value)) {
                return None;
            }
            let local_use = (i == success && region.contains(&index))
                || (i == failure && *op == OpKind::Release(result));
            if reads.contains(result) && !local_use {
                return None;
            }
        }
    }
    let with_retain = at > 0 && func.value(body.ops[at - 1]).kind == OpKind::Retain(input);
    let origin = func.value(result).origin.clone();
    let mut new_value = |kind, ty| {
        push(
            func,
            Op {
                kind,
                ty,
                origin: origin.clone(),
            },
        )
    };
    let tag = new_value(OpKind::TagOf { value: input }, TAG_TYPE);
    let number = new_value(OpKind::ConstInt(i128::from(tags::NUMBER)), TAG_TYPE);
    let numeric = new_value(
        OpKind::Binary {
            op: BinOp::Eq,
            lhs: tag,
            rhs: number,
        },
        HirType::Bool,
    );
    let value = new_value(OpKind::unerase(input), HirType::NUMBER);
    let text = new_value(
        OpKind::Call {
            callee: Callee::External("nts_number_to_string".to_owned()),
            args: vec![value],
            frame: None,
        },
        STRING,
    );

    let arms = split_region(func, success, region, result, text, vec![value, text]);
    func.blocks[success].terminator = Terminator::Jump {
        target: arms.general,
        args: Vec::new(),
    };
    let fallback = func.blocks[block]
        .ops
        .split_off(at - usize::from(with_retain));
    let original = std::mem::replace(&mut func.blocks[block].terminator, Terminator::Unreachable);
    let general = push_block(func, Vec::new(), fallback, original);
    func.blocks[block].ops.extend([tag, number, numeric]);
    func.blocks[block].terminator = branch(numeric, arms.inline, general);
    Some(text)
}
