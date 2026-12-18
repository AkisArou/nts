//! The snapshot view used to collect checked value transfers at capture time.

use std::cell::{OnceCell, RefCell};

use rustc_hash::{FxHashMap, FxHashSet};

use super::{Place, TransferContext, array_element, property_index::PropertyIndex};
use crate::{
    DeclarationModifiers, LiteralValue, NodeId, NodeRecord, PropertyKey, PropertyRecord,
    SemanticSnapshot, SymbolId, TypeId, TypeKind, VariableKind,
    implementations::ImplementationIndex, syntax, walk,
};

type Families = FxHashMap<(TypeId, PropertyKey, bool), Vec<(Place, TypeId)>>;

#[derive(Debug, Default)]
struct MethodWrites {
    named: FxHashSet<SymbolId>,
    computed: FxHashMap<NodeId, FxHashSet<Option<PropertyKey>>>,
}

pub(super) struct CheckedSite<'a> {
    snapshot: &'a SemanticSnapshot,
    properties: &'a PropertyIndex<'a>,
    shorthand: &'a dyn Fn(NodeId) -> Option<NodeId>,
    subclasses: FxHashMap<crate::SymbolId, Vec<TypeId>>,
    families: RefCell<Families>,
    implementations: OnceCell<ImplementationIndex>,
    method_writes: OnceCell<MethodWrites>,
}

impl<'a> CheckedSite<'a> {
    pub(super) fn new(
        snapshot: &'a SemanticSnapshot,
        properties: &'a PropertyIndex<'a>,
        shorthand: &'a dyn Fn(NodeId) -> Option<NodeId>,
    ) -> Self {
        let mut subclasses: FxHashMap<_, Vec<_>> = FxHashMap::default();
        for (&child, bases) in &snapshot.base_types {
            if !snapshot.types[child.0 as usize]
                .symbol
                .is_some_and(|symbol| {
                    snapshot.symbols[symbol.0 as usize]
                        .flags
                        .contains(crate::SymbolFlags::CLASS)
                })
            {
                continue;
            }
            for parent in bases {
                if let Some(symbol) = snapshot.types[parent.0 as usize].symbol {
                    subclasses.entry(symbol).or_default().push(child);
                }
            }
        }
        for children in subclasses.values_mut() {
            children.sort_unstable();
            children.dedup();
        }
        Self {
            snapshot,
            properties,
            shorthand,
            subclasses,
            families: RefCell::default(),
            implementations: OnceCell::new(),
            method_writes: OnceCell::new(),
        }
    }

    fn node(&self, id: NodeId) -> &NodeRecord {
        &self.snapshot.nodes[id.0 as usize]
    }

    fn kind_of(&self, id: NodeId) -> Option<u16> {
        walk::kind_of(self.snapshot, id)
    }

    fn children(&self, id: NodeId) -> Vec<NodeId> {
        walk::children(self.snapshot, id)
    }

    fn type_at(&self, id: NodeId) -> Option<TypeId> {
        self.snapshot.node_types.get(&id).copied()
    }

    fn class_binding(&self, value: NodeId) -> Option<NodeId> {
        let mut source = value;
        let mut seen = FxHashSet::default();
        loop {
            let value = walk::through_value_wrappers(self.snapshot, source)?;
            if matches!(self.kind_of(value), Some(syntax::CLASS_EXPRESSION)) {
                return Some(value);
            }
            let declaration = self.binding_declaration(value)?;
            if !seen.insert(declaration) {
                return None;
            }
            match self.kind_of(declaration)? {
                syntax::CLASS_DECLARATION => return Some(declaration),
                syntax::VARIABLE_DECLARATION => {
                    let list = walk::parent(self.snapshot, declaration)?;
                    if self.kind_of(list) != Some(syntax::VARIABLE_DECLARATION_LIST)
                        || VariableKind::from_flags(self.node(list).flags) != VariableKind::Const
                    {
                        return None;
                    }
                    source = walk::child(self.snapshot, declaration, "initializer")?;
                }
                _ => return None,
            }
        }
    }

    fn method_writes(&self) -> &MethodWrites {
        self.method_writes.get_or_init(|| {
            let snapshot = self.snapshot;
            let mut writes = MethodWrites::default();
            for node in &snapshot.nodes {
                let target = match (node.kind, node.children.as_slice()) {
                    (crate::NodeKind::Syntax(syntax::BINARY_EXPRESSION), [left, operator, _])
                        if matches!(
                            self.kind_of(*operator),
                            Some(syntax::EQUALS_TOKEN..=syntax::CARET_EQUALS_TOKEN)
                        ) =>
                    {
                        *left
                    }
                    (crate::NodeKind::Syntax(syntax::DELETE_EXPRESSION), [target]) => *target,
                    _ => continue,
                };
                let Some(target) = walk::through_value_wrappers(snapshot, target) else {
                    continue;
                };
                let Some((receiver, key, indexed)) = self.member(target) else {
                    continue;
                };
                writes
                    .named
                    .extend(self.node(target).symbol.or(self.node(key).symbol));
                if indexed && let Some(class) = self.class_binding(receiver) {
                    writes
                        .computed
                        .entry(class)
                        .or_default()
                        .insert(self.constant_key(key));
                }
            }
            writes
        })
    }

    fn has_stable_static_member(&self, class: NodeId, declaration: NodeId) -> bool {
        let Some(name) = walk::child(self.snapshot, declaration, "name") else {
            return false;
        };
        let Some(symbol) = self.node(name).symbol else {
            return false;
        };
        let writes = self.method_writes();
        let key = self.property_key(name);
        !writes.named.contains(&symbol)
            && writes
                .computed
                .get(&class)
                .is_none_or(|keys| !keys.contains(&None) && !keys.contains(&key))
    }

    fn member(&self, access: NodeId) -> Option<(NodeId, NodeId, bool)> {
        let indexed = match self.kind_of(access)? {
            syntax::PROPERTY_ACCESS_EXPRESSION => false,
            syntax::ELEMENT_ACCESS_EXPRESSION => true,
            _ => return None,
        };
        match self.node(access).children.as_slice() {
            [receiver, key] => Some((*receiver, *key, indexed)),
            [receiver, dot, key] if self.kind_of(*dot) == Some(syntax::QUESTION_DOT_TOKEN) => {
                Some((*receiver, *key, indexed))
            }
            _ => None,
        }
    }

    fn symbol_key(&self, id: NodeId) -> Option<PropertyKey> {
        let symbol = self.node(id).symbol?;
        self.snapshot
            .symbols
            .get(symbol.0 as usize)
            .map(|symbol| symbol.name.clone())
    }

    fn constant_key(&self, id: NodeId) -> Option<PropertyKey> {
        let ty = self.type_at(id)?;
        match &self.snapshot.types.get(ty.0 as usize)?.kind {
            TypeKind::UniqueSymbol => Some(PropertyKey::Symbol(ty)),
            TypeKind::Literal(LiteralValue::String(text)) => {
                Some(PropertyKey::Name(text.as_utf8()?.to_owned()))
            }
            _ => None,
        }
    }

    fn property(&self, receiver: TypeId, key: &PropertyKey) -> Option<&PropertyRecord> {
        let mut pending = vec![receiver];
        let mut seen = FxHashSet::default();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            match &self.snapshot.types.get(ty.0 as usize)?.kind {
                TypeKind::Object { .. } => {
                    if let Some(property) = self.properties.named(ty, key) {
                        return Some(property);
                    }
                    pending.extend(
                        self.snapshot
                            .base_types
                            .get(&ty)
                            .into_iter()
                            .flatten()
                            .rev(),
                    );
                }
                TypeKind::Intersection(items) => pending.extend(items.iter().rev()),
                TypeKind::TypeParameter {
                    constraint: Some(bound),
                    ..
                } => pending.push(*bound),
                _ => (),
            }
        }
        None
    }

    fn property_place(
        &self,
        declaration: NodeId,
        ty: TypeId,
        write: bool,
    ) -> Option<(Place, TypeId)> {
        if !matches!(
            self.kind_of(declaration),
            Some(syntax::GET_ACCESSOR | syntax::SET_ACCESSOR)
        ) {
            return Some((Place::Binding(declaration), ty));
        }
        let wanted = if write {
            syntax::SET_ACCESSOR
        } else {
            syntax::GET_ACCESSOR
        };
        let accessor = if self.kind_of(declaration) == Some(wanted) {
            declaration
        } else {
            let name = walk::child(self.snapshot, declaration, "name")?;
            let symbol = self.node(name).symbol?;
            self.snapshot.symbols[symbol.0 as usize]
                .declarations
                .iter()
                .copied()
                .find(|&at| self.kind_of(at) == Some(wanted))?
        };
        if write {
            let parameters = walk::child(self.snapshot, accessor, "parameters")?;
            let parameter = *self.node(parameters).children.first()?;
            let ty = self.type_at(parameter).unwrap_or(ty);
            Some((Place::Binding(parameter), ty))
        } else {
            Some((
                Place::Result(accessor),
                self.type_at(accessor).unwrap_or(ty),
            ))
        }
    }

    fn override_family(
        &self,
        bound: TypeId,
        key: &PropertyKey,
        write: bool,
    ) -> Vec<(Place, TypeId)> {
        let cache_key = (bound, key.clone(), write);
        if let Some(known) = self.families.borrow().get(&cache_key) {
            return known.clone();
        }
        let mut pending = vec![bound];
        let mut bases = vec![bound];
        let mut ancestors = FxHashSet::default();
        while let Some(ty) = bases.pop() {
            if ancestors.insert(ty) {
                bases.extend(
                    self.snapshot
                        .base_types
                        .get(&ty)
                        .into_iter()
                        .flatten()
                        .copied(),
                );
                if self.property(ty, key).is_some() {
                    pending.push(ty);
                }
            }
        }
        let mut seen = FxHashSet::default();
        let mut places = Vec::new();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            let shape = &self.snapshot.types[ty.0 as usize];
            let property = match &shape.kind {
                TypeKind::Object { properties } => properties
                    .iter()
                    .find(|field| field.own && &field.name == key),
                _ => None,
            };
            if let Some(property) = property
                && let Some(place) = property
                    .declaration
                    .and_then(|decl| self.property_place(decl, property.ty, write))
            {
                places.push(place);
            }
            if let Some(symbol) = shape.symbol {
                pending.extend(self.subclasses.get(&symbol).into_iter().flatten().rev());
            }
        }
        places.sort_unstable();
        places.dedup();
        self.families.borrow_mut().insert(cache_key, places.clone());
        places
    }
}

impl TransferContext for CheckedSite<'_> {
    fn snapshot(&self) -> &SemanticSnapshot {
        self.snapshot
    }

    fn records_places(&self) -> bool {
        true
    }

    fn literal_type(&self, at: NodeId) -> Option<TypeId> {
        (self.kind_of(at) == Some(syntax::OBJECT_LITERAL_EXPRESSION))
            .then(|| self.type_at(at))
            .flatten()
    }

    fn declared_result(&self, callable: NodeId) -> Option<TypeId> {
        let signature = self
            .snapshot
            .declared_signatures
            .get(&callable)
            .copied()
            .or_else(|| {
                let ty = self.type_at(callable)?;
                match self.snapshot.types.get(ty.0 as usize)?.kind {
                    TypeKind::Function(signature) => Some(signature),
                    _ => None,
                }
            })?;
        self.snapshot
            .signatures
            .get(signature.0 as usize)
            .map(|record| record.return_type)
    }

    fn authored_callee(&self, call: NodeId, declaration: NodeId) -> Option<NodeId> {
        let snapshot = self.snapshot;
        if walk::child(snapshot, declaration, "body").is_some() {
            return Some(declaration);
        }
        if self.node(declaration).flags & syntax::NODE_FLAGS_AMBIENT != 0 {
            return None;
        }
        let implementations = self
            .implementations
            .get_or_init(|| ImplementationIndex::build(snapshot));
        let implementation = implementations.implementation_of(declaration);
        if implementation == declaration || walk::child(snapshot, implementation, "body").is_none()
        {
            return None;
        }
        let callee =
            walk::through_value_wrappers(snapshot, walk::child(snapshot, call, "expression")?)?;
        let exact_dispatch = match self.kind_of(declaration) {
            Some(syntax::FUNCTION_DECLARATION) => {
                self.binding_declaration(callee).is_some_and(|binding| {
                    implementations.implementation_of(binding) == implementation
                })
            }
            // A constructor type or an instance of a class can pick a
            // different member. The exact class binding identifies its body.
            Some(syntax::METHOD_DECLARATION)
                if self
                    .node(declaration)
                    .modifiers
                    .contains(DeclarationModifiers::STATIC) =>
            {
                self.member(callee)
                    .and_then(|(receiver, _, _)| self.class_binding(receiver))
                    .is_some_and(|class| {
                        walk::parent(snapshot, declaration) == Some(class)
                            && self.has_stable_static_member(class, declaration)
                    })
            }
            Some(syntax::CONSTRUCTOR) => self
                .class_binding(callee)
                .is_some_and(|class| walk::parent(snapshot, declaration) == Some(class)),
            _ => false,
        };
        exact_dispatch.then_some(implementation)
    }

    fn is_invocation(&self, at: NodeId) -> bool {
        self.kind_of(at)
            .is_some_and(|kind| syntax::is_call_expression(kind) || kind == syntax::NEW_EXPRESSION)
    }

    fn callable_delegate(&self, at: NodeId) -> Option<NodeId> {
        let callable = super::standard_callable_wrapper(self.snapshot, at)?;
        let ty = self.type_at(callable)?;
        matches!(
            self.snapshot.types[ty.0 as usize].kind,
            TypeKind::Function(_)
        )
        .then_some(callable)
    }

    fn arguments_of(&self, at: NodeId) -> Vec<NodeId> {
        if self.kind_of(at) == Some(syntax::TAGGED_TEMPLATE_EXPRESSION) {
            let Some(template) = self.node(at).children.get(1..).and_then(|tail| tail.last())
            else {
                return Vec::new();
            };
            return std::iter::once(*template)
                .chain(self.children(*template).into_iter().filter_map(|span| {
                    (self.kind_of(span) == Some(syntax::TEMPLATE_SPAN))
                        .then(|| self.node(span).children.first().copied())
                        .flatten()
                }))
                .collect();
        }
        self.children(at)
            .into_iter()
            .skip(1)
            .filter(|&node| {
                self.kind_of(node).is_some_and(|kind| {
                    !syntax::is_type_node(kind) && kind != syntax::QUESTION_DOT_TOKEN
                })
            })
            .collect()
    }

    fn property_key(&self, at: NodeId) -> Option<PropertyKey> {
        if self.kind_of(at) == Some(syntax::COMPUTED_PROPERTY_NAME) {
            return self.constant_key(*self.node(at).children.first()?);
        }
        self.symbol_key(at).or_else(|| {
            let name = walk::text_of(self.snapshot, at)?.to_owned();
            Some(match self.kind_of(at)? {
                syntax::PRIVATE_IDENTIFIER => PropertyKey::Private(name),
                syntax::IDENTIFIER | syntax::STRING_LITERAL => PropertyKey::Name(name),
                _ => return None,
            })
        })
    }

    fn property_type(&self, receiver: TypeId, key: &PropertyKey) -> Option<TypeId> {
        self.property(receiver, key).map(|property| property.ty)
    }

    fn stored_place(&self, at: NodeId) -> Option<Place> {
        if self.kind_of(at) == Some(syntax::IDENTIFIER) {
            return self.binding_declaration(at).map(Place::Binding);
        }
        let (receiver, key, indexed) = self.member(at)?;
        let ty = self.type_at(receiver)?;
        let member = if indexed {
            self.constant_key(key)
        } else {
            self.property_key(key)
        };
        if let Some(member) = member
            && let Some(declaration) = self.property(ty, &member)?.declaration
        {
            return Some(if self.kind_of(declaration) == Some(syntax::GET_ACCESSOR) {
                Place::Result(declaration)
            } else {
                Place::Binding(declaration)
            });
        }
        indexed.then_some(Place::Element(receiver))
    }

    fn member_places(&self, at: NodeId, write: bool) -> Vec<(Place, TypeId)> {
        let Some((receiver, name, indexed)) = self.member(at) else {
            return Vec::new();
        };
        let Some(receiver) = self.type_at(receiver) else {
            return Vec::new();
        };
        let Some(key) = (if indexed {
            self.constant_key(name)
        } else {
            self.property_key(name)
        }) else {
            return Vec::new();
        };
        if matches!(key, PropertyKey::Private(_)) {
            // A private reference names the lexical field even if the checked
            // receiver is a subclass with a separately declared private name.
            let declaration = self.node(name).symbol.and_then(|symbol| {
                self.snapshot.symbols[symbol.0 as usize]
                    .declarations
                    .first()
                    .copied()
            });
            if let Some(declaration) = declaration
                && let Some(ty) = self
                    .type_at(declaration)
                    .or_else(|| self.property_type(receiver, &key))
            {
                return self
                    .property_place(declaration, ty, write)
                    .into_iter()
                    .collect();
            }
        } else if let TypeKind::TypeParameter {
            is_this: true,
            constraint: Some(bound),
            ..
        } = self.snapshot.types[receiver.0 as usize].kind
        {
            return self.override_family(bound, &key, write);
        }
        self.property(receiver, &key)
            .and_then(|property| self.property_place(property.declaration?, property.ty, write))
            .into_iter()
            .collect()
    }

    fn has_unresolved_receiver(&self, at: NodeId) -> bool {
        self.member(at).is_some_and(|(receiver, _, _)| {
            self.type_at(receiver).is_none_or(|ty| {
                matches!(
                    self.snapshot.types[ty.0 as usize].kind,
                    TypeKind::Any
                        | TypeKind::Unknown
                        | TypeKind::NonPrimitive
                        | TypeKind::TypeParameter {
                            constraint: None,
                            ..
                        }
                )
            })
        })
    }

    fn checked_missing_member(&self, at: NodeId) -> bool {
        let Some((mut receiver, _, _)) = self.member(at) else {
            return false;
        };
        let mut aliases = FxHashSet::default();
        while aliases.insert(receiver) {
            if self.type_at(receiver).is_none_or(|ty| {
                matches!(
                    self.snapshot.types[ty.0 as usize].kind,
                    TypeKind::Any
                        | TypeKind::Unknown
                        | TypeKind::NonPrimitive
                        | TypeKind::TypeParameter { .. }
                )
            }) {
                return false;
            }
            receiver = match self.kind_of(receiver) {
                Some(
                    syntax::PARENTHESIZED_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
                    | syntax::SATISFIES_EXPRESSION,
                ) => {
                    let Some(expression) = walk::child(self.snapshot, receiver, "expression")
                    else {
                        return false;
                    };
                    expression
                }
                Some(syntax::IDENTIFIER) => {
                    let Some(declaration) = self.binding_declaration(receiver) else {
                        return false;
                    };
                    let Some(list) = walk::parent(self.snapshot, declaration) else {
                        return false;
                    };
                    if self.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION)
                        || self.kind_of(list) != Some(syntax::VARIABLE_DECLARATION_LIST)
                        || VariableKind::from_flags(self.node(list).flags) != VariableKind::Const
                        || self.node(declaration).flags & syntax::NODE_FLAGS_AMBIENT != 0
                    {
                        return false;
                    }
                    let Some(initializer) = walk::child(self.snapshot, declaration, "initializer")
                    else {
                        return false;
                    };
                    initializer
                }
                Some(syntax::CALL_EXPRESSION) => {
                    // A checked ES method on a fresh regex supplies its
                    // standard result. A user-declared ambient result or
                    // an asserted receiver can conceal a different value.
                    return super::standard_es_member(self.snapshot, receiver).is_some_and(
                        |member| {
                            member.declaration_matches
                                && self.kind_of(member.receiver)
                                    == Some(syntax::REGULAR_EXPRESSION_LITERAL)
                                && !self.method_writes().named.contains(&member.symbol)
                        },
                    );
                }
                _ => return false,
            };
        }
        false
    }

    fn binding_declaration(&self, at: NodeId) -> Option<NodeId> {
        if self.node(at).parent.is_some_and(|parent| {
            self.kind_of(parent) == Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
        }) {
            return (self.shorthand)(at);
        }
        let mut symbol = self.node(at).symbol?;
        for _ in 0..self.snapshot.symbols.len() {
            let record = self.snapshot.symbols.get(symbol.0 as usize)?;
            if let Some(alias) = record.aliased {
                symbol = alias;
            } else {
                // A declaration can share a symbol with its callable or
                // constructor implementation. Namespace views and their
                // re-exports supply member reads through the property query.
                return record.declarations.iter().copied().find(|&declaration| {
                    Place::Binding(declaration).has_checked_owner(self.snapshot)
                        && !matches!(
                            self.kind_of(declaration),
                            Some(
                                syntax::MODULE_DECLARATION
                                    | syntax::NAMESPACE_EXPORT
                                    | syntax::EXPORT_SPECIFIER
                            )
                        )
                });
            }
        }
        None
    }

    fn stored_type(&self, at: NodeId) -> Option<TypeId> {
        let (receiver, key, indexed) = self.member(at)?;
        let receiver = self.type_at(receiver)?;
        let property = if indexed {
            self.constant_key(key)
        } else {
            self.property_key(key)
        };
        if let Some(property) = property
            && let Some(ty) = self.property_type(receiver, &property)
        {
            return Some(ty);
        }
        indexed
            .then(|| array_element(self.snapshot, receiver))
            .flatten()
    }

    fn indexed_receiver(&self, at: NodeId) -> Option<NodeId> {
        let (receiver, _, indexed) = self.member(at)?;
        indexed.then_some(receiver)
    }

    fn explicit_this(&self, at: NodeId) -> Option<(NodeId, TypeId)> {
        let callee = *self.node(at).children.first()?;
        let callee = walk::through_value_wrappers(self.snapshot, callee)?;
        let (function, key, _) = self.member(callee)?;
        let key = self.property_key(key)?;
        if !matches!(key.public_name(), Some("call" | "apply" | "bind")) {
            return None;
        }
        let ty = self.type_at(function)?;
        let TypeKind::Function(sig) = self.snapshot.types.get(ty.0 as usize)?.kind else {
            return None;
        };
        let contract = self.snapshot.signatures.get(sig.0 as usize)?.this_type?;
        Some((*self.arguments_of(at).first()?, contract))
    }

    fn method_receiver(&self, at: NodeId) -> Option<NodeId> {
        if self.kind_of(at) == Some(syntax::NEW_EXPRESSION) {
            return None;
        }
        let callee = *self.node(at).children.first()?;
        let (receiver, _, _) = self.member(callee)?;
        Some(receiver)
    }
}
