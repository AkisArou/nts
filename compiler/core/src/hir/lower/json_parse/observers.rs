//! Where the program can see which keys a parsed object has, and in what
//! order. A layout keeps neither, so a reader of a type seen here checks both.

use nts_semantic_schema::{
    NodeId, NodeKind, PropertyKey, SemanticSnapshot, SymbolId, TypeId, TypeKind, syntax,
};

use crate::hir::lower::{FuncBuilder, HirType, ManagedType};

/// Where the program can see an object's own keys: each site's operand type,
/// and whether what it reads is the object's own keys only or everything it
/// holds as well (`JSON.stringify`, a host). Found once for the program.
#[derive(Debug, Default)]
pub(in crate::hir::lower) struct Observers {
    sites: Vec<Observer>,
    pub(super) parsed: Vec<TypeId>,
}

#[derive(Debug, Clone)]
struct Observer {
    operand: TypeId,
    deep: bool,
}

/// Every site that observes an object's key order or its undeclared keys:
///
/// - `Object.keys`, `values`, `entries`, `getOwnPropertyNames`,
///   `getOwnPropertyDescriptors`, `assign`, `hasOwn`; `Reflect.ownKeys`;
///   `x.hasOwnProperty`; `for...in`; an object spread; `in`; a rest element
///   of an object pattern -- its own keys;
/// - `JSON.stringify`, `console`'s methods, a native call, an exported
///   function's parameters and result, and a store into an `any` or `unknown`
///   place -- everything it holds, since each can reach a key observer this
///   walk cannot see.
pub(super) fn observers(snapshot: &SemanticSnapshot, probe: &FuncBuilder<'_>) -> Observers {
    let mut sites = Vec::new();
    let mut references: rustc_hash::FxHashMap<SymbolId, Vec<NodeId>> =
        rustc_hash::FxHashMap::default();
    for (index, node) in snapshot.nodes.iter().enumerate() {
        if node.kind == NodeKind::Syntax(syntax::IDENTIFIER)
            && let (Some(symbol), Ok(index)) = (node.symbol, u32::try_from(index))
        {
            references.entry(symbol).or_default().push(NodeId(index));
        }
    }
    let mut add = |node: NodeId, deep: bool| {
        if literal_constant(probe, &references, node) {
            return;
        }
        if let Some(operand) = snapshot.node_types.get(&node).copied() {
            sites.push(Observer { operand, deep });
        }
    };
    for (index, node) in snapshot.nodes.iter().enumerate() {
        let NodeKind::Syntax(kind) = node.kind else {
            continue;
        };
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let id = NodeId(index);
        match kind {
            _ if probe.call_site(id).is_some() => call_observers(snapshot, probe, id, &mut add),
            syntax::ELEMENT_ACCESS_EXPRESSION => {
                if let Some((object, _)) = probe.open_key_nodes(id) {
                    add(object, false);
                }
            }
            syntax::FOR_IN_STATEMENT => {
                if let Some([_, _, Some(object), _]) = probe.child_slots::<4>(id) {
                    add(object, false);
                }
            }
            syntax::SPREAD_ASSIGNMENT => {
                if let Some(object) = probe.children(id).first().copied() {
                    add(object, false);
                }
            }
            syntax::BINARY_EXPRESSION => {
                let children = probe.children(id);
                let [target, operator, value] = children.as_slice() else {
                    continue;
                };
                match probe.kind_of(*operator) {
                    Some(syntax::IN_KEYWORD) => add(*value, false),
                    Some(syntax::EQUALS_TOKEN) if erased_place(snapshot, *target) => {
                        add(*value, true);
                    }
                    _ => {}
                }
            }
            syntax::VARIABLE_DECLARATION => {
                if let Some([Some(name), _, _, Some(value)]) = probe.child_slots::<4>(id)
                    && erased_place(snapshot, name)
                {
                    add(value, true);
                }
            }
            syntax::OBJECT_BINDING_PATTERN => {
                let rest = probe.children(id).into_iter().any(|element| {
                    probe.kind_of(element) == Some(syntax::BINDING_ELEMENT)
                        && matches!(probe.child_slots::<4>(element), Some([Some(_), ..]))
                });
                if rest {
                    add(id, false);
                }
            }
            _ => {}
        }
    }
    export_observers(snapshot, &mut sites);
    let mut found = Observers {
        sites,
        parsed: parsed_objects(snapshot, probe),
    };
    let casts = casts_to_a_dictionary(snapshot, probe, &found);
    found.sites.extend(casts);
    found
}

/// Object types that a typed parse can produce, including nested values.
fn parsed_objects(snapshot: &SemanticSnapshot, probe: &FuncBuilder<'_>) -> Vec<TypeId> {
    let mut pending = (0..snapshot.nodes.len())
        .filter_map(|index| u32::try_from(index).ok())
        .filter_map(|index| super::typed_parse(probe, NodeId(index)))
        .collect::<Vec<_>>();
    let mut seen = rustc_hash::FxHashSet::default();
    let mut objects = Vec::new();
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty) {
            continue;
        }
        let Some(record) = snapshot.types.get(ty.0 as usize) else {
            continue;
        };
        match &record.kind {
            TypeKind::Object { properties } => {
                if super::plain_object(probe, ty) {
                    objects.push(ty);
                }
                pending.extend(properties.iter().map(|property| property.ty));
                pending.extend(
                    snapshot
                        .index_signatures
                        .get(&ty)
                        .into_iter()
                        .flatten()
                        .map(|s| s.value),
                );
            }
            TypeKind::Array(element) => pending.push(*element),
            TypeKind::Tuple(tuple) => pending.extend(&tuple.elements),
            TypeKind::Union(members) => pending.extend(members),
            _ => {}
        }
    }
    let mut copies = Vec::new();
    if !objects.is_empty() {
        for literal in super::super::copied_keys::copies(probe) {
            let Some(HirType::Managed(ManagedType::Object(into))) =
                probe.literal_context_type(literal)
            else {
                continue;
            };
            for spread in probe.children(literal) {
                if probe.kind_of(spread) == Some(syntax::SPREAD_ASSIGNMENT)
                    && let Some(from) = probe
                        .children(spread)
                        .first()
                        .and_then(|source| snapshot.node_types.get(source))
                {
                    copies.push((*from, into));
                }
            }
        }
        let mut changed = true;
        while changed {
            changed = false;
            for &(from, into) in &copies {
                if !objects.contains(&into) && may_be_held_as(snapshot, from, &objects) {
                    objects.push(into);
                    changed = true;
                }
            }
        }
    }
    objects.sort_unstable();
    objects
}

/// The operands of `value as Record<string, V>`, where `found` lists a
/// dictionary's keys. The cast is the one way an object with a layout is read
/// as a dictionary: any other conversion is refused, and an erased value is
/// tested where it is read.
fn casts_to_a_dictionary(
    snapshot: &SemanticSnapshot,
    probe: &FuncBuilder<'_>,
    found: &Observers,
) -> Vec<Observer> {
    let type_of = |node: NodeId| snapshot.node_types.get(&node).copied();
    let mut casts = Vec::new();
    for index in 0..snapshot.nodes.len() {
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let id = NodeId(index);
        let assertion = matches!(
            probe.kind_of(id),
            Some(syntax::AS_EXPRESSION | syntax::TYPE_ASSERTION_EXPRESSION)
        );
        if !assertion {
            continue;
        }
        let Some(target) = type_of(id) else {
            continue;
        };
        if holds_a_dictionary(snapshot, target)
            && found.lists(snapshot, target)
            && let Some(operand) = type_of(probe.through_assertions(id))
            && !matches!(
                snapshot
                    .types
                    .get(operand.0 as usize)
                    .map(|record| &record.kind),
                Some(TypeKind::Any | TypeKind::Unknown)
            )
        {
            casts.push(Observer {
                operand,
                deep: true,
            });
        }
    }
    casts
}

/// Whether `ty` is a dictionary, or a union with one.
fn holds_a_dictionary(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
        Some(TypeKind::Union(members)) => {
            members.iter().any(|&member| dictionary(snapshot, member))
        }
        _ => dictionary(snapshot, ty),
    }
}

/// A call's observers: own-key reflection and `JSON.stringify`/`console` over
/// its arguments, `hasOwnProperty` over its receiver, and a native callee's
/// arguments.
fn call_observers(
    snapshot: &SemanticSnapshot,
    probe: &FuncBuilder<'_>,
    id: NodeId,
    add: &mut impl FnMut(NodeId, bool),
) {
    let Some(site) = probe.call_site(id) else {
        return;
    };
    let callee = site.callee;
    let arguments = site.arguments(probe);
    let named = probe.builtin_global_member(callee);
    let (own, deep) = match named.as_ref().map(|(g, m)| (g.name.as_str(), m.as_str())) {
        Some(
            (
                "Object",
                "keys"
                | "values"
                | "entries"
                | "getOwnPropertyNames"
                | "getOwnPropertyDescriptors"
                | "assign"
                | "hasOwn",
            )
            | ("Reflect", "ownKeys" | "has" | "getOwnPropertyDescriptor"),
        ) => (true, false),
        Some(("JSON", "stringify")) => (true, true),
        _ if probe.console_method(callee).is_some() => (true, true),
        _ => (false, false),
    };
    if own {
        for argument in arguments {
            add(argument, deep);
        }
        return;
    }
    if let Some(call) = probe.key_call(id) {
        add(call.receiver, false);
    } else if let Some((receiver, member)) = probe.member_access(callee)
        && matches!(member.as_str(), "hasOwnProperty" | "propertyIsEnumerable")
    {
        add(receiver, false);
    }
    let native = snapshot
        .call_targets
        .get(&id)
        .and_then(|target| target.callee)
        .is_some_and(|declaration| snapshot.nodes[declaration.0 as usize].native.is_some());
    if native {
        for argument in arguments {
            add(argument, true);
        }
    }
}

/// What the host sees: every exported binding's value, and a function's
/// result. A parameter is the host's value coming in, not a parse's going out;
/// a callback among them is a function type, whose own parameters `reaches`
/// follows.
fn export_observers(snapshot: &SemanticSnapshot, sites: &mut Vec<Observer>) {
    for module in &snapshot.modules {
        for (_, symbol) in &module.exports {
            let Some(record) = snapshot.symbols.get(symbol.0 as usize) else {
                continue;
            };
            for declaration in &record.declarations {
                // A type is not a value the host can be handed.
                if matches!(
                    snapshot
                        .nodes
                        .get(declaration.0 as usize)
                        .map(|node| node.kind),
                    Some(NodeKind::Syntax(
                        syntax::INTERFACE_DECLARATION | syntax::TYPE_ALIAS_DECLARATION
                    ))
                ) {
                    continue;
                }
                let Some(ty) = snapshot.node_types.get(declaration).copied() else {
                    continue;
                };
                let operand = match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
                    Some(TypeKind::Function(signature)) => snapshot
                        .signatures
                        .get(signature.0 as usize)
                        .map_or(ty, |signature| signature.return_type),
                    _ => ty,
                };
                sites.push(Observer {
                    operand,
                    deep: true,
                });
            }
        }
    }
}

/// Whether `node` names a `const` whose value is built of literals and which
/// the program never lets go of: every other reference reads a primitive
/// member, or hands it to `JSON.stringify` or `console`, neither of which
/// stores it. Such an object was made by the program, never by a parse, and
/// nothing a parse makes can be put inside it, so seeing its keys sees none of
/// a parse's (`startup-builtins` stringifies one and parses its text back).
fn literal_constant(
    probe: &FuncBuilder<'_>,
    references: &rustc_hash::FxHashMap<SymbolId, Vec<NodeId>>,
    node: NodeId,
) -> bool {
    let node = probe.through_parentheses(node);
    if probe.kind_of(node) != Some(syntax::IDENTIFIER) {
        return false;
    }
    let Some(symbol) = probe.node(node).symbol else {
        return false;
    };
    if !probe.immutable_binding(symbol.0) {
        return false;
    }
    let Some(record) = probe.snapshot.symbols.get(symbol.0 as usize) else {
        return false;
    };
    let [declaration] = record.declarations.as_slice() else {
        return false;
    };
    let Some([Some(name), _, _, Some(initializer)]) = probe.child_slots::<4>(*declaration) else {
        return false;
    };
    if probe.kind_of(*declaration) != Some(syntax::VARIABLE_DECLARATION)
        || probe.kind_of(probe.through_parentheses(initializer))
            != Some(syntax::OBJECT_LITERAL_EXPRESSION)
        || !literal_only(probe, initializer)
    {
        return false;
    }
    let primitive = |at: NodeId| {
        probe
            .snapshot
            .node_types
            .get(&at)
            .and_then(|ty| probe.snapshot.types.get(ty.0 as usize))
            .is_some_and(|record| {
                matches!(
                    record.kind,
                    TypeKind::String
                        | TypeKind::Number
                        | TypeKind::Boolean
                        | TypeKind::Literal(_)
                        | TypeKind::Null
                        | TypeKind::Undefined
                )
            })
    };
    references
        .get(&symbol)
        .into_iter()
        .flatten()
        .all(|reference| {
            if *reference == name {
                return true;
            }
            let Some(parent) = probe.operand_parent(*reference) else {
                return false;
            };
            match probe.kind_of(parent) {
                Some(syntax::PROPERTY_ACCESS_EXPRESSION) => {
                    probe.children(parent).first() == Some(reference) && primitive(parent)
                }
                _ if probe.call_site(parent).is_some() => {
                    let Some(site) = probe.call_site(parent) else {
                        return false;
                    };
                    let callee = site.callee;
                    callee != *reference
                        && (probe.console_method(callee).is_some()
                            || probe.builtin_global_member(callee).is_some_and(
                                |(global, member)| global.name == "JSON" && member == "stringify",
                            ))
                }
                _ => false,
            }
        })
}

/// An initializer written entirely of literals: strings, numbers, booleans,
/// `null`, and arrays and object literals of those.
fn literal_only(probe: &FuncBuilder<'_>, node: NodeId) -> bool {
    let node = probe.through_parentheses(node);
    match probe.kind_of(node) {
        Some(
            syntax::STRING_LITERAL
            | syntax::NUMERIC_LITERAL
            | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL
            | syntax::TRUE_KEYWORD
            | syntax::FALSE_KEYWORD
            | syntax::NULL_KEYWORD,
        ) => true,
        Some(syntax::PREFIX_UNARY_EXPRESSION) => probe
            .children(node)
            .last()
            .is_some_and(|operand| probe.kind_of(*operand) == Some(syntax::NUMERIC_LITERAL)),
        Some(syntax::ARRAY_LITERAL_EXPRESSION) => probe
            .children(node)
            .into_iter()
            .all(|element| literal_only(probe, element)),
        Some(syntax::OBJECT_LITERAL_EXPRESSION) => {
            probe.children(node).into_iter().all(|property| {
                probe.kind_of(property) == Some(syntax::PROPERTY_ASSIGNMENT)
                    && probe
                        .children(property)
                        .last()
                        .is_some_and(|value| literal_only(probe, *value))
            })
        }
        _ => false,
    }
}

/// Whether a node's type is `any`, `unknown` or `object`: a place that keeps
/// no layout.
fn erased_place(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    snapshot.node_types.get(&node).is_some_and(|ty| {
        matches!(
            snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
            Some(TypeKind::Any | TypeKind::Unknown | TypeKind::NonPrimitive)
        )
    })
}

impl Observers {
    /// Whether some site can see the keys of an object made at `ty`.
    pub(super) fn lists(&self, snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
        self.sites.iter().any(|site| {
            reaches(
                snapshot,
                site.operand,
                &[ty],
                if site.deep {
                    Asks::Everything
                } else {
                    Asks::Keys
                },
                &mut rustc_hash::FxHashSet::default(),
            )
        })
    }
}

/// Whether an object made at one of the types `made` may be held as `ty`.
pub(in crate::hir::lower) fn may_be_held_as(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    made: &[TypeId],
) -> bool {
    let mut seen = rustc_hash::FxHashSet::default();
    reaches(snapshot, ty, made, Asks::Held, &mut seen)
}

/// What is asked of a value's type.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asks {
    /// Whether a made object may be held as it.
    Held,
    /// Whether its own keys may be a made object's.
    Keys,
    /// Whether it may be a made object, or hold one however deep.
    Everything,
}

/// Whether `ty` is `Record<string, V>` in any spelling. Its values are tables,
/// which keep their own keys, and an object with a layout is read as one only
/// through a cast ([`casts_to_a_dictionary`]).
fn dictionary(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    let string = |ty: TypeId| {
        matches!(
            snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
            Some(TypeKind::String)
        )
    };
    matches!(
        snapshot.types.get(ty.0 as usize).map(|record| &record.kind),
        Some(TypeKind::Object { properties }) if properties.is_empty()
    ) && snapshot
        .index_signatures
        .get(&ty)
        .is_some_and(|signatures| signatures.iter().all(|signature| string(signature.key)))
}

/// Whether a value of type `ty` may be, or with [`Asks::Everything`] may hold,
/// an object a reader made. Conservative wherever the type does not decide: an
/// erased, generic or indexed type may hold anything, and an object type whose
/// property names are among one produced type's accepts that type's objects.
fn reaches(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
    produced: &[TypeId],
    asks: Asks,
    seen: &mut rustc_hash::FxHashSet<TypeId>,
) -> bool {
    let deep = asks == Asks::Everything;
    if produced.contains(&ty) {
        return true;
    }
    if !seen.insert(ty) {
        return false;
    }
    if let Some(signatures) = snapshot.index_signatures.get(&ty) {
        return asks == Asks::Held
            || !dictionary(snapshot, ty)
            || produced
                .iter()
                .any(|&made| holds_a_dictionary(snapshot, made))
            || (deep
                && signatures
                    .iter()
                    .any(|entry| reaches(snapshot, entry.value, produced, asks, seen)));
    }
    let Some(record) = snapshot.types.get(ty.0 as usize) else {
        return true;
    };
    match &record.kind {
        TypeKind::Any
        | TypeKind::Unknown
        | TypeKind::NonPrimitive
        | TypeKind::TypeParameter { .. }
        | TypeKind::Evolving
        | TypeKind::Conditional { .. }
        | TypeKind::IndexedAccess { .. }
        | TypeKind::Structured
        | TypeKind::Unsupported { .. } => true,
        TypeKind::Union(members) | TypeKind::Intersection(members) => members
            .iter()
            .any(|member| reaches(snapshot, *member, produced, asks, seen)),
        TypeKind::Object { properties } => {
            let accepts = produced.iter().any(|made| {
                let Some(TypeKind::Object { properties: made }) = snapshot
                    .types
                    .get(made.0 as usize)
                    .map(|record| &record.kind)
                else {
                    return false;
                };
                // An over-approximation of "a produced object is assignable to
                // this type": every member the type requires is one the produced
                // type has. An optional member it lacks does not stop the
                // assignment, and neither does one every object inherits.
                properties
                    .iter()
                    .filter(|property| !property.optional && !inherited(&property.name))
                    .all(|property| made.iter().any(|other| other.name == property.name))
            });
            accepts
                || (deep
                    && (properties
                        .iter()
                        .any(|property| reaches(snapshot, property.ty, produced, asks, seen))
                        || snapshot.type_arguments.get(&ty).is_some_and(|arguments| {
                            arguments
                                .iter()
                                .any(|argument| reaches(snapshot, *argument, produced, asks, seen))
                        })))
        }
        TypeKind::Array(element) => deep && reaches(snapshot, *element, produced, asks, seen),
        TypeKind::Tuple(tuple) => {
            deep && tuple
                .elements
                .iter()
                .any(|element| reaches(snapshot, *element, produced, asks, seen))
        }
        TypeKind::Function(signature) => {
            deep && snapshot
                .signatures
                .get(signature.0 as usize)
                .is_some_and(|signature| {
                    reaches(snapshot, signature.return_type, produced, asks, seen)
                        || signature
                            .parameters
                            .iter()
                            .any(|parameter| reaches(snapshot, parameter.ty, produced, asks, seen))
                })
        }
        TypeKind::Never
        | TypeKind::Void
        | TypeKind::Undefined
        | TypeKind::Null
        | TypeKind::Boolean
        | TypeKind::Number
        | TypeKind::BigInt
        | TypeKind::String
        | TypeKind::Symbol
        | TypeKind::UniqueSymbol
        | TypeKind::Literal(_)
        | TypeKind::KeyOf(_)
        | TypeKind::TemplateLiteral { .. } => false,
    }
}

/// Whether every object has the member from `Object.prototype`, so a type that
/// requires it requires nothing of a parsed object.
fn inherited(name: &PropertyKey) -> bool {
    name.public_name().is_some_and(|name| {
        matches!(
            name,
            "constructor"
                | "toString"
                | "toLocaleString"
                | "valueOf"
                | "hasOwnProperty"
                | "isPrototypeOf"
                | "propertyIsEnumerable"
                | "__proto__"
                | "__defineGetter__"
                | "__defineSetter__"
                | "__lookupGetter__"
                | "__lookupSetter__"
        )
    })
}
