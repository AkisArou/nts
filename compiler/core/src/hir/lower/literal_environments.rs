//! A literal's table member keeps its receiver ABI and reads captures from it.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    ClosureInfo, ClosureSource, Copy, Diagnostic, Field, Func, FuncBuilder, Hierarchy, HirType,
    Layout, LoweringSnapshot, ManagedType, NodeId, OpKind, PropertyKey, Shared, TypeId, TypeKind,
    ValueId, class_symbol, member_layouts::literal_member_is_storage, syntax,
};

mod indexed_effects;
pub(super) use indexed_effects::refuse_indexed_reads;

/// Capture bindings requested by normal body lowering. The lexical collector only
/// supplies possible bindings and their types to that build. A nested literal
/// settles its inputs when the enclosing build stores its environment.
#[derive(Debug, Default)]
pub(super) struct Uses {
    members: FxHashMap<(TypeId, NodeId), Inputs>,
    authored: FxHashMap<NodeId, FxHashMap<String, Inputs>>,
    member_cycles: FxHashSet<(TypeId, NodeId)>,
    authored_cycles: FxHashMap<NodeId, FxHashSet<String>>,
    changed: bool,
}

type Inputs = Rc<FxHashSet<u32>>;

impl Uses {
    fn for_member(&self, owner: TypeId, member: NodeId) -> Option<&FxHashSet<u32>> {
        self.members.get(&(owner, member)).map(Rc::as_ref)
    }

    pub(super) fn for_authored(&self, info: &ClosureInfo) -> Option<&FxHashSet<u32>> {
        if info.source != ClosureSource::Authored {
            return None;
        }
        self.authored
            .get(&info.node)?
            .get(info.within.as_deref().unwrap_or(""))
            .map(Rc::as_ref)
    }

    pub(super) fn refine(&self, sources: &mut [ClosureInfo]) -> bool {
        if !self.changed {
            return false;
        }
        let mut by_member: FxHashMap<NodeId, FxHashSet<u32>> = FxHashMap::default();
        for (&(_, node), symbols) in &self.members {
            by_member.entry(node).or_default().extend(symbols.iter());
        }
        for (&node, copies) in &self.authored {
            by_member
                .entry(node)
                .or_default()
                .extend(copies.values().flat_map(|symbols| symbols.iter()));
        }
        for info in sources {
            if info.source.has_authored_captures()
                && let Some(symbols) = by_member.get(&info.node)
            {
                info.captures
                    .retain(|capture| symbols.contains(&capture.symbol));
            }
        }
        true
    }
}

/// The inputs in scope for the body being built. A read may return a value
/// which no operation consumes, so requests are made at binding resolution.
pub(super) struct Requests {
    pub(super) body: NodeId,
    available: FxHashSet<u32>,
    used: RefCell<FxHashSet<u32>>,
}

impl Requests {
    fn new(info: &ClosureInfo) -> Self {
        Self {
            body: info.node,
            available: info.captures.iter().map(|capture| capture.symbol).collect(),
            used: RefCell::default(),
        }
    }

    pub(super) fn record(&self, symbol: u32) {
        if self.available.contains(&symbol) {
            self.used.borrow_mut().insert(symbol);
        }
    }
}

enum Body {
    Table {
        literal: NodeId,
        owner: TypeId,
        copy: Rc<super::body_entries::LiteralCopy>,
    },
    Authored(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Key {
    Member(TypeId, NodeId),
    Authored(usize),
}

#[derive(Clone, Copy)]
enum State {
    Pending,
    Building,
    Settled,
}

struct Job {
    body: Rc<Body>,
    state: State,
    inputs: Inputs,
    candidates: usize,
    dependencies: FxHashSet<Key>,
    readers: FxHashSet<Key>,
}

impl Job {
    fn new(body: Body) -> Self {
        Self {
            body: Rc::new(body),
            state: State::Pending,
            inputs: Rc::default(),
            candidates: 0,
            dependencies: FxHashSet::default(),
            readers: FxHashSet::default(),
        }
    }
}

#[derive(Default)]
struct Graph {
    jobs: FxHashMap<Key, Job>,
    active: Vec<Key>,
    revisit: BTreeSet<Key>,
    reentered: bool,
}

impl Graph {
    fn observe(&mut self, reader: Key, dependency: Key) {
        self.jobs
            .get_mut(&reader)
            .expect("an active capture reader")
            .dependencies
            .insert(dependency);
        self.jobs
            .get_mut(&dependency)
            .expect("an observed capture plan")
            .readers
            .insert(reader);
    }

    fn complete(&mut self, key: Key, observed_inputs: FxHashSet<u32>, candidates: usize) -> Inputs {
        debug_assert!(self.active.last() == Some(&key));
        self.active.pop();
        let job = self.jobs.get_mut(&key).expect("a running capture job");
        job.state = State::Settled;
        job.candidates = candidates;
        // A later probe can stop at a guard made reachable by another plan.
        // An incomplete build cannot invalidate inputs already requested.
        if !observed_inputs.is_subset(&job.inputs) {
            Rc::make_mut(&mut job.inputs).extend(observed_inputs);
            self.revisit.extend(job.readers.iter().copied());
        }
        Rc::clone(&job.inputs)
    }

    /// Once the inputs stop growing, only dependencies that construct an
    /// environment can close a cycle. Empty plans need no storage.
    fn cycles(&self, order: &[Key]) -> FxHashSet<Key> {
        if !self.reentered {
            return FxHashSet::default();
        }
        let nodes: Vec<_> = order
            .iter()
            .copied()
            .filter(|key| !self.jobs[key].inputs.is_empty())
            .collect();
        let indices: FxHashMap<_, _> = nodes.iter().copied().zip(0..).collect();
        let edges: Vec<Vec<usize>> = nodes
            .iter()
            .map(|key| {
                self.jobs[key]
                    .dependencies
                    .iter()
                    .filter_map(|dependency| indices.get(dependency).copied())
                    .collect()
            })
            .collect();
        let components = crate::hir::strongly_connected(&edges);
        let mut sizes = vec![0; nodes.len()];
        for &component in &components {
            sizes[component] += 1;
        }
        nodes
            .into_iter()
            .enumerate()
            .filter(|(index, _)| sizes[components[*index]] > 1 || edges[*index].contains(index))
            .map(|(_, key)| key)
            .collect()
    }
}

/// A capture plan can depend on a literal elsewhere in the source, as when a
/// call builds a caller-filled default. Settle dependencies at the allocation,
/// using the ordinary builder. Re-entry reads the current inputs. Growth
/// revisits only readers of the old inputs, up to each body's candidate set.
pub(super) struct Resolver<'a> {
    snapshot: &'a LoweringSnapshot<'a>,
    foreign: &'a crate::hir::runtime::ForeignTable,
    shared: &'a Shared,
    graph: RefCell<Graph>,
    authored: FxHashMap<NodeId, FxHashMap<String, usize>>,
}

impl Resolver<'_> {
    fn resolve(&self, key: Key, revisit: bool) -> Option<Inputs> {
        let body = {
            let mut graph = self.graph.borrow_mut();
            let job = graph.jobs.get_mut(&key)?;
            match job.state {
                State::Building => {
                    let provisional = Rc::clone(&job.inputs);
                    graph.reentered = true;
                    return Some(provisional);
                }
                State::Settled if !revisit => return Some(Rc::clone(&job.inputs)),
                State::Pending | State::Settled => {}
            }
            job.state = State::Building;
            let body = Rc::clone(&job.body);
            for dependency in std::mem::take(&mut job.dependencies) {
                graph
                    .jobs
                    .get_mut(&dependency)
                    .expect("a capture dependency")
                    .readers
                    .remove(&key);
            }
            graph.active.push(key);
            body
        };
        let (observed, candidates) = self.build(key, &body);
        Some(self.graph.borrow_mut().complete(key, observed, candidates))
    }

    fn request(&self, key: Key) -> Option<Inputs> {
        let reader = self.graph.borrow().active.last().copied();
        let inputs = self.resolve(key, false)?;
        // Register after the read. An acyclic dependency finishes before
        // returning, so its growth did not invalidate this reader.
        if let Some(reader) = reader {
            self.graph.borrow_mut().observe(reader, key);
        }
        Some(inputs)
    }

    pub(super) fn authored_inputs(&self, info: &ClosureInfo) -> Option<Inputs> {
        if info.source != ClosureSource::Authored {
            return None;
        }
        let index = *self
            .authored
            .get(&info.node)?
            .get(info.within.as_deref().unwrap_or(""))?;
        self.request(Key::Authored(index))
    }

    fn settle(self, order: Vec<Key>) -> Uses {
        for &key in &order {
            self.resolve(key, false);
        }
        loop {
            let next = self.graph.borrow_mut().revisit.pop_first();
            let Some(key) = next else {
                break;
            };
            self.resolve(key, true);
        }
        let graph = self.graph.into_inner();
        let cycles = graph.cycles(&order);
        let mut uses = Uses::default();
        for key in order {
            let job = &graph.jobs[&key];
            let cyclic = cycles.contains(&key);
            uses.changed |= job.inputs.len() != job.candidates || cyclic;
            match key {
                Key::Member(owner, member) => {
                    uses.members.insert((owner, member), Rc::clone(&job.inputs));
                    if cyclic {
                        uses.member_cycles.insert((owner, member));
                    }
                }
                Key::Authored(index) => {
                    let info = &self.shared.closures[index];
                    let suffix = info.within.clone().unwrap_or_default();
                    if cyclic {
                        uses.authored_cycles
                            .entry(info.node)
                            .or_default()
                            .insert(suffix.clone());
                    }
                    uses.authored
                        .entry(info.node)
                        .or_default()
                        .insert(suffix, Rc::clone(&job.inputs));
                }
            }
        }
        uses
    }
}

pub(super) fn discover<'a>(
    snapshot: &'a LoweringSnapshot<'a>,
    foreign: &'a crate::hir::runtime::ForeignTable,
    shared: &'a Shared,
) -> Uses {
    let probe = shared.builder(snapshot, foreign, Copy::default());
    let mut pending = table_bodies(snapshot, shared, &probe);
    let mut member_scope: FxHashMap<NodeId, bool> =
        pending.iter().map(|(node, _)| (*node, true)).collect();
    for info in &shared.closures {
        if info.source == ClosureSource::Authored && probe.is_a_literal_method(info.node) {
            member_scope.insert(info.node, true);
        }
    }
    let mut authored: FxHashMap<NodeId, FxHashMap<String, usize>> = FxHashMap::default();
    for (index, info) in shared.closures.iter().enumerate() {
        if info.source == ClosureSource::Authored
            && info.refusal.is_none()
            && !info.captures.is_empty()
            && in_member(&probe, info.node, &mut member_scope)
        {
            pending.push((info.node, Body::Authored(index)));
            authored
                .entry(info.node)
                .or_default()
                .insert(info.within.clone().unwrap_or_default(), index);
        }
    }
    let mut order = Vec::new();
    let mut jobs = FxHashMap::default();
    for (node, body) in pending {
        let key = match body {
            Body::Table { owner, .. } => Key::Member(owner, node),
            Body::Authored(index) => Key::Authored(index),
        };
        order.push(key);
        jobs.insert(key, Job::new(body));
    }
    Resolver {
        snapshot,
        foreign,
        shared,
        graph: RefCell::new(Graph {
            jobs,
            ..Graph::default()
        }),
        authored,
    }
    .settle(order)
}

fn table_bodies(
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    probe: &FuncBuilder<'_>,
) -> Vec<(NodeId, Body)> {
    let env = &shared.hierarchy.literal_environments;
    let literals: std::collections::BTreeSet<_> = env
        .members
        .values()
        .flatten()
        .filter_map(|(member, _)| probe.syntactic_parent(*member))
        .collect();
    let mut bodies = Vec::new();
    for literal in literals {
        let Some(form) = shared.hierarchy.literal_methods.allocation(literal) else {
            continue;
        };
        for copy in
            super::body_entries::literal_capture_copies(snapshot, shared, probe, literal, form)
        {
            let owner = copy.instance;
            let copy = Rc::new(copy);
            bodies.extend(
                env.members(owner)
                    .iter()
                    .filter(|(member, _)| probe.syntactic_parent(*member) == Some(literal))
                    .map(|&(member, _)| {
                        (
                            member,
                            Body::Table {
                                literal,
                                owner,
                                copy: Rc::clone(&copy),
                            },
                        )
                    }),
            );
        }
    }
    bodies
}

fn in_member(probe: &FuncBuilder<'_>, node: NodeId, cache: &mut FxHashMap<NodeId, bool>) -> bool {
    let mut path = Vec::new();
    let mut next = Some(node);
    let within = loop {
        let Some(at) = next else {
            break false;
        };
        if let Some(&known) = cache.get(&at) {
            break known;
        }
        path.push(at);
        next = probe.node(at).parent;
    };
    cache.extend(path.into_iter().map(|at| (at, within)));
    within
}

impl Resolver<'_> {
    fn probe(&self, copy: Copy) -> FuncBuilder<'_> {
        let mut builder = self.shared.builder(self.snapshot, self.foreign, copy);
        builder.capture_resolver = Some(self);
        builder.sort_helpers = super::array_sort::Registry::default();
        builder.key_answers = super::key_answers::Registry::default();
        builder
    }

    fn build(&self, key: Key, body: &Body) -> (FxHashSet<u32>, usize) {
        let mut inputs = FxHashSet::default();
        let mut candidates = 0;
        match (key, body) {
            (Key::Member(owner, member), Body::Table { literal, copy, .. }) => {
                let variants = std::iter::once(copy.ordinary.clone()).chain(
                    self.shared.naming.raising.contains(&member).then(|| Copy {
                        raises: true,
                        ..copy.raising.clone()
                    }),
                );
                for copy in variants {
                    let mut builder = self.probe(copy);
                    let Ok(info) = builder.literal_capture_info(member) else {
                        continue;
                    };
                    candidates = candidates.max(info.captures.len());
                    builder.capture_requests = Some(Requests::new(&info));
                    // A refusal can occur after reading an enclosing binding.
                    // Keep the requests, and let final lowering report its own
                    // diagnostic at the actual failing operation.
                    let _ = builder.lower_method_of(*literal, member, Some(owner));
                    inputs.extend(builder.take_capture_requests());
                }
            }
            (Key::Authored(index), Body::Authored(_)) => {
                let info = &self.shared.closures[index];
                let mut builder = self.probe(super::closure_bodies::closure_copy(info, false));
                builder.capture_requests = Some(Requests::new(info));
                builder.retyped_symbols =
                    super::closure_bodies::closure_aliases(self.snapshot, &builder.closures, index);
                candidates = info.captures.len();
                let built = builder.lower_closure(index, info);
                inputs = builder.take_capture_requests();
                if built.is_err() {
                    // This body did not reach its end. Its partial requests
                    // cannot change a stored callable field into a table slot.
                    inputs.extend(info.captures.iter().map(|capture| capture.symbol));
                }
            }
            _ => unreachable!("capture jobs retain their body identity"),
        }
        (inputs, candidates)
    }
}

/// Store captures only on the layout that owns the literal's implementation.
/// A shared interface may instead be a view of another implementation whose
/// layout has no such field. Consider both interface edges and value flow:
/// a conditional can use one arm's type for both arms even when neither is
/// an interface. The alternate supplier must still fit the public layout.
pub(super) fn collect(
    probe: &FuncBuilder<'_>,
    hierarchy: &mut Hierarchy,
    candidates: Vec<(TypeId, NodeId, PropertyKey)>,
) {
    if candidates.is_empty() {
        return;
    }
    let concrete = |ty| allocation_owner(probe, hierarchy, ty);
    let shared: FxHashSet<_> = hierarchy
        .implements
        .iter()
        .flat_map(|(&supplier, faces)| {
            let supplier = concrete(supplier);
            faces.iter().copied().filter(move |face| *face != supplier)
        })
        .collect();
    let snapshot = probe.snapshot;
    let mut environments = Environments::default();
    for (form, member, name) in candidates {
        if class_symbol(snapshot, form).is_some()
            || hierarchy.literal_methods.has_multiple_allocations(form)
        {
            continue;
        }
        let instances = if crate::hir::instantiate::is_an_anonymous_record(snapshot, form) {
            hierarchy
                .template_instances
                .get(&form)
                .map_or(&[][..], Vec::as_slice)
        } else {
            &[]
        };
        for owner in std::iter::once(form).chain(instances.iter().copied()) {
            if !literal_member_is_storage(snapshot, hierarchy, owner, &name)
                && !shared.contains(&owner)
                && !hierarchy.access_families.reaching(owner).any(|supplier| {
                    let supplier = concrete(supplier);
                    // Source flow includes the checker form before a copy
                    // substitutes its record. It describes this allocation.
                    supplier != owner && supplier != form
                })
            {
                environments.insert(owner, member);
            }
        }
    }
    hierarchy.literal_environments = environments;
}

/// A contextual literal can contribute several checker records to inference.
/// The records borrowing its bodies do not allocate another implementation.
fn allocation_owner(probe: &FuncBuilder<'_>, hierarchy: &Hierarchy, ty: TypeId) -> TypeId {
    if hierarchy.literal_methods.contains(ty) || hierarchy.faces.contains(&ty) {
        return ty;
    }
    let Some(TypeKind::Object { properties }) = probe
        .snapshot
        .types
        .get(ty.0 as usize)
        .map(|record| &record.kind)
    else {
        return ty;
    };
    let mut allocations = properties
        .iter()
        .filter_map(|property| property.declaration)
        .filter_map(|declaration| probe.syntactic_parent(declaration))
        .filter_map(|literal| hierarchy.literal_methods.allocation(literal));
    match allocations.next() {
        Some(owner) if allocations.all(|other| other == owner) => owner,
        _ => ty,
    }
}

#[derive(Debug, Default)]
pub(super) struct Environments {
    members: FxHashMap<TypeId, Vec<(NodeId, TypeId)>>,
    count: u32,
    uses: Uses,
}

impl Environments {
    pub(super) fn authored_cycle(&self, info: &ClosureInfo) -> bool {
        info.source == ClosureSource::Authored
            && self
                .uses
                .authored_cycles
                .get(&info.node)
                .is_some_and(|copies| copies.contains(info.within.as_deref().unwrap_or("")))
    }

    pub(super) fn settle(&mut self, uses: Uses) {
        self.members.retain(|owner, fields| {
            fields.retain(|(member, _)| {
                uses.for_member(*owner, *member)
                    .is_none_or(|symbols| !symbols.is_empty())
            });
            !fields.is_empty()
        });
        self.uses = uses;
    }

    pub(super) fn settle_authored(&self, closures: &mut [ClosureInfo]) {
        for info in closures {
            if let Some(symbols) = self.uses.for_authored(info) {
                info.captures
                    .retain(|capture| symbols.contains(&capture.symbol));
            }
        }
    }

    fn insert(&mut self, owner: TypeId, member: NodeId) {
        let members = self.members.entry(owner).or_default();
        if members.iter().any(|(node, _)| *node == member) {
            return;
        }
        let environment = crate::hir::SYNTHETIC_MEMBER_ENVIRONMENTS + self.count;
        assert!(environment < crate::hir::SYNTHETIC_OBJC_STATES);
        members.push((member, TypeId(environment)));
        self.count += 1;
    }

    fn members(&self, owner: TypeId) -> &[(NodeId, TypeId)] {
        self.members.get(&owner).map_or(&[], Vec::as_slice)
    }

    pub(super) fn fields(&self, owner: TypeId) -> impl Iterator<Item = Field> + '_ {
        self.members(owner).iter().map(move |&(member, ty)| Field {
            name: key(member),
            ty: HirType::Managed(ManagedType::Object(ty)),
            readonly: true,
            declared_by: Some(owner),
            written: None,
        })
    }

    fn environment(&self, owner: TypeId, member: NodeId) -> Option<TypeId> {
        self.members(owner)
            .iter()
            .find_map(|&(node, ty)| (member == node).then_some(ty))
    }
}

fn key(member: NodeId) -> PropertyKey {
    PropertyKey::Private(format!("#@environment{}", member.0))
}

pub(super) fn internal_field(field: &Field) -> bool {
    matches!(&field.ty, HirType::Managed(ManagedType::Object(ty)) if crate::hir::is_member_environment(*ty))
}

fn is_captured_array(func: &Func, value: ValueId) -> bool {
    if !matches!(
        func.value(value).ty,
        HirType::Managed(ManagedType::Array(_))
    ) {
        return false;
    }
    let mut pending = vec![value];
    let mut seen = FxHashSet::default();
    while let Some(value) = pending.pop() {
        for source in crate::hir::carried_values(func, value) {
            if !seen.insert(source) {
                continue;
            }
            if let OpKind::FieldGet { object, .. } = func.value(source).kind {
                if matches!(func.value(object).ty, HirType::Managed(ManagedType::Object(ty))
                    if crate::hir::is_member_environment(ty))
                {
                    return true;
                }
                pending.push(object);
            }
        }
    }
    false
}

fn layout(ty: TypeId, fields: Vec<Field>) -> Layout {
    Layout {
        types: vec![ty],
        name: format!(
            "MemberEnvironment{}",
            ty.0 - crate::hir::SYNTHETIC_MEMBER_ENVIRONMENTS
        ),
        interfaces: Vec::new(),
        fields,
        methods: std::collections::BTreeMap::new(),
        base: None,
    }
}

impl FuncBuilder<'_> {
    pub(super) fn validate_literal_indexed_stores(
        &self,
        member: NodeId,
        func: &Func,
    ) -> Result<(), Diagnostic> {
        if crate::hir::bounds::indexed_store_may_make_holes(func, |_, value| {
            is_captured_array(func, value)
                && !crate::hir::holes::values::holds_values(&func.value(value).ty)
        }) {
            return Err(self.unsupported(
                member,
                "an indexed write through a captured array that may leave holes (see #488)",
            ));
        }
        Ok(())
    }

    /// Record the value the operation actually examines, even if its machine
    /// representation makes the test fold. A written present assertion ends
    /// that obligation.
    pub(super) fn observe_indexed_absence(&mut self, mut node: NodeId, value: ValueId) {
        let kind = &self.values[value.0 as usize].kind;
        if !(matches!(
            kind,
            OpKind::ArrayGet { checked: true, .. } | OpKind::BlockParam(_)
        ) || crate::hir::carried_source(kind).is_some())
        {
            return;
        }
        loop {
            match self.kind_of(node) {
                Some(syntax::NON_NULL_EXPRESSION) => return,
                Some(
                    syntax::PARENTHESIZED_EXPRESSION
                    | syntax::AS_EXPRESSION
                    | syntax::TYPE_ASSERTION_EXPRESSION
                    | syntax::SATISFIES_EXPRESSION,
                ) => {
                    let Some(inner) = self.children(node).first().copied() else {
                        return;
                    };
                    node = inner;
                }
                _ => break,
            }
        }
        self.arrivals.pending_indexed_absence.push(value);
    }

    fn indexed_read_destination_admits_absence(&self, mut value: NodeId) -> bool {
        while let Some(parent) = self.syntactic_parent(value) {
            match self.kind_of(parent) {
                Some(
                    syntax::PARENTHESIZED_EXPRESSION
                    | syntax::AS_EXPRESSION
                    | syntax::TYPE_ASSERTION_EXPRESSION
                    | syntax::SATISFIES_EXPRESSION,
                ) => value = parent,
                Some(syntax::BINARY_EXPRESSION) => {
                    let children = self.children(parent);
                    let [left, operator, _] = children.as_slice() else {
                        return false;
                    };
                    if self.kind_of(*operator) != Some(syntax::QUESTION_QUESTION_TOKEN) {
                        return false;
                    }
                    if *left == value {
                        return false;
                    }
                    value = parent;
                }
                Some(syntax::CONDITIONAL_EXPRESSION)
                    if self.children(parent).first() != Some(&value) =>
                {
                    value = parent;
                }
                _ => {
                    return self
                        .checked_index_destination(parent)
                        .is_some_and(|ty| self.admits_undefined(Some(ty)));
                }
            }
        }
        false
    }

    /// Only destinations of the read itself. For example, a method's return
    /// says nothing about its receiver, and an erased slot may exclude
    /// undefined in its written type.
    fn checked_index_destination(&self, destination: NodeId) -> Option<TypeId> {
        match self.kind_of(destination)? {
            syntax::RETURN_STATEMENT => {
                let owner = self.enclosing_callable(destination)?;
                let checked = *self.snapshot.node_types.get(&owner)?;
                if self.kind_of(owner) == Some(syntax::GET_ACCESSOR) {
                    return Some(checked);
                }
                let TypeKind::Function(signature) =
                    self.snapshot.types.get(checked.0 as usize)?.kind
                else {
                    return None;
                };
                Some(
                    self.snapshot
                        .signatures
                        .get(signature.0 as usize)?
                        .return_type,
                )
            }
            syntax::PROPERTY_ASSIGNMENT => {
                let literal = self.syntactic_parent(destination)?;
                let outer = self
                    .contextual_type(literal, 1)
                    .or_else(|| self.type_of(literal))?;
                let HirType::Managed(ManagedType::Object(ty)) = outer else {
                    return None;
                };
                let key = self.property_key(*self.children(destination).first()?)?;
                Some(super::interfaces::property(self.snapshot, ty, &key)?.ty)
            }
            syntax::VARIABLE_DECLARATION => self
                .children(destination)
                .into_iter()
                .find(|&node| self.kind_of(node).is_some_and(syntax::is_type_node))
                .and_then(|node| self.snapshot.node_types.get(&node))
                .or_else(|| self.snapshot.node_types.get(&destination))
                .copied(),
            _ => None,
        }
    }

    fn literal_capture_info(&self, member: NodeId) -> Result<ClosureInfo, Diagnostic> {
        let index = self
            .capture_index(member, super::ClosureSource::has_authored_captures)
            .ok_or_else(|| self.unsupported(member, "a literal member without its capture plan"))?;
        let info = &self.closures[index];
        if let Some(reason) = info.refusal {
            return Err(self.unsupported(member, reason));
        }
        Ok(info.clone())
    }

    fn literal_captures(&self, owner: TypeId, member: NodeId) -> Result<ClosureInfo, Diagnostic> {
        let mut info = self.literal_capture_info(member)?;
        if let Some(symbols) = self
            .hierarchy
            .literal_environments
            .uses
            .for_member(owner, member)
        {
            info.captures
                .retain(|capture| symbols.contains(&capture.symbol));
        }
        Ok(info)
    }

    fn take_capture_requests(&mut self) -> FxHashSet<u32> {
        self.capture_requests
            .take()
            .map_or_else(FxHashSet::default, |requests| requests.used.into_inner())
    }

    pub(super) fn capture_plan_cycle(&self, at: NodeId) -> Diagnostic {
        self.unsupported(at, "a cycle between literal member capture plans")
    }

    pub(super) fn initialize_literal_environment(
        &mut self,
        owner: TypeId,
        member: NodeId,
        receiver: ValueId,
        owner_layout: &Layout,
    ) -> Result<(), Diagnostic> {
        let Some(ty) = self
            .hierarchy
            .literal_environments
            .environment(owner, member)
        else {
            return Ok(());
        };
        if self
            .hierarchy
            .literal_environments
            .uses
            .member_cycles
            .contains(&(owner, member))
        {
            return Err(self.capture_plan_cycle(member));
        }
        let field = owner_layout.index_of_key(&key(member)).ok_or_else(|| {
            self.unsupported(member, "a literal receiver without its capture field")
        })?;
        let mut info = self.literal_captures(owner, member)?;
        if let Some(resolver) = self.capture_resolver
            && let Some(symbols) = resolver.request(Key::Member(owner, member))
        {
            info.captures
                .retain(|capture| symbols.contains(&capture.symbol));
        }
        if info.captures.is_empty() {
            return Ok(());
        }
        let origin = self.origin(member);
        let environment = self.allocate(HirType::Managed(ManagedType::Object(ty)), &origin);
        let fields = self.store_captures(environment, &info, &origin)?;
        self.layouts.push(layout(ty, fields));
        self.field_set(receiver, field, environment, &origin);
        Ok(())
    }

    pub(super) fn bind_literal_environment(&mut self, member: NodeId) -> Result<(), Diagnostic> {
        let Some(receiver) = self.this else {
            return Ok(());
        };
        let HirType::Managed(ManagedType::Object(owner)) = self.values[receiver.0 as usize].ty
        else {
            return Ok(());
        };
        let Some(ty) = self
            .hierarchy
            .literal_environments
            .environment(owner, member)
        else {
            return Ok(());
        };
        let owner_layout = self.layout_of(member, owner)?;
        let field = owner_layout.index_of_key(&key(member)).ok_or_else(|| {
            self.unsupported(member, "a literal receiver without its capture field")
        })?;
        let info = self.literal_captures(owner, member)?;
        let origin = self.origin(member);
        let environment = self.push(
            OpKind::FieldGet {
                object: receiver,
                field,
            },
            HirType::Managed(ManagedType::Object(ty)),
            origin.clone(),
        );
        let fields = self.bind_captures(environment, &info, &origin)?;
        self.layouts.push(layout(ty, fields));
        self.in_closure = true;
        Ok(())
    }
}
