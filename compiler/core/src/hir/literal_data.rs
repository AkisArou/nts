//! Project a closed initializer in prepared HIR onto a typed construction
//! loop and read-only bytes. The original HIR still supplies the layouts,
//! allocation sites, and ownership facts.

use super::{
    ArrayFill, Func, HirType, ManagedType, OpKind, UnOp, ValueId, operands_of,
    operands_of_terminator,
};
use rustc_hash::FxHashMap;
use std::ops::Range;

const MIN_STORES: usize = 1024;
const MAX_DEPTH: usize = 64;

/// One array allocation and its repeated construction shape. The sample
/// site supplies the prepared array type and the backend's layout decisions.
#[derive(Debug)]
pub struct Array {
    pub sample: ValueId,
    /// Physical representations may additionally be chosen per allocation.
    pub allocations: Vec<ValueId>,
    /// A variable length is a little-endian u32 at this point in the stream.
    pub fixed_length: Option<u32>,
    /// An empty array requires no element operation.
    pub item: Option<Item>,
}

#[derive(Debug)]
pub enum Item {
    Number(NumberData),
    Array(Box<Array>),
}

/// The narrowest exact integer storage common to this column, or binary64.
/// Native array storage uses the prepared type independently of this width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberData {
    Integer { bytes: u8, signed: bool },
    Float,
}

#[derive(Debug)]
pub struct Plan {
    pub block: usize,
    /// Exactly these operations, including the root's length constant, can
    /// be replaced by one call producing the original root value.
    pub span: Range<usize>,
    pub root: ValueId,
    pub array: Array,
    pub data: Vec<u8>,
}

#[derive(Debug)]
struct ParsedArray {
    allocation: ValueId,
    items: Vec<ParsedItem>,
}

#[derive(Debug)]
enum ParsedItem {
    Number(Number),
    Array(ParsedArray),
}

#[derive(Debug, Clone, Copy)]
enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    fn of(kind: &OpKind) -> Option<Self> {
        match *kind {
            OpKind::ConstInt(n) => i64::try_from(n).ok().map(Self::Int),
            OpKind::ConstFloat(n) => Some(Self::Float(n)),
            _ => None,
        }
    }

    fn index(self) -> Option<u32> {
        u32::try_from(self.integer()?).ok()
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "checked exactly representable"
    )]
    fn integer(self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(n),
            Self::Float(n)
                if n.abs() <= 9_007_199_254_740_991.0
                    && n.fract() == 0.0
                    && n.to_bits() != (-0.0_f64).to_bits() =>
            {
                Some(n as i64)
            }
            Self::Float(_) => None,
        }
    }

    fn write(self, encoding: NumberData, data: &mut Vec<u8>) -> Option<()> {
        match encoding {
            NumberData::Integer { bytes, .. } => {
                data.extend_from_slice(&self.integer()?.to_le_bytes()[..usize::from(bytes)]);
            }
            NumberData::Float => {
                let Self::Float(n) = self else { return None };
                data.extend_from_slice(&n.to_le_bytes());
            }
        }
        Some(())
    }
}

impl NumberData {
    fn of(numbers: impl Iterator<Item = Number>) -> Self {
        let mut least = 0;
        let mut most = 0;
        for n in numbers {
            let Some(n) = n.integer() else {
                return Self::Float;
            };
            least = least.min(n);
            most = most.max(n);
        }
        let signed = least < 0;
        let fits = |bits: u8| {
            let magnitude = bits - u8::from(signed);
            least >= -(1_i64 << magnitude) && most < (1_i64 << magnitude)
        };
        let bytes = [1, 2, 4]
            .into_iter()
            .find(|&bytes| fits(bytes * 8))
            .unwrap_or(8);
        Self::Integer { bytes, signed }
    }
}

struct Reader<'a> {
    func: &'a Func,
    rest: &'a [ValueId],
    stores: usize,
}

impl Reader<'_> {
    fn next(&mut self) -> Option<ValueId> {
        let (&first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(first)
    }

    fn number(&self, value: ValueId) -> Option<Number> {
        let op = self.func.value(value);
        if op.ty == HirType::NUMBER
            && let OpKind::Unary {
                op: UnOp::Neg,
                operand,
            } = op.kind
            && let OpKind::ConstFloat(number) = self.func.value(operand).kind
        {
            return Some(Number::Float(-number));
        }
        Number::of(&op.kind)
    }

    fn array(&mut self, allocation: ValueId, depth: usize) -> Option<ParsedArray> {
        if depth == MAX_DEPTH {
            return None;
        }
        let op = self.func.value(allocation);
        let OpKind::ArrayNew {
            length,
            fill: ArrayFill::Filled,
            region: None,
        } = op.kind
        else {
            return None;
        };
        if !matches!(op.ty, HirType::Managed(ManagedType::Array(_))) {
            return None;
        }
        let length = usize::try_from(self.number(length)?.index()?).ok()?;
        // Every filled slot needs a store in the remaining run.
        if length > i32::MAX as usize || length > self.rest.len() {
            return None;
        }
        let mut items = Vec::new();
        for index in 0..length {
            items.push(self.item(allocation, index, depth)?);
        }
        Some(ParsedArray { allocation, items })
    }

    fn item(&mut self, array: ValueId, index: usize, depth: usize) -> Option<ParsedItem> {
        let mut child = None;
        loop {
            let at = self.next()?;
            match self.func.value(at).kind {
                _ if self.number(at).is_some() => {}
                OpKind::ArrayNew { .. } if child.is_none() => {
                    child = Some(self.array(at, depth + 1)?);
                }
                OpKind::ArraySet {
                    array: into,
                    index: at,
                    value,
                    ..
                } if into == array && self.number(at)?.index()? as usize == index => {
                    self.stores += 1;
                    return match child {
                        Some(child) if child.allocation == value => Some(ParsedItem::Array(child)),
                        Some(_) => None,
                        None => Some(ParsedItem::Number(self.number(value)?)),
                    };
                }
                _ => return None,
            }
        }
    }
}

fn shape(func: &Func, arrays: &[&ParsedArray]) -> Option<Array> {
    let first = arrays.first()?;
    let ty = &func.value(first.allocation).ty;
    if arrays
        .iter()
        .any(|array| &func.value(array.allocation).ty != ty)
    {
        return None;
    }
    let fixed_length = arrays
        .iter()
        .all(|array| array.items.len() == first.items.len())
        .then(|| u32::try_from(first.items.len()).ok())
        .flatten();
    let items = arrays.iter().flat_map(|array| &array.items);
    let HirType::Managed(ManagedType::Array(destination)) = ty else {
        return None;
    };
    let item = match items.clone().next() {
        Some(ParsedItem::Number(_)) => {
            if !matches!(**destination, HirType::Float { .. } | HirType::Int { .. }) {
                return None;
            }
            let numbers = items.map(|item| match item {
                ParsedItem::Number(n) => Some(*n),
                ParsedItem::Array(_) => None,
            });
            let numbers = numbers.collect::<Option<Vec<_>>>()?;
            let encoding = NumberData::of(numbers.into_iter());
            if encoding == NumberData::Float && !matches!(**destination, HirType::Float { .. }) {
                return None;
            }
            Some(Item::Number(encoding))
        }
        Some(ParsedItem::Array(_)) => {
            let children = items
                .map(|item| match item {
                    ParsedItem::Array(array) => Some(array),
                    ParsedItem::Number(_) => None,
                })
                .collect::<Option<Vec<_>>>()?;
            if children
                .iter()
                .any(|child| &func.value(child.allocation).ty != destination.as_ref())
            {
                return None;
            }
            Some(Item::Array(Box::new(shape(func, &children)?)))
        }
        None => None,
    };
    Some(Array {
        sample: first.allocation,
        allocations: arrays.iter().map(|array| array.allocation).collect(),
        fixed_length,
        item,
    })
}

fn encode(array: &ParsedArray, shape: &Array, data: &mut Vec<u8>) -> Option<()> {
    if shape.fixed_length.is_none() {
        data.extend_from_slice(&u32::try_from(array.items.len()).ok()?.to_le_bytes());
    }
    for item in &array.items {
        match (item, shape.item.as_ref()?) {
            (ParsedItem::Number(n), Item::Number(encoding)) => n.write(*encoding, data)?,
            (ParsedItem::Array(child), Item::Array(shape)) => encode(child, shape, data)?,
            _ => return None,
        }
    }
    Some(())
}

fn use_counts(func: &Func) -> Vec<usize> {
    let mut uses = vec![0; func.values.len()];
    for block in &func.blocks {
        let ops = block
            .ops
            .iter()
            .flat_map(|&id| operands_of(&func.value(id).kind));
        for id in ops.chain(operands_of_terminator(&block.terminator)) {
            uses[id.0 as usize] += 1;
        }
    }
    uses
}

fn closed(func: &Func, span: &[ValueId], root: ValueId, uses: &[usize]) -> bool {
    let mut outside: FxHashMap<_, _> = span
        .iter()
        .filter(|&&id| id != root)
        .map(|&id| (id, uses[id.0 as usize]))
        .collect();
    for &id in span {
        for read in operands_of(&func.value(id).kind) {
            if let Some(count) = outside.get_mut(&read) {
                *count -= 1;
            }
        }
    }
    outside.values().all(|&count| count == 0)
}

fn find_at(func: &Func, block: usize, at: usize, uses: &mut Option<Vec<usize>>) -> Option<Plan> {
    let ops = &func.blocks[block].ops;
    let (&root, rest) = ops.get(at + 1..)?.split_first()?;
    let OpKind::ArrayNew { length, .. } = func.value(root).kind else {
        return None;
    };
    if length != ops[at] {
        return None;
    }
    let mut reader = Reader {
        func,
        rest,
        stores: 0,
    };
    let parsed = reader.array(root, 0)?;
    if reader.stores < MIN_STORES {
        return None;
    }
    let end = ops.len() - reader.rest.len();
    if !closed(
        func,
        &ops[at..end],
        root,
        uses.get_or_insert_with(|| use_counts(func)),
    ) {
        return None;
    }
    let array = shape(func, &[&parsed])?;
    let mut data = Vec::new();
    encode(&parsed, &array, &mut data)?;
    Some(Plan {
        block,
        span: at..end,
        root,
        array,
        data,
    })
}

/// Find the disjoint runs a backend can replace. Blocks too small to pay for
/// a plan never build a use census or examine literal shapes.
#[must_use]
fn find(func: &Func) -> Vec<Plan> {
    let mut out = Vec::new();
    let mut uses = None;
    for (block, body) in func.blocks.iter().enumerate() {
        let mut at = 0;
        while body.ops.len() - at >= MIN_STORES {
            if let Some(plan) = find_at(func, block, at, &mut uses) {
                at = plan.span.end;
                out.push(plan);
            } else {
                at += 1;
            }
        }
    }
    out
}

/// Plans selected for this emission and a constant-time lookup by operation.
/// The mask is empty when every operation emits as before.
#[derive(Debug, Default)]
pub struct Plans {
    pub sites: Vec<Plan>,
    roots: FxHashMap<ValueId, usize>,
    omitted: Vec<bool>,
}

impl Plans {
    pub fn select(func: &Func, keep: impl Fn(&Plan) -> bool) -> Self {
        let sites: Vec<_> = find(func).into_iter().filter(keep).collect();
        if sites.is_empty() {
            return Self::default();
        }
        let mut roots = FxHashMap::default();
        let mut omitted = vec![false; func.values.len()];
        for (index, plan) in sites.iter().enumerate() {
            roots.insert(plan.root, index);
            for &id in &func.blocks[plan.block].ops[plan.span.clone()] {
                omitted[id.0 as usize] = id != plan.root;
            }
        }
        Self {
            sites,
            roots,
            omitted,
        }
    }

    #[must_use]
    pub fn omitted(&self, value: ValueId) -> bool {
        self.omitted.get(value.0 as usize).copied().unwrap_or(false)
    }

    #[must_use]
    pub fn root(&self, value: ValueId) -> Option<&Plan> {
        self.roots.get(&value).map(|&at| &self.sites[at])
    }
}
