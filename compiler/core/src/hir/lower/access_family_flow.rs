//! Concrete suppliers follow value transfers, not coincident member names.
//!
//! This graph carries source layout identities through coercion contexts.
//! Nested contracts transfer their payloads separately from their containers.
//! Erased source contracts retain all incoming layouts; an assertion cannot discard
//! a supplier's actual representation or absence. Each owner fact crosses an
//! edge once, using a worklist rather than rescanning the graph to convergence.
//!
//! The native JS boundary does not inject managed records: object and
//! reference-array parameters/setters are outward-only, and erased arguments
//! accept primitives. Exported record results are copies, so their managed
//! layout cannot come back through an interface argument. A published class
//! constructs its own receiver layout, already seeded here; its source field,
//! callback and result transfers supply the receiving contracts. Foreign/native
//! source call signatures and any/unknown contracts keep their conservative
//! incoming identities. An unproven family stays on the existing field path
//! and layout guard. Adding an inbound managed-object bridge must extend this
//! bound with the layouts that bridge constructs or can reintroduce.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{FuncBuilder, Hierarchy, NodeId, TypeId, TypeKind, interfaces, syntax};

/// The owners that reach each source type, for every type: asking about one is
/// a lookup, so no caller has to know in advance which types it will ask about
/// -- an instantiation such as `Box<number>` is its own type and its own entry.
#[derive(Debug, Clone, Default)]
pub(super) struct Bound {
    actual: FxHashSet<TypeId>,
    /// Indexed by [`Graph::index`]: the owners whose values reach that type.
    suppliers: Vec<FxHashSet<TypeId>>,
    transfers: Transfers,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct TransferSource {
    pub(super) ty: Option<TypeId>,
    pub(super) site: NodeId,
}

/// Distinct sources of a checked transfer, with one witnessing site per pair.
/// This retains relationships and their provenance without a per-node log.
#[derive(Debug, Clone, Default)]
pub(super) struct Transfers {
    pub(super) into: FxHashMap<TypeId, Vec<TransferSource>>,
    pub(super) thrown: FxHashMap<Option<TypeId>, NodeId>,
}

impl Bound {
    pub(super) fn collect(
        probe: &FuncBuilder<'_>,
        hierarchy: &Hierarchy,
        owners: &[TypeId],
        literals: &std::collections::BTreeMap<TypeId, Vec<NodeId>>,
    ) -> Self {
        let mut graph = Graph::new(probe);
        // A declaration-only reservation creates no object. It can reserve
        // the existing alias geometry, but never seeds an actual supplier.
        let actual: FxHashSet<_> = owners.iter().copied().collect();
        for owner in owners {
            graph.seed(*owner);
        }
        // `this` in a method is a value of the method's class and of every
        // class inheriting the method. TypeScript types it as the class's
        // polymorphic `this`: a type parameter constrained to the class and
        // carrying the class's own symbol -- which is how it is told from any
        // other parameter bounded by the class. No `new` reaches it, so
        // `registry.push(this)` supplied nothing to the registry's face. Each
        // owner flows into the `this` of its class and of each class above it.
        let mut this_of: FxHashMap<TypeId, Vec<TypeId>> = FxHashMap::default();
        let types = &probe.snapshot.types;
        for (at, ty) in types.iter().enumerate() {
            if let TypeKind::TypeParameter {
                constraint: Some(class),
                ..
            } = &ty.kind
                && ty.symbol.is_some()
                && types
                    .get(class.0 as usize)
                    .is_some_and(|bound| bound.symbol == ty.symbol)
                && let Ok(at) = u32::try_from(at)
            {
                this_of.entry(*class).or_default().push(TypeId(at));
            }
        }
        for owner in owners {
            for here in hierarchy.ancestors(*owner) {
                for this in this_of.get(&here).into_iter().flatten() {
                    graph.connect(*owner, *this);
                }
                // The hierarchy being built, not the probe's: the probe was
                // made before any base was recorded, so a subclass reached
                // only its own `this` and never the one its inherited method
                // pushes.
            }
        }
        let literal_owner: FxHashMap<_, _> = literals
            .iter()
            .flat_map(|(owner, sites)| sites.iter().map(|site| (*site, *owner)))
            .collect();
        let reached = reachable_sites(probe);
        for index in 0..probe.snapshot.nodes.len() {
            let Ok(index) = u32::try_from(index) else {
                continue;
            };
            let at = NodeId(index);
            if reached.contains(at) {
                graph.site = Some(at);
                graph.site(at, &literal_owner);
                if probe.kind_of(at) == Some(syntax::THROW_STATEMENT)
                    && let Some(&value) = probe.node(at).children.first()
                {
                    let source = graph.expression(value, &literal_owner);
                    graph.transfers.thrown.entry(source).or_insert(at);
                }
            }
        }
        let transfers = std::mem::take(&mut graph.transfers);
        Self {
            actual,
            suppliers: graph.finish(),
            transfers,
        }
    }

    pub(super) fn transfers(&self) -> &Transfers {
        &self.transfers
    }

    /// Whether an actual owner was seen to reach `face`. Unlike
    /// [`Self::permits`], a declaration-only type reaches nothing: it is
    /// never an object a value can hold.
    pub(super) fn reaches(&self, owner: TypeId, face: TypeId) -> bool {
        self.actual.contains(&owner) && self.suppliers_of(face).contains(&owner)
    }

    pub(super) fn permits(&self, owner: TypeId, face: TypeId) -> bool {
        !self.actual.contains(&owner) || self.suppliers_of(face).contains(&owner)
    }

    /// Every actual owner seen to reach `face`, in no particular order.
    pub(super) fn reaching(&self, face: TypeId) -> impl Iterator<Item = TypeId> + '_ {
        self.suppliers_of(face)
            .iter()
            .copied()
            .filter(|owner| self.actual.contains(owner))
    }

    fn suppliers_of(&self, face: TypeId) -> &FxHashSet<TypeId> {
        static NONE: std::sync::LazyLock<FxHashSet<TypeId>> =
            std::sync::LazyLock::new(FxHashSet::default);
        self.suppliers.get(Graph::index(face)).unwrap_or(&NONE)
    }
}

/// Source exports and module evaluation can reach code before a backend is
/// chosen. Imported helper exports are conservative roots too; an unreferenced
/// private declaration is not an executed coercion merely because it has a body.
fn reachable_sites(probe: &FuncBuilder<'_>) -> nts_semantic_schema::reachability::Reachability {
    let modules: Vec<_> = probe
        .snapshot
        .modules
        .iter()
        .filter(|module| !super::is_declaration_file(probe.snapshot, module))
        .collect();
    let roots = modules
        .iter()
        .flat_map(|module| module.exports.iter().map(|(_, symbol)| *symbol));
    let statements = modules
        .iter()
        .flat_map(|module| probe.children(module.root))
        .filter(|at| {
            probe.kind_of(*at).is_some_and(super::is_module_statement)
                || super::runs_a_static_initializer(probe, *at)
        });
    nts_semantic_schema::reachability::from_roots(probe.snapshot, roots, statements)
}

struct Graph<'p, 's> {
    probe: &'p FuncBuilder<'s>,
    edges: Vec<FxHashSet<usize>>,
    facts: Vec<FxHashSet<TypeId>>,
    pairs: FxHashSet<(TypeId, TypeId)>,
    site: Option<NodeId>,
    transfers: Transfers,
    missing_sources: FxHashSet<TypeId>,
    container_pairs: FxHashSet<(TypeId, TypeId)>,
}

impl<'p, 's> Graph<'p, 's> {
    fn new(probe: &'p FuncBuilder<'s>) -> Self {
        let count = probe.snapshot.types.len();
        Self {
            probe,
            edges: vec![FxHashSet::default(); count],
            facts: vec![FxHashSet::default(); count],
            pairs: FxHashSet::default(),
            site: None,
            transfers: Transfers::default(),
            missing_sources: FxHashSet::default(),
            container_pairs: FxHashSet::default(),
        }
    }

    fn index(ty: TypeId) -> usize {
        // Physical erasure is not a source value transfer. In particular,
        // number|undefined and string|undefined cannot exchange objects just
        // because both use NtsValue storage. Shared any/unknown source types
        // conservatively join values that actually enter those contracts.
        ty.0 as usize
    }

    fn seed(&mut self, owner: TypeId) {
        let at = Self::index(owner);
        if let Some(facts) = self.facts.get_mut(at) {
            facts.insert(owner);
        }
    }

    fn expression(&self, at: NodeId, literals: &FxHashMap<NodeId, TypeId>) -> Option<TypeId> {
        literals
            .get(&at)
            .copied()
            .or_else(|| self.probe.snapshot.node_types.get(&at).copied())
    }

    fn transfer(&mut self, source: Option<TypeId>, target: Option<TypeId>) {
        if let Some(target) = target {
            if let Some(source) = source {
                self.connect(source, target);
            } else if let Some(site) = self.site
                && self.missing_sources.insert(target)
            {
                self.transfers
                    .into
                    .entry(target)
                    .or_default()
                    .push(TransferSource { ty: None, site });
            }
        }
    }

    fn connect(&mut self, source: TypeId, target: TypeId) {
        let mut pending = vec![(source, target)];
        while let Some((source, target)) = pending.pop() {
            if !self.pairs.insert((source, target)) {
                continue;
            }
            if source != target
                && let Some(site) = self.site
            {
                self.transfers
                    .into
                    .entry(target)
                    .or_default()
                    .push(TransferSource {
                        ty: Some(source),
                        site,
                    });
            }
            let (Some(source_kind), Some(target_kind)) = (
                self.probe.snapshot.types.get(source.0 as usize),
                self.probe.snapshot.types.get(target.0 as usize),
            ) else {
                continue;
            };
            // Scalar payload conversion cannot transport an object identity.
            // Erased storage can: its tag still says which layout it holds.
            //
            // **And so can `object`**, which the checker gives a value after
            // `typeof value === "object" && value !== null`. Without it the
            // narrowing was a wall: a `Context` passed as `unknown` reached
            // `unknown`, the narrowed `value` read nothing from it, and
            // `value as Named` licensed no family -- `Named`'s slot was read
            // straight off a `Context`, a `string` taken for an erased value
            // (`tests/outcomes/a-string-field-read-through-a-cast-of-unknown`).
            if identity_type(&target_kind.kind) || self.probe.is_the_object_type(target) {
                let (from, to) = (Self::index(source), Self::index(target));
                if from != to {
                    self.edges[from].insert(to);
                }
            }
            match (&source_kind.kind, &target_kind.kind) {
                (TypeKind::Union(items) | TypeKind::Intersection(items), _) => {
                    pending.extend(items.iter().map(|item| (*item, target)));
                }
                (_, TypeKind::Union(items) | TypeKind::Intersection(items)) => {
                    pending.extend(items.iter().map(|item| (source, *item)));
                }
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
                    let one = &self.probe.snapshot.signatures[one.0 as usize];
                    let other = &self.probe.snapshot.signatures[other.0 as usize];
                    pending.push((one.return_type, other.return_type));
                    // Arguments arrive from the receiving callable contract.
                    if let (Some(contract), Some(implementation)) = (other.this_type, one.this_type)
                    {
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
    }

    fn declared(&self, at: NodeId) -> Option<TypeId> {
        let probe = self.probe;
        let name = probe.children(at).into_iter().find(|child| {
            matches!(
                probe.kind_of(*child),
                Some(
                    syntax::IDENTIFIER
                        | syntax::OBJECT_BINDING_PATTERN
                        | syntax::ARRAY_BINDING_PATTERN
                )
            )
        });
        name.and_then(|name| probe.snapshot.node_types.get(&name).copied())
            .or_else(|| probe.snapshot.node_types.get(&at).copied())
    }

    fn result(&self, callable: NodeId) -> Option<TypeId> {
        if self.probe.kind_of(callable) == Some(syntax::GET_ACCESSOR) {
            return self.probe.snapshot.node_types.get(&callable).copied();
        }
        super::super::generics::declared_signature(self.probe.snapshot, callable)
            .map(|signature| signature.return_type)
    }

    fn site(&mut self, at: NodeId, literals: &FxHashMap<NodeId, TypeId>) {
        let probe = self.probe;
        let type_at = |at: NodeId| probe.snapshot.node_types.get(&at).copied();
        match probe.kind_of(at) {
            Some(
                kind @ (syntax::VARIABLE_DECLARATION
                | syntax::PROPERTY_DECLARATION
                | syntax::PARAMETER),
            ) => {
                let initializer = match kind {
                    syntax::PARAMETER => probe.child_slots::<6>(at).and_then(|slots| slots[5]),
                    syntax::PROPERTY_DECLARATION => {
                        probe.child_slots::<5>(at).and_then(|slots| slots[4])
                    }
                    _ => probe.child_slots::<4>(at).and_then(|slots| slots[3]),
                };
                if let Some(initializer) = initializer {
                    self.transfer(self.expression(initializer, literals), self.declared(at));
                }
            }
            Some(syntax::IDENTIFIER) => self.identifier(at),
            Some(syntax::BINARY_EXPRESSION) => self.assignment(at, literals),
            Some(syntax::CONDITIONAL_EXPRESSION) => {
                if let Some([_, _, one, _, other]) = probe.child_slots::<5>(at) {
                    for value in one.into_iter().chain(other) {
                        self.transfer(self.expression(value, literals), type_at(at));
                    }
                }
            }
            Some(syntax::RETURN_STATEMENT) => {
                if let Some(value) = probe.children(at).first()
                    && let Some(callable) = probe.enclosing_callable(at)
                {
                    self.transfer(self.expression(*value, literals), self.result(callable));
                }
            }
            Some(syntax::ARROW_FUNCTION) => {
                if let Some(body) = probe.children(at).last()
                    && probe.kind_of(*body) != Some(syntax::BLOCK)
                {
                    self.transfer(self.expression(*body, literals), self.result(at));
                }
            }
            _ if self.probe.invocation(at).is_some() => self.call(at, literals),
            Some(
                syntax::AS_EXPRESSION
                | syntax::TYPE_ASSERTION_EXPRESSION
                | syntax::SATISFIES_EXPRESSION
                | syntax::NON_NULL_EXPRESSION
                | syntax::PARENTHESIZED_EXPRESSION,
            ) => {
                if let Some(value) = probe
                    .children(at)
                    .into_iter()
                    .find(|child| !syntax::is_type_node(probe.kind_of(*child).unwrap_or(0)))
                {
                    self.transfer(self.expression(value, literals), type_at(at));
                }
            }
            Some(syntax::OBJECT_LITERAL_EXPRESSION) => self.object_literal(at, literals),
            Some(syntax::ARRAY_LITERAL_EXPRESSION) => self.array_literal(at, literals),
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                self.transfer(self.stored_type(at), type_at(at));
            }
            Some(syntax::BINDING_ELEMENT) => self.binding(at, literals),
            Some(syntax::FOR_OF_STATEMENT) => {
                if let Some([_, Some(binding), Some(iterable), _]) = probe.child_slots::<4>(at) {
                    let element = type_at(iterable).and_then(|ty| self.array_element(ty));
                    let declarations =
                        if probe.kind_of(binding) == Some(syntax::VARIABLE_DECLARATION_LIST) {
                            probe.children(binding)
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

    fn array_literal(&mut self, at: NodeId, literals: &FxHashMap<NodeId, TypeId>) {
        let probe = self.probe;
        let element = probe
            .snapshot
            .node_types
            .get(&at)
            .and_then(|&ty| self.array_element(ty));
        for value in probe.children(at) {
            self.transfer(self.expression(value, literals), element);
            if let Some(target) = element
                && probe.kind_of(value) == Some(syntax::SPREAD_ELEMENT)
                && let Some(&operand) = probe.node(value).children.first()
                && let Some(source) = self.expression(operand, literals)
            {
                self.container_spread(value, source, target);
            }
        }
    }

    fn identifier(&mut self, at: NodeId) {
        let probe = self.probe;
        let type_at = |at: NodeId| probe.snapshot.node_types.get(&at).copied();
        if !super::snapshot_queries::names_a_member(probe.snapshot, at)
            && let Some(declaration) = probe
                .node(at)
                .symbol
                .and_then(|symbol| probe.snapshot.symbols.get(symbol.0 as usize))
                .and_then(|symbol| symbol.declarations.first())
                .copied()
            && matches!(
                probe.kind_of(declaration),
                Some(syntax::VARIABLE_DECLARATION | syntax::PARAMETER | syntax::BINDING_ELEMENT)
            )
        {
            self.transfer(self.declared(declaration), type_at(at));
        }
    }

    fn assignment(&mut self, at: NodeId, literals: &FxHashMap<NodeId, TypeId>) {
        let probe = self.probe;
        let type_at = |at: NodeId| probe.snapshot.node_types.get(&at).copied();
        if let [left, operator, right] = probe.children(at).as_slice() {
            if matches!(
                probe.kind_of(*operator),
                Some(
                    syntax::BAR_BAR_TOKEN
                        | syntax::AMPERSAND_AMPERSAND_TOKEN
                        | syntax::QUESTION_QUESTION_TOKEN
                )
            ) {
                self.transfer(self.expression(*left, literals), type_at(at));
                self.transfer(self.expression(*right, literals), type_at(at));
            }
            if probe.kind_of(*operator) != Some(syntax::EQUALS_TOKEN) {
                return;
            }
            let wanted = self.stored_type(*left).or_else(|| type_at(*left));
            let source = self.expression(*right, literals);
            self.transfer(source, wanted);
            if let Some(member) = probe.member_reference(*left)
                && member.indexed
                && let Some(target) = type_at(member.receiver).and_then(|ty| self.array_element(ty))
                && let Some(source) = source
            {
                self.container_transfer(at, source, target);
            }
        }
    }

    fn container_spread(&mut self, site: NodeId, source: TypeId, target: TypeId) {
        match &self.probe.snapshot.types[source.0 as usize].kind {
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
        // Host reach needs the source payload even where the field-family
        // proof walks the container's erased storage contract.
        if source != target && self.container_pairs.insert((source, target)) {
            self.transfers
                .into
                .entry(target)
                .or_default()
                .push(TransferSource {
                    ty: Some(source),
                    site,
                });
        }
    }

    fn call(&mut self, at: NodeId, literals: &FxHashMap<NodeId, TypeId>) {
        let probe = self.probe;
        let type_at = |at: NodeId| probe.snapshot.node_types.get(&at).copied();
        // CallableFunction.call/apply/bind have their own library signature.
        // The first argument is received by the underlying function's `this`
        // contract, not by the library wrapper's callable receiver contract.
        let function = probe.through_call_or_apply(at).or_else(|| {
            let member = probe.call_site(at)?.member(probe)?;
            let (function, name) = probe.member_access(member.access)?;
            let ty = *probe.snapshot.node_types.get(&function)?;
            (name == "bind" && probe.function_type_of_receiver(member.key, ty).is_some())
                .then_some(function)
        });
        if let Some(function) = function
            && let Some(ty) = type_at(function)
            && let Some(TypeKind::Function(signature)) = probe
                .snapshot
                .types
                .get(ty.0 as usize)
                .map(|record| &record.kind)
            && let Some(this_type) = probe.snapshot.signatures[signature.0 as usize].this_type
            && let Some(receiver) = probe.arguments_of(at).first()
        {
            self.transfer(self.expression(*receiver, literals), Some(this_type));
        }
        if let Some(signature) = probe
            .snapshot
            .call_targets
            .get(&at)
            .and_then(|target| probe.snapshot.signatures.get(target.signature.0 as usize))
        {
            let mut first_spread = None;
            for (index, argument) in probe.arguments_of(at).iter().enumerate() {
                let spread = probe.kind_of(*argument) == Some(syntax::SPREAD_ELEMENT);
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
                        self.array_element(parameter.ty).unwrap_or(parameter.ty)
                    } else {
                        parameter.ty
                    };
                    if spread {
                        if let Some(source) = probe
                            .children(*argument)
                            .first()
                            .and_then(|source| self.expression(*source, literals))
                        {
                            match &probe.snapshot.types[source.0 as usize].kind {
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
                        self.transfer(self.expression(*argument, literals), Some(target));
                    }
                }
            }
            if let Some(this_type) = signature.this_type
                && let Some(site) = probe.call_site(at)
                && let Some((receiver, _)) = probe.member_access(site.callee)
            {
                self.transfer(self.expression(receiver, literals), Some(this_type));
            }
            self.transfer(Some(signature.return_type), type_at(at));
        }
    }

    fn object_literal(&mut self, at: NodeId, literals: &FxHashMap<NodeId, TypeId>) {
        let probe = self.probe;
        if let Some(owner) = literals.get(&at) {
            for field in probe.children(at) {
                if !matches!(
                    probe.kind_of(field),
                    Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
                ) {
                    continue;
                }
                let children = probe.children(field);
                let Some(name) = children.first().and_then(|name| probe.property_key(*name)) else {
                    continue;
                };
                let Some(value) = children.last() else {
                    continue;
                };
                let wanted =
                    interfaces::property(probe.snapshot, *owner, &name).map(|property| property.ty);
                self.transfer(self.expression(*value, literals), wanted);
            }
        }
    }

    fn binding(&mut self, at: NodeId, literals: &FxHashMap<NodeId, TypeId>) {
        let probe = self.probe;
        let type_at = |at: NodeId| probe.snapshot.node_types.get(&at).copied();
        if let Some(pattern) = probe.node(at).parent {
            let owner = type_at(pattern);
            if let Some([_, property, name, initializer]) = probe.child_slots::<4>(at) {
                let member = property.or(name).and_then(|name| probe.property_key(name));
                let stored = owner.and_then(|owner| {
                    member
                        .as_ref()
                        .and_then(|member| {
                            interfaces::property(probe.snapshot, owner, member)
                                .map(|property| property.ty)
                        })
                        .or_else(|| self.array_element(owner))
                });
                self.transfer(stored, self.declared(at));
                if let Some(initializer) = initializer {
                    self.transfer(self.expression(initializer, literals), self.declared(at));
                }
            }
        }
    }

    fn array_element(&self, ty: TypeId) -> Option<TypeId> {
        match &self.probe.snapshot.types.get(ty.0 as usize)?.kind {
            TypeKind::Array(element) => Some(*element),
            #[expect(
                clippy::match_same_arms,
                reason = "keep audited semantic type variants explicit"
            )]
            TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
            _ => None,
        }
    }

    fn stored_type(&self, at: NodeId) -> Option<TypeId> {
        let probe = self.probe;
        if let Some((receiver, member)) = probe.member_access_key(at) {
            let receiver = probe.snapshot.node_types.get(&receiver)?;
            return interfaces::property(probe.snapshot, *receiver, &member)
                .map(|property| property.ty);
        }
        if probe.kind_of(at) == Some(syntax::ELEMENT_ACCESS_EXPRESSION) {
            let receiver = *probe.children(at).first()?;
            let receiver = *probe.snapshot.node_types.get(&receiver)?;
            return self.array_element(receiver);
        }
        None
    }

    fn finish(mut self) -> Vec<FxHashSet<TypeId>> {
        let mut pending = VecDeque::new();
        for (at, owners) in self.facts.iter().enumerate() {
            pending.extend(owners.iter().map(|owner| (at, *owner)));
        }
        while let Some((at, owner)) = pending.pop_front() {
            for target in &self.edges[at] {
                if self.facts[*target].insert(owner) {
                    pending.push_back((*target, owner));
                }
            }
        }
        self.facts
    }
}

fn identity_type(kind: &TypeKind) -> bool {
    matches!(
        kind,
        TypeKind::Any
            | TypeKind::Unknown
            | TypeKind::Evolving
            | TypeKind::Object { .. }
            | TypeKind::Array(_)
            | TypeKind::Tuple(_)
            | TypeKind::Union(_)
            | TypeKind::Intersection(_)
            | TypeKind::Function(_)
            | TypeKind::TypeParameter { .. }
            | TypeKind::Unsupported { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nts_semantic_schema::{SemanticSnapshot, SymbolId, TypeRecord};

    #[test]
    fn an_owner_reaches_this_of_every_base_after_64_levels() {
        for depth in [8, 80] {
            let mut snapshot = SemanticSnapshot {
                types: (0..=depth)
                    .map(|_| TypeRecord {
                        kind: TypeKind::Object {
                            properties: Vec::new(),
                        },
                        symbol: None,
                    })
                    .collect(),
                ..SemanticSnapshot::default()
            };
            snapshot.types[0].symbol = Some(SymbolId(0));
            snapshot.types[depth as usize].symbol = Some(SymbolId(1));
            for (class, symbol) in [(0, 0), (depth, 1)] {
                snapshot.types.push(TypeRecord {
                    kind: TypeKind::TypeParameter {
                        name: "this".into(),
                        is_this: true,
                        constraint: Some(TypeId(class)),
                    },
                    symbol: Some(SymbolId(symbol)),
                });
            }
            let indexed = super::super::LoweringSnapshot::new(&snapshot);
            let probe = FuncBuilder::probe(&indexed);
            let mut hierarchy = Hierarchy::default();
            for child in 1..=depth {
                hierarchy.base.insert(TypeId(child), TypeId(child - 1));
            }
            let bound = Bound::collect(
                &probe,
                &hierarchy,
                &[TypeId(depth)],
                &std::collections::BTreeMap::default(),
            );
            assert!(bound.reaches(TypeId(depth), TypeId(depth + 2)), "own this");
            assert!(
                bound.reaches(TypeId(depth), TypeId(depth + 1)),
                "root this at depth {depth}"
            );
            assert!(
                !bound.reaches(TypeId(0), TypeId(depth + 1)),
                "an unallocated base is not a supplier"
            );
        }
    }
}
