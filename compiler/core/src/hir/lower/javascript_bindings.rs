//! Storage for JavaScript bindings whose writes disagree with the checker.

use super::{
    Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, TypeId, ValueId,
    parameters::in_javascript, syntax,
};
use crate::hir::Absent;
use nts_semantic_schema::{SymbolId, SymbolRecord, TypeKind, VariableKind};
use rustc_hash::FxHashMap;

/// Possible physical values of a binding whose storage keeps a tag. An
/// unclassified write rules out narrowing by excluding the other kinds.
pub(super) struct WriteJoin {
    members: Vec<HirType>,
    complete: bool,
}

impl FuncBuilder<'_> {
    /// The checker continues to type a JavaScript binding from its declaration
    /// even when the program writes a value of another kind. The storage must
    /// carry every write, including writes made by other function bodies.
    pub(super) fn javascript_binding_storage(&self, symbol: u32) -> Option<HirType> {
        if !self.snapshot.has_javascript {
            return None;
        }
        self.snapshot
            .javascript_bindings
            .get_or_init(|| self.javascript_write_joins())
            .get(&SymbolId(symbol))
            .map(|_| HirType::Erased)
    }

    /// A write from another binding can carry every representation that
    /// reaches that read. The checker's old concrete type on that identifier
    /// cannot keep its destination concrete after the source needs a tag.
    fn javascript_write_joins(&self) -> FxHashMap<SymbolId, WriteJoin> {
        let mut joins = FxHashMap::default();
        let mut destinations: FxHashMap<SymbolId, Vec<SymbolId>> = FxHashMap::default();
        for (index, record) in (0..=u32::MAX).zip(&self.snapshot.symbols) {
            let symbol = SymbolId(index);
            let Some((declaration, name)) = self.javascript_declaration(record) else {
                continue;
            };
            let writes: Vec<_> = if self.variable_kind(declaration) == Some(VariableKind::Const) {
                Vec::new()
            } else {
                self.snapshot
                    .mentions_of(symbol)
                    .iter()
                    .copied()
                    .filter(|&at| at != name && self.writes_value_at(at))
                    .collect()
            };
            let initializer = self.javascript_written_value(name);
            for value in initializer.into_iter().chain(
                writes
                    .iter()
                    .filter_map(|&at| self.javascript_written_value(at)),
            ) {
                let value = self.through_parentheses(value);
                if self.kind_of(value) == Some(syntax::IDENTIFIER)
                    && let Some(source) = self.node(value).symbol
                {
                    destinations
                        .entry(self.denoted_symbol(source))
                        .or_default()
                        .push(symbol);
                }
            }
            if let Some(join) = self.javascript_write_join(declaration, name, &writes) {
                joins.insert(symbol, join);
            }
        }
        propagate_javascript_tags(&mut joins, destinations);
        joins
    }

    fn javascript_declaration(&self, record: &SymbolRecord) -> Option<(NodeId, NodeId)> {
        let declaration = *record.declarations.first()?;
        if !matches!(
            self.kind_of(declaration),
            Some(syntax::VARIABLE_DECLARATION | syntax::PARAMETER | syntax::BINDING_ELEMENT)
        ) || !in_javascript(self, declaration)
        {
            return None;
        }
        Some((declaration, self.name_node(declaration)?))
    }

    fn javascript_write_join(
        &self,
        declaration: NodeId,
        name: NodeId,
        writes: &[NodeId],
    ) -> Option<WriteJoin> {
        if writes.is_empty() {
            return None;
        }
        let declared = self.javascript_write_type(name);
        if declared == Some(HirType::Erased) {
            return None;
        }
        let mut members: Vec<_> = declared.into_iter().collect();
        let mut complete = self.variable_kind(declaration) == Some(VariableKind::Let)
            && self
                .child_slots::<4>(declaration)
                .and_then(|[_, _, _, initializer]| initializer)
                .is_some_and(|value| {
                    self.javascript_proven_write(value)
                        && self.javascript_write_type(value).as_ref() == members.first()
                });
        for &at in writes {
            let Some((written, proved)) = self.javascript_write_at(at) else {
                complete = false;
                continue;
            };
            complete &= proved;
            if !members
                .iter()
                .any(|member| self.javascript_write_fits(&written, member))
            {
                members.push(written);
            }
        }
        (members.len() > 1).then_some(WriteJoin { members, complete })
    }

    fn javascript_write_at(&self, at: NodeId) -> Option<(HirType, bool)> {
        if let Some(value) = self.javascript_written_value(at) {
            let schema = *self.snapshot.node_types.get(&value)?;
            // An unchecked expression has no known kind. Lowering still
            // checks its actual value against the slot if the write is
            // reached. A widened source binding supplies its tag separately,
            // through the binding-to-binding write graph.
            if matches!(
                self.snapshot.types.get(schema.0 as usize)?.kind,
                TypeKind::Any | TypeKind::Unknown | TypeKind::NonPrimitive
            ) {
                return None;
            }
            return Some((
                self.javascript_write_type(value)?,
                self.javascript_proven_write(value),
            ));
        }
        let parent = self.node(at).parent?;
        let [target, iterable, _] = self.children(parent).try_into().ok()?;
        if target != at {
            return None;
        }
        let ty = match self.kind_of(parent)? {
            syntax::FOR_IN_STATEMENT => HirType::Managed(ManagedType::String),
            syntax::FOR_OF_STATEMENT => match self.javascript_write_type(iterable)? {
                HirType::Managed(ManagedType::Array(element)) => *element,
                HirType::Managed(ManagedType::String) => HirType::Managed(ManagedType::String),
                _ => return None,
            },
            _ => return None,
        };
        Some((ty, false))
    }

    fn javascript_proven_write(&self, value: NodeId) -> bool {
        matches!(
            self.kind_of(self.through_parentheses(value)),
            Some(
                syntax::STRING_LITERAL
                    | syntax::NUMERIC_LITERAL
                    | syntax::TRUE_KEYWORD
                    | syntax::FALSE_KEYWORD
                    | syntax::OBJECT_LITERAL_EXPRESSION
            )
        )
    }

    fn javascript_write_type(&self, value: NodeId) -> Option<HirType> {
        let schema = *self.snapshot.node_types.get(&value)?;
        if super::absence::parts_within(self.snapshot, schema, None).are_only_absences() {
            return Some(HirType::Erased);
        }
        super::representations::representation(self.snapshot, schema)
    }

    fn javascript_write_fits(&self, written: &HirType, declared: &HirType) -> bool {
        written == declared
            || matches!((written, declared),
                (HirType::Managed(ManagedType::Object(written)),
                 HirType::Managed(ManagedType::Object(declared)))
                if self.descends_from(*written, *declared)
                    || self.same_data_layout(*written, *declared))
    }

    /// Two fresh anonymous records can have distinct checker ids for the same
    /// data layout. Their field names, order and types settle that layout.
    fn same_data_layout(&self, left: TypeId, right: TypeId) -> bool {
        let fields = |ty: TypeId| match self.snapshot.types.get(ty.0 as usize)? {
            super::TypeRecord {
                kind: TypeKind::Object { properties },
                symbol: None,
            } => Some(properties),
            _ => None,
        };
        let (Some(left), Some(right)) = (fields(left), fields(right)) else {
            return false;
        };
        left.len() == right.len()
            && left.iter().zip(right).all(|(left, right)| {
                left.own
                    && right.own
                    && left.kind.is_stored()
                    && right.kind.is_stored()
                    && left.name == right.name
                    && left.ty == right.ty
                    && left.optional == right.optional
            })
    }

    /// A concrete slot cannot reinterpret a value of another kind. This can
    /// still arrive through a write with no independently typed source node,
    /// such as an assignment pattern.
    pub(super) fn check_javascript_slot_write(
        &self,
        at: NodeId,
        value: ValueId,
        want: &HirType,
    ) -> Result<(), Diagnostic> {
        if !self.snapshot.has_javascript || !in_javascript(self, at) {
            return Ok(());
        }
        let op = &self.values[value.0 as usize];
        if !matches!(op.kind, OpKind::ConstNull | OpKind::ConstUndefined)
            && let (Some(written), Some(held)) =
                (self.spelling_for(&op.ty), self.spelling_for(want))
            && written != held
        {
            return Err(self.unsupported(
                at,
                &format!("a JavaScript binding whose {held} storage cannot hold a value of kind {written}"),
            ));
        }
        Ok(())
    }

    fn javascript_written_value(&self, target: NodeId) -> Option<NodeId> {
        if let Some(declaration) = self.node(target).parent
            && self.kind_of(declaration) == Some(syntax::VARIABLE_DECLARATION)
            && let Some([Some(name), _, _, initializer]) = self.child_slots::<4>(declaration)
            && name == target
        {
            return initializer;
        }
        self.written_value(target)
    }

    /// A declaration still describes the type of the input to a parameter or
    /// iteration. A read of the binding describes its current value instead.
    pub(super) fn javascript_binding_read(&self, at: NodeId) -> Option<SymbolId> {
        if !self.snapshot.has_javascript || self.kind_of(at) != Some(syntax::IDENTIFIER) {
            return None;
        }
        if let Some(parent) = self.node(at).parent
            && matches!(
                self.kind_of(parent),
                Some(syntax::VARIABLE_DECLARATION | syntax::PARAMETER | syntax::BINDING_ELEMENT)
            )
            && self.name_node(parent) == Some(at)
        {
            return None;
        }
        let symbol = self.node(at).symbol?;
        self.javascript_binding_storage(self.denoted_symbol(symbol).0)?;
        Some(symbol)
    }

    /// A local SSA definition can prove exactly what an erased binding holds.
    /// A load from a cell/global or an SSA join keeps its runtime tag.
    pub(super) fn javascript_binding_value(&self, value: ValueId) -> ValueId {
        match self.values[value.0 as usize].kind {
            OpKind::Erase {
                value,
                absent: Absent::Impossible,
                ..
            } => value,
            _ => value,
        }
    }

    /// What a successful `typeof` test proves about the representation that
    /// reached it. Excluding a spelling is enough only when every other
    /// possible writer has the same representation.
    fn javascript_guard_type(
        &self,
        symbol: SymbolId,
        spelling: &str,
        matches: bool,
    ) -> Option<HirType> {
        if matches {
            match spelling {
                "string" => return Some(HirType::Managed(ManagedType::String)),
                "symbol" => return Some(HirType::Managed(ManagedType::Symbol)),
                "boolean" => return Some(HirType::Bool),
                "number" => return Some(HirType::NUMBER),
                "bigint" => return Some(HirType::BigInt),
                _ => {}
            }
        }
        let join = self.snapshot.javascript_bindings.get()?.get(&symbol)?;
        if !join.complete {
            return None;
        }
        let mut possible = None;
        for member in &join.members {
            if (self.spelling_for(member)? == spelling) == matches
                && possible.replace(member).is_some()
            {
                return None;
            }
        }
        possible.cloned()
    }

    pub(super) fn javascript_guard(
        &self,
        condition: NodeId,
        when: bool,
    ) -> Option<(SymbolId, HirType)> {
        if !self.snapshot.has_javascript {
            return None;
        }
        let condition = self.through_parentheses(condition);
        if self.kind_of(condition) != Some(syntax::BINARY_EXPRESSION) {
            return None;
        }
        let [left, operator, right] = self.children(condition).try_into().ok()?;
        let equal = match self.kind_of(operator)? {
            syntax::EQUALS_EQUALS_EQUALS_TOKEN | syntax::EQUALS_EQUALS_TOKEN => true,
            syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN | syntax::EXCLAMATION_EQUALS_TOKEN => false,
            _ => return None,
        };
        let (left, right) = (
            self.through_parentheses(left),
            self.through_parentheses(right),
        );
        let (test, spelling) = if self.kind_of(left) == Some(syntax::TYPE_OF_EXPRESSION) {
            (left, right)
        } else {
            (right, left)
        };
        if self.kind_of(test) != Some(syntax::TYPE_OF_EXPRESSION)
            || self.kind_of(spelling) != Some(syntax::STRING_LITERAL)
        {
            return None;
        }
        let operand = self.through_parentheses(*self.children(test).first()?);
        let symbol = self.javascript_binding_read(operand)?;
        let spelling = super::module_exports::literal_text(self, spelling)?;
        let ty = self.javascript_guard_type(symbol, &spelling, equal == when)?;
        Some((symbol, ty))
    }
}

fn propagate_javascript_tags(
    joins: &mut FxHashMap<SymbolId, WriteJoin>,
    mut destinations: FxHashMap<SymbolId, Vec<SymbolId>>,
) {
    use std::collections::hash_map::Entry;

    let mut pending: Vec<_> = joins.keys().copied().collect();
    while let Some(source) = pending.pop() {
        for destination in destinations.remove(&source).into_iter().flatten() {
            match joins.entry(destination) {
                Entry::Occupied(mut join) => join.get_mut().complete = false,
                Entry::Vacant(slot) => {
                    slot.insert(WriteJoin {
                        members: Vec::new(),
                        complete: false,
                    });
                    pending.push(destination);
                }
            }
        }
    }
}
