//! Value transfers written at a checked syntax site.

mod checked;
mod occurrence;
mod projection;
mod property_index;

pub use occurrence::{Carrier, Place};
pub use projection::{Conversion, TransferSource, ValueTransfers};

use crate::{
    NodeData, NodeId, NodeKind, NodeRecord, PropertyKey, SemanticSnapshot, TypeId, TypeKind,
    syntax, walk,
};

/// Absence arms never carry suppliers. They are interned across unrelated
/// contracts, and a value of an actual absence arm cannot carry an identity.
#[must_use]
pub fn is_absence(kind: &TypeKind) -> bool {
    matches!(kind, TypeKind::Null | TypeKind::Undefined | TypeKind::Void)
}

/// Facts specific to the reader's view of a checked site. Layout planning
/// supplies its actual allocation owner and chosen call receiver.
pub trait TransferContext {
    fn snapshot(&self) -> &SemanticSnapshot;

    fn records_places(&self) -> bool {
        false
    }

    fn literal_type(&self, at: NodeId) -> Option<TypeId>;

    fn declared_result(&self, callable: NodeId) -> Option<TypeId>;

    fn authored_callee(&self, _call: NodeId, declaration: NodeId) -> Option<NodeId> {
        walk::child(self.snapshot(), declaration, "body").map(|_| declaration)
    }

    fn names_a_member(&self, at: NodeId) -> bool {
        let Some(parent) = self.snapshot().nodes[at.0 as usize].parent else {
            return false;
        };
        matches!(
            walk::kind_of(self.snapshot(), parent),
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::PROPERTY_ASSIGNMENT)
        ) && walk::child(self.snapshot(), parent, "name") == Some(at)
    }

    fn enclosing_callable(&self, id: NodeId) -> Option<NodeId> {
        let mut at = self.snapshot().nodes[id.0 as usize].parent;
        for _ in 0..64 {
            let here = at?;
            if matches!(
                walk::kind_of(self.snapshot(), here),
                Some(
                    syntax::FUNCTION_DECLARATION
                        | syntax::METHOD_DECLARATION
                        | syntax::ARROW_FUNCTION
                        | syntax::CONSTRUCTOR
                        | syntax::GET_ACCESSOR
                        | syntax::SET_ACCESSOR
                        | syntax::FUNCTION_EXPRESSION
                )
            ) {
                return Some(here);
            }
            at = self.snapshot().nodes[here.0 as usize].parent;
        }
        None
    }

    fn child_slots<const N: usize>(&self, id: NodeId) -> Option<[Option<NodeId>; N]> {
        let NodeData::Children { present, .. } = self.snapshot().nodes[id.0 as usize].data else {
            return None;
        };
        let mut children = flattened_children(self.snapshot(), id)
            .into_iter()
            .peekable();
        let mut slots = [None; N];
        for (bit, slot) in slots.iter_mut().enumerate() {
            if present & (1 << bit) == 0 {
                continue;
            }
            *slot = children.next();
            // The first slot can hold a flattened list of modifiers.
            if bit == 0
                && slot.is_some_and(|first| {
                    walk::kind_of(self.snapshot(), first).is_some_and(syntax::is_modifier)
                })
            {
                while children
                    .peek()
                    .and_then(|next| walk::kind_of(self.snapshot(), *next))
                    .is_some_and(syntax::is_modifier)
                {
                    children.next();
                }
            }
        }
        Some(slots)
    }

    fn is_invocation(&self, at: NodeId) -> bool;

    fn arguments_of(&self, at: NodeId) -> Vec<NodeId>;

    fn callable_delegate(&self, _at: NodeId) -> Option<NodeId> {
        None
    }

    fn property_key(&self, at: NodeId) -> Option<PropertyKey>;

    fn property_type(&self, receiver: TypeId, key: &PropertyKey) -> Option<TypeId>;

    fn stored_type(&self, at: NodeId) -> Option<TypeId>;

    fn stored_place(&self, _at: NodeId) -> Option<Place> {
        None
    }

    fn member_places(&self, _at: NodeId, _write: bool) -> Vec<(Place, TypeId)> {
        Vec::new()
    }

    fn has_unresolved_receiver(&self, _at: NodeId) -> bool {
        false
    }

    fn checked_missing_member(&self, _at: NodeId) -> bool {
        true
    }

    fn binding_declaration(&self, at: NodeId) -> Option<NodeId> {
        let snapshot = self.snapshot();
        let symbol = snapshot.nodes[at.0 as usize].symbol?;
        snapshot
            .symbols
            .get(symbol.0 as usize)?
            .declarations
            .first()
            .copied()
    }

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
        conversion: Conversion,
        from: Place,
        into: Place,
    },
    /// A container exposes an element type independently of its storage.
    Payload {
        source: TypeId,
        target: TypeId,
        site: NodeId,
        from: Place,
        into: Place,
    },
    /// The value supplied to an exception handler.
    Throw(NodeId, Option<TypeId>),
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
        walk.transfers.push(Transfer::Throw(value, source));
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
        flattened_children(self.snapshot, id)
    }

    fn expression(&self, id: NodeId) -> Option<TypeId> {
        self.context
            .literal_type(id)
            .or_else(|| self.snapshot.node_types.get(&id).copied())
    }

    fn transfer(
        &mut self,
        from: Place,
        source: Option<TypeId>,
        into: Place,
        target: Option<TypeId>,
    ) {
        self.convert(from, source, into, target, Conversion::Checked);
    }

    fn convert(
        &mut self,
        from: Place,
        source: Option<TypeId>,
        into: Place,
        target: Option<TypeId>,
        conversion: Conversion,
    ) {
        if let Some(target) = target {
            self.transfers.push(Transfer::Value {
                source,
                target,
                conversion,
                from,
                into,
            });
        }
    }

    fn supply(&mut self, value: NodeId, into: Place, target: Option<TypeId>) {
        self.transfer(
            Place::Expression(value),
            self.expression(value),
            into,
            target,
        );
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
                    // Checked suppliers use the authored default value.
                    // Layout compatibility retains its existing slot-three input.
                    syntax::PARAMETER if self.context.records_places() => {
                        self.context.child_slots::<6>(at).and_then(|slots| slots[5])
                    }
                    syntax::PROPERTY_DECLARATION => {
                        self.context.child_slots::<5>(at).and_then(|slots| slots[4])
                    }
                    _ => self.context.child_slots::<4>(at).and_then(|slots| slots[3]),
                };
                if let Some(initializer) = initializer {
                    self.supply(initializer, Place::Binding(at), self.declared(at));
                }
            }
            Some(syntax::IDENTIFIER) => self.identifier(at),
            Some(syntax::THIS_KEYWORD) if self.context.records_places() => {
                if let Some(owner) = self.receiver_owner(at) {
                    self.transfer(
                        Place::Receiver(owner),
                        type_at(at),
                        Place::Expression(at),
                        type_at(at),
                    );
                }
            }
            Some(syntax::BINARY_EXPRESSION) => self.assignment(at),
            Some(syntax::CONDITIONAL_EXPRESSION) => {
                if let Some([_, _, one, _, other]) = self.context.child_slots::<5>(at) {
                    for value in one.into_iter().chain(other) {
                        self.supply(value, Place::Expression(at), type_at(at));
                    }
                }
            }
            Some(syntax::RETURN_STATEMENT) => {
                if let Some(value) = self.children(at).first()
                    && let Some(callable) = self.context.enclosing_callable(at)
                {
                    self.supply(*value, Place::Result(callable), self.result(callable));
                }
            }
            Some(syntax::YIELD_EXPRESSION) => self.yielded_value(at),
            Some(syntax::ARROW_FUNCTION) => {
                if let Some(body) = self.children(at).last()
                    && self.kind_of(*body) != Some(syntax::BLOCK)
                {
                    self.supply(*body, Place::Result(at), self.result(at));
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
                    let conversion = match self.kind_of(at) {
                        Some(
                            syntax::AS_EXPRESSION
                            | syntax::TYPE_ASSERTION_EXPRESSION
                            | syntax::NON_NULL_EXPRESSION,
                        ) => Conversion::Asserted,
                        _ => Conversion::Checked,
                    };
                    self.convert(
                        Place::Expression(value),
                        self.expression(value),
                        Place::Expression(at),
                        type_at(at),
                        conversion,
                    );
                }
            }
            Some(syntax::OBJECT_LITERAL_EXPRESSION) => self.object_literal(at),
            Some(syntax::ARRAY_LITERAL_EXPRESSION) => self.array_literal(at),
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                self.member_read(at, type_at(at));
            }
            Some(syntax::BINDING_ELEMENT) => self.binding(at),
            Some(syntax::FOR_OF_STATEMENT) => self.for_of_binding(at),
            _ => {}
        }
    }

    fn yielded_value(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        if !self.context.records_places() || walk::child(snapshot, at, "asteriskToken").is_some() {
            return;
        }
        if let Some(value) = walk::child(snapshot, at, "expression")
            && let Some(callable) = self.context.enclosing_callable(at)
        {
            let element = self
                .result(callable)
                .and_then(|result| {
                    snapshot
                        .type_arguments
                        .get(&result)
                        .and_then(|arguments| arguments.first().copied())
                })
                .or_else(|| self.expression(value));
            if let Some(target) = element
                && let Some(source) = self.expression(value)
            {
                // The layout relation uses the old raw walk. A yielded
                // value belongs to the iterator's occurrence only.
                self.container_transfer(
                    at,
                    Place::Expression(value),
                    source,
                    Place::IteratorElement(callable),
                    target,
                );
            }
        }
    }

    fn member_read(&mut self, at: NodeId, target: Option<TypeId>) {
        let members = self.context.member_places(at, false);
        if members.is_empty() {
            let stored = self.context.stored_type(at);
            let checked_union = target.is_some_and(|ty| {
                matches!(self.snapshot.types[ty.0 as usize].kind, TypeKind::Union(_))
            });
            let conversion = if self.context.has_unresolved_receiver(at)
                || (checked_union && stored.is_none() && !self.context.checked_missing_member(at))
            {
                Conversion::Asserted
            } else {
                Conversion::Narrowed
            };
            self.convert(
                self.context
                    .stored_place(at)
                    .unwrap_or(Place::Expression(at)),
                stored,
                Place::Expression(at),
                target,
                conversion,
            );
        } else {
            for (place, ty) in members {
                self.convert(
                    place,
                    Some(ty),
                    Place::Expression(at),
                    target,
                    Conversion::Narrowed,
                );
            }
        }
    }

    fn receiver_owner(&self, mut at: NodeId) -> Option<NodeId> {
        loop {
            at = self.context.enclosing_callable(at)?;
            if self.kind_of(at) != Some(syntax::ARROW_FUNCTION) {
                return Some(at);
            }
        }
    }

    fn for_of_binding(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        if let Some([_, Some(binding), Some(iterable), _]) = self.context.child_slots::<4>(at) {
            let element = type_at(iterable).and_then(|ty| array_element(self.snapshot, ty));
            let declarations = if self.kind_of(binding) == Some(syntax::VARIABLE_DECLARATION_LIST) {
                self.children(binding)
            } else {
                vec![binding]
            };
            for declaration in declarations {
                let into = if self.kind_of(declaration) == Some(syntax::VARIABLE_DECLARATION) {
                    Place::Binding(declaration)
                } else {
                    self.context
                        .stored_place(declaration)
                        .unwrap_or(Place::Expression(declaration))
                };
                self.transfer(
                    Place::IteratorElement(iterable),
                    element,
                    into,
                    self.declared(declaration).or_else(|| type_at(declaration)),
                );
            }
        }
    }

    fn array_literal(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let element = snapshot
            .node_types
            .get(&at)
            .and_then(|&ty| array_element(self.snapshot, ty));
        for value in self.children(at) {
            if let Some(target) = element
                && self.kind_of(value) == Some(syntax::SPREAD_ELEMENT)
                && let Some(&operand) = self.node(value).children.first()
                && let Some(source) = self.expression(operand)
            {
                self.container_spread(value, operand, source, Place::Element(at), target);
                if self.context.records_places() {
                    continue;
                }
            }
            self.supply(value, Place::Element(at), element);
        }
    }

    fn identifier(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        if !self.context.names_a_member(at)
            && let Some(declaration) = self.context.binding_declaration(at)
        {
            let source = match self.kind_of(declaration) {
                Some(
                    syntax::VARIABLE_DECLARATION | syntax::PARAMETER | syntax::BINDING_ELEMENT,
                ) => self.declared(declaration),
                Some(syntax::FUNCTION_DECLARATION) if self.context.records_places() => {
                    type_at(declaration).or_else(|| type_at(at))
                }
                _ => return,
            };
            self.convert(
                Place::Binding(declaration),
                source,
                Place::Expression(at),
                type_at(at),
                Conversion::Narrowed,
            );
        } else if self.context.records_places()
            && self.node(at).parent.is_some_and(|parent| {
                self.kind_of(parent) == Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
            })
        {
            self.convert(
                Place::Expression(at),
                None,
                Place::Expression(at),
                type_at(at),
                Conversion::Asserted,
            );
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
                self.supply(*left, Place::Expression(at), type_at(at));
                self.supply(*right, Place::Expression(at), type_at(at));
            }
            if self.kind_of(*operator) != Some(syntax::EQUALS_TOKEN) {
                return;
            }
            let wanted = self.context.stored_type(*left).or_else(|| type_at(*left));
            let source = self.expression(*right);
            let members = self.context.member_places(*left, true);
            if members.is_empty() {
                let into = self
                    .context
                    .stored_place(*left)
                    .unwrap_or(Place::Expression(*left));
                self.transfer(Place::Expression(*right), source, into, wanted);
            } else {
                for (into, ty) in members {
                    self.transfer(Place::Expression(*right), source, into, Some(ty));
                }
            }
            if let Some(receiver) = self.context.indexed_receiver(*left)
                && let Some(target) =
                    type_at(receiver).and_then(|ty| array_element(self.snapshot, ty))
                && let Some(source) = source
            {
                self.container_transfer(
                    at,
                    Place::Expression(*right),
                    source,
                    Place::Element(receiver),
                    target,
                );
            }
        }
    }

    fn container_spread(
        &mut self,
        site: NodeId,
        operand: NodeId,
        source: TypeId,
        into: Place,
        target: TypeId,
    ) {
        let from = Place::Element(operand);
        match &self.snapshot.types[source.0 as usize].kind {
            TypeKind::Array(element) => self.container_transfer(site, from, *element, into, target),
            TypeKind::Tuple(tuple) => {
                for &element in &tuple.elements {
                    self.container_transfer(site, from, element, into, target);
                }
            }
            _ => {}
        }
    }

    fn container_transfer(
        &mut self,
        site: NodeId,
        from: Place,
        source: TypeId,
        into: Place,
        target: TypeId,
    ) {
        self.transfers.push(Transfer::Payload {
            source,
            target,
            site,
            from,
            into,
        });
    }

    fn call(&mut self, at: NodeId) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        let arguments = self.context.arguments_of(at);
        if let Some((receiver, contract)) = self.context.explicit_this(at) {
            self.supply(receiver, Place::Receiver(at), Some(contract));
        }
        if let Some(target) = snapshot.call_targets.get(&at)
            && let Some(signature) = snapshot.signatures.get(target.signature.0 as usize)
        {
            let authored = target
                .callee
                .and_then(|callee| self.context.authored_callee(at, callee));
            let declarations = authored
                .filter(|_| self.context.records_places())
                .and_then(|callee| walk::child(snapshot, callee, "parameters"))
                .map_or_else(Vec::new, |parameters| self.children(parameters));
            let declarations: Vec<_> = declarations
                .into_iter()
                .filter(|&parameter| {
                    self.kind_of(parameter) == Some(syntax::PARAMETER)
                        && walk::child(snapshot, parameter, "name")
                            .and_then(|name| walk::text_of(snapshot, name))
                            != Some("this")
                })
                .collect();
            self.call_arguments(at, &arguments, &signature.parameters, &declarations);
            if let Some(this_type) = signature.this_type
                && let Some(receiver) = self.context.method_receiver(at)
            {
                self.supply(
                    receiver,
                    Place::Receiver(authored.unwrap_or(at)),
                    Some(this_type),
                );
            }
            if self.context.records_places()
                && let Some(callee) = authored
                && let Some(receiver) = self.context.method_receiver(at)
            {
                self.supply(receiver, Place::Receiver(callee), type_at(receiver));
            }
            let result = if self.context.callable_delegate(at).is_some() {
                Place::UnresolvedResult(at)
            } else if let Some(callee) = authored {
                Place::Result(callee)
            } else if target
                .callee
                .is_some_and(|callee| self.node(callee).flags & syntax::NODE_FLAGS_AMBIENT != 0)
                || target.declaration.is_some_and(|declaration| {
                    snapshot
                        .declaration_sources
                        .get(declaration.source.0 as usize)
                        .is_some_and(|source| {
                            crate::Library::of_path(source.path.as_str()).is_some()
                        })
                })
                || signature.is_construct
            {
                Place::Result(at)
            } else {
                Place::UnresolvedResult(at)
            };
            self.transfer(
                result,
                Some(if self.context.records_places() {
                    authored
                        .and_then(|callee| self.result(callee))
                        .unwrap_or(signature.return_type)
                } else {
                    signature.return_type
                }),
                Place::Expression(at),
                type_at(at),
            );
            if self.context.records_places()
                && target.declaration.is_some_and(|declaration| {
                    snapshot
                        .declaration_sources
                        .get(declaration.source.0 as usize)
                        .is_some_and(|source| {
                            crate::Library::of_path(source.path.as_str())
                                == Some(crate::Library::Es)
                        })
                })
            {
                self.storage_call(at, &arguments);
            }
        }
    }

    fn call_arguments(
        &mut self,
        at: NodeId,
        arguments: &[NodeId],
        parameters: &[crate::ParameterRecord],
        declarations: &[NodeId],
    ) {
        let snapshot = self.snapshot;
        let mut first_spread = None;
        for (index, argument) in arguments.iter().enumerate() {
            let spread = self.kind_of(*argument) == Some(syntax::SPREAD_ELEMENT);
            if spread {
                first_spread.get_or_insert(index);
            }
            let receiving: Vec<_> = if let Some(first) = first_spread {
                // A spread can change every later argument position. Keep
                // each possible receiving contract, including rest storage.
                parameters.iter().enumerate().skip(first).collect()
            } else {
                parameters
                    .get(index)
                    .map(|parameter| (index, parameter))
                    .or_else(|| {
                        parameters
                            .iter()
                            .enumerate()
                            .next_back()
                            .filter(|(_, parameter)| parameter.rest)
                    })
                    .into_iter()
                    .collect()
            };
            for (ordinal, parameter) in receiving {
                let into = declarations.get(ordinal).map_or(
                    Place::Argument(at, ordinal),
                    |&declaration| {
                        if parameter.rest {
                            Place::Element(declaration)
                        } else {
                            Place::Binding(declaration)
                        }
                    },
                );
                let contract = declarations
                    .get(ordinal)
                    .and_then(|&declaration| self.declared(declaration))
                    .unwrap_or(parameter.ty);
                let target = if parameter.rest {
                    array_element(self.snapshot, contract).unwrap_or(contract)
                } else {
                    contract
                };
                if spread {
                    if let Some(&operand) = self.children(*argument).first()
                        && let Some(source) = self.expression(operand)
                    {
                        let from = Place::Element(operand);
                        match &snapshot.types[source.0 as usize].kind {
                            TypeKind::Array(element) => {
                                self.transfer(from, Some(*element), into, Some(target));
                            }
                            TypeKind::Tuple(elements) => {
                                for element in &elements.elements {
                                    self.transfer(from, Some(*element), into, Some(target));
                                }
                            }
                            _ => self.supply(operand, into, Some(target)),
                        }
                    }
                } else {
                    self.supply(*argument, into, Some(target));
                }
            }
        }
    }

    fn storage_call(&mut self, at: NodeId, arguments: &[NodeId]) {
        let snapshot = self.snapshot;
        let type_at = |at: NodeId| snapshot.node_types.get(&at).copied();
        if self.kind_of(at) == Some(syntax::NEW_EXPRESSION) {
            if let Some(ty) = type_at(at)
                && matches!(table_kind(snapshot, ty), Some("Map" | "Set"))
                && let [contents] = arguments
                && let Some(element) = type_at(*contents).and_then(|ty| array_element(snapshot, ty))
            {
                for (ordinal, &payload) in payloads(snapshot, ty).iter().enumerate() {
                    self.container_transfer(
                        at,
                        Place::Element(*contents),
                        element,
                        payload_place(snapshot, ty, at, ordinal),
                        payload,
                    );
                }
            }
            return;
        }
        let Some(receiver) = self.context.method_receiver(at) else {
            return;
        };
        let Some(ty) = type_at(receiver) else { return };
        let Some(name) = walk::child(snapshot, at, "expression")
            .and_then(|callee| walk::child(snapshot, callee, "name"))
            .and_then(|name| walk::text_of(snapshot, name))
        else {
            return;
        };
        if let Some(element) = array_element(snapshot, ty) {
            let values = match name {
                "push" | "unshift" => arguments,
                "fill" => arguments.get(..1).unwrap_or_default(),
                "splice" => arguments.get(2..).unwrap_or_default(),
                _ => &[],
            };
            for &value in values {
                if self.kind_of(value) == Some(syntax::SPREAD_ELEMENT)
                    && let Some(&operand) = self.node(value).children.first()
                    && let Some(source) = type_at(operand)
                {
                    self.container_spread(at, operand, source, Place::Element(receiver), element);
                } else {
                    self.supply(value, Place::Element(receiver), Some(element));
                }
            }
        } else if let Some(table) = table_kind(snapshot, ty) {
            let payloads = payloads(snapshot, ty);
            if matches!((table, name), ("Map", "set") | ("Set", "add")) {
                for (ordinal, (&value, &payload)) in arguments.iter().zip(payloads).enumerate() {
                    self.supply(
                        value,
                        payload_place(snapshot, ty, receiver, ordinal),
                        Some(payload),
                    );
                }
            } else if matches!(table, "Map" | "ReadonlyMap") && name == "get" {
                if let Some(&value) = payloads.get(1) {
                    self.transfer(
                        Place::Element(receiver),
                        Some(value),
                        Place::Expression(at),
                        type_at(at),
                    );
                }
            } else if let Some(view) = checked_table_view(snapshot, at) {
                let result = type_at(at).map_or(&[][..], |ty| self::payloads(snapshot, ty));
                for (ordinal, &source) in payloads.iter().enumerate() {
                    if (view == TableView::Keys && ordinal != 0)
                        || (view == TableView::Values && ordinal + 1 != payloads.len())
                    {
                        continue;
                    }
                    for &target in result {
                        self.container_transfer(
                            at,
                            payload_place(snapshot, ty, receiver, ordinal),
                            source,
                            Place::Element(at),
                            target,
                        );
                    }
                }
            }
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
                self.supply(*value, Place::Binding(field), wanted);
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
                let from = self
                    .context
                    .stored_place(at)
                    .unwrap_or(Place::Element(pattern));
                self.transfer(from, stored, Place::Binding(at), self.declared(at));
                if let Some(initializer) = initializer {
                    self.supply(initializer, Place::Binding(at), self.declared(at));
                }
            }
        }
    }
}

fn flattened_children(snapshot: &SemanticSnapshot, id: NodeId) -> Vec<NodeId> {
    let children = &snapshot.nodes[id.0 as usize].children;
    let mut flat = Vec::with_capacity(children.len());
    for child in children {
        let node = &snapshot.nodes[child.0 as usize];
        if node.kind == NodeKind::List {
            flat.extend_from_slice(&node.children);
        } else {
            flat.push(*child);
        }
    }
    flat
}

/// The element contract of a checked array.
#[must_use]
pub fn array_element(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<TypeId> {
    match &snapshot.types.get(ty.0 as usize)?.kind {
        TypeKind::Array(element) => Some(*element),
        _ => None,
    }
}

/// Own ES `call` and `apply` declarations do not add a host boundary. This
/// checks the declaration owner independently of the IR receiver selector.
#[must_use]
pub fn standard_callable_wrapper(snapshot: &SemanticSnapshot, at: NodeId) -> Option<NodeId> {
    let member = standard_es_member(snapshot, at)?;
    (matches!(member.name, "call" | "apply")
        && matches!(member.owner, "CallableFunction" | "NewableFunction"))
    .then_some(member.receiver)
}

struct StandardMember<'a> {
    receiver: NodeId,
    symbol: crate::SymbolId,
    owner: &'a str,
    name: &'a str,
    declaration_matches: bool,
}

fn standard_es_member(snapshot: &SemanticSnapshot, at: NodeId) -> Option<StandardMember<'_>> {
    let target = snapshot.call_targets.get(&at)?.declaration?;
    let source = snapshot.declaration_sources.get(target.source.0 as usize)?;
    if crate::Library::of_path(source.path.as_str()) != Some(crate::Library::Es) {
        return None;
    }
    let access = walk::through_value_wrappers(snapshot, walk::child(snapshot, at, "expression")?)?;
    let name = walk::child(snapshot, access, "name")?;
    let symbol = snapshot.nodes[name.0 as usize]
        .symbol
        .or(snapshot.nodes[access.0 as usize].symbol)?;
    let record = &snapshot.symbols[symbol.0 as usize];
    let owner = &snapshot.symbols[record.owner?.0 as usize];
    if owner.library.as_ref() != Some(&crate::Library::Es) {
        return None;
    }
    Some(StandardMember {
        receiver: walk::child(snapshot, access, "expression")?,
        symbol,
        owner: owner.name.public_name()?,
        name: record.name.public_name()?,
        declaration_matches: record.declaration_sites.contains(&target),
    })
}

fn table_kind(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<&str> {
    snapshot.provided_name(ty).filter(|name| {
        matches!(
            *name,
            "Map" | "ReadonlyMap" | "Set" | "ReadonlySet" | "MapIterator" | "SetIterator"
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableView {
    Keys,
    Values,
    Entries,
}

/// A checked view of provided table storage. A same-named authored member
/// does not have the selected ES declaration, even on a table subclass.
#[must_use]
pub fn checked_table_view(snapshot: &SemanticSnapshot, at: NodeId) -> Option<TableView> {
    let member = standard_es_member(snapshot, at)?;
    let receiver = table_kind(snapshot, *snapshot.node_types.get(&member.receiver)?)?;
    let same_table = matches!(
        (receiver, member.owner),
        ("Map" | "ReadonlyMap", "Map" | "ReadonlyMap")
            | ("Set" | "ReadonlySet", "Set" | "ReadonlySet")
    );
    if !same_table || !member.declaration_matches {
        return None;
    }
    Some(match member.name {
        "keys" => TableView::Keys,
        "values" => TableView::Values,
        "entries" => TableView::Entries,
        _ => return None,
    })
}

fn payloads(snapshot: &SemanticSnapshot, ty: TypeId) -> &[TypeId] {
    match &snapshot.types[ty.0 as usize].kind {
        TypeKind::Array(element) => std::slice::from_ref(element),
        TypeKind::Tuple(tuple) => &tuple.elements,
        _ if table_kind(snapshot, ty).is_some() => {
            snapshot.type_arguments.get(&ty).map_or(&[], Vec::as_slice)
        }
        _ => &[],
    }
}

/// A map's keys and values have independent storage even when they have the
/// same checked type. An iterator's exposed payload has just one contract.
#[must_use]
pub fn payload_place(snapshot: &SemanticSnapshot, ty: TypeId, at: NodeId, ordinal: usize) -> Place {
    if ordinal == 0 && matches!(table_kind(snapshot, ty), Some("Map" | "ReadonlyMap")) {
        Place::Key(at)
    } else {
        Place::Element(at)
    }
}

/// Project the authored transfers reached by the snapshot's checked program.
/// The checker callback has exactly the lifetime of this collection.
pub fn checked(
    snapshot: &SemanticSnapshot,
    reached: &crate::reachability::Reachability,
    shorthand: impl Fn(NodeId) -> Option<NodeId>,
    assignable: impl FnMut(TypeId, TypeId) -> Option<bool>,
) -> ValueTransfers {
    let properties = property_index::PropertyIndex::new(snapshot);
    let context = checked::CheckedSite::new(snapshot, &properties, &shorthand);
    let mut projection = projection::Projection::new(snapshot, &properties, assignable);
    let mut transfers = Vec::new();
    for (index, node) in (0..=u32::MAX).zip(&snapshot.nodes) {
        let at = NodeId(index);
        if !reached.contains(at) || node.flags & syntax::NODE_FLAGS_AMBIENT != 0 {
            continue;
        }
        at_site(snapshot, &context, at, &mut transfers);
        for transfer in transfers.drain(..) {
            match transfer {
                Transfer::Value {
                    source,
                    target,
                    conversion,
                    from,
                    into,
                } => {
                    let source = source
                        .or_else(|| inferred_iterator_element(snapshot, at, from, into, target));
                    projection.transfer(
                        from,
                        source,
                        Carrier {
                            place: into,
                            ty: target,
                        },
                        at,
                        conversion,
                    );
                }
                Transfer::Payload {
                    source,
                    target,
                    site,
                    from,
                    into,
                } => {
                    projection.transfer(
                        from,
                        Some(source),
                        Carrier {
                            place: into,
                            ty: target,
                        },
                        site,
                        Conversion::Checked,
                    );
                }
                Transfer::Throw(value, source) => projection.throw(value, source, at),
            }
        }
    }
    let transfers = projection.finish();
    #[cfg(debug_assertions)]
    {
        let valid = transfers.validate(snapshot);
        debug_assert!(valid.is_ok(), "{valid:?}");
    }
    transfers
}

fn inferred_iterator_element(
    snapshot: &SemanticSnapshot,
    site: NodeId,
    from: Place,
    into: Place,
    target: TypeId,
) -> Option<TypeId> {
    let (Place::IteratorElement(iterable), Place::Binding(binding)) = (from, into) else {
        return None;
    };
    // Without an annotation the checker infers this simple binding from the
    // iterator's yielded value. An assignment or pattern needs its own proof.
    (walk::kind_of(snapshot, binding) == Some(syntax::VARIABLE_DECLARATION)
        && walk::child(snapshot, site, "initializer").is_some_and(|initializer| {
            walk::kind_of(snapshot, initializer) == Some(syntax::VARIABLE_DECLARATION_LIST)
        })
        && walk::child(snapshot, binding, "type").is_none()
        && walk::child(snapshot, binding, "name")
            .is_some_and(|name| walk::kind_of(snapshot, name) == Some(syntax::IDENTIFIER))
        && snapshot.node_types.contains_key(&iterable))
    .then_some(target)
}

/// Append matching container, field and callable payload contracts.
pub fn nested_contracts(
    snapshot: &SemanticSnapshot,
    source: TypeId,
    target: TypeId,
    pending: &mut Vec<(TypeId, TypeId)>,
) {
    match (
        &snapshot.types[source.0 as usize].kind,
        &snapshot.types[target.0 as usize].kind,
    ) {
        (TypeKind::Array(one), TypeKind::Array(other)) => {
            pending.push((*one, *other));
        }
        (TypeKind::Tuple(one), TypeKind::Tuple(other)) => {
            pending.extend(
                one.elements
                    .iter()
                    .copied()
                    .zip(other.elements.iter().copied()),
            );
        }
        (TypeKind::Tuple(items), TypeKind::Array(element)) => {
            pending.extend(items.elements.iter().map(|item| (*item, *element)));
        }
        (TypeKind::Array(element), TypeKind::Tuple(items)) => {
            pending.extend(items.elements.iter().map(|item| (*element, *item)));
        }
        (TypeKind::Object { properties: one }, TypeKind::Object { properties: other }) => {
            for wanted in other {
                if let Some(found) = one.iter().find(|found| found.name == wanted.name) {
                    pending.push((found.ty, wanted.ty));
                }
            }
        }
        (TypeKind::Function(one), TypeKind::Function(other)) => {
            let one = &snapshot.signatures[one.0 as usize];
            let other = &snapshot.signatures[other.0 as usize];
            pending.push((one.return_type, other.return_type));
            if let (Some(contract), Some(implementation)) = (other.this_type, one.this_type) {
                pending.push((contract, implementation));
            }
            pending.extend(
                one.parameters
                    .iter()
                    .zip(&other.parameters)
                    .map(|(implementation, contract)| (contract.ty, implementation.ty)),
            );
        }
        _ => {}
    }
}
