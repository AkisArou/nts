//! A constructor object owns the storage of a single class evaluation.

use nts_semantic_schema::SymbolId;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    ClosureInfo, ClosureSource, Diagnostic, FuncBuilder, HirType, Layout, ManagedType, NodeId,
    NodeKind, OpKind, TypeId, TypeKind, ValueId, instance_type_of, is_static_member, reads_a_name,
    signature_layout, syntax,
};
use crate::hir::{ClassTest, Field, Param, ParamShape, UnOp, class_token, facts::Facts};

#[derive(Debug)]
pub(super) struct ClassRecord {
    /// One layout per declaration. Keeping the constructor signature as its
    /// base lets ordinary call results, captures and writes hold the value.
    layout: Layout,
    fields: FxHashMap<SymbolId, u32>,
}

pub(super) fn records(
    probe: &FuncBuilder<'_>,
    closures: &[ClosureInfo],
) -> FxHashMap<NodeId, ClassRecord> {
    let classes: Vec<_> = repeatable_classes(probe, closures).collect();
    if classes.is_empty() {
        return FxHashMap::default();
    }
    // Inherited statics need the base evaluation from the derived record.
    // Until that link exists, a class serving as a base keeps its static ABI.
    let bases: FxHashSet<_> = probe
        .snapshot
        .base_types
        .values()
        .flatten()
        .filter_map(|&base| super::class_symbol(probe.snapshot, base))
        .collect();

    let mut signatures = FxHashMap::<_, TypeId>::default();
    for (index, ty) in probe.snapshot.types.iter().enumerate() {
        if let (Some(symbol), TypeKind::Function(signature)) = (ty.symbol, &ty.kind) {
            let instance = probe.snapshot.signatures[signature.0 as usize].return_type;
            signatures
                .entry((symbol.0, instance))
                .or_insert(TypeId(u32::try_from(index).unwrap_or(u32::MAX)));
        }
    }

    let mut records = FxHashMap::default();
    for (class, instance) in classes {
        let references = class_references(probe, class);
        if references.captured
            || super::class_symbol(probe.snapshot, instance)
                .is_some_and(|symbol| bases.contains(&symbol))
            || !needs_constructor_record(probe, class, references.value_used)
        {
            continue;
        }
        let base = probe
            .snapshot
            .node_types
            .get(&class)
            .copied()
            .filter(|&ty| probe.is_a_signature(ty))
            .or_else(|| {
                let symbol = super::class_symbol(probe.snapshot, instance)?;
                signatures.get(&(symbol, instance)).copied()
            });
        let index = probe.class_tokens.len() + records.len();
        let record = class_token(index);
        let mut layout = Layout {
            types: vec![record],
            name: crate::hir::builtin::constructor_name(&format!("ClassRecord{index}")),
            interfaces: Vec::new(),
            fields: Vec::new(),
            methods: std::collections::BTreeMap::new(),
            base,
        };
        let mut fields = FxHashMap::default();
        for member in probe.children(class) {
            if let Some((symbol, field)) = static_slot(probe, member)
                && let std::collections::hash_map::Entry::Vacant(slot) = fields.entry(symbol)
            {
                slot.insert(u32::try_from(layout.fields.len()).unwrap_or(u32::MAX));
                layout.fields.push(field);
            }
        }
        records.insert(class, ClassRecord { layout, fields });
    }
    records
}

fn needs_constructor_record(probe: &FuncBuilder<'_>, class: NodeId, value_used: bool) -> bool {
    // A direct construction can call the shared body without allocating a
    // constructor object. A value use or static element needs the object.
    probe.kind_of(class) == Some(syntax::CLASS_EXPRESSION)
        || value_used
        || probe.children(class).into_iter().any(|member| {
            is_static_member(probe.snapshot, member)
                || probe.kind_of(member) == Some(syntax::CLASS_STATIC_BLOCK)
        })
}

#[derive(Default)]
struct ClassReferences {
    captured: bool,
    value_used: bool,
}

fn class_references(probe: &FuncBuilder<'_>, class: NodeId) -> ClassReferences {
    let mut references = ClassReferences::default();
    let Some(name) = probe.name_node(class) else {
        return references;
    };
    let Some(symbol) = probe.node(name).symbol else {
        return references;
    };
    let declaring = probe.enclosing_callable(class);
    for &reference in probe.snapshot.mentions_of(symbol) {
        if reference == name
            || !reads_a_name(probe, reference)
            || !super::initialization::runtime_reference(probe, reference)
        {
            continue;
        }
        let direct_new = probe
            .syntactic_parent(reference)
            .and_then(|parent| probe.invocation(parent))
            .is_some_and(|site| site.construct && site.callee == reference);
        references.value_used |= !direct_new;
        // The class-binding capture currently carries readiness. Constructor
        // values already stored in ordinary bindings follow ordinary capture.
        let reader = probe.enclosing_callable(reference);
        if reader != declaring
            && !reader.is_some_and(|member| {
                is_static_member(probe.snapshot, member)
                    && probe.enclosing_class(member) == Some(class)
            })
        {
            references.captured = true;
            return references;
        }
    }
    references
}

fn repeatable_classes<'a>(
    probe: &'a FuncBuilder<'_>,
    closures: &[ClosureInfo],
) -> impl Iterator<Item = (NodeId, TypeId)> + 'a {
    // The existing static method-value wrappers call entries without a
    // constructor argument. Those declarations stay on that ABI until their
    // method objects can carry the evaluation in which they were produced.
    let wrapped: FxHashSet<_> = closures
        .iter()
        .filter(|closure| {
            closure.source == ClosureSource::Function
                && is_static_member(probe.snapshot, closure.node)
        })
        .filter_map(|closure| probe.enclosing_class(closure.node))
        .collect();
    probe
        .snapshot
        .nodes
        .iter()
        .enumerate()
        .filter_map(move |(index, node)| {
            if !matches!(
                node.kind,
                NodeKind::Syntax(syntax::CLASS_DECLARATION | syntax::CLASS_EXPRESSION)
            ) {
                return None;
            }
            let class = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
            if !probe.snapshot.scopes.evaluation_can_repeat(class) || wrapped.contains(&class) {
                return None;
            }
            // A derived record needs its base constructor for inherited
            // static storage and lookups. Keep the existing inheritance ABI
            // until the record can carry that link.
            if probe.extends_operand(class).is_some() || probe.class_decorator(class).is_some() {
                return None;
            }
            Some((class, instance_type_of(probe.snapshot, class)?))
        })
}

fn static_slot(probe: &FuncBuilder<'_>, member: NodeId) -> Option<(SymbolId, Field)> {
    if probe.kind_of(member) != Some(syntax::PROPERTY_DECLARATION)
        || !is_static_member(probe.snapshot, member)
    {
        return None;
    }
    let [_, Some(name), _, _, initializer] = probe.child_slots::<5>(member)? else {
        return None;
    };
    let symbol = probe.node(name).symbol?;
    let key = probe.member_key(member)?;
    if key.public_name() == Some("prototype") {
        return None;
    }
    let ty = probe.type_of(name)?;
    if !ty.can_be_global() || ty == HirType::Erased && initializer.is_none() {
        return None;
    }
    let field = Field {
        name: key,
        ty,
        written: probe.written_kind(name),
        declared_by: None,
        readonly: false,
    };
    Some((symbol, field))
}

impl FuncBuilder<'_> {
    pub(super) fn repeated_class(&self, class: NodeId) -> bool {
        self.module.class_records.contains_key(&class)
    }

    pub(super) fn class_record_type(
        &mut self,
        class: NodeId,
    ) -> Result<Option<HirType>, Diagnostic> {
        let Some(record) = self.module.class_records.get(&class) else {
            return Ok(None);
        };
        let layout = record.layout.clone();
        let ty = HirType::Managed(ManagedType::Object(layout.types[0]));
        if !self.layouts.iter().any(|other| other.types == layout.types) {
            for field in &layout.fields {
                self.materialize(class, &field.ty)?;
            }
            if let Some(base) = layout.base {
                self.layouts.push(signature_layout(self.snapshot, base));
            }
            self.layouts.push(layout);
        }
        Ok(Some(ty))
    }

    pub(super) fn evaluate_class_record(&mut self, class: NodeId) -> Result<ValueId, Diagnostic> {
        let record = self.lower_class_definition(class)?;
        if self.is_terminated() {
            let ty = self.type_of(class).unwrap_or(HirType::Erased);
            if self.probing_cut_writes() {
                return Ok(self.unknown_cut_value(class, ty));
            }
            // The class definition transferred control. Lower its consumer in
            // a block with no incoming edge, as for other throwing expressions.
            let unreachable = self.new_block();
            self.switch_to(unreachable);
            self.materialize(class, &ty)?;
            return Ok(self.push(crate::hir::zero_of(&ty), ty, self.origin(class)));
        }
        record.ok_or_else(|| self.unsupported(class, "a class expression used as a value"))
    }

    pub(super) fn initialize_class_record_field(
        &mut self,
        class: NodeId,
        record: ValueId,
        member: NodeId,
        initializer: NodeId,
    ) -> Result<(), Diagnostic> {
        let Some((slot, ty)) = self
            .name_node(member)
            .and_then(|name| self.node(name).symbol)
            .and_then(|symbol| self.class_record_field(class, symbol))
        else {
            return self.lower_initializer_effects(initializer);
        };
        let value = self.lower_expecting(initializer, &ty)?;
        let value = self.coerce(value, &ty, member)?;
        self.field_set(record, slot, value, &self.origin(member));
        Ok(())
    }

    fn class_record_field(&self, class: NodeId, symbol: SymbolId) -> Option<(u32, HirType)> {
        let record = self.module.class_records.get(&class)?;
        let slot = *record.fields.get(&symbol)?;
        Some((slot, record.layout.fields[slot as usize].ty.clone()))
    }

    pub(super) fn read_class_record_name(&self, symbol: SymbolId) -> Option<ValueId> {
        self.class_environment
            .iter()
            .rev()
            .find_map(|&(class, value)| {
                self.name_node(class)
                    .is_some_and(|name| self.node(name).symbol == Some(symbol))
                    .then_some(value)
            })
    }

    pub(super) fn lower_class_statement(&mut self, class: NodeId) -> Result<(), Diagnostic> {
        let record = self.lower_class_definition(class)?;
        if self.is_terminated() {
            return Ok(());
        }
        if let Some(value) = record
            && let Some(symbol) = self
                .name_node(class)
                .and_then(|name| self.node(name).symbol)
        {
            self.bindings.insert(symbol.0, value);
        }
        if let Some(symbol) = self
            .children(class)
            .into_iter()
            .find(|at| self.kind_of(*at) == Some(syntax::IDENTIFIER))
            .and_then(|name| self.node(name).symbol)
        {
            if self.initialization.class_cell(symbol.0) {
                let cell = self.open_class_cell(symbol.0, class)?;
                let origin = self.origin(class);
                let ready = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
                self.field_set(cell, 0, ready, &origin);
            }
            self.mark_initialized(class, symbol.0);
        }
        Ok(())
    }

    pub(super) fn bind_static_record_parameter(
        &mut self,
        class: NodeId,
        member: NodeId,
        params: &mut Vec<Param>,
    ) -> Result<(), Diagnostic> {
        let Some(ty) = self.class_record_type(class)? else {
            return Ok(());
        };
        let origin = self.origin(member);
        let record = self.push(OpKind::Param(0), ty.clone(), origin.clone());
        self.this = Some(record);
        self.class_environment.push((class, record));
        params.push(Param {
            name: "this".to_owned(),
            shape: ParamShape::Ordinary,
            ty,
            origin,
            known: Facts::TOP,
            written: None,
        });
        Ok(())
    }

    pub(super) fn lower_static_record_argument(
        &mut self,
        call: NodeId,
        member: NodeId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let Some(class) = self
            .enclosing_class(member)
            .filter(|&class| self.repeated_class(class))
        else {
            return Ok(None);
        };
        let access = self.call_site(call).map(|site| site.callee);
        let receiver = access
            .and_then(|at| self.member_reference(at))
            .map(|reference| reference.receiver)
            .ok_or_else(|| {
                self.unsupported(call, "a static call without its class evaluation receiver")
            })?;
        self.lower_class_record_receiver(call, receiver, class)
            .map(Some)
    }

    pub(super) fn lower_static_member_receiver(
        &mut self,
        at: NodeId,
        receiver: NodeId,
        member: NodeId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let Some(class) = self
            .enclosing_class(member)
            .filter(|&class| self.repeated_class(class))
        else {
            return Ok(None);
        };
        self.lower_class_record_receiver(at, receiver, class)
            .map(Some)
    }

    pub(super) fn class_record_place(
        &mut self,
        at: NodeId,
        object: NodeId,
        symbol: SymbolId,
    ) -> Option<Result<super::Place, Diagnostic>> {
        let declaration = self.snapshot.symbols[symbol.0 as usize]
            .declarations
            .iter()
            .copied()
            .find(|&node| self.kind_of(node) == Some(syntax::PROPERTY_DECLARATION))?;
        let class = self.enclosing_class(declaration)?;
        if !self.repeated_class(class) {
            return None;
        }
        Some(self.dynamic_static_place(at, object, class, symbol))
    }

    fn dynamic_static_place(
        &mut self,
        at: NodeId,
        object: NodeId,
        class: NodeId,
        symbol: SymbolId,
    ) -> Result<super::Place, Diagnostic> {
        let (field, _) = self.class_record_field(class, symbol).ok_or_else(|| {
            self.unsupported(
                at,
                "a member without storage on a repeatedly evaluated class",
            )
        })?;
        let object = self.lower_class_record_receiver(at, object, class)?;
        Ok(super::Place::Field { object, field })
    }

    pub(super) fn lower_class_record_receiver(
        &mut self,
        at: NodeId,
        object: NodeId,
        class: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let want = self
            .class_record_type(class)?
            .ok_or_else(|| self.unsupported(at, "a class receiver without evaluation storage"))?;
        let value = self.lower_expression(object)?;
        if self.values[value.0 as usize].ty == want {
            return Ok(value);
        }
        let HirType::Managed(ManagedType::Object(class)) = want else {
            unreachable!("class records are objects")
        };
        let origin = self.origin(at);
        // A constructor signature can describe multiple layouts. The guard
        // authenticates the slot offsets before the projection.
        let erased = self.erase_uniform_argument(value, at, Some((object, None)))?;
        let matches = self.push(
            OpKind::InstanceOf {
                value: erased,
                classes: vec![class],
                test: ClassTest::Class,
            },
            HirType::Bool,
            origin.clone(),
        );
        let mismatch = self.push(
            OpKind::Unary {
                op: UnOp::Not,
                operand: matches,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.refuse_when(at, mismatch, "TypeError", "Incompatible class receiver")?;
        Ok(self.push(OpKind::unerase(erased), want, origin))
    }
}
