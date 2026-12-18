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

use nts_semantic_schema::value_transfers::{self, Transfer, TransferContext};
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
        let context = LayoutSite {
            probe,
            literals: &literal_owner,
        };
        let reached = reachable_sites(probe);
        let mut raw = Vec::new();
        for (index, _) in (0..=u32::MAX).zip(&probe.snapshot.nodes) {
            let at = NodeId(index);
            if reached.contains(at) {
                graph.site = Some(at);
                value_transfers::at_site(probe.snapshot, &context, at, &mut raw);
                for transfer in raw.drain(..) {
                    match transfer {
                        Transfer::Value { source, target } => graph.transfer(source, Some(target)),
                        Transfer::Payload {
                            source,
                            target,
                            site,
                        } => {
                            graph.container_transfer(site, source, target);
                        }
                        Transfer::Throw(source) => {
                            graph.transfers.thrown.entry(source).or_insert(at);
                        }
                    }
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

/// Layout planning supplies the owner chosen by object allocation.
struct LayoutSite<'p, 's, 'l> {
    probe: &'p FuncBuilder<'s>,
    literals: &'l FxHashMap<NodeId, TypeId>,
}

impl TransferContext for LayoutSite<'_, '_, '_> {
    fn literal_type(&self, at: NodeId) -> Option<TypeId> {
        self.literals.get(&at).copied()
    }

    fn declared_result(&self, callable: NodeId) -> Option<TypeId> {
        super::super::generics::declared_signature(self.probe.snapshot, callable)
            .map(|signature| signature.return_type)
    }

    fn names_a_member(&self, at: NodeId) -> bool {
        super::snapshot_queries::names_a_member(self.probe.snapshot, at)
    }

    fn enclosing_callable(&self, at: NodeId) -> Option<NodeId> {
        self.probe.enclosing_callable(at)
    }

    fn child_slots<const N: usize>(&self, at: NodeId) -> Option<[Option<NodeId>; N]> {
        self.probe.child_slots(at)
    }

    fn is_invocation(&self, at: NodeId) -> bool {
        self.probe.invocation(at).is_some()
    }

    fn arguments_of(&self, at: NodeId) -> Vec<NodeId> {
        self.probe.arguments_of(at)
    }

    fn property_key(&self, at: NodeId) -> Option<super::PropertyKey> {
        self.probe.property_key(at)
    }

    fn property_type(&self, receiver: TypeId, key: &super::PropertyKey) -> Option<TypeId> {
        interfaces::property(self.probe.snapshot, receiver, key).map(|property| property.ty)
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
            return value_transfers::array_element(probe.snapshot, receiver);
        }
        None
    }

    fn indexed_receiver(&self, access: NodeId) -> Option<NodeId> {
        let member = self.probe.member_reference(access)?;
        member.indexed.then_some(member.receiver)
    }

    fn explicit_this(&self, at: NodeId) -> Option<(NodeId, TypeId)> {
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
            return Some((*receiver, this_type));
        }
        None
    }

    fn method_receiver(&self, at: NodeId) -> Option<NodeId> {
        let site = self.probe.call_site(at)?;
        self.probe
            .member_access(site.callee)
            .map(|(receiver, _)| receiver)
    }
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
