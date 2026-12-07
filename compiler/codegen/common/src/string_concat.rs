//! The scalar sizing and fill order shared by the native emitters.

use nts_core::hir::{Callee, Func, OpKind, Terminator, ValueId};

#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub index: usize,
    pub source: ValueId,
    pub fragment: bool,
}

#[derive(Debug)]
pub enum Step {
    /// Read the descriptor and add its length and width to the totals.
    Size(Part),
    /// Check the u64 total and allocate at the width found by Size.
    Allocate,
    /// Write one part at the cumulative offset in code units, then advance.
    Write { index: usize, advance: bool },
}

pub fn steps<'a>(func: &'a Func, parts: &'a [ValueId]) -> impl Iterator<Item = Step> + 'a {
    parts
        .iter()
        .copied()
        .enumerate()
        .map(|(index, source)| {
            Step::Size(Part {
                index,
                source,
                fragment: matches!(func.value(source).kind, OpKind::StringFragment { .. }),
            })
        })
        .chain(std::iter::once(Step::Allocate))
        .chain((0..parts.len()).map(|index| Step::Write {
            index,
            advance: index + 1 < parts.len(),
        }))
}

/// Blocks that end by throwing or can reach only such blocks. Walk backward
/// from the terminal sites so a cycle with a possible normal exit stays hot.
#[must_use]
pub fn cold_blocks(func: &Func) -> Vec<bool> {
    let count = func.blocks.len();
    let mut cold = vec![false; count];
    if !func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .any(|&value| matches!(func.value(value).kind, OpKind::ConcatParts(_)))
    {
        return cold;
    }

    let mut predecessors = vec![Vec::new(); count];
    let mut remaining = vec![0; count];
    let mut work = Vec::new();
    for (index, block) in func.blocks.iter().enumerate() {
        if matches!(block.terminator, Terminator::Unreachable)
            || block.ops.iter().any(|&value| {
                matches!(
                    &func.value(value).kind,
                    OpKind::Call { callee: Callee::External(name), .. } if name == "nts_raise"
                )
            })
        {
            cold[index] = true;
            work.push(index);
        } else {
            for target in block.terminator.successors() {
                remaining[index] += 1;
                predecessors[target.0 as usize].push(index);
            }
        }
    }
    while let Some(index) = work.pop() {
        for &pred in &predecessors[index] {
            remaining[pred] -= 1;
            if remaining[pred] == 0 {
                cold[pred] = true;
                work.push(pred);
            }
        }
    }
    cold
}

#[must_use]
pub fn cold_name(function: &str, value: ValueId) -> String {
    format!("__nts_cold_concat_{function}_{}", value.0)
}
