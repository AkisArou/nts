//! The classes a `typeof A` value may hold.
//!
//! A class reaches such a value only where one of its own, of type `typeof K`,
//! is put somewhere declared another type. A class that stays under its own
//! type throughout answers for that type alone, however many others have the
//! same members.

use std::collections::BTreeSet;

use nts_semantic_schema::{PropertyKey, SymbolId, TypeId, TypeKind};
use rustc_hash::{FxHashMap, FxHashSet};

use super::super::initialization::runtime_reference;
use super::super::{
    NodeId, NodeKind, construction::ReferencedValue, instance_type_of, reads_a_name, syntax,
};
use super::DeclarationModifiers;
use super::analysis::{Analysis, Open};

/// The classes the program uses as values.
struct Held {
    all: BTreeSet<NodeId>,
    /// Those put where another type is declared.
    retyped: BTreeSet<NodeId>,
}

/// What the program says of the places a class value is put.
struct Places {
    /// The class each constructor type is of.
    constructors: FxHashMap<TypeId, NodeId>,
    /// Functions read otherwise than by a call of their name.
    passed: FxHashSet<SymbolId>,
    /// Whether the program names a type for something it holds as `unknown`.
    recovers: bool,
}

impl Analysis<'_, '_> {
    /// The classes each dynamic receiver can hold.
    pub(super) fn with_candidates(&self, open: Vec<Open>) -> Vec<(Open, Vec<NodeId>)> {
        if open.is_empty() {
            return Vec::new();
        }
        let held = self.classes_held();
        open.into_iter()
            .map(|open| {
                let roots = self.receiver_classes(open.receiver, open.site.member);
                let classes = held
                    .all
                    .iter()
                    .copied()
                    .filter(|class| {
                        roots.iter().any(|root| {
                            class == root
                                || held.retyped.contains(class)
                                    && (self.chain(*class).any(|above| above == *root)
                                        || self.fits_structurally(*class, *root))
                        })
                    })
                    .collect();
                (open, classes)
            })
            .collect()
    }

    /// The classes whose constructor type a receiver is declared at.
    fn receiver_classes(&self, receiver: NodeId, member: SymbolId) -> Vec<NodeId> {
        let roots = self.classes_typed_at(receiver);
        if roots.is_empty() {
            return vec![self.members[&member].owner];
        }
        roots
    }

    /// The classes the type at `receiver` names the constructors of.
    pub(super) fn classes_typed_at(&self, receiver: NodeId) -> Vec<NodeId> {
        let snapshot = self.probe.snapshot;
        let mut roots = Vec::new();
        let mut pending: Vec<TypeId> = snapshot
            .node_types
            .get(&receiver)
            .copied()
            .into_iter()
            .collect();
        let mut seen = FxHashSet::default();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            let Some(record) = snapshot.types.get(ty.0 as usize) else {
                continue;
            };
            match &record.kind {
                TypeKind::Union(arms) | TypeKind::Intersection(arms) => {
                    pending.extend(arms.iter().copied());
                }
                TypeKind::TypeParameter { constraint, .. } => pending.extend(*constraint),
                TypeKind::Function(_) => {
                    if let Some(class) = record.symbol.and_then(|symbol| {
                        snapshot.symbols[symbol.0 as usize]
                            .declarations
                            .iter()
                            .copied()
                            .find(|class| self.classes.contains_key(class))
                    }) {
                        roots.push(class);
                    }
                }
                _ => {}
            }
        }
        roots
    }

    /// Every class some expression evaluates to, whose value can then arrive
    /// wherever its type fits.
    fn classes_held(&self) -> Held {
        let places = self.places();
        let mut held = Held {
            all: BTreeSet::new(),
            retyped: BTreeSet::new(),
        };
        let mut every = false;
        for id in self.nodes() {
            every |= self
                .probe
                .member_access(id)
                .is_some_and(|(_, name)| name == "constructor");
            let Some(class) = self
                .class_named_at(id)
                .or_else(|| self.class_typed_at(id, &places))
                .filter(|class| self.classes.contains_key(class))
            else {
                continue;
            };
            if self.is_a_value_use(id) {
                held.all.insert(class);
                if !self.keeps_its_type(id, class, &places) {
                    held.retyped.insert(class);
                }
            }
        }
        // `this` in a static is the class it is called through, at the type
        // of the class declaring it.
        let owners: BTreeSet<_> = self
            .sites
            .values()
            .filter(|site| site.on_this && site.access.is_none())
            .map(|site| site.receiver)
            .collect();
        let unnamed: Vec<_> = self
            .classes
            .keys()
            .copied()
            .filter(|&class| every || self.chain(class).any(|above| owners.contains(&above)))
            .collect();
        for classes in [&mut held.all, &mut held.retyped] {
            classes.extend(&unnamed);
            // A class expression evaluated once has no value to pass: a use of
            // it as one is refused, so it is never what a receiver holds.
            classes.retain(|class| {
                self.probe.kind_of(*class) == Some(syntax::CLASS_DECLARATION)
                    || !self.classes[class].once
            });
        }
        held
    }

    fn nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        (0..=u32::MAX)
            .zip(&self.probe.snapshot.nodes)
            .filter(|(_, node)| node.kind != NodeKind::List)
            .map(|(at, _)| NodeId(at))
    }

    /// The class the expression at `id` names or is.
    fn class_named_at(&self, id: NodeId) -> Option<NodeId> {
        match self.probe.kind_of(id)? {
            syntax::IDENTIFIER
                if self.probe.node(id).symbol.is_none() || !reads_a_name(self.probe, id) =>
            {
                None
            }
            syntax::IDENTIFIER | syntax::PROPERTY_ACCESS_EXPRESSION => self
                .probe
                .static_class_reference(id)
                .or_else(|| self.class_of_symbol(self.probe.namespace_export_symbol(id)?))
                .map(|(class, _)| class),
            syntax::CLASS_EXPRESSION => Some(id),
            _ => None,
        }
    }

    /// The class whose constructor type the expression at `id` has.
    fn class_typed_at(&self, id: NodeId, places: &Places) -> Option<NodeId> {
        let class = places.class_at(self, id)?;
        let evaluated = match self.probe.kind_of(id)? {
            syntax::IDENTIFIER => reads_a_name(self.probe, id),
            syntax::PROPERTY_ACCESS_EXPRESSION
            | syntax::ELEMENT_ACCESS_EXPRESSION
            | syntax::CALL_EXPRESSION
            | syntax::CONDITIONAL_EXPRESSION
            | syntax::BINARY_EXPRESSION
            | syntax::PARENTHESIZED_EXPRESSION
            | syntax::AS_EXPRESSION
            | syntax::TYPE_ASSERTION_EXPRESSION
            | syntax::NON_NULL_EXPRESSION
            | syntax::SATISFIES_EXPRESSION
            | syntax::AWAIT_EXPRESSION
            | syntax::YIELD_EXPRESSION
            | syntax::THIS_KEYWORD => true,
            _ => false,
        };
        evaluated.then_some(class)
    }

    fn class_of_symbol(&self, symbol: SymbolId) -> Option<(NodeId, ReferencedValue)> {
        let symbol = self.probe.denoted_symbol(symbol);
        let class = self.probe.referenced_declaration(symbol)?;
        Some((
            class,
            ReferencedValue {
                symbol,
                bindings: Vec::new(),
            },
        ))
    }

    /// Whether the class at `id` goes somewhere, rather than being named by a
    /// member access, a construction or a declaration.
    fn is_a_value_use(&self, id: NodeId) -> bool {
        if !runtime_reference(self.probe, id) {
            return false;
        }
        let value = self.wrapped(id);
        let Some(parent) = self.probe.syntactic_parent(value) else {
            return false;
        };
        match self.probe.kind_of(parent) {
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => self
                .probe
                .member_reference(parent)
                .is_some_and(|reference| reference.receiver != value && reference.indexed),
            Some(syntax::NEW_EXPRESSION) => self
                .probe
                .invocation(parent)
                .is_none_or(|site| site.callee != value),
            Some(syntax::BINARY_EXPRESSION) => {
                let [left, operator, _] = self.probe.children(parent)[..] else {
                    return true;
                };
                left == value || self.probe.kind_of(operator) != Some(syntax::INSTANCEOF_KEYWORD)
            }
            // The class a `const` names is followed through the name.
            Some(syntax::VARIABLE_DECLARATION) => {
                self.probe.kind_of(self.probe.through_assertions(value))
                    != Some(syntax::CLASS_EXPRESSION)
                    && self.probe.name_node(parent).is_some_and(|name| {
                        name != value && self.probe.static_class_reference(name).is_none()
                    })
            }
            Some(
                syntax::EXPRESSION_WITH_TYPE_ARGUMENTS
                | syntax::EXPORT_SPECIFIER
                | syntax::EXPORT_ASSIGNMENT
                | syntax::CLASS_DECLARATION
                | syntax::CLASS_EXPRESSION
                | syntax::IMPORT_SPECIFIER
                | syntax::IMPORT_CLAUSE,
            ) => false,
            _ => true,
        }
    }

    fn places(&self) -> Places {
        let snapshot = self.probe.snapshot;
        let constructors: FxHashMap<TypeId, NodeId> = (0..=u32::MAX)
            .zip(&snapshot.types)
            .filter(|(_, record)| matches!(record.kind, TypeKind::Function(_)))
            .filter_map(|(at, record)| {
                snapshot.symbols[record.symbol?.0 as usize]
                    .declarations
                    .iter()
                    .copied()
                    .find(|class| self.classes.contains_key(class))
                    .map(|class| (TypeId(at), class))
            })
            .collect();
        let narrows = snapshot.signatures.iter().any(|signature| {
            signature
                .type_predicate
                .as_ref()
                .and_then(|predicate| predicate.narrowed_to)
                .is_some_and(|ty| constructors.contains_key(&ty))
        });
        let mut places = Places {
            constructors,
            passed: FxHashSet::default(),
            recovers: narrows,
        };
        for id in self.nodes() {
            match self.probe.kind_of(id) {
                Some(syntax::IDENTIFIER | syntax::PROPERTY_ACCESS_EXPRESSION)
                    if !self.probe.is_callee(id) =>
                {
                    let symbol = if self.probe.kind_of(id) == Some(syntax::IDENTIFIER) {
                        self.probe
                            .node(id)
                            .symbol
                            .filter(|_| reads_a_name(self.probe, id))
                    } else {
                        self.probe.namespace_export_symbol(id)
                    };
                    let declares = self.probe.syntactic_parent(id).is_some_and(|parent| {
                        matches!(
                            self.probe.kind_of(parent),
                            Some(
                                syntax::FUNCTION_DECLARATION
                                    | syntax::EXPORT_SPECIFIER
                                    | syntax::IMPORT_SPECIFIER
                            )
                        )
                    });
                    if let Some(symbol) = symbol.filter(|_| !declares) {
                        places.passed.insert(self.probe.denoted_symbol(symbol));
                    }
                }
                // `<T>value` holds its type first.
                Some(syntax::AS_EXPRESSION) => {
                    let asserted = self.probe.children(id).first().copied();
                    places.recovers |= asserted.is_some_and(|value| self.is_unknown(value));
                }
                Some(syntax::TYPE_ASSERTION_EXPRESSION) => {
                    let asserted = self.probe.children(id).last().copied();
                    places.recovers |= asserted.is_some_and(|value| self.is_unknown(value));
                }
                _ => {}
            }
        }
        places
    }

    fn is_unknown(&self, id: NodeId) -> bool {
        let snapshot = self.probe.snapshot;
        snapshot
            .node_types
            .get(&id)
            .and_then(|ty| snapshot.types.get(ty.0 as usize))
            .is_some_and(|record| record.kind == TypeKind::Unknown)
    }

    /// Whether the class value at `id` goes nowhere, or only where its own
    /// `typeof class` is declared. A container does not count as one: what is
    /// in an array or a field is reached through the container's type, which
    /// may be given another.
    fn keeps_its_type(&self, id: NodeId, class: NodeId, places: &Places) -> bool {
        let probe = self.probe;
        let Some(parent) = probe.syntactic_parent(id) else {
            return true;
        };
        let same = |at: NodeId| places.class_at(self, at) == Some(class);
        // `unknown` is given a type again only by an assertion or a guard.
        let holds = |name: NodeId| {
            probe.kind_of(name) == Some(syntax::IDENTIFIER)
                && (same(name) || !places.recovers && self.is_unknown(name))
        };
        if let Some(site) = probe.call_site(parent) {
            return site.callee == id
                || probe
                    .snapshot
                    .call_targets
                    .get(&parent)
                    .and_then(|target| target.callee)
                    .is_some_and(|callee| {
                        probe.kind_of(callee) == Some(syntax::FUNCTION_DECLARATION)
                            && probe.has_a_body(callee)
                    })
                    && probe
                        .taken_by_the_call(parent, id)
                        .and_then(|ty| places.constructors.get(&ty))
                        == Some(&class)
                    && self.declared_for(parent, id, places) == Some(class);
        }
        match probe.kind_of(parent) {
            // Its own value is the operand's, and is asked about where it goes.
            Some(
                syntax::PARENTHESIZED_EXPRESSION
                | syntax::AS_EXPRESSION
                | syntax::TYPE_ASSERTION_EXPRESSION
                | syntax::NON_NULL_EXPRESSION
                | syntax::SATISFIES_EXPRESSION,
            ) => same(parent),
            Some(syntax::CONDITIONAL_EXPRESSION) => {
                probe.children(parent).first() == Some(&id) || same(parent)
            }
            Some(syntax::BINARY_EXPRESSION) => {
                let [left, operator, _] = probe.children(parent)[..] else {
                    return false;
                };
                match probe.kind_of(operator) {
                    Some(syntax::EQUALS_TOKEN) => left == id || holds(left),
                    Some(
                        syntax::EQUALS_EQUALS_TOKEN
                        | syntax::EQUALS_EQUALS_EQUALS_TOKEN
                        | syntax::EXCLAMATION_EQUALS_TOKEN
                        | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN
                        | syntax::INSTANCEOF_KEYWORD,
                    ) => true,
                    _ => same(parent),
                }
            }
            Some(syntax::VARIABLE_DECLARATION) => probe.name_node(parent).is_some_and(holds),
            Some(syntax::RETURN_STATEMENT) => {
                probe.enclosing_callable(parent).is_some_and(|callable| {
                    probe.kind_of(callable) == Some(syntax::FUNCTION_DECLARATION)
                        && probe
                            .declared_result_type(callable)
                            .and_then(|ty| places.constructors.get(&ty))
                            == Some(&class)
                        && probe
                            .name_node(callable)
                            .and_then(|name| probe.node(name).symbol)
                            .is_some_and(|symbol| {
                                !places.passed.contains(&probe.denoted_symbol(symbol))
                            })
                })
            }
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => probe
                .member_reference(parent)
                .is_some_and(|reference| reference.receiver == id),
            Some(
                syntax::EXPRESSION_STATEMENT
                | syntax::TYPE_OF_EXPRESSION
                | syntax::VOID_EXPRESSION
                | syntax::IF_STATEMENT,
            ) => true,
            _ => false,
        }
    }

    /// The class whose constructor type the parameter taking `argument` is
    /// written at. The call's own signature says `typeof B` of a `T extends
    /// typeof A` given `B`, and the body knows it as a `typeof A`.
    fn declared_for(&self, call: NodeId, argument: NodeId, places: &Places) -> Option<NodeId> {
        let at = self
            .probe
            .arguments_of(call)
            .iter()
            .position(|&node| node == argument)?;
        let (parameter, _) = self.probe.declared_parameter(call, at)?;
        places.class_at(self, self.probe.name_node(parameter)?)
    }

    /// Whether TypeScript may take `class` where `typeof root` is wanted
    /// though neither extends the other. Answered by the names alone, so it
    /// says yes too often, which costs a test and never an answer.
    fn fits_structurally(&self, class: NodeId, root: NodeId) -> bool {
        let snapshot = self.probe.snapshot;
        let nominal = |class: NodeId| {
            self.chain(class).any(|class| {
                self.probe.children(class).into_iter().any(|member| {
                    let modifiers = self.probe.node(member).modifiers;
                    modifiers.contains(DeclarationModifiers::PRIVATE)
                        || modifiers.contains(DeclarationModifiers::PROTECTED)
                        || self.probe.name_node(member).is_some_and(|name| {
                            self.probe.kind_of(name) == Some(syntax::PRIVATE_IDENTIFIER)
                        })
                })
            })
        };
        let statics = self
            .chain(root)
            .flat_map(|class| &self.classes[&class].statics)
            .all(|(key, _)| self.lookup(class, key).is_some());
        if !statics || nominal(root) {
            return false;
        }
        let names = |class: NodeId| -> FxHashSet<PropertyKey> {
            instance_type_of(snapshot, class)
                .and_then(|ty| snapshot.types.get(ty.0 as usize))
                .map(|record| match &record.kind {
                    TypeKind::Object { properties } => properties
                        .iter()
                        .filter(|property| !property.optional)
                        .map(|property| property.name.clone())
                        .collect(),
                    _ => FxHashSet::default(),
                })
                .unwrap_or_default()
        };
        names(root).is_subset(&names(class))
    }
}

impl Places {
    /// The class whose constructor type the node at `at` has.
    fn class_at(&self, analysis: &Analysis<'_, '_>, at: NodeId) -> Option<NodeId> {
        let ty = analysis.probe.snapshot.node_types.get(&at)?;
        self.constructors.get(ty).copied()
    }
}
