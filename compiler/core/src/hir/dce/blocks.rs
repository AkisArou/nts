//! Canonical straight-line blocks, before lifetimes and counting are decided.

use crate::hir::{Func, OpKind, Terminator, ValueId, simplify};
use rustc_hash::FxHashMap;

/// Concatenate an unconditional successor with its sole predecessor. No
/// operation crosses another operation or a real branch. The successor's
/// parameters name the arguments on its only edge. Entry points stay put,
/// including implicit await rejection entries. A reachable loop header has
/// an entry and a back edge (or is block zero), so it cannot be absorbed.
///
/// Build chains from their heads rather than repeatedly appending a growing
/// prefix into its successor: every operation and block is moved once.
pub(in crate::hir) fn merge_straight_lines(func: &mut Func) -> usize {
    let count = func.blocks.len();
    let mut incoming = vec![0usize; count];
    let mut predecessor = vec![0usize; count];
    let mut entry = vec![false; count];
    if count > 0 {
        entry[0] = true;
    }
    for (at, block) in func.blocks.iter().enumerate() {
        for to in block.terminator.successors() {
            incoming[to.0 as usize] += 1;
            predecessor[to.0 as usize] = at;
        }
        for id in &block.ops {
            if let OpKind::Await {
                rejects_to: Some(ref rejection),
                ..
            } = func.value(*id).kind
            {
                entry[rejection.handler.0 as usize] = true;
            }
        }
    }
    let absorb: Vec<_> = (0..count)
        .map(|at| {
            !entry[at]
                && incoming[at] == 1
                && matches!(&func.blocks[predecessor[at]].terminator,
                    Terminator::Jump { target, args }
                    if target.0 as usize == at && predecessor[at] != at
                        && same_types(func, &func.blocks[at].params, args))
        })
        .collect();
    let mut merges = Vec::new();
    let mut aliases = FxHashMap::default();
    for (head, can_absorb) in absorb.iter().enumerate() {
        if *can_absorb {
            continue;
        }
        let mut at = head;
        while let Terminator::Jump { target, args } = &func.blocks[at].terminator {
            let to = target.0 as usize;
            if !absorb[to] {
                break;
            }
            for (&param, &arg) in func.blocks[to].params.iter().zip(args) {
                if aliases.insert(param, Alias::Pending(arg)).is_some() {
                    return 0;
                }
            }
            merges.push((head, to));
            at = to;
        }
    }
    // A disconnected cycle has no chain head. An alias cycle in a chain
    // would be an invalid SSA use. Leave that function for the verifier.
    if merges.is_empty() || !resolve_aliases(&mut aliases) {
        return 0;
    }
    for &(head, to) in &merges {
        let block = &mut func.blocks[to];
        let mut ops = std::mem::take(&mut block.ops);
        let terminator = std::mem::replace(&mut block.terminator, Terminator::Unreachable);
        func.blocks[head].ops.append(&mut ops);
        func.blocks[head].terminator = terminator;
    }
    super::prune_unreachable(func);
    if !aliases.is_empty() {
        let substitute = |id| match aliases.get(&id) {
            Some(Alias::Resolved(value)) => *value,
            _ => id,
        };
        for block in &mut func.blocks {
            for &op in &block.ops {
                simplify::substitute(&mut func.values[op.0 as usize].kind, substitute);
            }
            simplify::substitute_terminator(&mut block.terminator, substitute);
        }
        if let Some(validation) = &mut func.validation {
            validation.remap(substitute);
        }
        func.async_result = func.async_result.map(substitute);
    }
    merges.len()
}

fn same_types(func: &Func, params: &[ValueId], args: &[ValueId]) -> bool {
    params.len() == args.len()
        && params.iter().zip(args).all(|(&param, &arg)| {
            func.values
                .get(param.0 as usize)
                .zip(func.values.get(arg.0 as usize))
                .is_some_and(|(param, arg)| param.ty == arg.ty)
        })
}

#[derive(Clone, Copy)]
enum Alias {
    Pending(ValueId),
    Visiting,
    Resolved(ValueId),
}

/// Record every parameter-to-argument pair before resolving any pair. Values
/// on an edge arrive together, so a permutation reads its incoming values.
/// Each pending alias joins a path once. Subsequent paths stop at the result
/// already recorded for it, even when a chain spans many blocks.
fn resolve_aliases(aliases: &mut FxHashMap<ValueId, Alias>) -> bool {
    let params: Vec<_> = aliases.keys().copied().collect();
    let mut path = Vec::new();
    for param in params {
        let mut at = param;
        let resolved = loop {
            match aliases.get(&at).copied() {
                Some(Alias::Pending(next)) => {
                    aliases.insert(at, Alias::Visiting);
                    path.push(at);
                    at = next;
                }
                Some(Alias::Visiting) => return false,
                Some(Alias::Resolved(value)) => break value,
                None => break at,
            }
        };
        for visited in path.drain(..) {
            aliases.insert(visited, Alias::Resolved(resolved));
        }
    }
    true
}
