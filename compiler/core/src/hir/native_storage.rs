//! Stack storage is a function-local borrow, not a managed allocation.
//!
//! Run before suspension and inlining, then verify again on prepared HIR.
//! Unknown uses escape. Foreign no-escape annotations are trusted contracts;
//! direct TS callees earn the same fact from their bodies. Returning an alias
//! counts as escape even when its caller could have kept it local.
use super::{BinOp, BlockId, Callee, Func, HirType, OpKind, Program, Terminator, ValueId};
use rustc_hash::FxHashMap;

pub(super) const STACK_LIMIT: u32 = 65536;
type Borrows = FxHashMap<String, Vec<bool>>;

pub(super) fn check(program: &Program) -> Vec<(usize, ValueId, &'static str)> {
    if !program
        .funcs
        .iter()
        .any(|f| live(f).any(|v| matches!(f.value(v).kind, OpKind::NativeLocal { .. })))
    {
        return Vec::new();
    }
    let borrows = summaries(program);
    let mut problems = Vec::new();
    for (at, func) in program.funcs.iter().enumerate() {
        let mut bytes = 0_u32;
        let mut continuations = None;
        for (block, body) in func.blocks.iter().enumerate() {
            for &value in &body.ops {
                let OpKind::NativeLocal { count } = func.value(value).kind else {
                    continue;
                };
                let size = match &func.value(value).ty {
                    // The budget is target-independent, so on `NativeAbi::BOUND`.
                    HirType::NativePointer(p) => {
                        super::layout::native_shape(p, super::native::NativeAbi::BOUND)
                            .and_then(|s| s.size.checked_mul(count))
                    }
                    _ => None,
                };
                let reason = if count == 0
                    || size
                        .and_then(|size| bytes.checked_add(size))
                        .is_none_or(|total| total > STACK_LIMIT)
                {
                    Some("native local storage exceeds the 65536-byte function budget")
                } else if suspends(func)
                    && !confined(
                        func,
                        block,
                        value,
                        continuations
                            .get_or_insert_with(|| super::stack_checks::continuations(func)),
                    )
                {
                    Some("native local storage in a suspending function")
                } else if in_cycle(func, BlockId(u32::try_from(block).unwrap_or(u32::MAX)))
                    && carried(func, value)
                {
                    Some("native local storage inside a loop; allocate it outside the loop")
                } else if !borrowed(func, value, &borrows) {
                    Some(
                        "native local address escapes: it may not be returned, stored, captured, freed, or passed to a retaining or unclassified callee",
                    )
                } else {
                    None
                };
                bytes = bytes.saturating_add(size.unwrap_or(STACK_LIMIT));
                if let Some(reason) = reason {
                    problems.push((at, value, reason));
                }
            }
        }
    }
    problems
}

/// Whether a local's every use is in the block that made it or a continuation
/// split from it by a stack check, before anything can suspend, and no use is
/// on a block's way out.
///
/// Its storage is one slot per site in both backends, zeroed where the op
/// runs, so what the suspension refusal guards against is an *address*
/// outliving the use it was made for: kept past an `await`, where a resumed
/// body has a different stack. A local used only here cannot be. (A loop's
/// is [`carried`]'s question, which is narrower.) The compiler's own `GError **` slot for an
/// `@ntsThrows` call is always one -- written by C, read back at once -- and
/// refusing it refused every throwing `GLib` call in a loop or an `async`
/// function: `for (let line = s.read_line_utf8(); …)`.
///
/// **This is about our own control flow, not the callee's.** That the C
/// function does not keep the address past the call is a convention the
/// local relies on -- `@ntsNoEscape`, which `borrowed` checks, or `GError`'s
/// own, for the slot an `@ntsThrows` call is given -- and nothing here
/// establishes it. A new use of `confined` for another kind of native call
/// relies on that convention too, and should say which.
fn confined(func: &Func, block: usize, value: ValueId, continuations: &[Option<usize>]) -> bool {
    let uses = |op| super::verify::operands(&func.value(op).kind).contains(&value);
    let mut permitted = vec![None; func.blocks.len()];
    let mut block = block;
    let Some(mut start) = func.blocks[block].ops.iter().position(|op| *op == value) else {
        return false;
    };
    loop {
        let ops = &func.blocks[block].ops;
        let end = ops[start..]
            .iter()
            .position(|op| suspends_at(func, *op))
            .map_or(ops.len(), |offset| start + offset);
        permitted[block] = Some(start..end);
        let Some(next) = continuations[block] else {
            break;
        };
        if end != ops.len() || permitted[next].is_some() {
            break;
        }
        block = next;
        start = 0;
    }
    func.blocks.iter().zip(permitted).all(|(block, extent)| {
        let extent = extent.unwrap_or(0..0);
        !block.ops[..extent.start].iter().copied().any(uses)
            && !block.ops[extent.end..].iter().copied().any(uses)
            && !super::operands_of_terminator(&block.terminator).contains(&value)
    })
}

/// Whether a local made in a loop can be read by a later iteration than the
/// one that made it: whether its address, or one derived from it, is a block
/// argument, which is how SSA carries a value around a back edge.
///
/// The site's storage is one slot, zeroed each time the op runs, so the
/// hazard is two iterations' addresses held at once -- `prev = s` read after
/// the next `local<T>()` -- which both name the one slot. A use not carried
/// through a block argument reads the latest execution of the op, which is
/// the storage as the current iteration wrote it; a store, capture or return
/// is an escape `borrowed` refuses on its own. So a record a COM call writes
/// through its out pointer, read after the call's `HRESULT` branch, is
/// iteration-local, as `child.desiredSize` in a panel's measure loop is.
fn carried(func: &Func, value: ValueId) -> bool {
    let aliases = aliases(func, value);
    func.blocks
        .iter()
        .flat_map(|block| &block.params)
        .any(|param| aliases[param.0 as usize])
}

fn live(func: &Func) -> impl Iterator<Item = ValueId> + '_ {
    func.blocks.iter().flat_map(|b| b.ops.iter().copied())
}

/// Whether a body can give up control before it returns.
///
/// Asked before `suspend::transform`, so an `async` function is still one
/// function holding a frame rather than the two it becomes. Shared with
/// [`super::native_callback`], which asks the same question about a bridged
/// body for an unrelated reason.
pub(super) fn suspends(func: &Func) -> bool {
    func.async_result.is_some()
        || func.frame.is_some()
        || live(func).any(|value| suspends_at(func, value))
}

fn suspends_at(func: &Func, value: ValueId) -> bool {
    matches!(
        func.value(value).kind,
        OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. }
    )
}

// Start at unknown, not at "nothing escapes". A recursive cycle with no
// independently established borrow remains unknown and cannot receive locals.
fn summaries(program: &Program) -> Borrows {
    let mut summaries: Borrows = program
        .funcs
        .iter()
        .map(|f| (f.name.clone(), vec![false; f.params.len()]))
        .collect();
    loop {
        let mut changes = Vec::new();
        for func in &program.funcs {
            if suspends(func) || func.abstract_declaration {
                continue;
            }
            for value in live(func) {
                let OpKind::Param(index) = func.value(value).kind else {
                    continue;
                };
                let index = index as usize;
                if matches!(func.value(value).ty, HirType::NativePointer(_))
                    && !summaries[&func.name][index]
                    && borrowed(func, value, &summaries)
                {
                    changes.push((func.name.clone(), index));
                }
            }
        }
        if changes.is_empty() {
            return summaries;
        }
        for (name, at) in changes {
            if let Some(summary) = summaries.get_mut(&name) {
                summary[at] = true;
            }
        }
    }
}

fn edges(term: &Terminator) -> Vec<(BlockId, &[ValueId])> {
    match term {
        Terminator::Jump { target, args } => vec![(*target, args)],
        Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => vec![(*then_target, then_args), (*else_target, else_args)],
        _ => Vec::new(),
    }
}

fn aliases(func: &Func, root: ValueId) -> Vec<bool> {
    let mut aliases = vec![false; func.values.len()];
    aliases[root.0 as usize] = true;
    loop {
        let mut changed = false;
        for block in &func.blocks {
            for &value in &block.ops {
                let parent = match func.value(value).kind {
                    OpKind::NativeIndexAddress { pointer, .. }
                    | OpKind::NativeFieldAddress { pointer, .. } => Some(pointer),
                    OpKind::Convert(pointer)
                        if matches!(func.value(value).ty, HirType::NativePointer(_)) =>
                    {
                        Some(pointer)
                    }
                    _ => None,
                };
                if parent.is_some_and(|p| aliases[p.0 as usize]) && !aliases[value.0 as usize] {
                    aliases[value.0 as usize] = true;
                    changed = true;
                }
            }
            for (target, args) in edges(&block.terminator) {
                for (&arg, &param) in args.iter().zip(&func.blocks[target.0 as usize].params) {
                    if aliases[arg.0 as usize] && !aliases[param.0 as usize] {
                        aliases[param.0 as usize] = true;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return aliases;
        }
    }
}

fn borrowed(func: &Func, root: ValueId, summaries: &Borrows) -> bool {
    let aliases = aliases(func, root);
    let is_alias = |v: ValueId| aliases[v.0 as usize];
    for block in &func.blocks {
        for &value in &block.ops {
            let op = func.value(value);
            for operand in super::verify::operands(&op.kind)
                .into_iter()
                .filter(|v| is_alias(*v))
            {
                let safe = match &op.kind {
                    // A bit-field read joins the loads: it reaches the record
                    // through its pointer and keeps nothing, there being no
                    // address of a bit-field to store anywhere -- which is the
                    // whole reason it is its own op. Without it a
                    // `local<Flags>()` holding one was refused as an escape.
                    OpKind::NativeBitLoad { pointer, .. }
                    | OpKind::NativeLoad { pointer, .. }
                    | OpKind::NativeIndexAddress { pointer, .. }
                    | OpKind::NativeFieldAddress { pointer, .. } => operand == *pointer,
                    OpKind::NativeStore { pointer, value, .. }
                    | OpKind::NativeBitStore { pointer, value, .. } => {
                        operand == *pointer && !is_alias(*value)
                    }
                    OpKind::Convert(_) => matches!(op.ty, HirType::NativePointer(_)),
                    // A copy reads and writes bytes and keeps nothing -- it is
                    // `*d = *s`, which stores no address anywhere -- so both
                    // its operands are safe, the *source* included. That is
                    // what separates it from a store, where an aliased value
                    // being written is the address escaping into the storage
                    // it points at. Comparison keeps nothing either, which is
                    // why they share an arm, and nor do a pointer's bits, which
                    // nothing turns back into an address.
                    OpKind::NativeCopy { .. }
                    | OpKind::NativePointerBits { .. }
                    | OpKind::Binary {
                        op: BinOp::Eq | BinOp::Ne,
                        ..
                    } => true,
                    OpKind::Call { callee, args, .. } => {
                        args.iter().enumerate().all(|(at, arg)| {
                            if !is_alias(*arg) {
                                return true;
                            }
                            match callee {
                                Callee::Native(target) => matches!(
                                    target.retention.get(at),
                                    Some(crate::hir::native::Retention::NotRetained)
                                ),
                                Callee::Direct(name) => summaries
                                    .get(name)
                                    .and_then(|s| s.get(at))
                                    .copied()
                                    .unwrap_or(false),
                                // The runtime's own answer, which `escape` reads
                                // too: a helper that keeps none of this slot.
                                Callee::External(name) => super::runtime::keeps(name)
                                    .is_some_and(|kept| !kept.contains(&at)),
                                _ => false,
                            }
                        })
                    }
                    _ => false,
                };
                if !safe {
                    return false;
                }
            }
        }
        match &block.terminator {
            Terminator::Return(Some(value)) if is_alias(*value) => return false,
            Terminator::Branch { cond, .. } if is_alias(*cond) => return false,
            _ => {}
        }
    }
    true
}

fn in_cycle(func: &Func, start: BlockId) -> bool {
    let mut pending = func.blocks[start.0 as usize].terminator.successors();
    let mut seen = vec![false; func.blocks.len()];
    while let Some(next) = pending.pop() {
        if next == start {
            return true;
        }
        if !seen[next.0 as usize] {
            seen[next.0 as usize] = true;
            pending.extend(func.blocks[next.0 as usize].terminator.successors());
        }
    }
    false
}
