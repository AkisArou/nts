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
//!
//! A host is one more place nothing is typed. It can hand a generator it was
//! given to an exported function as often as it likes.

use nts_semantic_schema::{MemberKind, TupleType};
use rustc_hash::{FxHashMap, FxHashSet};

use super::module_exports::entry_modules;
use super::queued_generators::is_an_expression;
use super::{
    FuncBuilder, NodeId, PropertyKey, SemanticSnapshot, TypeId, TypeKind, provided, syntax,
};

/// How deep [`may_hold`] looks before it answers that a type may.
const DEEPEST: usize = 8;

/// The classes a value of a type is or answers.
pub(super) struct Reach {
    /// Each class and how many calls away it is: none for a generator, one for
    /// a function that answers one.
    pub(super) classes: Vec<(usize, TypeId)>,
    /// Whether a value of the type is nothing else but `undefined` or a
    /// primitive, by every arm of every union on the way.
    exact: bool,
}

impl Reach {
    /// Where a type has a class in it, by following what functions answer and
    /// the arms of unions. Each type is entered once, so one that answers itself
    /// ends the walk.
    fn of(snapshot: &SemanticSnapshot, classes: &FxHashSet<TypeId>, ty: TypeId) -> Self {
        let mut found = Self {
            classes: Vec::new(),
            exact: true,
        };
        let mut seen = FxHashSet::from_iter([ty]);
        let mut at = vec![(0, ty)];
        while let Some((calls, ty)) = at.pop() {
            if classes.contains(&ty) {
                found.classes.push((calls, ty));
                continue;
            }
            let mut enter = |calls, ty| {
                if seen.insert(ty) {
                    at.push((calls, ty));
                }
            };
            match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
                Some(TypeKind::Function(signature)) => {
                    match snapshot.signatures.get(signature.0 as usize) {
                        Some(signature) => enter(calls + 1, signature.return_type),
                        None => found.exact = false,
                    }
                }
                Some(TypeKind::Union(arms)) => arms.iter().for_each(|arm| enter(calls, *arm)),
                Some(kind) if is_a_primitive(kind) => {}
                _ => found.exact = false,
            }
        }
        found.classes.sort_unstable();
        found
    }

    /// Whether this is a function, whatever it answers.
    pub(super) fn is_called(&self) -> bool {
        self.classes.iter().all(|(calls, _)| *calls > 0)
    }

    /// Whether a function of this type is one of the other and hands on nothing
    /// wider, two classes of one frame being the same.
    pub(super) fn answers_as(&self, other: &Self, root: impl Fn(TypeId) -> TypeId) -> bool {
        let rooted = |reach: &Self| -> FxHashSet<(usize, TypeId)> {
            reach
                .classes
                .iter()
                .map(|(calls, class)| (*calls, root(*class)))
                .collect()
        };
        self.is_called()
            && other.is_called()
            && self.exact
            && other.exact
            && rooted(self) == rooted(other)
    }
}

/// The types that are a class or answer one, and those alone.
pub(super) struct Reached(FxHashMap<TypeId, Reach>);

impl Reached {
    pub(super) fn of(snapshot: &SemanticSnapshot, classes: &FxHashSet<TypeId>) -> Self {
        Self(
            (0..snapshot.types.len())
                .map(|at| TypeId(u32::try_from(at).unwrap_or(u32::MAX)))
                .map(|ty| (ty, Reach::of(snapshot, classes, ty)))
                .filter(|(_, reach)| !reach.classes.is_empty())
                .collect(),
        )
    }

    pub(super) fn get(&self, ty: TypeId) -> Option<&Reach> {
        self.0.get(&ty)
    }

    /// The classes a type is or answers.
    pub(super) fn classes(&self, ty: TypeId) -> impl Iterator<Item = TypeId> {
        self.get(ty)
            .into_iter()
            .flat_map(|reach| reach.classes.iter().map(|(_, class)| *class))
    }
}

/// Every function value that answers a class, and the type it is written as.
pub(super) fn functions_answering(
    probe: &FuncBuilder<'_>,
    reached: &Reached,
) -> Vec<(NodeId, TypeId)> {
    let mut found: Vec<(NodeId, TypeId)> = probe
        .snapshot
        .node_types
        .iter()
        .filter(|(node, ty)| {
            reached.get(**ty).is_some_and(Reach::is_called)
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
    pub(super) fn of(probe: &FuncBuilder<'_>, reached: &Reached) -> Self {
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
            for class in answer.into_iter().flat_map(|ty| reached.classes(ty)) {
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
        reached: &Reached,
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
                    wider.extend(reached.classes(*ty));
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
        TypeKind::Array(_) | TypeKind::Tuple(_) => false,
        kind => !is_a_primitive(kind),
    }
}

/// The classes a host can hand this program a generator of: through an exported
/// function's parameter, or a field it can store to.
pub(super) fn handed_in(probe: &FuncBuilder<'_>, classes: &FxHashSet<TypeId>) -> FxHashSet<TypeId> {
    let snapshot = probe.snapshot;
    let mut handed = FxHashSet::default();
    // A type, and whether the host is what supplies a value of it.
    let mut at: Vec<(TypeId, bool)> = Vec::new();
    for (module, starts) in snapshot.modules.iter().zip(entry_modules(snapshot)) {
        if !starts {
            continue;
        }
        for (_, symbol) in &module.exports {
            let symbol = &snapshot.symbols[symbol.0 as usize];
            let symbol = symbol
                .aliased
                .map_or(symbol, |to| &snapshot.symbols[to.0 as usize]);
            for &declaration in &symbol.declarations {
                let mut published = vec![declaration];
                // An instance's type has no static members.
                if probe.kind_of(declaration) == Some(syntax::CLASS_DECLARATION) {
                    published.extend(probe.children(declaration));
                }
                at.extend(
                    published
                        .into_iter()
                        .flat_map(|node| [Some(node), probe.name_node(node)])
                        .filter_map(|node| snapshot.node_types.get(&node?))
                        .map(|ty| (*ty, false)),
                );
            }
        }
    }
    let mut seen: FxHashSet<(TypeId, bool)> = FxHashSet::default();
    while let Some((ty, supplied)) = at.pop() {
        if !seen.insert((ty, supplied)) {
            continue;
        }
        if classes.contains(&ty) {
            if supplied {
                handed.insert(ty);
            }
            continue;
        }
        // What a promise or a collection holds is said only here.
        let holds = snapshot.type_arguments.get(&ty).into_iter().flatten();
        at.extend(holds.map(|held| (*held, supplied)));
        match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
            Some(TypeKind::Function(signature)) => {
                let Some(signature) = snapshot.signatures.get(signature.0 as usize) else {
                    continue;
                };
                at.push((signature.return_type, supplied));
                if !supplied {
                    at.extend(signature.parameters.iter().map(|taken| (taken.ty, true)));
                }
            }
            Some(TypeKind::Object { properties }) => {
                at.extend(properties.iter().map(|property| {
                    let is_stored = property.kind != MemberKind::Method && !property.readonly;
                    (property.ty, supplied || is_stored)
                }));
                // A field holds what the program put there too.
                at.extend(properties.iter().map(|property| (property.ty, supplied)));
            }
            Some(
                TypeKind::Union(within)
                | TypeKind::Intersection(within)
                | TypeKind::Tuple(TupleType {
                    elements: within, ..
                }),
            ) => at.extend(within.iter().map(|ty| (*ty, supplied))),
            Some(TypeKind::Array(element)) => at.push((*element, supplied)),
            _ => {}
        }
    }
    handed
}

fn is_a_primitive(kind: &TypeKind) -> bool {
    matches!(
        kind,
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
    )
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
