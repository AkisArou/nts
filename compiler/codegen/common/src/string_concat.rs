//! The scalar sizing and fill order shared by the native emitters.

use nts_core::hir::{Callee, Func, HirType, OpKind, StringFormat, Terminator, ValueId};
use rustc_hash::FxHashMap;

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

/// An already-evaluated scalar passed to a cold copy for pure formatting.
#[derive(Clone, Copy, Debug)]
pub enum ColdNumber {
    I32(ValueId),
    Double(ValueId),
}

impl ColdNumber {
    #[must_use]
    pub fn input(self) -> ValueId {
        match self {
            Self::I32(value) | Self::Double(value) => value,
        }
    }
}

#[derive(Debug)]
pub struct ColdCopies {
    pub blocks: Vec<bool>,
    numbers: FxHashMap<ValueId, ColdNumber>,
}

impl ColdCopies {
    #[must_use]
    pub fn new(func: &Func) -> Self {
        let blocks = cold_blocks(func);
        let measured: rustc_hash::FxHashSet<_> = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .filter_map(|&value| match func.value(value).kind {
                OpKind::Length(of) => Some(of),
                _ => None,
            })
            .collect();
        let mut numbers = FxHashMap::default();
        for (block, &cold) in func.blocks.iter().zip(&blocks) {
            if !cold {
                continue;
            }
            for &value in &block.ops {
                let OpKind::ConcatParts(parts) = &func.value(value).kind else {
                    continue;
                };
                for &part in parts {
                    if !measured.contains(&part)
                        && let Some(number) = pure_number(func, part)
                    {
                        numbers.insert(part, number);
                    }
                }
            }
        }
        Self { blocks, numbers }
    }

    /// A fragment read by a length check stays at its original site.
    #[must_use]
    pub fn number(&self, part: ValueId) -> Option<ColdNumber> {
        self.numbers.get(&part).copied()
    }
}

// Move only formatting of an exact scalar. Its producer (including a getter
// or other observable conversion) still executes at its original HIR site.
fn pure_number(func: &Func, part: ValueId) -> Option<ColdNumber> {
    let OpKind::StringFragment {
        input,
        format: StringFormat::Number,
    } = func.value(part).kind
    else {
        return None;
    };
    match func.value(input).ty {
        HirType::Int {
            bits: 32,
            signed: true,
        } => Some(ColdNumber::I32(input)),
        HirType::NUMBER => Some(ColdNumber::Double(input)),
        _ => None,
    }
}

/// Blocks that end by throwing or can reach only such blocks. Walk backward
/// from the terminal sites so a cycle with a possible normal exit stays hot.
fn cold_blocks(func: &Func) -> Vec<bool> {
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
