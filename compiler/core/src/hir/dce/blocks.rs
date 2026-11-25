//! Canonical straight-line blocks, before lifetimes and counting are decided.

use crate::hir::{Func, OpKind, Terminator};

/// Concatenate an unconditional successor with its sole predecessor. No
/// operation crosses another operation or a real branch. Parameters and entry
/// points stay put, including implicit await rejection entries. A reachable
/// loop header has an entry/back edge (or is block zero), so it cannot be an
/// absorbed successor.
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
                && func.blocks[at].params.is_empty()
                && matches!(&func.blocks[predecessor[at]].terminator,
                    Terminator::Jump { target, args }
                    if target.0 as usize == at && args.is_empty() && predecessor[at] != at)
        })
        .collect();
    let mut visited = vec![false; count];
    let mut merged = 0;
    // The second pass only catches disconnected cycles. They have no chain
    // head, but must not turn this walk into a recursive or repeated search.
    for heads_only in [true, false] {
        for at in 0..count {
            if visited[at] || (heads_only && absorb[at]) {
                continue;
            }
            visited[at] = true;
            let mut ops = std::mem::take(&mut func.blocks[at].ops);
            let mut terminator =
                std::mem::replace(&mut func.blocks[at].terminator, Terminator::Unreachable);
            while let Terminator::Jump { target, .. } = terminator {
                let to = target.0 as usize;
                if !absorb[to] || visited[to] {
                    break;
                }
                visited[to] = true;
                ops.append(&mut func.blocks[to].ops);
                terminator =
                    std::mem::replace(&mut func.blocks[to].terminator, Terminator::Unreachable);
                merged += 1;
            }
            func.blocks[at].ops = ops;
            func.blocks[at].terminator = terminator;
        }
    }
    if merged > 0 {
        super::prune_unreachable(func);
    }
    merged
}
