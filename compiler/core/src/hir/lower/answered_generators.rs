//! Generators a function answers, seen as something else.
//!
//! [`super::queued_generators`] counts who holds a generator by the expressions
//! typed as its class. A function's answer is not one until something typed the
//! class reads it: `twice(() => gen())` with `twice<T>(make: () => T)` holds a
//! generator, twice over, and no expression in it is typed one. So a function
//! that answers a class is followed too, by its own expressions -- it may be
//! called, or handed on as a function answering the same class -- and by its
//! name where it is a member, since the object it is a member of can be seen as
//! an interface whose member answers something wider.

use rustc_hash::{FxHashMap, FxHashSet};

use super::queued_generators::is_an_expression;
use super::{
    FuncBuilder, NodeId, PropertyKey, SemanticSnapshot, TypeId, TypeKind, provided, syntax,
};

/// A function answering a function answering … past this is not followed, and
/// counts as answering nothing.
const DEEPEST: usize = 8;

/// The class a value of a type is, after this many calls: none for a
/// generator, one for a function that answers one.
pub(super) fn answers(
    snapshot: &SemanticSnapshot,
    classes: &FxHashSet<TypeId>,
    ty: TypeId,
) -> Option<(usize, TypeId)> {
    let mut at = ty;
    for depth in 0..DEEPEST {
        if classes.contains(&at) {
            return Some((depth, at));
        }
        let TypeKind::Function(signature) = snapshot.types.get(at.0 as usize)?.kind else {
            return None;
        };
        at = snapshot.signatures.get(signature.0 as usize)?.return_type;
    }
    None
}

/// Every function value that answers a class, and the type it is written as.
pub(super) fn functions_answering(
    probe: &FuncBuilder<'_>,
    classes: &FxHashSet<TypeId>,
) -> Vec<(NodeId, TypeId)> {
    let mut found: Vec<(NodeId, TypeId)> = probe
        .snapshot
        .node_types
        .iter()
        .filter(|(node, ty)| {
            matches!(answers(probe.snapshot, classes, **ty), Some((1.., _)))
                && (is_an_expression(probe, **node)
                    || matches!(
                        probe.kind_of(**node),
                        Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION)
                    ))
        })
        .map(|(node, ty)| (*node, *ty))
        .collect();
    found.sort_unstable();
    found
}

/// Whether a node is what a call calls.
pub(super) fn is_a_callee(probe: &FuncBuilder<'_>, call: NodeId, node: NodeId) -> bool {
    probe
        .invocation(call)
        .is_some_and(|site| site.callee == node)
}

/// The members of this program's classes and object literals that have a body.
pub(super) struct Members {
    methods: FxHashMap<PropertyKey, Vec<NodeId>>,
    /// The classes a member of each name answers.
    answering: FxHashMap<PropertyKey, FxHashSet<TypeId>>,
}

impl Members {
    pub(super) fn of(probe: &FuncBuilder<'_>, classes: &FxHashSet<TypeId>) -> Self {
        let mut members = Self {
            methods: FxHashMap::default(),
            answering: FxHashMap::default(),
        };
        for index in 0..probe.snapshot.nodes.len() {
            let node = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
            let answer = match probe.kind_of(node) {
                Some(syntax::METHOD_DECLARATION | syntax::GET_ACCESSOR) => {
                    probe.declared_result_type(node)
                }
                // `{ make: () => gen() }`, and a class's `make = () => gen()`.
                Some(syntax::PROPERTY_ASSIGNMENT | syntax::PROPERTY_DECLARATION) => probe
                    .children(node)
                    .last()
                    .and_then(|value| probe.snapshot.node_types.get(value).copied()),
                _ => continue,
            };
            let Some(key) = probe.member_key(node) else {
                continue;
            };
            if let Some((_, class)) = answer.and_then(|ty| answers(probe.snapshot, classes, ty)) {
                members
                    .answering
                    .entry(key.clone())
                    .or_default()
                    .insert(class);
            }
            if probe.kind_of(node) == Some(syntax::METHOD_DECLARATION) {
                members.methods.entry(key).or_default().push(node);
            }
        }
        members
    }

    /// The methods a call of this one may run instead, by their name alone.
    pub(super) fn overrides(
        &self,
        probe: &FuncBuilder<'_>,
        method: NodeId,
    ) -> impl Iterator<Item = NodeId> {
        (probe.kind_of(method) == Some(syntax::METHOD_DECLARATION))
            .then(|| probe.member_key(method))
            .flatten()
            .and_then(|key| self.methods.get(&key))
            .into_iter()
            .flatten()
            .copied()
            .filter(move |other| *other != method)
    }

    /// The classes answered by a member that something reads as answering more
    /// than its class.
    pub(super) fn seen_wider(
        &self,
        probe: &FuncBuilder<'_>,
        classes: &FxHashSet<TypeId>,
    ) -> FxHashSet<TypeId> {
        let mut wider = FxHashSet::default();
        if self.answering.is_empty() {
            return wider;
        }
        for (node, ty) in &probe.snapshot.node_types {
            let Some(read) = member_read(probe, *node) else {
                continue;
            };
            let answered = match &read {
                Read::Named(key) => self.answering.get(key).into_iter().collect::<Vec<_>>(),
                Read::Computed => self.answering.values().collect(),
            };
            for class in answered.into_iter().flatten() {
                if may_hold(probe.snapshot, classes, *ty, *class, DEEPEST) {
                    wider.insert(*class);
                    wider.extend(answers(probe.snapshot, classes, *ty).map(|(_, seen)| seen));
                }
            }
        }
        wider
    }
}

/// The member a node reads.
enum Read {
    Named(PropertyKey),
    /// Its name is known only to the run.
    Computed,
}

impl Read {
    fn of(key: Option<PropertyKey>) -> Self {
        key.map_or(Self::Computed, Self::Named)
    }
}

fn member_read(probe: &FuncBuilder<'_>, node: NodeId) -> Option<Read> {
    let children = probe.children(node);
    match probe.kind_of(node)? {
        syntax::PROPERTY_ACCESS_EXPRESSION => Some(Read::of(probe.property_key(*children.last()?))),
        syntax::ELEMENT_ACCESS_EXPRESSION => {
            let index = *children.last()?;
            let is_an_element = probe.snapshot.node_types.get(&index).is_some_and(|ty| {
                matches!(
                    probe.snapshot.types.get(ty.0 as usize).map(|ty| &ty.kind),
                    Some(
                        TypeKind::Number
                            | TypeKind::Literal(nts_semantic_schema::LiteralValue::Number(_))
                    )
                )
            });
            (!is_an_element).then(|| Read::of(probe.checked_expression_key(index)))
        }
        // `{ make }` and `{ make: other }`, each a read of `make`.
        syntax::IDENTIFIER => {
            let element = probe.syntactic_parent(node)?;
            if probe.kind_of(element) != Some(syntax::BINDING_ELEMENT)
                || probe.kind_of(probe.syntactic_parent(element)?)
                    != Some(syntax::OBJECT_BINDING_PATTERN)
            {
                return None;
            }
            Some(Read::of(
                probe.property_key(*probe.children(element).first()?),
            ))
        }
        _ => None,
    }
}

/// Whether a member typed `ty` may be one that answers `class`, and hands the
/// generator on as something other than its class.
///
/// By what an assignment to it needs rather than by the assignment, which the
/// checker does not report: an object type can hold a generator only where every
/// member it names is a generator's.
fn may_hold(
    snapshot: &SemanticSnapshot,
    classes: &FxHashSet<TypeId>,
    ty: TypeId,
    class: TypeId,
    depth: usize,
) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return true;
    };
    if ty == class {
        return false;
    }
    let within = |ty: TypeId| may_hold(snapshot, classes, ty, class, depth);
    let Some(record) = snapshot.types.get(ty.0 as usize) else {
        return true;
    };
    match &record.kind {
        TypeKind::Function(signature) => snapshot
            .signatures
            .get(signature.0 as usize)
            .is_none_or(|signature| within(signature.return_type)),
        TypeKind::Union(members) | TypeKind::Intersection(members) => {
            members.iter().any(|ty| within(*ty))
        }
        TypeKind::Object { .. } if classes.contains(&ty) => element_may_be(snapshot, ty, class),
        TypeKind::Object { properties } => {
            provided(snapshot, ty) != Some("Promise")
                && matches!(
                    &snapshot.types[class.0 as usize].kind,
                    TypeKind::Object { properties: own }
                        if properties
                            .iter()
                            .all(|wanted| own.iter().any(|own| own.name == wanted.name))
                )
        }
        TypeKind::Boolean
        | TypeKind::Number
        | TypeKind::BigInt
        | TypeKind::String
        | TypeKind::Symbol
        | TypeKind::UniqueSymbol
        | TypeKind::Literal(_)
        | TypeKind::Never
        | TypeKind::Void
        | TypeKind::Undefined
        | TypeKind::Null
        | TypeKind::Array(_)
        | TypeKind::Tuple(_) => false,
        _ => true,
    }
}

/// Whether a generator of one class may answer as another, by what they yield.
fn element_may_be(snapshot: &SemanticSnapshot, wide: TypeId, narrow: TypeId) -> bool {
    let element = |class: TypeId| {
        let ty = *snapshot.type_arguments.get(&class)?.first()?;
        Some((ty, &snapshot.types.get(ty.0 as usize)?.kind))
    };
    let (Some((wide, wide_kind)), Some((narrow, narrow_kind))) = (element(wide), element(narrow))
    else {
        return true;
    };
    wide == narrow
        || match (wide_kind, narrow_kind) {
            (TypeKind::Number, TypeKind::Number) | (TypeKind::String, TypeKind::String) => true,
            (
                TypeKind::Number
                | TypeKind::String
                | TypeKind::Boolean
                | TypeKind::BigInt
                | TypeKind::Symbol,
                _,
            ) => matches!(narrow_kind, TypeKind::Literal(_) | TypeKind::Never),
            _ => true,
        }
}
