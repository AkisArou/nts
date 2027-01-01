//! Constructor selection starts with the referenced value, never its result type.

use nts_semantic_schema::{
    AmbientMemberKind, CallTarget, DeclarationModifiers, DeclarationSite, Library, LiteralValue,
    SemanticSnapshot, SignatureRecord, SymbolId, TypeId, walk,
};
use rustc_hash::FxHashSet;

use super::module_cut_writes::CutEffect;
use super::{
    Callee, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, RunBody, TypeKind, ValueId,
    call_site::CallSite, class_symbol, const_alias_of, declaration_initializer, declares_a_class,
    instance_type_of, is_a_generic_declaration, names_a_class_element, syntax,
    the_constructor_declared_by,
};

/// A subclass of a builtin with a class in its chain that is not that
/// builtin's storage: one declaring fields, or one that is not a subclass of it.
pub(super) const NOT_ITS_STORAGE: &str = "a subclass of a builtin with a class in its chain that \
     declares fields or is not that builtin's storage";

/// A class whose `extends` operand references something other than the base
/// its type names: `extends (Own as unknown as typeof Base)` runs `Own`.
const BASE_THROUGH_A_CAST: &str =
    "a class extending a cast, whose base its type names something it does not run";

/// The type a `new` is called through says its constructor builds something it
/// does not.
const SITE_HOLDS_OTHERWISE: &str =
    "a `new` whose constructor builds something other than the type its site holds";

pub(super) const UNSUPPORTED_AMBIENT_STATIC: &str =
    "a static member of an erased ambient without a supported runtime target";

pub(super) struct CheckedGlobalReference {
    pub(super) symbol: SymbolId,
    pub(super) name: String,
    pub(super) library: Library,
    pub(super) bindings: Vec<u32>,
}

pub(super) struct ReferencedValue {
    pub(super) symbol: SymbolId,
    pub(super) bindings: Vec<u32>,
}

pub(super) struct ComputedStaticMember {
    pub(super) receiver: NodeId,
    pub(super) class: NodeId,
    pub(super) reference: ReferencedValue,
    pub(super) symbol: SymbolId,
}

/// A constructor read that can be represented by its identity and the effects
/// of evaluating its bindings and any namespace qualification.
pub(super) struct AmbientConstructorOperand {
    at: NodeId,
    pub(super) reference: ReferencedValue,
    receiver: Option<Box<Self>>,
}

impl AmbientConstructorOperand {
    pub(super) fn is_direct(&self) -> bool {
        self.receiver.is_none() && self.reference.bindings.is_empty()
    }
}

/// Global identity is separate from the ordered bindings that authorize an
/// executable read. The collector may retain the former without the latter.
pub(super) struct CheckedGlobalIdentity {
    pub(super) symbol: SymbolId,
    pub(super) name: String,
    pub(super) library: Library,
}

impl CheckedGlobalIdentity {
    pub(super) fn with_bindings(self, bindings: Vec<u32>) -> CheckedGlobalReference {
        CheckedGlobalReference {
            symbol: self.symbol,
            name: self.name,
            library: self.library,
            bindings,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ReferenceStep {
    Terminal(SymbolId),
    Alias { symbol: SymbolId, next: SymbolId },
}

impl ReferenceStep {
    pub(super) const fn symbol(self) -> SymbolId {
        match self {
            Self::Terminal(symbol) | Self::Alias { symbol, .. } => symbol,
        }
    }
}

/// Publish the runtime method before any pass computes reachability, raising
/// entries or argument conventions from the call table.
pub(super) fn rebind_computed_static_calls(
    snapshot: &SemanticSnapshot,
) -> Option<(SemanticSnapshot, FxHashSet<NodeId>)> {
    let candidates: Vec<_> = snapshot
        .call_targets
        .iter()
        .filter_map(|(&id, &target)| {
            let declaration = target.callee?;
            if !super::is_static_member(snapshot, declaration)
                || super::probe_kind(snapshot, declaration) != Some(syntax::METHOD_DECLARATION)
            {
                return None;
            }
            let callee = CallSite::from_snapshot(snapshot, id)?.callee;
            let access = walk::through_value_wrappers(snapshot, callee).unwrap_or(callee);
            (super::snapshot_queries::probe_kind(snapshot, access)
                == Some(syntax::ELEMENT_ACCESS_EXPRESSION))
            .then_some((id, target))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let indexed = super::LoweringSnapshot::new(snapshot);
    let probe = FuncBuilder::probe(&indexed);
    let rebound: Vec<_> = candidates
        .into_iter()
        .filter_map(|(id, target)| {
            probe
                .rebind_computed_static_call(id, target)
                .map(|target| (id, target))
        })
        .collect();
    if rebound.is_empty() {
        return None;
    }
    let mut snapshot = snapshot.clone();
    let sites = rebound.iter().map(|(id, _)| *id).collect();
    snapshot.call_targets.extend(rebound);
    Some((snapshot, sites))
}

impl FuncBuilder<'_> {
    /// Invalid or incompatible value provenance must survive ordinary lowering
    /// as a named refusal, even when it disqualifies an intrinsic.
    pub(super) fn check_value_identity(&self, at: NodeId) -> Result<(), Diagnostic> {
        self.check_ambient_value_root(at)?;
        let root = self.member_access(at).map_or(at, |(object, _)| object);
        let root = self.through_assertions(root);
        if self.kind_of(root) == Some(syntax::IDENTIFIER)
            && let Some(symbol) = self.node(root).symbol
            && let Err(error) = super::super::features::global_binding(
                &self.snapshot.symbols,
                symbol,
                super::super::features::GlobalMeaning::Value,
            )
        {
            return Err(self.unsupported(root, &error.to_string()));
        }
        Ok(())
    }

    pub(super) fn check_ambient_value_root(&self, at: NodeId) -> Result<(), Diagnostic> {
        if self.snapshot.ambient_values.is_empty() {
            return Ok(());
        }
        let mut root = at;
        let mut unresolved = None;
        for node in self.value_receiver_chain(at) {
            root = node;
            if let Some(member) = self.snapshot.ambient_members.get(&node)
                && member.target.is_none()
            {
                unresolved = Some((node, member.kind));
            }
        }
        self.check_ambient_value(root)?;
        if let Some((member, kind)) = unresolved {
            let reason = match kind {
                AmbientMemberKind::Static => UNSUPPORTED_AMBIENT_STATIC,
                AmbientMemberKind::Namespace => {
                    "a namespace member of an erased ambient without a supported runtime target"
                }
            };
            return Err(self.unsupported(member, reason));
        }
        Ok(())
    }

    pub(super) fn value_receiver_chain(&self, at: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(self.through_assertions(at)), |&node| {
            if !matches!(
                self.kind_of(node),
                Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION)
            ) {
                return None;
            }
            self.children(node)
                .first()
                .map(|&receiver| self.through_assertions(receiver))
        })
    }

    pub(super) fn ambient_member_kind(
        &self,
        at: NodeId,
    ) -> Option<nts_semantic_schema::AmbientMemberKind> {
        let member = self.snapshot.ambient_members.get(&at)?;
        member.target.map(|_| member.kind)
    }

    pub(super) fn access_member_symbol(&self, access: NodeId, key: NodeId) -> Option<SymbolId> {
        if let Some(checked) = self.checked_computed_static_member(access) {
            return self
                .computed_static_member(access, checked)
                .ok()
                .map(|member| member.symbol);
        }
        if let Some(member) = self.snapshot.ambient_members.get(&access) {
            return member.target;
        }
        if self.ambient_in_member_key(access) {
            return None;
        }
        self.node(key).symbol
    }

    pub(super) fn ambient_key_class_receiver(&self, access: NodeId) -> Option<NodeId> {
        if !self.ambient_in_member_key(access) {
            return None;
        }
        let checked = self.checked_computed_static_member(access)?;
        self.computed_static_member(access, checked)
            .ok()
            .map(|member| member.class)
    }

    pub(super) fn checked_computed_static_member(&self, access: NodeId) -> Option<SymbolId> {
        if !self.needs_computed_static_receiver(access) {
            return None;
        }
        self.node(access)
            .symbol
            .filter(|&symbol| super::is_static_member_symbol(self.snapshot, symbol))
            .or_else(|| {
                self.checked_member_symbol(access)
                    .filter(|&symbol| super::is_static_member_symbol(self.snapshot, symbol))
            })
    }

    pub(super) fn needs_computed_static_receiver(&self, access: NodeId) -> bool {
        self.computed_member_key(access).is_some()
            && self.member_reference(access).is_some_and(|member| {
                // Super already has a distinct, lexically determined route.
                self.kind_of(member.receiver) != Some(syntax::SUPER_KEYWORD)
            })
    }

    pub(super) fn unsupported_computed_static(&self, access: NodeId) -> Diagnostic {
        let access = self.through_assertions(access);
        let receiver = self
            .member_reference(access)
            .map_or(access, |member| member.receiver);
        let receiver = self.through_assertions(receiver);
        let name = self
            .node(receiver)
            .symbol
            .and_then(|symbol| self.snapshot.symbols[symbol.0 as usize].name.public_name())
            .or_else(|| self.node(receiver).text.as_ref()?.as_utf8())
            .unwrap_or("computed receiver");
        self.unsupported(
            access,
            &format!("a computed static member whose binding `{name}` does not supply a compatible class member"),
        )
    }

    pub(super) fn computed_static_result(
        &mut self,
        id: NodeId,
        access: NodeId,
        value: ValueId,
        source: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let wanted = self
            .type_of(id)
            .ok_or_else(|| self.unsupported_computed_static(access))?;
        let actual = &self.values[value.0 as usize].ty;
        if *actual == wanted {
            return Ok(value);
        }
        // Erasing to the shared tagged representation preserves the actual
        // value. A different concrete representation needs a separate proof.
        if wanted == HirType::Erased {
            return self
                .coerce_from(value, &wanted, id, source)
                .map_err(|_| self.unsupported_computed_static(access));
        }
        Err(self.unsupported_computed_static(access))
    }

    pub(super) fn computed_static_member(
        &self,
        access: NodeId,
        checked: SymbolId,
    ) -> Result<ComputedStaticMember, Diagnostic> {
        let error = || self.unsupported_computed_static(access);
        let receiver = self.member_reference(access).ok_or_else(error)?.receiver;
        let (class, reference) = self.static_class_reference(receiver).ok_or_else(error)?;
        let symbol = if self
            .class_supplies_static_member(class, access, checked)
            .is_some()
        {
            checked
        } else {
            if self.kind_of(class) == Some(syntax::CLASS_DECLARATION)
                && self
                    .name_node(class)
                    .is_some_and(|name| super::reassigned_anywhere(self, name))
            {
                return Err(error());
            }
            let (_, key) = self.member_access_key(access).ok_or_else(error)?;
            let actual = self.static_member_on_class(class, &key).ok_or_else(error)?;
            self.compatible_static_member(access, checked, actual)
                .ok_or_else(error)?;
            self.class_supplies_static_member(class, access, actual)
                .ok_or_else(error)?;
            actual
        };
        Ok(ComputedStaticMember {
            receiver,
            class,
            reference,
            symbol,
        })
    }

    pub(super) fn computed_static_call(
        &self,
        access: NodeId,
        declaration: NodeId,
    ) -> Result<ComputedStaticMember, Diagnostic> {
        let checked = self
            .checked_computed_static_member(access)
            .or_else(|| self.node(self.name_node(declaration)?).symbol)
            .ok_or_else(|| self.unsupported_computed_static(access))?;
        self.computed_static_member(access, checked)
    }

    fn rebind_computed_static_call(&self, id: NodeId, target: CallTarget) -> Option<CallTarget> {
        let site = self.call_site(id)?;
        let member = site.member(self)?;
        if !self.needs_computed_static_receiver(member.access)
            || site.optional
            || site.crosses_optional_chain_boundary(self, member)
        {
            return None;
        }
        let declaration = target.callee?;
        let selected = self.computed_static_call(member.access, declaration).ok()?;
        if self.node(self.name_node(declaration)?).symbol == Some(selected.symbol) {
            return None;
        }
        let [callee] = self.snapshot.symbols[selected.symbol.0 as usize]
            .declarations
            .as_slice()
        else {
            return None;
        };
        if self.kind_of(*callee) != Some(syntax::METHOD_DECLARATION) {
            return None;
        }
        let signature = super::super::generics::own_signature_id(self.snapshot, *callee)?;
        if !self.compatible_static_signature(
            &self.snapshot.signatures[signature.0 as usize],
            &self.snapshot.signatures[target.signature.0 as usize],
        ) {
            return None;
        }
        let node = self.node(*callee);
        let location = node.origin.location;
        let declaration = self
            .snapshot
            .source_contexts
            .get(&location.file)
            .map(|&source| DeclarationSite {
                source,
                span: location.span,
                kind: syntax::METHOD_DECLARATION,
            });
        Some(CallTarget {
            signature,
            callee: Some(*callee),
            declaration,
        })
    }

    fn static_member_on_class(
        &self,
        mut class: NodeId,
        key: &nts_semantic_schema::PropertyKey,
    ) -> Option<SymbolId> {
        for _ in 0..self.snapshot.types.len() {
            let mut symbol = None;
            for member in self.children(class) {
                if names_a_class_element(self.kind_of(member))
                    && super::is_static_member(self.snapshot, member)
                    && self.member_key(member).as_ref()? == key
                    && self.static_member_installed(member)?
                {
                    symbol = Some(self.node(self.name_node(member)?).symbol?);
                }
            }
            if symbol.is_some() {
                return symbol;
            }
            class = self.proven_static_base_class(class)?;
        }
        None
    }

    pub(super) fn static_member_installed(&self, member: NodeId) -> Option<bool> {
        if !self
            .node(member)
            .modifiers
            .contains(DeclarationModifiers::ERASED_STATIC_FIELD)
        {
            return Some(true);
        }
        // A later assignment can materialize a field erased at class
        // definition. Without a presence proof the inherited slot is unsafe.
        (!super::module_bindings::may_install_static_field(self, member)).then_some(false)
    }

    fn compatible_static_member(
        &self,
        access: NodeId,
        checked: SymbolId,
        actual: SymbolId,
    ) -> Option<()> {
        let checked = self.snapshot.symbols.get(checked.0 as usize)?;
        let actual = self.snapshot.symbols.get(actual.0 as usize)?;
        let [checked_declaration] = checked.declarations.as_slice() else {
            return None;
        };
        let [actual_declaration] = actual.declarations.as_slice() else {
            return None;
        };
        let kind = self.kind_of(*checked_declaration)?;
        if self.kind_of(*actual_declaration)? != kind
            || self.node(*checked_declaration).native.is_some()
            || self.node(*actual_declaration).native.is_some()
        {
            return None;
        }
        if kind == syntax::METHOD_DECLARATION {
            let modifiers = self.node(*actual_declaration).modifiers;
            let unsupported = [
                DeclarationModifiers::ASYNC,
                DeclarationModifiers::GENERATOR,
                DeclarationModifiers::DECLARE,
            ];
            if unsupported
                .into_iter()
                .any(|modifier| modifiers.contains(modifier))
                || self.binds_this(*actual_declaration)
            {
                return None;
            }
            let expected =
                super::super::generics::own_signature(self.snapshot, *checked_declaration)?;
            let actual = super::super::generics::own_signature(self.snapshot, *actual_declaration)?;
            return self
                .compatible_static_signature(actual, expected)
                .then_some(());
        }
        if kind != syntax::PROPERTY_DECLARATION {
            return None;
        }
        // Static storage is typed from the declaration name. Symbol records
        // need not carry a type even when both declarations are fully typed.
        let expected = *self
            .snapshot
            .node_types
            .get(&self.name_node(*checked_declaration)?)?;
        let held = *self
            .snapshot
            .node_types
            .get(&self.name_node(*actual_declaration)?)?;
        (self.static_type_fits(held, expected)
            && (!self.writes_value_at(access)
                || (!self
                    .node(*actual_declaration)
                    .modifiers
                    .contains(DeclarationModifiers::READONLY)
                    && self.static_type_fits(expected, held))))
        .then_some(())
    }

    pub(super) fn compatible_static_signature(
        &self,
        actual: &SignatureRecord,
        checked: &SignatureRecord,
    ) -> bool {
        actual.type_parameters.is_empty()
            && checked.type_parameters.is_empty()
            && actual.type_predicate.is_none()
            && checked.type_predicate.is_none()
            && actual.this_type == checked.this_type
            && actual.parameters.len() == checked.parameters.len()
            && actual
                .parameters
                .iter()
                .zip(&checked.parameters)
                .all(|(held, expected)| {
                    held.optional == expected.optional
                        && held.rest == expected.rest
                        && held.ty == expected.ty
                })
            && self.static_type_fits(actual.return_type, checked.return_type)
    }

    /// The common scalar widening cases have an explicit coercion in HIR.
    /// A structural type with a different layout needs its own ABI proof.
    fn static_type_fits(&self, actual: TypeId, checked: TypeId) -> bool {
        if actual == checked {
            return true;
        }
        let actual_type = &self.snapshot.types[actual.0 as usize].kind;
        let checked_type = &self.snapshot.types[checked.0 as usize].kind;
        match (actual_type, checked_type) {
            (TypeKind::Union(arms), _) => {
                arms.iter().all(|&arm| self.static_type_fits(arm, checked))
            }
            (_, TypeKind::Union(arms)) => {
                arms.iter().any(|&arm| self.static_type_fits(actual, arm))
            }
            (TypeKind::Literal(LiteralValue::Number(_)), TypeKind::Number)
            | (TypeKind::Literal(LiteralValue::String(_)), TypeKind::String)
            | (TypeKind::Literal(LiteralValue::Boolean(_)), TypeKind::Boolean)
            | (TypeKind::Literal(LiteralValue::BigInt(_)), TypeKind::BigInt) => true,
            _ => false,
        }
    }

    fn checked_member_symbol(&self, access: NodeId) -> Option<SymbolId> {
        let (receiver, key) = self.member_access_key(access)?;
        let ty = *self.snapshot.node_types.get(&receiver)?;
        let declaration = self.member_declaration(ty, &key)?;
        self.node(self.name_node(declaration)?).symbol
    }

    /// A named namespace provides its export directly. A structural namespace
    /// type on an arbitrary expression does not establish that identity.
    pub(super) fn namespace_export_symbol(&self, access: NodeId) -> Option<SymbolId> {
        if let Some(member) = self.snapshot.ambient_members.get(&access) {
            return (member.kind == AmbientMemberKind::Namespace)
                .then_some(member.target)
                .flatten();
        }
        let (receiver, _) = self.member_access_key(access)?;
        if self.names_a_namespace(receiver) || self.denotes_a_module(receiver) {
            return self
                .node(access)
                .symbol
                .or_else(|| self.checked_member_symbol(access));
        }
        None
    }

    pub(super) fn ambient_key_namespace_export(&self, access: NodeId) -> Option<SymbolId> {
        self.ambient_in_member_key(access)
            .then(|| self.namespace_export_symbol(access))
            .flatten()
    }

    /// Direct export lookup omits the receiver, including its bracket keys.
    pub(super) fn computed_namespace_callee(&self, access: NodeId) -> bool {
        let access = self.through_assertions(access);
        self.namespace_export_symbol(access).is_some()
            && self
                .value_receiver_chain(access)
                .any(|link| self.computed_member_key(link).is_some())
    }

    pub(super) fn computed_member_key(&self, access: NodeId) -> Option<NodeId> {
        let member = self.member_reference(access)?;
        if !member.indexed {
            return None;
        }
        let key = member.key;
        (!matches!(
            self.kind_of(key),
            Some(
                syntax::STRING_LITERAL
                    | syntax::NUMERIC_LITERAL
                    | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL
            )
        ))
        .then_some(key)
    }

    pub(super) fn ambient_in_member_key(&self, access: NodeId) -> bool {
        !self.snapshot.ambient_values.is_empty()
            && self
                .computed_member_key(access)
                .is_some_and(|key| self.ambient_in_operand(key).is_some())
    }

    pub(super) fn check_ambient_value(&self, at: NodeId) -> Result<(), Diagnostic> {
        use nts_semantic_schema::AmbientAccess;

        let Some(value) = self.snapshot.ambient_values.get(&at) else {
            return Ok(());
        };
        let name = &self.snapshot.symbols[value.declaration.0 as usize].name;
        match &value.access {
            AmbientAccess::Read(_) => Ok(()),
            AmbientAccess::Incompatible { expected, actual, .. } => Err(self.unsupported(
                at,
                &format!(
                    "a read of ambient `{name}` declared as `{expected}` whose runtime supplier has type `{actual}`"
                ),
            )),
            AmbientAccess::Unbound => Err(self.unsupported(
                at,
                &format!("an erased ambient binding `{name}` without a runtime supplier"),
            )),
            AmbientAccess::Write => Err(self.unsupported(
                at, &format!("a write to erased ambient binding `{name}`"),
            )),
        }
    }

    /// The shared identity reader for builtin calls, members and construction.
    /// Constant aliases preserve the checked global identity; their reads still
    /// owe the ordinary initialization checks when lowering consumes this proof.
    pub(super) fn checked_global_reference(&self, at: NodeId) -> Option<CheckedGlobalReference> {
        let reference = self.referenced_value(at)?;
        Some(
            self.checked_global_identity(reference.symbol)?
                .with_bindings(reference.bindings),
        )
    }

    /// The same checked global membership authority used by executable reads,
    /// without claiming that any source binding has been initialized yet.
    pub(super) fn checked_global_identity(
        &self,
        symbol: SymbolId,
    ) -> Option<CheckedGlobalIdentity> {
        let binding = super::super::features::global_binding(
            &self.snapshot.symbols,
            symbol,
            super::super::features::GlobalMeaning::Value,
        )
        .ok()??;
        Some(CheckedGlobalIdentity {
            symbol: binding.symbol(),
            name: binding.name().to_owned(),
            library: binding.library().clone(),
        })
    }

    pub(super) fn reference_start(&self, at: NodeId) -> Option<SymbolId> {
        let at = self.through_assertions(at);
        match self.kind_of(at) {
            Some(syntax::IDENTIFIER) => self.node(at).symbol,
            // A symbol on a more complex expression proves neither the value
            // that expression returns nor that it has no effects to evaluate.
            _ => None,
        }
    }

    /// One existing const-alias step: checked import identity first, then the
    /// same declaration/const-initializer rule as the ordinary value reader.
    pub(super) fn reference_step(&self, symbol: SymbolId) -> Option<ReferenceStep> {
        self.snapshot.symbols.get(symbol.0 as usize)?;
        let symbol = self.denoted_symbol(symbol);
        let record = self.snapshot.symbols.get(symbol.0 as usize)?;
        let [declaration] = record.declarations.as_slice() else {
            return Some(ReferenceStep::Terminal(symbol));
        };
        let Some(target) = const_alias_of(self, *declaration) else {
            return Some(ReferenceStep::Terminal(symbol));
        };
        Some(ReferenceStep::Alias {
            symbol,
            next: SymbolId(target),
        })
    }

    pub(super) fn referenced_value(&self, at: NodeId) -> Option<ReferencedValue> {
        self.reference_from_symbol(self.reference_start(at)?)
    }

    /// Resolve a checked static member through the source binding that
    /// supplies the constructor. A checked member type alone cannot prove
    /// which class a mutable binding holds.
    pub(super) fn ambient_static_reference(
        &self,
        access: NodeId,
        target: SymbolId,
    ) -> Option<ReferencedValue> {
        let receiver = self.member_reference(access)?.receiver;
        let (class, reference) = self.static_class_reference(receiver)?;
        if self.kind_of(class) == Some(syntax::CLASS_DECLARATION)
            && self
                .name_node(class)
                .is_some_and(|name| super::reassigned_anywhere(self, name))
        {
            return None;
        }
        self.class_supplies_static_member(class, access, target)?;
        Some(reference)
    }

    /// Find a class through a binding or namespace export, preserving the
    /// alias bindings that the static access must check for initialization.
    pub(super) fn static_class_reference(
        &self,
        receiver: NodeId,
    ) -> Option<(NodeId, ReferencedValue)> {
        let receiver = self.through_assertions(receiver);
        let start = self
            .reference_start(receiver)
            .or_else(|| self.namespace_export_symbol(receiver))?;
        let mut reference = self.reference_from_symbol(start)?;
        for _ in 0..self.snapshot.symbols.len() {
            if let Some(class) = self.referenced_declaration(reference.symbol)
                && self.kind_of(class).is_some_and(declares_a_class)
            {
                return Some((class, reference));
            }
            let [declaration] = self.snapshot.symbols[reference.symbol.0 as usize]
                .declarations
                .as_slice()
            else {
                return None;
            };
            if self.kind_of(*declaration) != Some(syntax::VARIABLE_DECLARATION) {
                return None;
            }
            let name = self.name_node(*declaration)?;
            if super::reassigned_anywhere(self, name) {
                return None;
            }
            let initializer = self.through_assertions(declaration_initializer(
                &self.children(*declaration),
                name,
                |at| self.kind_of(at),
            )?);
            let next = self.reference_start(initializer).or_else(|| {
                (self.kind_of(initializer) == Some(syntax::PROPERTY_ACCESS_EXPRESSION)
                    && self.value_receiver_chain(initializer).all(|link| {
                        self.kind_of(link) != Some(syntax::ELEMENT_ACCESS_EXPRESSION)
                            && self.node(link).flags & syntax::NODE_FLAGS_OPTIONAL_CHAIN == 0
                    }))
                .then(|| self.namespace_export_symbol(initializer))
                .flatten()
            })?;
            let next = self.reference_from_symbol(next)?;
            reference.bindings.push(reference.symbol.0);
            reference.bindings.extend(next.bindings);
            reference.symbol = next.symbol;
        }
        None
    }

    /// The binding a `new` or a class test reads its constructor from: a name,
    /// or a class exported by a namespace (`ns.Class`), through the bindings
    /// that hold one. A bracket key the program computes is an evaluation of
    /// its own, which no reference stands for.
    pub(super) fn constructor_reference(&self, at: NodeId) -> Option<ReferencedValue> {
        let named = self.referenced_value(at);
        let is_a_class = |reference: &ReferencedValue| {
            self.referenced_declaration(reference.symbol)
                .and_then(|declaration| self.kind_of(declaration))
                .is_some_and(declares_a_class)
        };
        if named.as_ref().is_some_and(is_a_class) {
            return named;
        }
        let at = self.through_assertions(at);
        if self
            .value_receiver_chain(at)
            .any(|link| self.computed_member_key(link).is_some())
        {
            return named;
        }
        self.static_class_reference(at)
            .map(|(_, reference)| reference)
            .or(named)
    }

    fn class_supplies_static_member(
        &self,
        mut class: NodeId,
        access: NodeId,
        target: SymbolId,
    ) -> Option<()> {
        let record = &self.snapshot.symbols[target.0 as usize];
        let declaration = record
            .declarations
            .iter()
            .copied()
            .find(|&node| self.enclosing_class(node).is_some())?;
        if !self.static_member_installed(declaration)? {
            return None;
        }
        let owner = self.enclosing_class(declaration)?;
        if class == owner {
            return Some(());
        }
        // An inherited data write can create a property on the receiver.
        // An inherited setter instead invokes the declaring class's accessor.
        if self.writes_value_at(access)
            && !record
                .declarations
                .iter()
                .any(|&member| self.kind_of(member) == Some(syntax::SET_ACCESSOR))
        {
            return None;
        }
        let (_, key) = self.member_access_key(access)?;
        for _ in 0..self.snapshot.types.len() {
            if class == owner {
                return Some(());
            }
            // A checked annotation can name an inherited member even when
            // the actual constructor shadows it with an own static.
            for member in self.children(class) {
                if names_a_class_element(self.kind_of(member))
                    && super::is_static_member(self.snapshot, member)
                    && self.member_key(member).is_none_or(|own_key| own_key == key)
                    && self.static_member_installed(member)?
                {
                    return None;
                }
            }
            class = if self.computed_member_key(access).is_some() {
                self.proven_static_base_class(class)?
            } else {
                self.static_base_class(class)?
            };
        }
        None
    }

    pub(super) fn static_base_class(&self, class: NodeId) -> Option<NodeId> {
        let instance = instance_type_of(self.snapshot, class)?;
        let base = *self.snapshot.base_types.get(&instance)?.first()?;
        self.referenced_declaration(SymbolId(class_symbol(self.snapshot, base)?))
    }

    pub(super) fn proven_static_base_class(&self, class: NodeId) -> Option<NodeId> {
        let (actual, _) = self.static_class_reference(self.extends_operand(class)?)?;
        let checked = self.static_base_class(class)?;
        (actual == checked).then_some(actual)
    }

    fn reference_from_symbol(&self, mut symbol: SymbolId) -> Option<ReferencedValue> {
        let mut bindings = Vec::new();
        for _ in 0..self.snapshot.symbols.len() {
            match self.reference_step(symbol)? {
                ReferenceStep::Terminal(symbol) => {
                    #[cfg(test)]
                    super::view_class_tests::note_discovery_bindings(bindings.len());
                    return Some(ReferencedValue { symbol, bindings });
                }
                ReferenceStep::Alias {
                    symbol: binding,
                    next,
                } => {
                    #[cfg(test)]
                    super::view_class_tests::note_alias_link();
                    bindings.push(binding.0);
                    symbol = next;
                }
            }
        }
        None
    }

    /// The declaration whose body a reference to `symbol` runs: a class or
    /// function declaration, or the class expression a binding is initialized
    /// with. Such a binding holds no value (see `lower_variable_statement`);
    /// it names its class as a declaration does. A `let` or `var` does so only
    /// where nothing writes it again -- the rule `initializer_settles` states
    /// for a function -- since a reassigned one can hold another constructor.
    pub(super) fn referenced_declaration(&self, symbol: SymbolId) -> Option<NodeId> {
        let record = self.snapshot.symbols.get(symbol.0 as usize)?;
        record.declarations.iter().find_map(|&declaration| {
            let kind = self.kind_of(declaration)?;
            if declares_a_class(kind) {
                return Some(declaration);
            }
            // An overloaded factory's first declaration is a signature; the
            // body is its implementation's.
            if kind == syntax::FUNCTION_DECLARATION {
                return Some(self.implementation_of(declaration));
            }
            if kind != syntax::VARIABLE_DECLARATION {
                return None;
            }
            let name = self.name_node(declaration)?;
            if self.declaration_kind(declaration) != nts_semantic_schema::VariableKind::Const
                && super::reassigned_anywhere(self, name)
            {
                return None;
            }
            declaration_initializer(&self.children(declaration), name, |at| self.kind_of(at))
                .filter(|at| self.kind_of(*at) == Some(syntax::CLASS_EXPRESSION))
        })
    }

    pub(super) fn read_constructor_binding(
        &mut self,
        at: NodeId,
        reference: &ReferencedValue,
    ) -> Result<(), Diagnostic> {
        for binding in &reference.bindings {
            self.check_initialized(at, *binding)?;
        }
        self.check_initialized(at, reference.symbol.0)
    }

    /// Proof for a discarded provided constructor. Empty collections have
    /// no iterable to run. A finalizer is registered for a later job.
    pub(super) fn discard_unrepresented_builtin_construction(
        &mut self,
        at: NodeId,
    ) -> Option<Result<(), Diagnostic>> {
        let site = self.invocation(at).filter(|site| site.construct)?;
        let global = self.checked_global_reference(site.callee)?;
        let arguments = site.arguments(self);
        let (callback, can_throw) =
            match (&global.library, global.name.as_str(), arguments.as_slice()) {
                (Library::Es, "Boolean", _)
                | (Library::Es, "Map" | "Set" | "WeakMap" | "WeakSet", []) => (None, false),
                (Library::Es, "WeakRef", _) => (None, true),
                (Library::Es, "FinalizationRegistry", [callback, ..]) => (Some(*callback), true),
                _ => return None,
            };
        if arguments
            .iter()
            .any(|&at| self.kind_of(at) == Some(syntax::SPREAD_ELEMENT))
        {
            return None;
        }
        Some((|| {
            self.check_global_reference_initialized(site.callee, &global)?;
            let mut effects = Vec::new();
            for argument in arguments {
                if Some(argument) == callback {
                    effects.push(CutEffect::Register(self.cut_callback(argument, Some(at))?));
                } else {
                    self.lower_for_its_effects(argument)?;
                }
                if self.is_terminated() {
                    return Ok(());
                }
            }
            self.place_cut_effects(at, effects);
            if can_throw && self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&self.origin(at));
            }
            Ok(())
        })())
    }

    pub(super) fn lower_referenced_construction(
        &mut self,
        id: NodeId,
        callee: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let reference = self.constructor_reference(callee)?;
        if let Some(global) = self.checked_global_reference(callee) {
            if global.library != Library::Es {
                return None;
            }
            return Some((|| {
                for binding in &global.bindings {
                    self.check_initialized(callee, *binding)?;
                }
                self.lower_builtin_construction(id, &global)
            })());
        }
        let declaration = self.referenced_declaration(reference.symbol)?;
        if self.kind_of(declaration).is_some_and(declares_a_class) {
            let class = instance_type_of(self.snapshot, declaration)
                .and_then(|ty| class_symbol(self.snapshot, ty))?;
            if !self.an_implemented_class(class) {
                return None;
            }
            Some((|| {
                self.read_constructor_binding(callee, &reference)?;
                if self.calls_symbol_constructor(id) {
                    return self.reject_symbol_construction(id, &self.arguments_of(id));
                }
                self.lower_source_class_construction(id, callee, declaration)
            })())
        } else {
            Some((|| {
                self.read_constructor_binding(callee, &reference)?;
                self.lower_source_function_construction(id, declaration)
            })())
        }
    }

    fn lower_source_class_construction(
        &mut self,
        id: NodeId,
        callee: NodeId,
        declaration: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let declared = instance_type_of(self.snapshot, declaration)
            .ok_or_else(|| self.unrepresentable(declaration, "the referenced constructor"))?;
        // The declaration chose the class; the checker's type at this site says
        // which instantiation of it, which `Box<T>` alone cannot. A site typed
        // as some other class or a builtin is a cast, which says nothing about
        // this class: its own instance type is built, and must be what the
        // site holds.
        let class = class_symbol(self.snapshot, declared);
        let names_the_class = class.is_some()
            && self
                .snapshot
                .node_types
                .get(&id)
                .is_some_and(|site| class_symbol(self.snapshot, *site) == class);
        // A class whose instances are its builtin base's storage is built by
        // the nearest constructor up its chain, or by that builtin.
        if let Some(native) = self.native_instance(declaration, None) {
            if !names_the_class {
                self.refuse_a_site_holding_otherwise(id, &native)?;
            }
            let target = self
                .native_constructor_of(declaration)
                .ok_or_else(|| self.unsupported(id, NOT_ITS_STORAGE))?;
            return self.construct_native(id, target, native, declared);
        }
        let ty = if names_the_class {
            self.type_of(id)
                .ok_or_else(|| self.unrepresentable(id, "a `new`"))?
        } else {
            let built = self
                .represent(declared)
                .ok_or_else(|| self.unrepresentable(declaration, "the referenced constructor"))?;
            self.refuse_a_site_holding_otherwise(id, &built)?;
            built
        };
        let ty = self.widened(id, ty);
        let HirType::Managed(ManagedType::Object(type_id)) = ty else {
            return Err(
                self.unsupported(id, "a source constructor without object instance storage")
            );
        };
        if !self.bases_are_what_they_reference(declaration) {
            return Err(self.unsupported(id, BASE_THROUGH_A_CAST));
        }
        self.require_an_implemented_constructor(id, type_id)?;
        if self.probing_cut_writes()
            && let Some(result) = self.probe_implicit_construction(id, declaration, &ty)
        {
            return result;
        }
        let name = self
            .hierarchy
            .name
            .get(&type_id)
            .cloned()
            .unwrap_or_else(|| "constructor".to_owned());
        let constructor = self.constructor_running(type_id);
        // The checker's resolution is the arguments' authority only where it
        // reached this constructor, which carries the instantiation; a cast
        // reaches some other one.
        let resolved = self
            .snapshot
            .call_targets
            .get(&id)
            .and_then(|target| target.callee)
            .map(|callee| self.implementation_of(callee));
        let saved = self.argument_declaration;
        if let Some(constructor) = constructor
            && resolved != Some(constructor)
        {
            self.argument_declaration = Some(RunBody::declared(id, constructor));
        }
        let result = self.lower_new_object(id, ty, type_id, callee, name);
        self.argument_declaration = saved;
        result
    }

    /// The constructor a `new` of a source class runs, found by the route
    /// `lower_referenced_construction` takes: the class its callee references,
    /// then the nearest constructor declared up that class's chain. The copy
    /// planner asks this rather than the checker, whose resolution through a
    /// value typed `new (n: number) => Sized` is that type's signature, which
    /// has no body. `None` where the callee references no source class.
    pub(super) fn referenced_constructor(&self, site: NodeId) -> Option<NodeId> {
        let callee = self.invocation(site)?.callee;
        let reference = self.constructor_reference(callee)?;
        if self.checked_global_reference(callee).is_some() {
            return None;
        }
        let declaration = self.referenced_declaration(reference.symbol)?;
        if !self.kind_of(declaration).is_some_and(declares_a_class) {
            return None;
        }
        let declared = instance_type_of(self.snapshot, declaration)?;
        let Some(HirType::Managed(ManagedType::Object(type_id))) = self.represent(declared) else {
            return None;
        };
        self.constructor_running(type_id)
    }

    /// The constructor a `super(...)` runs, found as `lower_super` finds it:
    /// the nearest one declared above the enclosing class. Through `class Sub
    /// extends Base` with `const Base: new (n: number) => Sized = Sized`, the
    /// checker resolves the call to the annotation's signature.
    pub(super) fn super_constructor(&self, call: NodeId) -> Option<NodeId> {
        let owner = self.super_constructor_owner(self.super_constructor_base(call)?)?;
        self.constructor_declared_at(owner)
    }

    pub(super) fn super_constructor_base(&self, call: NodeId) -> Option<TypeId> {
        let class = self.enclosing_class(call)?;
        let declared = instance_type_of(self.snapshot, class)?;
        if let Some(HirType::Managed(ManagedType::Object(ty))) = self.represent(declared)
            && let Some(base) = self.hierarchy.base.get(&ty)
        {
            return Some(*base);
        }
        is_a_generic_declaration(self.snapshot, declared)
            .then(|| self.class_base(declared))
            .flatten()
    }

    pub(super) fn super_constructor_owner(&self, base: TypeId) -> Option<TypeId> {
        self.settled_ancestors(base).find(|ty| {
            self.hierarchy.constructs.contains(ty)
                || (is_a_generic_declaration(self.snapshot, *ty)
                    && self.constructor_declared_at(*ty).is_some())
        })
    }

    /// The nearest constructor declared up `type_id`'s class chain.
    fn constructor_running(&self, type_id: TypeId) -> Option<NodeId> {
        self.constructor_declared_at(self.hierarchy.constructor(type_id)?)
    }

    pub(super) fn constructor_declared_at(&self, owner: TypeId) -> Option<NodeId> {
        class_symbol(self.snapshot, owner)
            .and_then(|symbol| self.snapshot.symbols.get(symbol as usize))
            .and_then(|record| {
                record
                    .declarations
                    .iter()
                    .find_map(|class| the_constructor_declared_by(self, *class))
            })
    }

    fn lower_source_function_construction(
        &mut self,
        id: NodeId,
        declaration: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        if self
            .node(declaration)
            .modifiers
            .contains(nts_semantic_schema::DeclarationModifiers::ASYNC)
            || self
                .children(declaration)
                .iter()
                .any(|child| self.kind_of(*child) == Some(syntax::ASTERISK_TOKEN))
        {
            return Err(self.unsupported(id, "construction through a non-constructible function"));
        }
        let ty = self
            .read_type(declaration)
            .ok_or_else(|| self.unrepresentable(declaration, "a function constructor"))?;
        let TypeKind::Function(signature) = self.snapshot.types[ty.0 as usize].kind else {
            return Err(self.unsupported(id, "a function constructor without a callable signature"));
        };
        let signature = &self.snapshot.signatures[signature.0 as usize];
        let returns_object = self.represent(signature.return_type).is_some_and(|ty| {
            matches!(ty, HirType::Managed(ref kind) if !matches!(kind, ManagedType::String | ManagedType::Symbol))
        });
        if signature.this_type.is_some()
            || !returns_object
            || !self.constructor_factory_returns_objects(declaration)
        {
            return Err(self.unsupported(
                id,
                "a function constructor requiring instance storage or a primitive-return fallback",
            ));
        }
        let return_type = signature.return_type;
        // Reached only through a cast, so the factory's own return is what is
        // built, and must be what the site holds.
        let returned = self.represent(return_type).ok_or_else(|| {
            self.unrepresentable(declaration, "the referenced constructor's object return")
        })?;
        self.refuse_a_site_holding_otherwise(id, &returned)?;
        // A proved object return is the result of [[Construct]]. No instance
        // receiver is observed by this signature, so its allocation is dead.
        let saved_signature = self.callee_signature;
        let saved_declaration = self.argument_declaration;
        self.callee_signature = Some((id, ty));
        self.argument_declaration = Some(RunBody::declared(id, declaration));
        let result = (|| {
            let name_node = self.name_node(declaration).unwrap_or(declaration);
            let arguments = self.arguments_of(id);
            let captured = self
                .node(name_node)
                .symbol
                .and_then(|symbol| self.closure_bound_to(symbol.0))
                .and_then(|ty| match ty {
                    HirType::Managed(ManagedType::Object(ty)) => {
                        self.closures.get(super::closure_index(ty))
                    }
                    _ => None,
                })
                .is_some_and(|info| !info.captures.is_empty());
            if captured {
                return self.lower_closure_call(id, name_node, &arguments);
            }
            let name = self.emitted_callee_name(Some(declaration), name_node)?;
            let specialization = self.calls.suffix(id).map_or("", String::as_str);
            let name = format!("{name}{specialization}{}", self.raising_suffix_of(id));
            let callee = Callee::Direct(name);
            let (args, lent) = self.lower_call_arguments(id, &callee, &arguments, None)?;
            self.finish_call_typed(id, callee, args, lent, Some(declaration), Some(returned))
        })();
        self.callee_signature = saved_signature;
        self.argument_declaration = saved_declaration;
        result
    }

    /// A typed object return alone does not exclude `null!` or `as any`.
    /// This factory form needs neither a receiver nor a primitive-return
    /// fallback only when the authored returns themselves prove that fact.
    fn constructor_factory_returns_objects(&self, declaration: NodeId) -> bool {
        if self.binds_this(declaration) {
            return false;
        }
        let Some(body) = self
            .children(declaration)
            .into_iter()
            .find(|at| self.kind_of(*at) == Some(syntax::BLOCK))
        else {
            return false;
        };
        // A terminal authored return excludes an implicit undefined result.
        if self.children(body).last().and_then(|at| self.kind_of(*at))
            != Some(syntax::RETURN_STATEMENT)
        {
            return false;
        }
        let mut context = self.children(declaration);
        while let Some(at) = context.pop() {
            if self.kind_of(at) == Some(syntax::META_PROPERTY) {
                return false;
            }
            context.extend(self.children(at));
        }
        let mut pending = self.children(body);
        while let Some(at) = pending.pop() {
            match self.kind_of(at) {
                Some(syntax::RETURN_STATEMENT) => {
                    let Some(value) = self.children(at).first().copied() else {
                        return false;
                    };
                    if !matches!(
                        self.kind_of(self.through_assertions(value)),
                        Some(
                            syntax::ARRAY_LITERAL_EXPRESSION
                                | syntax::OBJECT_LITERAL_EXPRESSION
                                | syntax::NEW_EXPRESSION
                                | syntax::FUNCTION_EXPRESSION
                                | syntax::ARROW_FUNCTION
                                | syntax::CLASS_EXPRESSION
                        )
                    ) {
                        return false;
                    }
                }
                Some(kind)
                    if super::binds_its_own_this(kind)
                        || matches!(kind, syntax::ARROW_FUNCTION | syntax::CLASS_EXPRESSION) =>
                {
                    continue;
                }
                _ => {}
            }
            pending.extend(self.children(at));
        }
        true
    }

    /// Construct the authenticated builtin `global` at `id`: a `new` of it, or
    /// the `super(...)` of a typed-array subclass that is its storage.
    pub(super) fn lower_builtin_construction(
        &mut self,
        id: NodeId,
        global: &CheckedGlobalReference,
    ) -> Result<ValueId, Diagnostic> {
        if global.name == "SharedArrayBuffer" {
            let callee = self.invocation(id).map_or(id, |site| site.callee);
            return Err(self.unsupported(callee, super::SHARED_BUFFER_REFUSAL));
        }
        // Named here, ahead of the general refusal below: a literal pattern
        // compiles to a generated matcher, and a constructed one is the later
        // part that reaches the TypeScript interpreter (builtins.md,
        // decision 5), so "a builtin this compiler does not construct" would
        // say the wrong thing.
        if global.name == "RegExp" {
            return Err(self.unsupported(id, "dynamic `new RegExp` construction"));
        }
        if global.name == "Array" {
            let ty = self.allocated_array_type(id)?;
            return self.lower_array_construction(id, &ty);
        }
        if let Some(element) = super::super::builtin::typed_array_kind(&global.name) {
            if self.kind_of(id) == Some(syntax::NEW_EXPRESSION) {
                let built = HirType::Managed(ManagedType::View(element));
                self.refuse_a_site_holding_otherwise(id, &built)?;
            }
            return self.lower_new_typed_array(id, &global.name, element);
        }
        if matches!(
            global.name.as_str(),
            "Float16Array" | "BigInt64Array" | "BigUint64Array"
        ) {
            return Err(self.unsupported(
                id,
                &format!(
                    "construction of `{}` without its typed-array storage kind",
                    global.name
                ),
            ));
        }
        if super::super::builtin::is_error(&global.name) {
            let type_id = self
                .provided_error_class(global)
                .ok_or_else(|| self.unsupported(id, "an unavailable error constructor"))?;
            self.refuse_a_site_holding_otherwise(
                id,
                &HirType::Managed(ManagedType::Object(type_id)),
            )?;
            let layout = self
                .provided_layout(type_id)
                .unwrap_or_else(|| self.layout_for_provided_error(type_id, &global.name));
            if !self
                .layouts
                .iter()
                .any(|layout| layout.types.contains(&type_id))
            {
                self.layouts.push(layout);
            }
            // At the declaration's wider type, where one widens it.
            let ty = self.widened(id, HirType::Managed(ManagedType::Object(type_id)));
            let HirType::Managed(ManagedType::Object(allocated)) = ty else {
                return Err(self.unsupported(id, "an error constructed as something else"));
            };
            let callee = self.invocation(id).map_or(id, |site| site.callee);
            return self.lower_new_object(id, ty, allocated, callee, global.name.clone());
        }
        if let Some(wrapper) = super::primitive_wrapper::Wrapper::named(&global.name) {
            return self.lower_primitive_wrapper(id, wrapper);
        }
        let ty = self
            .type_of(id)
            .ok_or_else(|| self.unrepresentable(id, "a `new`"))?;
        if !matches!(
            global.name.as_str(),
            "Map" | "Set" | "Promise" | "Date" | "ArrayBuffer" | "DataView"
        ) {
            return Err(self.unsupported(
                id,
                &format!(
                    "a `new {}`, a builtin this compiler does not construct",
                    global.name
                ),
            ));
        }
        let ty = self.widened(id, ty);
        let ty = self.instead_of_an_unchosen_collection(id, ty);
        // These build what their site holds, so the site's representation
        // must be the global's own.
        let builds = matches!(
            (global.name.as_str(), &ty),
            ("Map", HirType::Managed(ManagedType::Map(..)))
                | ("Set", HirType::Managed(ManagedType::Set(_)))
                | ("Promise", HirType::Managed(ManagedType::Promise(_)))
                | ("Date", HirType::Managed(ManagedType::Date))
                | ("ArrayBuffer", HirType::Managed(ManagedType::Buffer))
                | ("DataView", HirType::Managed(ManagedType::DataView))
        );
        if !builds {
            return Err(self.unsupported(id, SITE_HOLDS_OTHERWISE));
        }
        self.lower_new_provided(id, &ty)
            .unwrap_or_else(|| Err(self.unsupported(id, "an unavailable builtin constructor")))
    }

    /// Whether every class from `class` up extends what its type says it does:
    /// the class its `extends` operand references is the checker's base, or
    /// the builtin global it references is. Only a proven difference answers
    /// `false` -- a cast as a base; an operand naming neither (a mixin call)
    /// is the checker's to say, as it always was.
    fn bases_are_what_they_reference(&self, class: NodeId) -> bool {
        let mut class = class;
        for _ in 0..self.snapshot.nodes.len() {
            let (Some(operand), Some(declared)) = (
                self.extends_operand(class),
                instance_type_of(self.snapshot, class),
            ) else {
                return true;
            };
            let Some(base) = self
                .snapshot
                .base_types
                .get(&declared)
                .and_then(|bases| bases.first().copied())
            else {
                return true;
            };
            if let Some(global) = self.checked_global_reference(operand) {
                return super::provided(self.snapshot, base) == Some(global.name.as_str())
                    || self.constructs(&global, base);
            }
            let Some(next) = self
                .referenced_value(operand)
                .and_then(|reference| self.referenced_declaration(reference.symbol))
                .filter(|next| self.kind_of(*next).is_some_and(declares_a_class))
            else {
                return true;
            };
            let next_class = instance_type_of(self.snapshot, next)
                .and_then(|ty| class_symbol(self.snapshot, ty));
            if next_class.is_none() || next_class != class_symbol(self.snapshot, base) {
                return false;
            }
            class = next;
        }
        true
    }

    /// Find a recorded read anywhere in an operand, including callee, key,
    /// arguments and branches. A new syntax kind cannot hide a child read.
    pub(super) fn ambient_in_operand(&self, operand: NodeId) -> Option<NodeId> {
        if self.snapshot.ambient_values.is_empty() {
            return None;
        }
        let mut pending = vec![operand];
        while let Some(node) = pending.pop() {
            if self.snapshot.ambient_values.contains_key(&node) {
                return Some(node);
            }
            pending.extend(self.node(node).children.iter().rev().copied());
        }
        None
    }

    /// The fixed layout can supply a base whose reference proves both its
    /// identity and absence of effects. Everything else has an evaluation site.
    pub(super) fn evaluated_heritage(&self, class: NodeId) -> Option<NodeId> {
        let operand = self.extends_operand(class)?;
        (self.ambient_in_operand(operand).is_some() || !self.nominal_heritage(class, operand))
            .then_some(operand)
    }

    fn nominal_heritage(&self, class: NodeId, at: NodeId) -> bool {
        if self.symbol_heritage(class) {
            return true;
        }
        let at = self.through_assertions(at);
        if self.kind_of(at) == Some(syntax::NULL_KEYWORD) {
            return true;
        }
        if self
            .value_receiver_chain(at)
            .any(|link| self.computed_member_key(link).is_some())
        {
            return false;
        }
        let reference = match self.kind_of(at) {
            Some(syntax::IDENTIFIER) => self
                .static_class_reference(at)
                .map(|(_, reference)| reference)
                .or_else(|| self.referenced_value(at)),
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => self
                .constructor_operand_reference(at, "class heritage")
                .ok()
                .map(|operand| operand.reference)
                .or_else(|| self.referenced_value(self.unchanged_const_data_member(at)?)),
            _ => None,
        };
        reference.is_some_and(|reference| self.fixed_heritage_reference(class, &reference))
    }

    /// Symbol is a valid, effect-free heritage operand even though it has no
    /// construct signature and the checker supplies no instance base for it.
    fn symbol_heritage(&self, class: NodeId) -> bool {
        let Some(at) = self.extends_operand(class) else {
            return false;
        };
        let at = self.through_parentheses(at);
        self.kind_of(at) == Some(syntax::IDENTIFIER)
            && self.node(at).symbol.is_some_and(|symbol| {
                self.checked_global_identity(symbol)
                    .is_some_and(|global| global.library == Library::Es && global.name == "Symbol")
            })
    }

    /// Find a call reaching Symbol's rejecting constructor through an
    /// implicit chain of source constructors or an explicit super call.
    pub(super) fn calls_symbol_constructor(&self, at: NodeId) -> bool {
        let Some(site) = self.invocation(at) else {
            return false;
        };
        let is_super = self.kind_of(site.callee) == Some(syntax::SUPER_KEYWORD);
        let class = if is_super {
            self.enclosing_class(at)
        } else if site.construct {
            self.static_class_reference(site.callee)
                .map(|(class, _)| class)
        } else {
            return false;
        };
        let Some(mut class) = class else {
            return false;
        };
        let mut seen = FxHashSet::default();
        let mut skip_constructor = is_super;
        while seen.insert(class) {
            if !skip_constructor && the_constructor_declared_by(self, class).is_some() {
                return false;
            }
            if self.symbol_heritage(class) {
                return true;
            }
            let Some(operand) = self.extends_operand(class) else {
                return false;
            };
            if let Some(inline) = self.inline_heritage_class(class) {
                class = inline;
            } else if let Some((base, reference)) = self.static_class_reference(operand)
                && self.fixed_heritage_reference(class, &reference)
            {
                class = base;
            } else {
                return false;
            }
            skip_constructor = false;
        }
        false
    }

    pub(super) fn reject_symbol_construction(
        &mut self,
        at: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        for &argument in arguments {
            if self.kind_of(argument) == Some(syntax::SPREAD_ELEMENT) {
                return Err(self.unsupported(argument, "a spread argument to a Symbol constructor"));
            }
            self.lower_for_its_effects(argument)?;
            if self.is_terminated() {
                break;
            }
        }
        let origin = self.origin(at);
        if self.is_terminated() {
            // An argument transferred control before the constructor ran.
            let unreachable = self.new_block();
            self.switch_to(unreachable);
        } else {
            let always = self.push(
                super::OpKind::ConstBool(true),
                HirType::Bool,
                origin.clone(),
            );
            self.refuse_when(at, always, "TypeError", "Symbol is not a constructor")?;
        }
        match self.type_of(at) {
            None | Some(HirType::Void | HirType::Erased) => {
                Ok(self.push(super::OpKind::ConstUndefined, HirType::Void, origin))
            }
            Some(ty) => self.zero_of(at, ty, "the unreachable result of a Symbol constructor"),
        }
    }

    /// An inline class expression has its own nominal identity. Its
    /// definition still runs at the heritage evaluation site.
    pub(super) fn inline_heritage_class(&self, class: NodeId) -> Option<NodeId> {
        let operand = self.through_assertions(self.extends_operand(class)?);
        if self.kind_of(operand) != Some(syntax::CLASS_EXPRESSION) {
            return None;
        }
        let instance = instance_type_of(self.snapshot, operand)?;
        let derived = instance_type_of(self.snapshot, class)?;
        let base = *self.snapshot.base_types.get(&derived)?.first()?;
        (instance == base
            || class_symbol(self.snapshot, instance)
                .is_some_and(|symbol| class_symbol(self.snapshot, base) == Some(symbol)))
        .then_some(operand)
    }

    fn fixed_heritage_reference(&self, class: NodeId, reference: &ReferencedValue) -> bool {
        let declaration = self.referenced_declaration(reference.symbol);
        if let Some(name) = declaration
            .filter(|&at| self.kind_of(at) == Some(syntax::CLASS_DECLARATION))
            .and_then(|at| self.name_node(at))
            && super::reassigned_anywhere(self, name)
        {
            return false;
        }
        self.heritage_matches_base(class, reference)
            || self.declared_gobject_parent_is(class, reference.symbol)
    }

    /// Generated `GObject` bindings publish construct signatures on ambient
    /// constants. Their `GType` supplies the native parent. Confirm that the
    /// operand used by native registration names the authenticated binding.
    fn declared_gobject_parent_is(&self, class: NodeId, symbol: SymbolId) -> bool {
        self.extends_operand(class)
            .and_then(|at| self.node(at).symbol)
            .is_some_and(|operand| self.denoted_symbol(operand) == symbol)
            && matches!(
                crate::hir::native::gobject_parent(self.snapshot, class),
                Some(crate::hir::native::GType::Declared(_))
            )
    }

    /// The nominal layout only supports a base that can be authenticated
    /// before the native class is installed. Preserve the normal operand
    /// diagnostic when evaluating the expression itself cannot lower.
    pub(super) fn lower_module_heritage(&mut self, class: NodeId) -> Result<(), Diagnostic> {
        let Some(at) = self.evaluated_heritage(class) else {
            return Ok(());
        };
        if self.inline_heritage_class(class).is_some() {
            return Ok(());
        }
        // The shared class definition path handles this case, including keys
        // evaluated along the ambient namespace chain.
        if self.ambient_in_operand(at).is_some() {
            return Ok(());
        }
        if let Ok(operand) = self.constructor_operand_reference(at, "class heritage")
            && self.fixed_heritage_reference(class, &operand.reference)
        {
            return self.read_ambient_constructor_operand(&operand);
        }
        self.lower_for_its_effects(at)?;
        Err(self.unsupported(
            at,
            "a class heritage expression without a fixed runtime base",
        ))
    }

    pub(super) fn ambient_constructor_operand(
        &self,
        at: NodeId,
        position: &str,
    ) -> Result<Option<AmbientConstructorOperand>, Diagnostic> {
        let Some(ambient) = self.ambient_in_operand(at) else {
            return Ok(None);
        };
        let operand = self
            .constructor_operand_reference(at, position)
            .or_else(|error| {
                // Keep the named supplier diagnostic even when we cannot lower
                // the enclosing expression (for example an incompatible callee).
                self.check_ambient_value(ambient)?;
                Err(error)
            })?;
        Ok(Some(operand))
    }

    fn constructor_operand_reference(
        &self,
        at: NodeId,
        position: &str,
    ) -> Result<AmbientConstructorOperand, Diagnostic> {
        let unsupported = |shape| self.unsupported(at, &format!("{shape} in {position}"));
        if self.node(at).flags & syntax::NODE_FLAGS_OPTIONAL_CHAIN != 0 {
            return Err(unsupported("an optional chain"));
        }
        let (reference, receiver) = match self.kind_of(at) {
            Some(
                syntax::PARENTHESIZED_EXPRESSION
                | syntax::NON_NULL_EXPRESSION
                | syntax::SATISFIES_EXPRESSION,
            ) => {
                let inner = self
                    .node(at)
                    .children
                    .first()
                    .copied()
                    .ok_or_else(|| unsupported("a wrapper without an expression"))?;
                return self.constructor_operand_reference(inner, position);
            }
            Some(syntax::IDENTIFIER) => {
                self.check_ambient_value(at)?;
                (self.referenced_value(at), None)
            }
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                let children = self.children(at);
                let [object, _] = children.as_slice() else {
                    return Err(unsupported("a member without a receiver and key"));
                };
                let receiver = self.constructor_operand_reference(*object, position)?;
                let Some(symbol) = self.namespace_export_symbol(at) else {
                    return Err(unsupported(
                        "a member without an authenticated namespace export",
                    ));
                };
                (self.reference_from_symbol(symbol), Some(Box::new(receiver)))
            }
            Some(syntax::THIS_KEYWORD) => return Err(unsupported("a `this` receiver")),
            Some(syntax::SUPER_KEYWORD) => return Err(unsupported("a `super` receiver")),
            Some(syntax::BINARY_EXPRESSION)
                if self
                    .children(at)
                    .get(1)
                    .is_some_and(|op| self.kind_of(*op) == Some(syntax::COMMA_TOKEN)) =>
            {
                return Err(unsupported("a comma expression"));
            }
            // No other expression can supply this proof. In particular a
            // call, conditional or cast may have a class type without
            // evaluating to the constructor that type names.
            Some(kind) => return Err(unsupported(&super::spell(kind, "an expression"))),
            None => return Err(unsupported("a node without an expression kind")),
        };
        let reference =
            reference.ok_or_else(|| unsupported("an unresolved constructor binding"))?;
        Ok(AmbientConstructorOperand {
            at,
            reference,
            receiver,
        })
    }

    pub(super) fn read_ambient_constructor_operand(
        &mut self,
        operand: &AmbientConstructorOperand,
    ) -> Result<(), Diagnostic> {
        if let Some(receiver) = &operand.receiver {
            self.read_ambient_constructor_operand(receiver)?;
        }
        self.evaluate_selected_member_key(operand.at)?;
        self.read_constructor_binding(operand.at, &operand.reference)
    }

    /// Evaluate an authenticated declaration reference whose value is discarded.
    /// A named function or constructor needs its qualification and readiness
    /// checks even when no function object or constructor value is built.
    pub(super) fn lower_named_reference_effects(
        &mut self,
        at: NodeId,
    ) -> Option<Result<(), Diagnostic>> {
        let operand = self
            .constructor_operand_reference(at, "a discarded reference")
            .ok()?;
        let symbol = operand.reference.symbol;
        if self.referenced_declaration(symbol).is_none()
            && self.checked_global_identity(symbol).is_none()
        {
            return None;
        }
        Some(self.read_ambient_constructor_operand(&operand))
    }

    pub(super) fn source_constructor_class(&self, reference: &ReferencedValue) -> Option<u32> {
        let declaration = self.referenced_declaration(reference.symbol)?;
        if !self.kind_of(declaration).is_some_and(declares_a_class) {
            return None;
        }
        let ty = instance_type_of(self.snapshot, declaration)?;
        class_symbol(self.snapshot, ty)
    }

    /// Definition reads the heritage before any static element can run.
    /// A checked type alone cannot authorize an erased constructor operand.
    pub(super) fn lower_ambient_heritage(&mut self, class: NodeId) -> Result<(), Diagnostic> {
        let Some(at) = self.extends_operand(class) else {
            return Ok(());
        };
        let Some(operand) =
            self.ambient_constructor_operand(at, "erased ambient class heritage")?
        else {
            return Ok(());
        };
        if !self.heritage_matches_base(class, &operand.reference) {
            return Err(self.unsupported(
                at,
                "an erased ambient heritage operand without the checked runtime base",
            ));
        }
        self.read_ambient_constructor_operand(&operand)
    }

    fn heritage_matches_base(&self, class: NodeId, reference: &ReferencedValue) -> bool {
        instance_type_of(self.snapshot, class)
            .and_then(|ty| self.snapshot.base_types.get(&ty)?.first().copied())
            .is_some_and(|base| {
                if let Some(global) = self.checked_global_identity(reference.symbol) {
                    super::provided(self.snapshot, base) == Some(global.name.as_str())
                        || self.constructs(&global.with_bindings(Vec::new()), base)
                } else {
                    self.source_constructor_class(reference)
                        .is_some_and(|symbol| Some(symbol) == class_symbol(self.snapshot, base))
                }
            })
    }

    /// Whether `callee` references the class whose constructor `constructor`
    /// is (or which `constructor` is, for a class with none written).
    pub(super) fn references_the_class_of(&self, callee: NodeId, constructor: NodeId) -> bool {
        let mut class = constructor;
        while !self.kind_of(class).is_some_and(declares_a_class) {
            let Some(parent) = self.node(class).parent else {
                return false;
            };
            class = parent;
        }
        if let Some(declaration) = self
            .referenced_value(callee)
            .and_then(|reference| self.referenced_declaration(reference.symbol))
        {
            return declaration == class;
        }
        // `Catalog.Entry`: a member of a namespace or a class, named by the
        // checker's symbol for it.
        self.kind_of(callee) == Some(syntax::PROPERTY_ACCESS_EXPRESSION)
            && self
                .node(callee)
                .symbol
                .map(|symbol| self.denoted_symbol(symbol))
                .and_then(|symbol| self.snapshot.symbols.get(symbol.0 as usize))
                .is_some_and(|record| record.declarations.contains(&class))
    }

    /// Whether `callee` references what the `new` at `id` builds: a global
    /// whose instance type it is, or a declared class whose instance type it
    /// is. A binding's delegated constructor answers for that type only.
    pub(super) fn references_what_it_builds(&self, callee: NodeId, id: NodeId) -> bool {
        let Some(built) = self.snapshot.node_types.get(&id).copied() else {
            return false;
        };
        if let Some(global) = self.checked_global_reference(callee) {
            return self.constructs(&global, built);
        }
        // A binding's `declare var URL` merges with its `interface URL` into one
        // symbol, which is the built type's own, or the type records the
        // value constructing it.
        if let Some(reference) = self.referenced_value(callee) {
            let owner = self
                .snapshot
                .types
                .get(built.0 as usize)
                .and_then(|record| record.symbol)
                .map(|symbol| self.denoted_symbol(symbol));
            if owner == Some(reference.symbol)
                || self.constructor_value_of(built) == Some(reference.symbol)
            {
                return true;
            }
        }
        self.constructor_reference(callee)
            .and_then(|reference| self.referenced_declaration(reference.symbol))
            .filter(|declaration| self.kind_of(*declaration).is_some_and(declares_a_class))
            .and_then(|declaration| instance_type_of(self.snapshot, declaration))
            .and_then(|instance| class_symbol(self.snapshot, instance))
            .is_some_and(|class| class_symbol(self.snapshot, built) == Some(class))
    }

    /// The provided error class an authenticated error global constructs: its
    /// entry in the canonical provided-error index, whose prototype the global
    /// owns, or the synthetic one where the prototype was not captured. One
    /// answer for `new` and `instanceof`; a program's own class of the same
    /// name is never it.
    pub(super) fn provided_error_class(&self, global: &CheckedGlobalReference) -> Option<TypeId> {
        let index = super::super::builtin::error_index(&global.name)?;
        Some(
            self.hierarchy
                .provided_errors
                .iter()
                .filter_map(|(ty, found)| {
                    if *found != index {
                        return None;
                    }
                    self.constructor_value_of(*ty)
                        .is_none_or(|symbol| symbol == global.symbol)
                        .then_some(*ty)
                })
                .min()
                .unwrap_or_else(|| super::super::provided_error_type(index)),
        )
    }

    /// The instance type an authenticated global constructs (`constructs`).
    pub(super) fn global_instance_type(&self, global: &CheckedGlobalReference) -> Option<TypeId> {
        (0..self.snapshot.types.len())
            .filter_map(|at| u32::try_from(at).ok().map(TypeId))
            .find(|ty| {
                matches!(
                    self.snapshot.types[ty.0 as usize].kind,
                    TypeKind::Object { .. }
                ) && self.constructs(global, *ty)
            })
    }

    /// Whether `global` is what constructs `ty`, by identity: the checker
    /// records it as the constructor value of `ty`'s owner, or the owner is the
    /// global's own symbol, as a `declare var` merged with its interface is.
    /// Never by name: a program's own class named like a builtin is not it.
    fn constructs(&self, global: &CheckedGlobalReference, ty: TypeId) -> bool {
        let owner = self
            .snapshot
            .types
            .get(ty.0 as usize)
            .and_then(|record| record.symbol)
            .map(|symbol| self.denoted_symbol(symbol));
        owner == Some(global.symbol) || self.constructor_value_of(ty) == Some(global.symbol)
    }

    fn constructor_value_of(&self, ty: TypeId) -> Option<SymbolId> {
        let symbol = self.snapshot.types.get(ty.0 as usize)?.symbol?;
        let value = self
            .snapshot
            .symbols
            .get(symbol.0 as usize)?
            .constructor_value?;
        Some(self.denoted_symbol(value))
    }

    /// A `new` answers the type its site holds, so what its constructor builds
    /// must be that: the same representation, an object of the site's class or
    /// one below it, an error where the site holds one, or an erased site that
    /// carries the value's own tag. A cast that says the constructor builds
    /// something else is refused, rather than its object read as what the cast
    /// claims.
    pub(super) fn refuse_a_site_holding_otherwise(
        &self,
        id: NodeId,
        built: &HirType,
    ) -> Result<(), Diagnostic> {
        let Some(site) = self.type_of(id) else {
            return Ok(());
        };
        // A value dropped where it is made is read as nothing: `new C();`
        // runs the constructor, and no use holds what the cast claims.
        let mut use_of = self.node(id).parent;
        while let Some(at) = use_of
            && self.kind_of(at) == Some(syntax::PARENTHESIZED_EXPRESSION)
        {
            use_of = self.node(at).parent;
        }
        if use_of.is_some_and(|at| {
            matches!(
                self.kind_of(at),
                Some(syntax::EXPRESSION_STATEMENT | syntax::VOID_EXPRESSION)
            )
        }) {
            return Ok(());
        }
        let holds = site == *built
            || site == HirType::Erased
            || matches!((built, &site), (
                HirType::Managed(ManagedType::Object(built)),
                HirType::Managed(ManagedType::Object(site)),
            ) if self.descends_from(*built, *site)
                || (self.is_provided_error(*built) && self.is_provided_error(*site)));
        if holds {
            Ok(())
        } else {
            Err(self.unsupported(id, SITE_HOLDS_OTHERWISE))
        }
    }

    fn is_provided_error(&self, ty: TypeId) -> bool {
        super::provided(self.snapshot, ty).is_some_and(super::super::builtin::is_error)
            || self.provided_error_base(ty).is_some()
            || self
                .hierarchy
                .provided_errors
                .iter()
                .any(|(error, _)| *error == ty)
    }
}
