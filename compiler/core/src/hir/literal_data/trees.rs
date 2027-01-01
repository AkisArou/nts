//! A closed run of prepared literal allocations and stores. The data stream
//! describes construction, so each execution still creates fresh objects.
use super::{MAX_DEPTH, MIN_STORES, Number, closed, use_counts};
use crate::hir::{
    Absent, ArrayFill, Callee, Func, HirType, ManagedType, Memory, OpKind, Program, UnOp, ValueId,
    layout, tags,
};
use nts_semantic_schema::JsText;
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::Range;

/// The same field and element representations used by the native emitters.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u8)]
enum Storage {
    Value,
    Reference,
    Bool,
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
}

impl Storage {
    fn of(ty: &HirType) -> Option<Self> {
        Some(match ty {
            HirType::Erased => Self::Value,
            HirType::Managed(
                ManagedType::Array(_)
                | ManagedType::Table(_, _)
                | ManagedType::Object(_)
                | ManagedType::String,
            ) => Self::Reference,
            HirType::Bool => Self::Bool,
            HirType::Int { bits: 8, .. } => Self::I8,
            HirType::Int { bits: 16, .. } => Self::I16,
            HirType::Int { bits: 32, .. } => Self::I32,
            HirType::Int { bits: 64, .. } => Self::I64,
            HirType::Float { bits: 32 } => Self::F32,
            HirType::Float { bits: 64 } => Self::F64,
            _ => return None,
        })
    }

    fn accepts(self, literal: &Literal<'_>) -> bool {
        match self {
            Self::Value => !matches!(literal, Literal::Integer(_)),
            Self::Reference => matches!(
                literal,
                Literal::String(_) | Literal::Null | Literal::Container(_)
            ),
            Self::Bool => matches!(literal, Literal::Bool(_)),
            Self::I8 | Self::I16 | Self::I32 | Self::I64 => {
                matches!(literal, Literal::Integer(_))
            }
            Self::F32 | Self::F64 => matches!(literal, Literal::Number(_)),
        }
    }
}

/// Descriptor entries use the sample's actual prepared allocation type.
#[derive(Debug)]
pub struct TreePlan {
    pub block: usize,
    pub span: Range<usize>,
    pub root: ValueId,
    pub data: Vec<u8>,
    pub strings: Vec<JsText>,
    pub descriptors: Vec<ValueId>,
    pub keys: Vec<u32>,
}

enum Literal<'a> {
    Undefined,
    Null,
    Bool(bool),
    Integer(i64),
    Number(f64),
    String(&'a JsText),
    Container(Container<'a>),
}

enum Container<'a> {
    Array {
        allocation: ValueId,
        storage: Storage,
        items: Vec<Literal<'a>>,
    },
    Table(Vec<(&'a JsText, Literal<'a>)>),
    Record {
        allocation: ValueId,
        kind: Kind,
        fields: Vec<(u32, Storage, Literal<'a>)>,
    },
}

enum Store<'a> {
    Array(ValueId, u32),
    Table(ValueId, &'a JsText),
    Field(ValueId, u32),
}

struct Reader<'a> {
    program: &'a Program,
    func: &'a Func,
    rest: &'a [ValueId],
    writes: &'a [usize],
    stores: usize,
    tables: usize,
}

impl<'a> Reader<'a> {
    fn next(&mut self) -> Option<ValueId> {
        let (&first, rest) = self.rest.split_first()?;
        self.rest = rest;
        Some(first)
    }

    fn constant(&self, value: ValueId) -> Option<Literal<'a>> {
        let op = self.func.value(value);
        Some(match &op.kind {
            OpKind::ConstUndefined => Literal::Undefined,
            OpKind::ConstNull => Literal::Null,
            OpKind::ConstBool(value) => Literal::Bool(*value),
            OpKind::ConstInt(value) => Literal::Integer(i64::try_from(*value).ok()?),
            OpKind::ConstFloat(value) => Literal::Number(*value),
            OpKind::Unary {
                op: UnOp::Neg,
                operand,
            } if op.ty == HirType::NUMBER => {
                let OpKind::ConstFloat(number) = self.func.value(*operand).kind else {
                    return None;
                };
                Literal::Number(-number)
            }
            OpKind::ConstString(text) => Literal::String(text),
            _ => return None,
        })
    }

    // Only erasures that emit a tag, without changing array presence or storage.
    fn payload(&self, value: ValueId) -> Option<ValueId> {
        match self.func.value(value).kind {
            OpKind::Erase {
                value,
                slots: Absent::Impossible,
                ..
            } if !matches!(
                self.func.value(value).kind,
                OpKind::ConstNull | OpKind::ConstUndefined
            ) =>
            {
                Some(value)
            }
            OpKind::Erase { .. } => None,
            _ => Some(value),
        }
    }

    fn number(&self, value: ValueId) -> Option<Number> {
        Some(match self.constant(value)? {
            Literal::Integer(value) => Number::Int(value),
            Literal::Number(value) => Number::Float(value),
            _ => return None,
        })
    }

    fn allocate(&mut self, root: ValueId, depth: usize) -> Option<Container<'a>> {
        if depth == MAX_DEPTH {
            return None;
        }
        let op = self.func.value(root);
        match &op.kind {
            OpKind::ArrayNew {
                length,
                fill: ArrayFill::Filled,
                region: None,
            } => self.array(root, *length, depth),
            OpKind::ObjectNew {
                frame: false,
                region: None,
            } => self.record(root, depth),
            OpKind::Call {
                callee: Callee::External(name),
                args,
                frame: None,
            } if name == "nts_table_new" && self.string_kind(args) => self.table(root, depth),
            _ => None,
        }
    }

    fn string_kind(&self, args: &[ValueId]) -> bool {
        matches!(args, [kind] if self.number(*kind).and_then(Number::index) == Some(1))
    }

    fn array(&mut self, root: ValueId, length: ValueId, depth: usize) -> Option<Container<'a>> {
        let HirType::Managed(ManagedType::Array(element)) = &self.func.value(root).ty else {
            return None;
        };
        let storage = Storage::of(element)?;
        let count = self.number(length)?.index()?;
        if count as usize > self.rest.len() || count >= i32::MAX as u32 {
            return None;
        }
        let mut items = Vec::new();
        for index in 0..count {
            let (store, literal) = self.store(depth)?;
            if !matches!(store, Store::Array(receiver, slot) if receiver == root && slot == index)
                || !storage.accepts(&literal)
            {
                return None;
            }
            items.push(literal);
        }
        Some(Container::Array {
            allocation: root,
            storage,
            items,
        })
    }

    fn table(&mut self, root: ValueId, depth: usize) -> Option<Container<'a>> {
        if !matches!(&self.func.value(root).ty,
            HirType::Managed(ManagedType::Table(key, entry))
                if **key == HirType::Managed(ManagedType::String) && **entry == HirType::Erased)
        {
            return None;
        }
        self.tables += 1;
        let mut entries = Vec::new();
        for _ in 0..self.writes[root.0 as usize] {
            let (Store::Table(receiver, key), literal) = self.store(depth)? else {
                return None;
            };
            if receiver != root {
                return None;
            }
            entries.push((key, literal));
        }
        Some(Container::Table(entries))
    }

    fn record(&mut self, root: ValueId, depth: usize) -> Option<Container<'a>> {
        let ty = &self.func.value(root).ty;
        let HirType::Managed(ManagedType::Object(id)) = *ty else {
            return None;
        };
        // A callable has record storage, but its erased tag is also used by
        // typeof, generic stores, and JSON. Use the same authority as Erase.
        let kind = match tags::of_prepared(self.program, ty)? {
            tags::OBJECT => Kind::Record,
            tags::FUNCTION => Kind::FunctionRecord,
            _ => return None,
        };
        let record = self.program.layout(id)?;
        let placed = layout::place(&record.fields)?;
        let mut seen = FxHashSet::default();
        let mut fields = Vec::new();
        for _ in 0..self.writes[root.0 as usize] {
            let (Store::Field(receiver, field), literal) = self.store(depth)? else {
                return None;
            };
            if receiver != root || !seen.insert(field) {
                return None;
            }
            let at = field as usize;
            let storage = Storage::of(&record.fields.get(at)?.ty)?;
            if !storage.accepts(&literal) {
                return None;
            }
            fields.push((*placed.offsets.get(at)?, storage, literal));
        }
        Some(Container::Record {
            allocation: root,
            kind,
            fields,
        })
    }

    fn target(&self, kind: &OpKind) -> Option<(Store<'a>, ValueId)> {
        Some(match kind {
            OpKind::ArraySet {
                array,
                index,
                value,
                ..
            } => (Store::Array(*array, self.number(*index)?.index()?), *value),
            OpKind::FieldSet {
                object,
                field,
                value,
            } => (Store::Field(*object, *field), *value),
            OpKind::Call {
                callee: Callee::External(name),
                args,
                frame: None,
            } if name == "nts_map_set" => {
                let [table, key, value, rest @ ..] = args.as_slice() else {
                    return None;
                };
                let Literal::String(text) = self.constant(self.payload(*key)?)? else {
                    return None;
                };
                if !self.string_kind(rest) || self.func.value(*value).ty != HirType::Erased {
                    return None;
                }
                (Store::Table(*table, text), *value)
            }
            _ => return None,
        })
    }

    fn stored_literal(
        &mut self,
        child: Option<(ValueId, Container<'a>)>,
        target: &Store<'_>,
        value: ValueId,
        retained: Option<ValueId>,
    ) -> Option<Literal<'a>> {
        let payload = self.payload(value)?;
        if let Some((allocation, container)) = child {
            if payload != allocation {
                return None;
            }
            if let Some(retained) = retained {
                // Insertion into a fresh slot can take the allocation's
                // original count. The prepared retain and release straddle
                // only the store, so there is no intervening allocation.
                if retained != value || matches!(target, Store::Table(..)) {
                    return None;
                }
                let release = self.next()?;
                if !matches!(self.func.value(release).kind, OpKind::Release(id) if id == retained) {
                    return None;
                }
            } else if matches!(target, Store::Table(..))
                && self.program.provider == Memory::ReferenceCounting
            {
                // Map insertion holds its own reference. The prepared
                // store is followed by the writer's relinquishment.
                let release = self.next()?;
                if !matches!(self.func.value(release).kind,
                    OpKind::Release(released) if released == allocation || released == value)
                {
                    return None;
                }
            }
            return Some(Literal::Container(container));
        }
        if retained.is_some() {
            return None;
        }
        let literal = self.constant(payload)?;
        if self.func.value(value).ty == HirType::Erased
            && let Literal::Integer(integer) = literal
        {
            #[expect(
                clippy::cast_precision_loss,
                reason = "the original erasure converts to double"
            )]
            let number = integer as f64;
            return Some(Literal::Number(number));
        }
        Some(literal)
    }

    fn store(&mut self, depth: usize) -> Option<(Store<'a>, Literal<'a>)> {
        let mut child = None;
        loop {
            let id = self.next()?;
            let kind = &self.func.value(id).kind;
            let (kind, retained) = if let OpKind::Retain(value) = *kind {
                (&self.func.value(self.next()?).kind, Some(value))
            } else {
                (kind, None)
            };
            if let Some((target, value)) = self.target(kind) {
                let literal = self.stored_literal(child, &target, value, retained)?;
                self.stores += 1;
                return Some((target, literal));
            }
            if retained.is_some() {
                return None;
            }
            if self.constant(id).is_some()
                || matches!(kind, OpKind::Erase { .. }) && self.payload(id).is_some()
            {
                continue;
            }
            if child.is_some() {
                return None;
            }
            child = Some((id, self.allocate(id, depth + 1)?));
        }
    }
}

// Stream tags consumed by nts_literal_tree in nts_runtime_part_maps.h.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Kind {
    Undefined,
    Null,
    False,
    True,
    Integer,
    Number,
    String,
    Array,
    Table,
    Record,
    FunctionRecord,
}

#[derive(Default)]
struct Encoder<'a> {
    data: Vec<u8>,
    strings: Vec<JsText>,
    string_indices: FxHashMap<&'a JsText, u32>,
    descriptors: Vec<ValueId>,
    descriptor_indices: FxHashMap<&'a HirType, u32>,
    keys: Vec<u32>,
    key_shapes: FxHashMap<Vec<u32>, u32>,
}

impl<'a> Encoder<'a> {
    fn u32(&mut self, value: u32) {
        self.data.extend(value.to_le_bytes());
    }

    fn descriptor(&mut self, func: &'a Func, sample: ValueId) -> Option<u32> {
        let ty = &func.value(sample).ty;
        let next = u32::try_from(self.descriptors.len()).ok()?;
        let index = *self.descriptor_indices.entry(ty).or_insert(next);
        if index == next {
            self.descriptors.push(sample);
        }
        Some(index)
    }

    fn string(&mut self, text: &'a JsText) -> Option<u32> {
        let next = u32::try_from(self.strings.len()).ok()?;
        let index = *self.string_indices.entry(text).or_insert(next);
        if index == next {
            self.strings.push(text.clone());
        }
        Some(index)
    }

    fn key_shape(&mut self, entries: &[(&'a JsText, Literal<'a>)]) -> Option<u32> {
        let indices = entries
            .iter()
            .map(|(key, _)| self.string(key))
            .collect::<Option<Vec<_>>>()?;
        let next = u32::try_from(self.keys.len()).ok()?;
        // Even an empty shape occupies one word, its entry count.
        let index = *self.key_shapes.entry(indices.clone()).or_insert(next);
        if index == next {
            self.keys.push(u32::try_from(indices.len()).ok()?);
            self.keys.extend(indices);
        }
        Some(index)
    }

    fn container(&mut self, func: &'a Func, node: &Container<'a>) -> Option<()> {
        match node {
            Container::Array {
                allocation,
                storage,
                items,
            } => {
                let descriptor = self.descriptor(func, *allocation)?;
                self.data.push(Kind::Array as u8);
                self.u32(descriptor);
                self.u32(u32::try_from(items.len()).ok()?);
                self.data.push(*storage as u8);
                for item in items {
                    self.literal(func, item)?;
                }
            }
            Container::Table(entries) => {
                let keys = self.key_shape(entries)?;
                self.data.push(Kind::Table as u8);
                self.u32(keys);
                for (_, item) in entries {
                    self.literal(func, item)?;
                }
            }
            Container::Record {
                allocation,
                kind,
                fields,
            } => {
                let descriptor = self.descriptor(func, *allocation)?;
                self.data.push(*kind as u8);
                self.u32(descriptor);
                self.u32(u32::try_from(fields.len()).ok()?);
                for (offset, storage, item) in fields {
                    self.u32(*offset);
                    self.data.push(*storage as u8);
                    self.literal(func, item)?;
                }
            }
        }
        Some(())
    }

    fn literal(&mut self, func: &'a Func, literal: &Literal<'a>) -> Option<()> {
        match literal {
            Literal::Undefined => self.data.push(Kind::Undefined as u8),
            Literal::Null => self.data.push(Kind::Null as u8),
            Literal::Bool(false) => self.data.push(Kind::False as u8),
            Literal::Bool(true) => self.data.push(Kind::True as u8),
            Literal::Integer(value) => {
                self.data.push(Kind::Integer as u8);
                self.data.extend(value.to_le_bytes());
            }
            Literal::Number(value) => {
                self.data.push(Kind::Number as u8);
                self.data.extend(value.to_le_bytes());
            }
            Literal::String(text) => {
                let index = self.string(text)?;
                self.data.push(Kind::String as u8);
                self.u32(index);
            }
            Literal::Container(node) => self.container(func, node)?,
        }
        Some(())
    }
}

fn write_counts(func: &Func) -> Vec<usize> {
    let mut counts = vec![0; func.values.len()];
    for id in func.blocks.iter().flat_map(|block| &block.ops) {
        let target = match &func.value(*id).kind {
            OpKind::FieldSet { object, .. } => *object,
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if name == "nts_map_set" => {
                let Some(&receiver) = args.first() else {
                    continue;
                };
                receiver
            }
            _ => continue,
        };
        counts[target.0 as usize] += 1;
    }
    counts
}

#[derive(Default)]
pub(super) struct Census {
    writes: Option<Vec<usize>>,
    uses: Option<Vec<usize>>,
}

pub(super) fn find_at(
    program: &Program,
    func: &Func,
    block: usize,
    at: usize,
    census: &mut Census,
) -> Option<TreePlan> {
    let ops = &func.blocks[block].ops;
    let (&root, rest) = ops.get(at + 1..)?.split_first()?;
    // The first constant is the root's length or key-kind argument.
    let starts_here = match &func.value(root).kind {
        OpKind::ArrayNew { length, .. } => *length == ops[at],
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => name == "nts_table_new" && args.as_slice() == [ops[at]],
        _ => false,
    };
    if !starts_here {
        return None;
    }
    let mut reader = Reader {
        program,
        func,
        rest,
        writes: census.writes.get_or_insert_with(|| write_counts(func)),
        stores: 0,
        tables: 0,
    };
    let tree = reader.allocate(root, 0)?;
    if reader.stores < MIN_STORES || reader.tables == 0 {
        return None;
    }
    let end = ops.len() - reader.rest.len();
    if !closed(
        func,
        &ops[at..end],
        root,
        census.uses.get_or_insert_with(|| use_counts(func)),
    ) {
        return None;
    }
    let mut encoder = Encoder::default();
    encoder.container(func, &tree)?;
    Some(TreePlan {
        block,
        span: at..end,
        root,
        data: encoder.data,
        strings: encoder.strings,
        descriptors: encoder.descriptors,
        keys: encoder.keys,
    })
}
