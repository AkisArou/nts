//! The source reference and arguments of an invocation.

use nts_semantic_schema::{SemanticSnapshot, SymbolId};

use super::{
    FuncBuilder, HirType, ManagedType, MemberKey, NodeId, PropertyKey, TypeId, probe_kind, syntax,
};

#[derive(Clone, Copy)]
pub(super) struct CallSite {
    pub(super) id: NodeId,
    pub(super) callee: NodeId,
    pub(super) optional: bool,
    pub(super) construct: bool,
    template: Option<NodeId>,
}

#[derive(Clone, Copy)]
pub(super) struct MemberReference {
    pub(super) access: NodeId,
    pub(super) receiver: NodeId,
    pub(super) key: NodeId,
    pub(super) indexed: bool,
    pub(super) optional: bool,
}

impl CallSite {
    pub(super) fn from_snapshot(snapshot: &SemanticSnapshot, id: NodeId) -> Option<Self> {
        let kind = probe_kind(snapshot, id)?;
        if !syntax::is_call_expression(kind) && kind != syntax::NEW_EXPRESSION {
            return None;
        }
        let children = &snapshot.nodes[id.0 as usize].children;
        let &callee = children.first()?;
        let template = if kind == syntax::TAGGED_TEMPLATE_EXPRESSION {
            Some(*children.last().filter(|_| children.len() > 1)?)
        } else {
            None
        };
        let optional = kind == syntax::CALL_EXPRESSION
            && children.get(1).is_some_and(|&child| {
                probe_kind(snapshot, child) == Some(syntax::QUESTION_DOT_TOKEN)
            });
        Some(Self {
            id,
            callee,
            optional,
            construct: kind == syntax::NEW_EXPRESSION,
            template,
        })
    }

    pub(super) fn member(self, probe: &FuncBuilder) -> Option<MemberReference> {
        probe.member_reference(probe.through_assertions(self.callee))
    }

    pub(super) fn rebound_static_declaration(self, probe: &FuncBuilder) -> Option<NodeId> {
        probe
            .snapshot
            .rebound_static_calls
            .contains(&self.id)
            .then(|| probe.snapshot.call_targets.get(&self.id)?.callee)
            .flatten()
    }

    /// Exception analysis uses the implementation selected at a call. The
    /// checked access retains the symbol from its original declaration.
    pub(super) fn reference_symbol(
        self,
        probe: &FuncBuilder,
        expression: NodeId,
    ) -> Option<SymbolId> {
        let provider = probe.snapshot.source_builtin_calls.get(&self.id);
        if let Some(declaration) = provider
            .map(|binding| binding.function)
            .or_else(|| self.rebound_static_declaration(probe))
        {
            return probe.node(probe.name_node(declaration)?).symbol;
        }
        probe.node(expression).symbol
    }

    /// An invocation outside a member's optional chain consumes the value
    /// produced by that chain, including its absent result.
    pub(super) fn crosses_optional_chain_boundary(
        self,
        probe: &FuncBuilder,
        member: MemberReference,
    ) -> bool {
        probe.ends_an_optional_chain(member.access) && !probe.ends_an_optional_chain(self.callee)
    }

    pub(super) fn has_template_substitutions(self, probe: &FuncBuilder) -> bool {
        self.template
            .is_some_and(|template| probe.kind_of(template) == Some(syntax::TEMPLATE_EXPRESSION))
    }

    pub(super) fn method_member(self, probe: &FuncBuilder) -> Option<MemberReference> {
        let member = self.member(probe)?;
        if member.access == self.callee {
            return Some(member);
        }
        if self.checked_optional_method(probe).is_some() {
            return Some(member);
        }
        // The member itself needs a callable type for method dispatch. A cast
        // can supply that type for an unknown field, and a non-null assertion
        // can narrow a possibly missing method. Both invoke the source value.
        if self.crosses_optional_chain_boundary(probe, member)
            || !probe.is_function_typed(member.access)
        {
            return None;
        }
        let may_be_absent = probe
            .snapshot
            .node_types
            .get(&member.access)
            .copied()
            .into_iter()
            .chain(probe.read_type(member.access))
            .any(|ty| probe.admits_absence(ty));
        (!may_be_absent).then_some(member)
    }

    /// A non-null-asserted optional interface method still uses its method
    /// slot. The assertion does not load a function value or end the chain.
    pub(super) fn checked_optional_method(
        self,
        probe: &FuncBuilder,
    ) -> Option<(TypeId, MemberKey)> {
        if self.optional || self.construct || self.template.is_some() {
            return None;
        }
        let mut callee = self.callee;
        let mut asserted = false;
        loop {
            match probe.kind_of(callee) {
                Some(syntax::NON_NULL_EXPRESSION) => asserted = true,
                Some(syntax::PARENTHESIZED_EXPRESSION) => {}
                _ => break,
            }
            callee = *probe.children(callee).first()?;
        }
        if !asserted {
            return None;
        }
        self.optional_member_method(probe, probe.member_reference(callee)?)
    }

    /// The optional interface method this call runs, however the program made
    /// sure it is there: `o.m!()`, `o.m?.()`, or `o.m()` where `o.m` was tested.
    pub(super) fn optional_interface_method(
        self,
        probe: &FuncBuilder,
    ) -> Option<(TypeId, MemberKey)> {
        if self.construct || self.template.is_some() {
            return None;
        }
        self.optional_member_method(probe, self.member(probe)?)
    }

    fn optional_member_method(
        self,
        probe: &FuncBuilder,
        member: MemberReference,
    ) -> Option<(TypeId, MemberKey)> {
        if self.crosses_optional_chain_boundary(probe, member) {
            return None;
        }
        // Select the source contract before asking how the value is held.
        // A field family may keep the receiver erased when its suppliers
        // disagree, but that does not make the interface method a value call.
        let source = *probe.snapshot.node_types.get(&member.receiver)?;
        let source = if probe.ends_an_optional_chain(member.access) {
            probe.present_part(source).unwrap_or(source)
        } else {
            source
        };
        optional_method_at(probe, source, probe.access_key(member.access, "")?)
    }

    pub(super) fn arguments(self, probe: &FuncBuilder) -> Vec<NodeId> {
        if let Some(template) = self.template {
            // The template object is the first argument. Each substitution is
            // an independent argument, evaluated at this invocation.
            return std::iter::once(template)
                .chain(
                    probe
                        .children(template)
                        .into_iter()
                        .filter_map(|span| probe.template_substitution(span)),
                )
                .collect();
        }
        probe
            .children(self.id)
            .into_iter()
            .skip(1)
            .filter(|&node| is_an_argument(probe.kind_of(node)))
            .collect()
    }

    /// [`Self::arguments`] over the snapshot alone, for a call that is not a
    /// tagged template: the questions asked before there is a builder.
    pub(super) fn arguments_in(self, snapshot: &SemanticSnapshot) -> Vec<NodeId> {
        if self.template.is_some() {
            return vec![];
        }
        nts_semantic_schema::walk::children(snapshot, self.id)
            .into_iter()
            .skip(1)
            .filter(|&node| is_an_argument(probe_kind(snapshot, node)))
            .collect()
    }

    /// Which parameter an argument fills, for the layout its context gives it.
    /// `f<string>(x)` and `f?.(x)` write a type or a token between the callee
    /// and `x`, which fills no parameter: `x` is the first.
    pub(super) fn contextual_argument(self, probe: &FuncBuilder, operand: NodeId) -> Option<usize> {
        let operands: Vec<NodeId> = probe
            .children(self.id)
            .into_iter()
            .skip(1)
            .filter(|&child| is_an_argument(probe.kind_of(child)))
            .collect();
        if let Some(template) = self.template {
            let start = operands.iter().position(|&node| node == template)?;
            let offset = self
                .arguments(probe)
                .iter()
                .position(|&argument| argument == operand)?;
            return Some(start + offset);
        }
        operands.iter().position(|&node| node == operand)
    }
}

/// The optional interface method `key` of a value of type `source`, with the
/// interface, where the interface's table holds it.
pub(super) fn optional_method_at(
    probe: &FuncBuilder,
    source: TypeId,
    key: PropertyKey,
) -> Option<(TypeId, MemberKey)> {
    let HirType::Managed(ManagedType::Object(face)) = probe.represent(source)? else {
        return None;
    };
    if !probe.hierarchy.faces.contains(&face) {
        return None;
    }
    let property = super::interfaces::property(probe.snapshot, face, &key)?;
    if !property.optional
        || property.kind != nts_semantic_schema::MemberKind::Method
        || probe.projected_callable(face, &key).is_some()
    {
        return None;
    }
    let method = MemberKey::method(key);
    probe.hierarchy.declaring(face, &method)?;
    (!super::interfaces::optional_method_uses_storage(probe, face, &method))
        .then_some((face, method))
}

/// Whether an invocation's child after the callee is a runtime argument:
/// neither a type argument nor the `?.` token.
fn is_an_argument(kind: Option<u16>) -> bool {
    kind.is_some_and(|kind| !syntax::is_type_node(kind) && kind != syntax::QUESTION_DOT_TOKEN)
}

/// Whether `id` is `import(...)`, over the snapshot alone: the same call-site
/// view as [`FuncBuilder::call_site`], for questions asked before there is a
/// builder (which modules evaluate lazily, which a reach walk follows).
pub(crate) fn imports_dynamically(snapshot: &SemanticSnapshot, id: NodeId) -> bool {
    CallSite::from_snapshot(snapshot, id).is_some_and(|site| {
        !site.construct && probe_kind(snapshot, site.callee) == Some(syntax::IMPORT_KEYWORD)
    })
}

impl FuncBuilder<'_> {
    /// Calls, tagged templates and construction share the invocation view.
    /// A tag supplies a template object followed by its substitutions.
    pub(super) fn invocation(&self, id: NodeId) -> Option<CallSite> {
        CallSite::from_snapshot(self.snapshot, id)
    }

    pub(super) fn call_site(&self, id: NodeId) -> Option<CallSite> {
        self.invocation(id).filter(|site| !site.construct)
    }

    pub(super) fn is_optional_call(&self, id: NodeId) -> bool {
        self.call_site(id).is_some_and(|site| site.optional)
    }

    pub(super) fn arguments_of(&self, id: NodeId) -> Vec<NodeId> {
        self.invocation(id)
            .map_or_else(Vec::new, |site| site.arguments(self))
    }

    pub(super) fn template_argument_site(&self, template: NodeId) -> Option<NodeId> {
        if !matches!(
            self.kind_of(template),
            Some(syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL | syntax::TEMPLATE_EXPRESSION)
        ) {
            return None;
        }
        let site = self.call_site(self.node(template).parent?)?;
        (site.template == Some(template)).then_some(site.id)
    }

    fn template_substitution(&self, span: NodeId) -> Option<NodeId> {
        if self.kind_of(span) != Some(syntax::TEMPLATE_SPAN) {
            return None;
        }
        self.node(span).children.first().copied()
    }

    /// The expression consuming this value. A tagged substitution is consumed
    /// by the invocation; a substitution in a plain template keeps its span.
    pub(super) fn operand_parent(&self, operand: NodeId) -> Option<NodeId> {
        let parent = self.syntactic_parent(operand)?;
        if self.template_substitution(parent) == Some(operand)
            && let Some(template) = self.syntactic_parent(parent)
            && let Some(site) = self.template_argument_site(template)
        {
            return Some(site);
        }
        Some(parent)
    }

    pub(super) fn member_reference(&self, access: NodeId) -> Option<MemberReference> {
        let indexed = match self.kind_of(access)? {
            syntax::PROPERTY_ACCESS_EXPRESSION => false,
            syntax::ELEMENT_ACCESS_EXPRESSION => true,
            _ => return None,
        };
        let children = &self.node(access).children;
        let (receiver, key, optional) = match *children.as_slice() {
            [receiver, key] => (receiver, key, false),
            [receiver, dot, key] if self.kind_of(dot) == Some(syntax::QUESTION_DOT_TOKEN) => {
                (receiver, key, true)
            }
            _ => return None,
        };
        Some(MemberReference {
            access,
            receiver,
            key,
            indexed,
            optional,
        })
    }
}
