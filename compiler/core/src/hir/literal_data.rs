//! Project a closed initializer in prepared HIR onto a typed construction
//! loop and read-only bytes. The original HIR still supplies the layouts,
//! allocation sites, and ownership facts.

use super::{
    ArrayFill, Func, HirType, ManagedType, OpKind, Program, UnOp, ValueId, operands_of,
    operands_of_terminator,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;

mod trees;
pub use trees::TreePlan;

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
    Bool,
    Array(Box<Array>),
    Record(Box<Record>),
}

/// One concrete record and its first writes, in source order. Fields absent
/// from the recipe keep the allocator's initial state.
#[derive(Debug)]
pub struct Record {
    pub sample: ValueId,
    pub fields: Vec<Field>,
}

#[derive(Debug)]
pub struct Field {
    pub index: u32,
    pub ty: HirType,
    pub item: Item,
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
    Bool(bool),
    Array(ParsedArray),
    Record(ParsedRecord),
}

#[derive(Debug)]
struct ParsedRecord {
    allocation: ValueId,
    fields: Vec<(u32, ParsedItem)>,
}

enum Store {
    Array(ValueId, u32),
    Field(ValueId, u32),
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

    /// The scalar payloads this plan can write into prepared storage.
    /// Strings and absent or erased values still use their original writes.
    fn scalar(&self, value: ValueId) -> Option<ParsedItem> {
        match self.func.value(value).kind {
            OpKind::ConstBool(value) => Some(ParsedItem::Bool(value)),
            _ => self.number(value).map(ParsedItem::Number),
        }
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
            let (store, item) = self.store(depth)?;
            if !matches!(store, Store::Array(into, at) if into == allocation && at as usize == index)
            {
                return None;
            }
            items.push(item);
        }
        Some(ParsedArray { allocation, items })
    }

    fn record(&mut self, allocation: ValueId, depth: usize) -> Option<ParsedRecord> {
        if depth == MAX_DEPTH {
            return None;
        }
        let mut fields = Vec::new();
        loop {
            let before = self.rest;
            let stores = self.stores;
            if let Some((Store::Field(into, index), item)) = self.store(depth)
                && into == allocation
            {
                fields.push((index, item));
            } else {
                // Let the parent validate the store that consumes this object.
                self.rest = before;
                self.stores = stores;
                break;
            }
        }
        Some(ParsedRecord { allocation, fields })
    }

    fn store(&mut self, depth: usize) -> Option<(Store, ParsedItem)> {
        let mut child = None;
        loop {
            let at = self.next()?;
            let (store, value) = match self.func.value(at).kind {
                _ if self.scalar(at).is_some() => continue,
                OpKind::ArrayNew { .. } if child.is_none() => {
                    child = Some((at, ParsedItem::Array(self.array(at, depth + 1)?)));
                    continue;
                }
                OpKind::ObjectNew {
                    frame: false,
                    region: None,
                } if child.is_none() => {
                    child = Some((at, ParsedItem::Record(self.record(at, depth + 1)?)));
                    continue;
                }
                OpKind::ArraySet {
                    array,
                    index,
                    value,
                    ..
                } => (Store::Array(array, self.number(index)?.index()?), value),
                OpKind::FieldSet {
                    object,
                    field,
                    value,
                } => (Store::Field(object, field), value),
                _ => return None,
            };
            self.stores += 1;
            let item = match child {
                Some((definition, item)) if definition == value => item,
                Some(_) => return None,
                None => self.scalar(value)?,
            };
            return Some((store, item));
        }
    }
}

fn array_shape(program: &Program, func: &Func, arrays: &[&ParsedArray]) -> Option<Array> {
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
    let items = arrays
        .iter()
        .flat_map(|array| &array.items)
        .collect::<Vec<_>>();
    let HirType::Managed(ManagedType::Array(destination)) = ty else {
        return None;
    };
    let item = if items.is_empty() {
        None
    } else {
        Some(item_shape(program, func, destination, &items)?)
    };
    Some(Array {
        sample: first.allocation,
        allocations: arrays.iter().map(|array| array.allocation).collect(),
        fixed_length,
        item,
    })
}

fn item_shape(
    program: &Program,
    func: &Func,
    destination: &HirType,
    items: &[&ParsedItem],
) -> Option<Item> {
    Some(match items.first()? {
        ParsedItem::Number(_) => Item::Number(number_shape(destination, items)?),
        ParsedItem::Bool(_)
            if *destination == HirType::Bool
                && items.iter().all(|item| matches!(item, ParsedItem::Bool(_))) =>
        {
            Item::Bool
        }
        ParsedItem::Array(_) => {
            let children = items
                .iter()
                .map(|&item| match item {
                    ParsedItem::Array(array) if func.value(array.allocation).ty == *destination => {
                        Some(array)
                    }
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            Item::Array(Box::new(array_shape(program, func, &children)?))
        }
        ParsedItem::Record(_) => {
            Item::Record(Box::new(record_shape(program, func, destination, items)?))
        }
        ParsedItem::Bool(_) => return None,
    })
}

fn number_shape(destination: &HirType, items: &[&ParsedItem]) -> Option<NumberData> {
    if !matches!(destination, HirType::Float { .. } | HirType::Int { .. }) {
        return None;
    }
    let numbers = items
        .iter()
        .map(|&item| match item {
            ParsedItem::Number(n) => Some(*n),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let encoding = NumberData::of(numbers.into_iter());
    if encoding == NumberData::Float && !matches!(destination, HirType::Float { .. }) {
        return None;
    }
    Some(encoding)
}

fn record_shape(
    program: &Program,
    func: &Func,
    destination: &HirType,
    items: &[&ParsedItem],
) -> Option<Record> {
    let HirType::Managed(ManagedType::Object(ty)) = destination else {
        return None;
    };
    let layout = program.layout(*ty)?;
    let records = items
        .iter()
        .map(|&item| match item {
            ParsedItem::Record(record) if func.value(record.allocation).ty == *destination => {
                Some(record)
            }
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let first = records.first()?;
    if records
        .iter()
        .any(|record| record.fields.len() != first.fields.len())
    {
        return None;
    }
    let mut seen = FxHashSet::default();
    let mut fields = Vec::with_capacity(first.fields.len());
    for (column, &(index, _)) in first.fields.iter().enumerate() {
        if !seen.insert(index) {
            return None;
        }
        let ty = &layout.fields.get(index as usize)?.ty;
        let values = records
            .iter()
            .map(|record| {
                let (actual, value) = &record.fields[column];
                (*actual == index).then_some(value)
            })
            .collect::<Option<Vec<_>>>()?;
        fields.push(Field {
            index,
            ty: ty.clone(),
            item: item_shape(program, func, ty, &values)?,
        });
    }
    Some(Record {
        sample: first.allocation,
        fields,
    })
}

fn encode(array: &ParsedArray, shape: &Array, data: &mut Vec<u8>) -> Option<()> {
    if shape.fixed_length.is_none() {
        data.extend_from_slice(&u32::try_from(array.items.len()).ok()?.to_le_bytes());
    }
    for item in &array.items {
        encode_item(item, shape.item.as_ref()?, data)?;
    }
    Some(())
}

fn encode_item(item: &ParsedItem, shape: &Item, data: &mut Vec<u8>) -> Option<()> {
    match (item, shape) {
        (ParsedItem::Number(n), Item::Number(encoding)) => n.write(*encoding, data)?,
        (ParsedItem::Bool(value), Item::Bool) => data.push(u8::from(*value)),
        (ParsedItem::Array(child), Item::Array(shape)) => encode(child, shape, data)?,
        (ParsedItem::Record(record), Item::Record(shape)) => {
            for ((_, value), field) in record.fields.iter().zip(&shape.fields) {
                encode_item(value, &field.item, data)?;
            }
        }
        _ => return None,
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

fn find_at(
    program: &Program,
    func: &Func,
    block: usize,
    at: usize,
    uses: &mut Option<Vec<usize>>,
) -> Option<Plan> {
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
    let array = array_shape(program, func, &[&parsed])?;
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
fn find(program: &Program, func: &Func, native: bool) -> (Vec<Plan>, Vec<TreePlan>) {
    let mut arrays = Vec::new();
    let mut trees = Vec::new();
    let mut uses = None;
    let mut census = trees::Census::default();
    for (block, body) in func.blocks.iter().enumerate() {
        let mut at = 0;
        while body.ops.len() - at >= MIN_STORES {
            if let Some(plan) = find_at(program, func, block, at, &mut uses) {
                at = plan.span.end;
                arrays.push(plan);
            } else if native
                && let Some(plan) = trees::find_at(program, func, block, at, &mut census)
            {
                at = plan.span.end;
                trees.push(plan);
            } else {
                at += 1;
            }
        }
    }
    (arrays, trees)
}

/// Plans selected for this emission and a constant-time lookup by operation.
/// The mask is empty when every operation emits as before.
#[derive(Debug, Default)]
pub struct Plans {
    pub sites: Vec<Plan>,
    pub trees: Vec<TreePlan>,
    roots: FxHashMap<ValueId, usize>,
    tree_roots: FxHashMap<ValueId, usize>,
    omitted: Vec<bool>,
}

impl Plans {
    pub fn select(program: &Program, func: &Func, keep: impl Fn(&Plan) -> bool) -> Self {
        let (sites, trees) = find(program, func, false);
        Self::index(func, sites.into_iter().filter(keep).collect(), trees)
    }

    #[must_use]
    pub fn native(program: &Program, func: &Func) -> Self {
        let (sites, trees) = find(program, func, true);
        Self::index(func, sites, trees)
    }

    fn index(func: &Func, sites: Vec<Plan>, trees: Vec<TreePlan>) -> Self {
        if sites.is_empty() && trees.is_empty() {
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
        let mut tree_roots = FxHashMap::default();
        for (index, plan) in trees.iter().enumerate() {
            tree_roots.insert(plan.root, index);
            for &id in &func.blocks[plan.block].ops[plan.span.clone()] {
                omitted[id.0 as usize] = id != plan.root;
            }
        }
        Self {
            sites,
            trees,
            roots,
            tree_roots,
            omitted,
        }
    }

    #[must_use]
    pub fn tree(&self, value: ValueId) -> Option<&TreePlan> {
        self.tree_roots.get(&value).map(|&at| &self.trees[at])
    }

    #[must_use]
    pub fn constructs(&self, value: ValueId) -> bool {
        self.roots.contains_key(&value) || self.tree_roots.contains_key(&value)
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
