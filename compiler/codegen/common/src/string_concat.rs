//! The scalar sizing and fill order shared by the native emitters.

use nts_core::hir::{
    Callee, Digits, Func, HirType, OpKind, StringFormat, Terminator, ValueId,
    string_units::FuncViews, string_width,
};
use rustc_hash::FxHashMap;

/// How one part of a copy is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// A string, its data, length and width read from its header here.
    String,
    /// A string whose header a loop's view loaded once before the loop
    /// (`hir::string_units`); its registers stand for the loads. Valid because
    /// a live string's header never changes: a string is flat, and the one
    /// operation that changes a header in place -- an append into a uniquely
    /// owned string -- consumes the value it changes, so no read of that
    /// value follows it (`NtsUnits` in `nts_runtime.h`).
    Viewed(usize),
    /// A primitive formatted into frame storage, read through its descriptor.
    Fragment,
    /// An int32 formatted as scalars at its site: magnitude, sign and length,
    /// bounded by what its input's facts proved there.
    Decimal(Digits),
}

#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub index: usize,
    pub source: ValueId,
    pub read: Source,
}

/// The width the copy is allocated and written at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    /// Every part is proved stored one byte a unit (`hir::string_width`):
    /// allocated narrow, with no width read from any part.
    Narrow,
    /// The widest part's width, combined from each part at run time.
    Dynamic,
}

#[derive(Debug)]
pub enum Step {
    /// Read the part and add its length (and, at `Width::Dynamic`, its width)
    /// to the totals.
    Size(Part),
    /// Check the u64 total and allocate at the plan's width.
    Allocate,
    /// Write one part at the cumulative offset in code units, then advance.
    Write { part: Part, advance: bool },
}

/// One copy's decisions, made once for both native emitters.
#[derive(Debug)]
pub struct Plan {
    pub width: Width,
    pub steps: Vec<Step>,
}

/// Where a copy is emitted: at its own site, where a loop's views and an
/// int32 fragment's scalars are in reach, or in a cold wrapper, which takes
/// every part as a parameter and formats a cold number into its own frame.
#[derive(Clone, Copy, Debug)]
pub enum Site<'a> {
    Hot(Option<&'a FuncViews>),
    Cold(&'a ColdCopies),
}

#[must_use]
pub fn plan(func: &Func, value: ValueId, parts: &[ValueId], site: Site<'_>) -> Plan {
    let width = if parts.iter().all(|&part| string_width::narrow(func, part)) {
        Width::Narrow
    } else {
        Width::Dynamic
    };
    let parts: Vec<Part> = parts
        .iter()
        .copied()
        .enumerate()
        .map(|(index, source)| Part {
            index,
            source,
            read: read_of(func, value, source, site),
        })
        .collect();
    let count = parts.len();
    let steps = parts
        .iter()
        .map(|&part| Step::Size(part))
        .chain(std::iter::once(Step::Allocate))
        .chain(parts.iter().map(|&part| Step::Write {
            part,
            advance: part.index + 1 < count,
        }))
        .collect();
    Plan { width, steps }
}

fn read_of(func: &Func, value: ValueId, source: ValueId, site: Site<'_>) -> Source {
    match (site, &func.value(source).kind) {
        // A hot copy writes an int32's digits itself. A cold wrapper formats
        // its numbers, int32s included, into its own frame; any other
        // fragment arrives formatted, as a descriptor.
        (
            Site::Hot(_),
            OpKind::StringFragment {
                format: StringFormat::Int32(digits),
                ..
            },
        ) => Source::Decimal(*digits),
        (_, OpKind::StringFragment { .. }) => Source::Fragment,
        (Site::Hot(Some(views)), _) => views
            .part(value, source)
            .map_or(Source::String, |(at, _)| Source::Viewed(at)),
        _ => Source::String,
    }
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
    stays: rustc_hash::FxHashSet<ValueId>,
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
        let mut stays = rustc_hash::FxHashSet::default();
        for (block, &cold) in func.blocks.iter().zip(&blocks) {
            if !cold {
                continue;
            }
            for &value in &block.ops {
                let OpKind::ConcatParts(parts) = &func.value(value).kind else {
                    continue;
                };
                for &part in parts {
                    let int32 = matches!(
                        func.value(part).kind,
                        OpKind::StringFragment {
                            format: StringFormat::Int32(_),
                            ..
                        }
                    );
                    // An int32 is always formatted again in the wrapper: it
                    // has no descriptor to pass. One a length check reads is
                    // also formatted at its site, for that check.
                    if measured.contains(&part) && !int32 {
                        continue;
                    }
                    if let Some(number) = pure_number(func, part) {
                        numbers.insert(part, number);
                        if measured.contains(&part) {
                            stays.insert(part);
                        }
                    }
                }
            }
        }
        Self {
            blocks,
            numbers,
            stays,
        }
    }

    /// The scalar a cold wrapper formats `part` from, where it formats it.
    #[must_use]
    pub fn number(&self, part: ValueId) -> Option<ColdNumber> {
        self.numbers.get(&part).copied()
    }

    /// Whether `part` is formatted only in its cold wrapper, so its own site
    /// emits nothing. A fragment read by a length check stays at its site.
    #[must_use]
    pub fn moved(&self, part: ValueId) -> bool {
        self.numbers.contains_key(&part) && !self.stays.contains(&part)
    }
}

// Move only formatting of an exact scalar. Its producer (including a getter
// or other observable conversion) still executes at its original HIR site.
fn pure_number(func: &Func, part: ValueId) -> Option<ColdNumber> {
    let OpKind::StringFragment {
        input,
        format: StringFormat::Number | StringFormat::Int32(_),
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
