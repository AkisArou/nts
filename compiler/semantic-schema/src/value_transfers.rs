//! Value transfers written at a checked syntax site.

use crate::{
    NodeId, NodeKind, NodeRecord, PropertyKey, SemanticSnapshot, TypeId, TypeKind, syntax, walk,
};

/// Facts specific to the reader's view of a checked site. Layout planning
/// supplies its actual allocation owner and chosen call receiver.
pub trait TransferContext {
    fn literal_type(&self, at: NodeId) -> Option<TypeId>;

    fn declared_result(&self, callable: NodeId) -> Option<TypeId>;

    fn names_a_member(&self, at: NodeId) -> bool;

    fn enclosing_callable(&self, at: NodeId) -> Option<NodeId>;

    fn child_slots<const N: usize>(&self, at: NodeId) -> Option<[Option<NodeId>; N]>;

    fn is_invocation(&self, at: NodeId) -> bool;

    fn arguments_of(&self, at: NodeId) -> Vec<NodeId>;

    fn property_key(&self, at: NodeId) -> Option<PropertyKey>;

    fn property_type(&self, receiver: TypeId, key: &PropertyKey) -> Option<TypeId>;

    fn stored_type(&self, at: NodeId) -> Option<TypeId>;

    fn indexed_receiver(&self, access: NodeId) -> Option<NodeId>;

    fn explicit_this(&self, at: NodeId) -> Option<(NodeId, TypeId)>;

    fn method_receiver(&self, at: NodeId) -> Option<NodeId>;
}

/// A syntax transfer before either reader projects its nested contracts.
#[derive(Clone, Copy, Debug)]
pub enum Transfer {
    /// An expression supplies a receiving contract. An absent source type
    /// still records that a value enters the contract at this site.
    Value {
        source: Option<TypeId>,
        target: TypeId,
    },
    /// A container exposes an element type independently of its storage.
    Payload {
        source: TypeId,
        target: TypeId,
        site: NodeId,
    },
    /// The value supplied to an exception handler.
    Throw(Option<TypeId>),
}

/// Append the value transfers at `site` in written order.
pub fn at_site(
    snapshot: &SemanticSnapshot,
    context: &impl TransferContext,
    site: NodeId,
    transfers: &mut Vec<Transfer>,
) {
    let mut walk = Site {
        snapshot,
        context,
        transfers,
    };
    walk.site(site);
    if walk.kind_of(site) == Some(syntax::THROW_STATEMENT)
        && let Some(&value) = walk.node(site).children.first()
    {
        let source = walk.expression(value);
        walk.transfers.push(Transfer::Throw(source));
    }
}

struct Site<'a, 'out, C> {
    snapshot: &'a SemanticSnapshot,
    context: &'a C,
    transfers: &'out mut Vec<Transfer>,
}

impl<C: TransferContext> Site<'_, '_, C> {
    fn node(&self, id: NodeId) -> &NodeRecord {
        &self.snapshot.nodes[id.0 as usize]
    }

    fn kind_of(&self, id: NodeId) -> Option<u16> {
        walk::kind_of(self.snapshot, id)
    }

    fn children(&self, id: NodeId) -> Vec<NodeId> {
        let children = &self.node(id).children;
        let mut flat = Vec::with_capacity(children.len());
        for child in children {
            let node = self.node(*child);
            if node.kind == NodeKind::List {
                flat.extend_from_slice(&node.children);
            } else {
                flat.push(*child);
            }
        }
        flat
    }

    fn expression(&self, id: NodeId) -> Option<TypeId> {
        self.context
            .literal_type(id)
            .or_else(|| self.snapshot.node_types.get(&id).copied())
    }

    fn transfer(&mut self, source: Option<TypeId>, target: Option<TypeId>) {
        if let Some(target) = target {
            self.transfers.push(Transfer::Value { source, target });
        }
    }

    fn declared(&self, at: NodeId) -> Option<TypeId> {
        let snapshot = self.snapshot;
        let name = self.children(at).into_iter().find(|child| {
            matches!(
                self.kind_of(*child),
                Some(
                    syntax::IDENTIFIER
                        | syntax::OBJECT_BINDING_PATTERN
                        | syntax::ARRAY_BINDING_PATTERN
                )
            )
        });
        name.and_then(|name| snapshot.node_types.get(&name).copied())
            .or_else(|| snapshot.node_types.get(&at).copied())
    }

    fn result(&self, callable: NodeId) -> Option<TypeId> {
        if self.kind_of(callable) == Some(syntax::GET_ACCESSOR) {
            return self.snapshot.node_types.get(&callable).copied();
        }
        self.context.declared_result(callable)
    }

    fn site(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        match self.kind_of(at) {
            Some(
                kind @ (syntax::VARIABLE_DECLARATION
                | syntax::PROPERTY_DECLARATION
                | syntax::PARAMETER),
            ) => {
                let initializer = match kind {
                    syntax::PARAMETER => {
                        self.context.child_slots::<6>(at).and_then(|slots| slots[5])
                    }
                    syntax::PROPERTY_DECLARATION => {
                        self.context.child_slots::<5>(at).and_then(|slots| slots[4])
                    }
                    _ => self.context.child_slots::<4>(at).and_then(|slots| slots[3]),
                };
                if let Some(initializer) = initializer {
                    self.transfer(self.expression(initializer), self.declared(at));
                }
            }
            Some(syntax::IDENTIFIER) => self.identifier(at),
            Some(syntax::BINARY_EXPRESSION) => self.assignment(at),
            Some(syntax::CONDITIONAL_EXPRESSION) => {
                if let Some([_, _, one, _, other]) = self.context.child_slots::<5>(at) {
                    for value in one.into_iter().chain(other) {
                        self.transfer(self.expression(value), type_at(at));
                    }
                }
            }
            Some(syntax::RETURN_STATEMENT) => {
                if let Some(value) = self.children(at).first()
                    && let Some(callable) = self.context.enclosing_callable(at)
                {
                    self.transfer(self.expression(*value), self.result(callable));
                }
            }
            Some(syntax::ARROW_FUNCTION) => {
                if let Some(body) = self.children(at).last()
                    && self.kind_of(*body) != Some(syntax::BLOCK)
                {
                    self.transfer(self.expression(*body), self.result(at));
                }
            }
            _ if self.context.is_invocation(at) => self.call(at),
            Some(
                syntax::AS_EXPRESSION
                | syntax::TYPE_ASSERTION_EXPRESSION
                | syntax::SATISFIES_EXPRESSION
                | syntax::NON_NULL_EXPRESSION
                | syntax::PARENTHESIZED_EXPRESSION,
            ) => {
                if let Some(value) = self
                    .children(at)
                    .into_iter()
                    .find(|child| !syntax::is_type_node(self.kind_of(*child).unwrap_or(0)))
                {
                    self.transfer(self.expression(value), type_at(at));
                }
            }
            Some(syntax::OBJECT_LITERAL_EXPRESSION) => self.object_literal(at),
            Some(syntax::ARRAY_LITERAL_EXPRESSION) => self.array_literal(at),
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                self.transfer(self.context.stored_type(at), type_at(at));
            }
            Some(syntax::BINDING_ELEMENT) => self.binding(at),
            Some(syntax::FOR_OF_STATEMENT) => {
                if let Some([_, Some(binding), Some(iterable), _]) =
                    self.context.child_slots::<4>(at)
                {
                    let element = type_at(iterable).and_then(|ty| array_element(self.snapshot, ty));
                    let declarations =
                        if self.kind_of(binding) == Some(syntax::VARIABLE_DECLARATION_LIST) {
                            self.children(binding)
                        } else {
                            vec![binding]
                        };
                    for declaration in declarations {
                        self.transfer(
                            element,
                            self.declared(declaration).or_else(|| type_at(declaration)),
                        );
                    }
                }
            }
            _ => {}
        }
    }

    fn array_literal(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let element = snapshot
            .node_types
            .get(&at)
            .and_then(|&ty| array_element(self.snapshot, ty));
        for value in self.children(at) {
            self.transfer(self.expression(value), element);
            if let Some(target) = element
                && self.kind_of(value) == Some(syntax::SPREAD_ELEMENT)
                && let Some(&operand) = self.node(value).children.first()
                && let Some(source) = self.expression(operand)
            {
                self.container_spread(value, source, target);
            }
        }
    }

    fn identifier(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        if !self.context.names_a_member(at)
            && let Some(declaration) = self
                .node(at)
                .symbol
                .and_then(|symbol| snapshot.symbols.get(symbol.0 as usize))
                .and_then(|symbol| symbol.declarations.first())
                .copied()
            && matches!(
                self.kind_of(declaration),
                Some(syntax::VARIABLE_DECLARATION | syntax::PARAMETER | syntax::BINDING_ELEMENT)
            )
        {
            self.transfer(self.declared(declaration), type_at(at));
        }
    }

    fn assignment(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        if let [left, operator, right] = self.children(at).as_slice() {
            if matches!(
                self.kind_of(*operator),
                Some(
                    syntax::BAR_BAR_TOKEN
                        | syntax::AMPERSAND_AMPERSAND_TOKEN
                        | syntax::QUESTION_QUESTION_TOKEN
                )
            ) {
                self.transfer(self.expression(*left), type_at(at));
                self.transfer(self.expression(*right), type_at(at));
            }
            if self.kind_of(*operator) != Some(syntax::EQUALS_TOKEN) {
                return;
            }
            let wanted = self.context.stored_type(*left).or_else(|| type_at(*left));
            let source = self.expression(*right);
            self.transfer(source, wanted);
            if let Some(receiver) = self.context.indexed_receiver(*left)
                && let Some(target) =
                    type_at(receiver).and_then(|ty| array_element(self.snapshot, ty))
                && let Some(source) = source
            {
                self.container_transfer(at, source, target);
            }
        }
    }

    fn container_spread(&mut self, site: NodeId, source: TypeId, target: TypeId) {
        match &self.snapshot.types[source.0 as usize].kind {
            TypeKind::Array(element) => self.container_transfer(site, *element, target),
            TypeKind::Tuple(tuple) => {
                for &element in &tuple.elements {
                    self.container_transfer(site, element, target);
                }
            }
            _ => {}
        }
    }

    fn container_transfer(&mut self, site: NodeId, source: TypeId, target: TypeId) {
        self.transfers.push(Transfer::Payload {
            source,
            target,
            site,
        });
    }

    fn call(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        if let Some((receiver, contract)) = self.context.explicit_this(at) {
            self.transfer(self.expression(receiver), Some(contract));
        }
        if let Some(signature) = snapshot
            .call_targets
            .get(&at)
            .and_then(|target| snapshot.signatures.get(target.signature.0 as usize))
        {
            let mut first_spread = None;
            for (index, argument) in self.context.arguments_of(at).iter().enumerate() {
                let spread = self.kind_of(*argument) == Some(syntax::SPREAD_ELEMENT);
                if spread {
                    first_spread.get_or_insert(index);
                }
                let parameters: Vec<_> = if let Some(first) = first_spread {
                    // A spread can change every later argument position. Keep
                    // each possible receiving contract, including rest storage.
                    signature.parameters.iter().skip(first).collect()
                } else {
                    signature
                        .parameters
                        .get(index)
                        .or_else(|| {
                            signature
                                .parameters
                                .last()
                                .filter(|parameter| parameter.rest)
                        })
                        .into_iter()
                        .collect()
                };
                for parameter in parameters {
                    let target = if parameter.rest {
                        array_element(self.snapshot, parameter.ty).unwrap_or(parameter.ty)
                    } else {
                        parameter.ty
                    };
                    if spread {
                        if let Some(source) = self
                            .children(*argument)
                            .first()
                            .and_then(|source| self.expression(*source))
                        {
                            match &snapshot.types[source.0 as usize].kind {
                                TypeKind::Array(element) => {
                                    self.transfer(Some(*element), Some(target));
                                }
                                TypeKind::Tuple(elements) => {
                                    for element in &elements.elements {
                                        self.transfer(Some(*element), Some(target));
                                    }
                                }
                                _ => self.transfer(Some(source), Some(target)),
                            }
                        }
                    } else {
                        self.transfer(self.expression(*argument), Some(target));
                    }
                }
            }
            if let Some(this_type) = signature.this_type
                && let Some(receiver) = self.context.method_receiver(at)
            {
                self.transfer(self.expression(receiver), Some(this_type));
            }
            self.transfer(Some(signature.return_type), type_at(at));
        }
    }

    fn object_literal(&mut self, at: NodeId) {
        if let Some(owner) = self.context.literal_type(at) {
            for field in self.children(at) {
                if !matches!(
                    self.kind_of(field),
                    Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
                ) {
                    continue;
                }
                let children = self.children(field);
                let Some(name) = children
                    .first()
                    .and_then(|name| self.context.property_key(*name))
                else {
                    continue;
                };
                let Some(value) = children.last() else {
                    continue;
                };
                let wanted = self.context.property_type(owner, &name);
                self.transfer(self.expression(*value), wanted);
            }
        }
    }

    fn binding(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        if let Some(pattern) = self.node(at).parent {
            let owner = type_at(pattern);
            if let Some([_, property, name, initializer]) = self.context.child_slots::<4>(at) {
                let member = property
                    .or(name)
                    .and_then(|name| self.context.property_key(name));
                let stored = owner.and_then(|owner| {
                    member
                        .as_ref()
                        .and_then(|member| self.context.property_type(owner, member))
                        .or_else(|| array_element(self.snapshot, owner))
                });
                self.transfer(stored, self.declared(at));
                if let Some(initializer) = initializer {
                    self.transfer(self.expression(initializer), self.declared(at));
                }
            }
        }
    }
}

/// The element contract of a checked array.
#[must_use]
pub fn array_element(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<TypeId> {
    match &snapshot.types.get(ty.0 as usize)?.kind {
        TypeKind::Array(element) => Some(*element),
        _ => None,
    }
}
