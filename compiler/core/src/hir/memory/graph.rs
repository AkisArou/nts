//! Sparse inclusion solver. Events carry one new object, or a changed payload;
//! loads/stores materialize only the slots they actually touch. No all-pairs
//! closure and no iteration over hash tables determines a published answer.

use std::collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry};
use std::num::NonZeroUsize;

use super::super::HirType;
use super::super::contents::{Tags, Unknown, ValueFact};
use super::Reason;
use super::id_set::IdSet;

pub(super) type Node = usize;
pub(super) type Object = usize;
/// A reference supplied through an unobserved route.
pub(super) const OUTSIDE: Object = 0;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Slot {
    Field(String),
    Elements,
    Keys,
    Values,
    Backing,
    Raised,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{contents::Tags, facts::Facts};

    fn allocated(graph: &mut Graph, label: &str) -> (Node, Object) {
        allocated_in(graph, label, None, 0)
    }

    fn allocated_in(
        graph: &mut Graph,
        label: &str,
        site: Option<usize>,
        context: usize,
    ) -> (Node, Object) {
        let node = graph.node();
        let object = graph.object(
            ObjectInfo {
                label: label.to_owned(),
                site,
                context,
                instance: Instance::Recent,
                open: false,
            },
            node,
        );
        (node, object)
    }

    #[test]
    fn inclusions_do_not_unify_their_sources() {
        let mut graph = Graph::new(10_000, 1_000);
        let (left, a) = allocated(&mut graph, "left");
        let (right, b) = allocated(&mut graph, "right");
        let join = graph.node();
        graph.copy(left, join);
        graph.copy(right, join);
        graph.solve();
        assert_eq!(graph.values[left].objects, IdSet::from([a]));
        assert_eq!(graph.values[right].objects, IdSet::from([b]));
        assert_eq!(graph.values[join].objects, IdSet::from([a, b]));
    }

    /// Two sets that overflow separately but both may hold the universal
    /// outside object stay two classes: a sentinel joins none.
    #[test]
    fn the_outside_object_never_joins_a_weak_class() {
        let mut graph = Graph::new(10_000, 1_000);
        graph.alias_limit = 1;
        let mut classes = Vec::new();
        for side in ["left", "right"] {
            let (first, a) = allocated(&mut graph, &format!("{side}-a"));
            let (second, b) = allocated(&mut graph, &format!("{side}-b"));
            let join = graph.node();
            graph.insert(join, 0);
            graph.copy(first, join);
            graph.copy(second, join);
            graph.solve();
            assert!(graph.is_widened(a) && graph.is_widened(b));
            assert!(graph.values[join].objects.contains(0));
            classes.push(graph.representative(a));
        }
        assert!(!graph.is_widened(0));
        assert_eq!(graph.class_members(0), [0]);
        assert_ne!(classes[0], classes[1]);
    }

    /// Every literal string points at the immortal sentinel. A sentinel never
    /// joins a weak class, so nothing migrates its users and none are kept;
    /// an ordinary object still records each user.
    #[test]
    fn a_sentinel_keeps_no_users_and_an_ordinary_object_keeps_each() {
        let mut graph = Graph::new(10_000, 1_000);
        let (literal, immortal) = allocated(&mut graph, "immortal");
        graph.sentinel(immortal);
        let (owner, object) = allocated(&mut graph, "owner");
        let strings: Vec<_> = (0..20).map(|_| graph.node()).collect();
        for &string in &strings {
            graph.insert(string, immortal);
            graph.insert(string, object);
        }
        graph.copy(literal, owner);
        graph.solve();
        assert!(graph.users[immortal].is_empty());
        assert!(graph.users[OUTSIDE].is_empty());
        for &string in &strings {
            assert!(graph.values[string].objects.contains(immortal));
            assert!(graph.users[object].contains(string));
        }
        assert!(graph.users[object].contains(owner));
        assert!(graph.values[owner].objects.contains(immortal));
    }

    #[test]
    fn loads_discover_late_stores_and_an_unseen_writer_poisons_old_facts() {
        let mut graph = Graph::new(10_000, 1_000);
        let (owner, _) = allocated(&mut graph, "owner");
        let scalar = graph.node();
        graph.payload(scalar, ValueFact::number(Facts::constant(3.0)));
        let read = graph.node();
        graph.load(owner, Slot::Values, read);
        graph.store(owner, Slot::Values, scalar);
        graph.solve();
        assert!(
            graph
                .payload_fact(read)
                .is_some_and(|fact| fact.has_only(Tags::NUMBER))
        );
        graph.open(owner);
        graph.solve();
        assert_eq!(
            graph.payload_fact(read),
            Some(ValueFact::Unknown(Unknown::OpenWriterSet))
        );
    }

    #[test]
    fn recent_and_older_slots_are_both_visible_without_strong_updates() {
        let mut graph = Graph::new(10_000, 1_000);
        let (recent, a) = allocated(&mut graph, "recent");
        let (older, b) = allocated(&mut graph, "older");
        graph.join_instances(a, b);
        let (old_value, old_object) = allocated(&mut graph, "old-value");
        let (new_value, new_object) = allocated(&mut graph, "new-value");
        graph.store(older, Slot::Elements, old_value);
        graph.store(recent, Slot::Elements, new_value);
        let read = graph.node();
        graph.load(recent, Slot::Elements, read);
        graph.solve();
        assert_eq!(
            graph.values[read].objects,
            IdSet::from([old_object, new_object])
        );
    }

    #[test]
    fn widening_preserves_old_loads_future_stores_and_every_origin() {
        let mut graph = Graph::new(100_000, 10_000);
        graph.alias_limit = 2;
        let owners: Vec<_> = (0..3)
            .map(|at| allocated(&mut graph, &format!("owner-{at}")))
            .collect();
        let (first, a) = allocated(&mut graph, "first");
        let (last, b) = allocated(&mut graph, "last");
        let read = graph.node();
        graph.store(owners[0].0, Slot::Elements, first);
        graph.load(owners[0].0, Slot::Elements, read);
        graph.solve();
        let merged = graph.node();
        for &(value, _) in &owners {
            graph.copy(value, merged);
        }
        graph.solve();
        graph.store(owners[2].0, Slot::Elements, last);
        graph.solve();
        assert!(graph.failure.is_none());
        let class = graph.representative(owners[0].1);
        assert!(
            owners
                .iter()
                .all(|(_, object)| graph.representative(*object) == class)
        );
        assert_eq!(graph.values[read].objects, IdSet::from([a, b]));
        assert_eq!(graph.members[class].len(), 3);
        graph.open(owners[1].0);
        graph.solve();
        assert_eq!(
            graph.payload_fact(read),
            Some(ValueFact::Unknown(Unknown::OpenWriterSet))
        );
    }

    #[test]
    fn dense_weak_field_unions_have_bounded_sets_and_linear_work() {
        for n in [16, 32, 64] {
            let mut graph = Graph::new(1_000_000, 100_000);
            let owners = graph.node();
            let children = graph.node();
            for at in 0..n {
                let (owner, _) = allocated(&mut graph, &format!("owner-{at}"));
                let (child, _) = allocated(&mut graph, &format!("child-{at}"));
                graph.copy(owner, owners);
                graph.copy(child, children);
            }
            graph.store(owners, Slot::Elements, children);
            let read = graph.node();
            graph.load(owners, Slot::Elements, read);
            graph.solve();
            assert!(graph.failure.is_none(), "n={n}: {:?}", graph.failure);
            assert!(
                graph
                    .values
                    .iter()
                    .all(|value| value.objects.len() <= graph.alias_limit)
            );
            assert!(graph.work <= 160 * n, "n={n}: {} work", graph.work);
            assert!(
                graph
                    .classes()
                    .iter()
                    .map(|(_, members)| members.len())
                    .sum::<usize>()
                    >= 2 * n - 14
            );
        }
    }

    #[test]
    fn cyclic_stores_cannot_reenter_a_class_migration() {
        let mut graph = Graph::new(100_000, 10_000);
        graph.alias_limit = 2;
        let values: Vec<_> = (0..16)
            .map(|at| allocated(&mut graph, &format!("cyclic-{at}")))
            .collect();
        for at in 0..values.len() {
            graph.store(
                values[at].0,
                Slot::Elements,
                values[(at + 1) % values.len()].0,
            );
            graph.store(
                values[at].0,
                Slot::Elements,
                values[(at + 3) % values.len()].0,
            );
        }
        graph.solve();
        let joined = graph.node();
        for &(value, _) in &values {
            graph.copy(value, joined);
        }
        graph.solve();
        assert!(graph.failure.is_none());
        assert!(
            graph
                .slots
                .keys()
                .all(|(owner, _)| graph.representative(*owner) == *owner)
        );
        for (node, value) in graph.values.iter().enumerate() {
            assert!(value.objects.len() <= graph.alias_limit);
            assert!(
                value
                    .objects
                    .iter()
                    .all(|object| graph.representative(*object) == *object
                        && (graph.sentinels[*object] || graph.users[*object].contains(node)))
            );
        }
    }

    #[test]
    fn distributed_cycles_widen_once_and_never_refill_precise_sets() {
        for n in [16, 32, 64] {
            let mut graph = Graph::new(100_000, 10_000);
            let nodes: Vec<_> = (0..n)
                .map(|at| allocated(&mut graph, &format!("cycle-{at}")).0)
                .collect();
            for at in 0..n {
                graph.copy(nodes[at], nodes[(at + 1) % n]);
            }
            graph.solve();
            assert!(graph.failure.is_none());
            assert!(
                graph
                    .values
                    .iter()
                    .all(|value| value.changes <= graph.alias_limit + 1)
            );
            assert!(
                graph
                    .values
                    .iter()
                    .all(|value| value.weak.is_some() && value.objects.len() == 1)
            );
            assert!(graph.work <= 120 * n, "n={n}: {} work", graph.work);
            let maximum = graph
                .values
                .iter()
                .map(|value| value.changes)
                .max()
                .unwrap_or(0);
            for (at, node) in nodes.iter().copied().enumerate() {
                let (new_value, _) = allocated(&mut graph, &format!("later-{at}"));
                graph.copy(new_value, node);
            }
            graph.solve();
            assert!(graph.failure.is_none());
            assert_eq!(
                graph
                    .values
                    .iter()
                    .map(|value| value.changes)
                    .max()
                    .unwrap_or(0),
                maximum
            );
            assert!(graph.work <= 200 * n, "n={n}: {} work", graph.work);
        }
    }

    #[test]
    fn qualified_weak_aliases_keep_cross_activation_holds() {
        use super::super::lifetime::{self, Bound, Context, Exposure, Step};

        let contexts = [
            Context {
                parent: None,
                ancestors: &[],
                key: "caller",
                fallback: false,
                interval: Err("no caller"),
            },
            Context {
                parent: Some(0),
                ancestors: &[0],
                key: "callee",
                fallback: false,
                interval: Err("its calls can repeat"),
            },
            Context {
                parent: Some(0),
                ancestors: &[0],
                key: "closure:merged",
                fallback: false,
                interval: Err("its calls may reenter"),
            },
        ];
        let published = Bound::Outside(Reason::Outside("module slot".to_owned()));
        for (case, expected, stored) in [
            ("borrowed", Bound::Frame(1), false),
            ("published widened value", published.clone(), false),
            ("held by caller", Bound::Frame(0), true),
            ("captured by global", published.clone(), true),
            ("returned by merged closure", Bound::Frame(0), false),
        ] {
            let origin = if case == "returned by merged closure" {
                2
            } else {
                1
            };
            let mut graph = Graph::new(10_000, 1_000);
            graph.preserve_lifetime_scopes();
            graph.alias_limit = 1;
            let mut allocation = |context, index| {
                allocated_in(&mut graph, &format!("object-{index}"), Some(index), context)
            };
            let caller = allocation(0, 0);
            let caller_peer = allocation(0, 1);
            let child = allocation(origin, 2);
            let child_peer = allocation(origin, 3);

            // Real cross-activation stores still constrain the child after
            // the owner's slot and its prior watches migrate into a class.
            let slot = Slot::Field("captured".to_owned());
            let loaded = graph.node();
            graph.load(caller_peer.0, slot.clone(), loaded);
            if stored {
                graph.store(caller.0, slot, child.0);
            }

            // A shared consumer sees both activations, and each overflows.
            let shared = graph.node();
            for node in [caller.0, child.0, child_peer.0, caller_peer.0] {
                graph.copy(node, shared);
            }
            graph.solve();
            assert!(graph.is_widened(caller.1) && graph.is_widened(child.1));
            assert_ne!(
                graph.representative(caller.1),
                graph.representative(child.1)
            );
            let roots = match case {
                "published widened value" => {
                    vec![(shared, Exposure::Outside("module slot".to_owned()))]
                }
                "captured by global" => {
                    // The owning environment is published via a global.
                    vec![(caller_peer.0, Exposure::Outside("module slot".to_owned()))]
                }
                "returned by merged closure" => vec![(child_peer.0, Exposure::Returned(2))],
                _ => Vec::new(),
            };
            let result = lifetime::analyze(&mut graph, &contexts, &roots);
            assert!(graph.failure.is_none(), "{case}: {:?}", graph.failure);
            for object in [child.1, child_peer.1] {
                assert_eq!(result.bounds[object], expected, "{case}");
                if stored {
                    assert!(
                        matches!(result.steps[result.witnesses[object]], Step::Stored { .. }),
                        "{case}"
                    );
                }
            }
            if stored {
                assert_eq!(
                    graph.values[loaded].objects,
                    IdSet::from([graph.representative(child.1)]),
                    "{case}"
                );
            }
        }
    }

    #[test]
    fn numeric_cycles_widen_without_losing_their_tags() {
        for n in [16, 32, 64] {
            let mut graph = Graph::new(100_000, 10_000);
            let nodes: Vec<_> = (0..n)
                .map(|at| {
                    let node = graph.node();
                    graph.payload(node, ValueFact::number(Facts::constant(f64::from(at))));
                    node
                })
                .collect();
            for (at, &node) in nodes.iter().enumerate() {
                graph.copy(node, nodes[(at + 1) % nodes.len()]);
            }
            graph.solve();
            assert!(graph.failure.is_none());
            assert!(nodes.iter().all(|&node| {
                graph
                    .payload_fact(node)
                    .is_some_and(|fact| fact.has_only(Tags::NUMBER))
            }));
            assert!(
                graph
                    .payloads
                    .iter()
                    .all(|payload| payload.changes <= graph.alias_limit + 4)
            );
            assert!(
                graph.work <= 100 * nodes.len(),
                "n={n}: {} work",
                graph.work
            );
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Instance {
    Recent,
    Summary,
}

#[derive(Debug, Clone)]
pub(super) struct ObjectInfo {
    pub label: String,
    pub site: Option<usize>,
    pub context: usize,
    pub instance: Instance,
    pub open: bool,
}

/// Allocation activations have independent lifetime seeds. External storage
/// has its own contract, even when it is first observed in that activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    Unqualified,
    Allocation(usize),
    External(usize),
}

#[derive(Debug, Clone)]
enum Weak {
    One(Scope, Object),
    Many(BTreeMap<Scope, Object>),
}

impl Weak {
    fn get(&self, scope: Scope) -> Option<Object> {
        match self {
            Self::One(only, object) => (*only == scope).then_some(*object),
            Self::Many(classes) => classes.get(&scope).copied(),
        }
    }

    /// Keep a handle to the class. Union-find resolves it after migrations.
    fn remember(&mut self, scope: Scope, object: Object) -> Option<Object> {
        if let Some(previous) = self.get(scope) {
            return Some(previous);
        }
        match self {
            Self::One(only, first) => {
                *self = Self::Many(BTreeMap::from([(*only, *first), (scope, object)]));
            }
            Self::Many(classes) => {
                classes.insert(scope, object);
            }
        }
        None
    }

    fn len(&self) -> usize {
        match self {
            Self::One(..) => 1,
            Self::Many(classes) => classes.len(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Value {
    pub objects: IdSet,
    pub changes: usize,
    /// Out of line: few nodes ever widen.
    weak: Option<Box<Weak>>,
    copies: IdSet,
    seen: IdSet,
    watches: Option<NonZeroUsize>,
    payload: Option<NonZeroUsize>,
    opened: bool,
}

#[derive(Debug)]
struct Payload {
    fact: ValueFact,
    changes: usize,
    queued: bool,
}

#[derive(Debug, Clone)]
pub(super) enum Watch {
    Load { slot: Slot, into: Node },
    Store { slot: Slot, from: Node },
}

#[derive(Debug, Clone, Copy)]
enum Event {
    Object(Node, Object),
    Payload(Node),
    Open(Object),
}

/// Summary objects that never join a weak class: see `Graph::sentinels`.
pub(super) const SENTINELS: usize = 2;

#[derive(Debug)]
pub(super) struct Graph {
    pub event: Option<super::events::Origin>,
    pub stores: Vec<super::events::Store>,
    pub unknown_events: BTreeMap<super::events::Origin, Reason>,
    pub values: Vec<Value>,
    /// Only nodes with a slot watch or payload have a row in these arenas.
    watches: Vec<Vec<Watch>>,
    payloads: Vec<Payload>,
    pub objects: Vec<ObjectInfo>,
    twins: Vec<Option<Object>>,
    /// Summary objects that stand for unbounded storage (`outside:any-reference`
    /// and the immortal summary). One sits beside any set without counting
    /// against its alias limit, and none ever joins a weak class: absorbing
    /// the universal outside object would merge every set it reaches.
    sentinels: Vec<bool>,
    parents: Vec<Object>,
    members: Vec<Vec<Object>>,
    users: Vec<IdSet>,
    merging: bool,
    unions: Vec<(Object, Object)>,
    pub slots: BTreeMap<(Object, Slot), Node>,
    /// Values stored into the universal outside object, in first-store order:
    /// each is an outside root of the lifetime analysis.
    pub escapes: Vec<Node>,
    escaped: BTreeSet<Node>,
    /// Payload-only edges that keep the number a value can be: an unerasure
    /// to a double reads its source's numeric facts, whatever else the
    /// source could hold.
    number_views: BTreeMap<Node, BTreeSet<Node>>,
    pending: VecDeque<Event>,
    pub work: usize,
    pub work_limit: usize,
    pub edges: usize,
    pub edge_limit: usize,
    pub failure: Option<Reason>,
    pub alias_limit: usize,
    lifetime_scopes: bool,
    seal_collection_payloads: bool,
    /// One empty node shared by scalar HIR values when the consumer reads
    /// only references. It has no facts, copies, watches or worklist events.
    inert: Option<Node>,
}

/// Whether prepared HIR's backend representation can carry a reference the
/// graph tracks. Erased values use the boxed representation even on a path
/// that supplies a number. Native pointers also have allocation identities.
fn reference_representation(ty: &HirType) -> bool {
    match ty {
        HirType::PossiblyUndefined(payload) => reference_representation(payload),
        HirType::NativePointer(_) => true,
        ty => ty.may_hold_a_reference(),
    }
}

impl Graph {
    /// The solved constraints, also used to replay aliases arriving from a
    /// publication boundary. This reader cannot add edges or merge classes.
    pub(super) fn flow_from(&self, node: Node) -> (&IdSet, &[Watch]) {
        let value = &self.values[node];
        let watches = value
            .watches
            .map_or(&[][..], |index| self.watches[index.get() - 1].as_slice());
        (&value.copies, watches)
    }

    pub(super) fn payload_fact(&self, node: Node) -> Option<ValueFact> {
        self.values[node]
            .payload
            .map(|index| self.payloads[index.get() - 1].fact)
    }

    pub(super) fn new(work_limit: usize, edge_limit: usize) -> Self {
        Self {
            event: None,
            stores: Vec::new(),
            unknown_events: BTreeMap::new(),
            values: Vec::new(),
            watches: Vec::new(),
            payloads: Vec::new(),
            objects: vec![ObjectInfo {
                label: "outside:any-reference".to_owned(),
                site: None,
                context: 0,
                instance: Instance::Summary,
                open: true,
            }],
            twins: vec![None],
            sentinels: vec![true],
            parents: vec![0],
            members: vec![vec![0]],
            users: vec![IdSet::new()],
            merging: false,
            unions: Vec::new(),
            slots: BTreeMap::new(),
            escapes: Vec::new(),
            escaped: BTreeSet::new(),
            number_views: BTreeMap::new(),
            pending: VecDeque::new(),
            work: 0,
            work_limit,
            edges: 0,
            edge_limit,
            failure: None,
            alias_limit: 8,
            lifetime_scopes: false,
            seal_collection_payloads: false,
            inert: None,
        }
    }

    /// The frame plan reads the graph's reference facts. Select that mode
    /// before building any constraints. The report and contents consumers
    /// retain distinct nodes and payload facts for every value.
    pub(super) fn omit_scalar_payloads(&mut self) {
        debug_assert!(self.inert.is_none() && self.payloads.is_empty());
        debug_assert!(!self.seal_collection_payloads);
        self.inert = Some(self.node());
    }

    pub(super) fn value_node(&mut self, ty: &HirType) -> Node {
        match self.inert {
            Some(inert) if !reference_representation(ty) => inert,
            _ => self.node(),
        }
    }

    pub(super) fn is_inert(&self, node: Node) -> bool {
        self.inert == Some(node)
    }

    pub(super) const fn records_payload_facts(&self) -> bool {
        self.inert.is_none()
    }

    /// The memory report needs activation-qualified slots and escapes. The
    /// array-layout consumer needs only the unqualified representation join.
    pub(super) fn preserve_lifetime_scopes(&mut self) {
        debug_assert_eq!(self.objects.len(), 1);
        self.lifetime_scopes = true;
    }

    fn scope(&self, object: Object) -> Scope {
        let info = &self.objects[object];
        if !self.lifetime_scopes {
            Scope::Unqualified
        } else if info.site.is_some() {
            Scope::Allocation(info.context)
        } else {
            Scope::External(info.context)
        }
    }

    pub(super) fn state_change_limit(&self) -> usize {
        let partitions = self
            .values
            .iter()
            .filter_map(|value| value.weak.as_deref().map(Weak::len))
            .max()
            .unwrap_or(1);
        self.alias_limit
            .max(1)
            .saturating_add(partitions + SENTINELS)
    }

    /// Charge the extra entries that do not fit the report's per-node
    /// allowance. Insertion and traversal already charge each such entry.
    pub(super) fn report_alias_cost(&self) -> usize {
        let allowance = self.alias_limit.max(1).saturating_add(SENTINELS);
        self.values
            .iter()
            .map(|value| value.objects.len().saturating_sub(allowance))
            .sum()
    }

    pub(super) fn charge(&mut self) -> bool {
        if self.failure.is_some() {
            return false;
        }
        if self.work >= self.work_limit {
            self.failure = Some(Reason::WorkBudget);
            return false;
        }
        self.work += 1;
        true
    }

    /// Charge a known scan before allocating its result. An optional analysis
    /// publishes no partial facts when even one dependency is unfinished.
    pub(super) fn charge_many(&mut self, units: usize) -> bool {
        if self.failure.is_some() {
            return false;
        }
        if units > self.work_limit.saturating_sub(self.work) {
            self.failure = Some(Reason::WorkBudget);
            return false;
        }
        self.work += units;
        true
    }

    pub(super) fn node(&mut self) -> Node {
        Self::push_node(&mut self.values)
    }

    fn push_node(values: &mut Vec<Value>) -> Node {
        let id = values.len();
        values.push(Value::default());
        id
    }

    pub(super) fn object(&mut self, info: ObjectInfo, value: Node) -> Object {
        let id = self.objects.len();
        self.objects.push(info);
        self.twins.push(None);
        self.sentinels.push(false);
        self.parents.push(id);
        self.members.push(vec![id]);
        self.users.push(IdSet::new());
        self.insert(value, id);
        id
    }

    /// Mark a summary object created after the universal outside object. At
    /// most `SENTINELS` exist, so each set grows by at most that many beyond
    /// its alias limit.
    pub(super) fn sentinel(&mut self, object: Object) {
        debug_assert!(self.sentinels.iter().filter(|it| **it).count() < SENTINELS);
        self.sentinels[object] = true;
        self.users[object] = IdSet::new();
    }

    pub(super) fn insert(&mut self, value: Node, object: Object) {
        if self.is_inert(value) {
            return;
        }
        let object = self.representative(object);
        if !self.charge() {
            return;
        }
        let sentinel = self.sentinels[object];
        let already_weak = self.values[value].weak.is_some();
        if !sentinel
            && let Some(weak) = &self.values[value].weak
            && let Some(class) = weak.get(self.scope(object))
        {
            self.unify(class, object);
            return;
        }
        if self.values[value].objects.contains(object) {
            return;
        }
        let weak = !sentinel
            && (already_weak
                || self.is_widened(object)
                || self.values[value]
                    .objects
                    .iter()
                    .filter(|other| !self.sentinels[**other])
                    .count()
                    >= self.alias_limit.max(1));
        self.values[value].objects.insert(object);
        if self.values[value].opened {
            self.pending.push_back(Event::Open(object));
        }
        // A sentinel never joins a weak class, so nothing migrates its users.
        if !sentinel {
            self.users[object].insert(value);
        }
        self.pending.push_back(Event::Object(value, object));
        if weak {
            self.make_weak(value, object);
            self.unify(object, object);
        } else {
            self.changed(value, 1);
        }
    }

    fn changed(&mut self, value: Node, count: usize) {
        let state = &mut self.values[value];
        state.changes += count;
        let partitions = state.weak.as_deref().map_or(1, Weak::len);
        debug_assert!(
            state.changes
                <= self
                    .alias_limit
                    .max(1)
                    .saturating_add(partitions + SENTINELS),
            "points-to node {value} changed {} times at limit {}",
            state.changes,
            self.alias_limit
        );
    }

    /// A node widens once per activation partition. A canonical migration
    /// changes the class handle's resolution without adding another partition
    /// or scanning the node's other partitions.
    fn make_weak(&mut self, value: Node, class: Object) {
        let scope = self.scope(class);
        if let Some(weak) = &mut self.values[value].weak {
            if let Some(previous) = weak.remember(scope, class) {
                if previous != class {
                    self.unions.push((previous, class));
                }
            } else {
                self.changed(value, 1);
            }
            return;
        }

        let mut weak = Weak::One(scope, class);
        for &other in &self.values[value].objects {
            if other != class
                && !self.sentinels[other]
                && let Some(previous) = weak.remember(self.scope(other), other)
            {
                self.unions.push((previous, other));
            }
        }
        let partitions = weak.len();
        self.values[value].weak = Some(Box::new(weak));
        self.changed(value, partitions);
    }

    fn migrate_users(&mut self, from: Object, into: Object) -> bool {
        // A sentinel keeps no user set (`insert`): migrating it would lose its users.
        debug_assert!(!self.sentinels[from] && !self.sentinels[into]);
        for value in std::mem::take(&mut self.users[from]) {
            if !self.charge() {
                return false;
            }
            self.values[value].objects.remove(from);
            self.values[value].objects.insert(into);
            self.users[into].insert(value);
            if self.values[value].seen.remove(from) {
                self.values[value].seen.insert(into);
            }
            if self.values[value].opened {
                self.objects[into].open = true;
            }
            self.make_weak(value, into);
        }
        true
    }

    pub(super) fn representative(&self, mut object: Object) -> Object {
        while self.parents[object] != object {
            object = self.parents[object];
        }
        object
    }

    /// Every object a weak class absorbed, its representative included.
    pub(super) fn class_members(&self, object: Object) -> &[Object] {
        &self.members[self.representative(object)]
    }

    pub(super) fn is_widened(&self, object: Object) -> bool {
        self.members[self.representative(object)].len() > 1
    }

    pub(super) fn label(&self, object: Object) -> String {
        let object = self.representative(object);
        if self.is_widened(object) {
            format!("weak-alias-class {object}")
        } else {
            self.objects[object].label.clone()
        }
    }

    pub(super) fn classes(&self) -> Vec<(String, Vec<String>)> {
        self.members
            .iter()
            .enumerate()
            .filter(|(_, members)| members.len() > 1)
            .map(|(object, members)| {
                let mut names: Vec<_> = members
                    .iter()
                    .map(|member| self.objects[*member].label.clone())
                    .collect();
                names.sort();
                (self.label(object), names)
            })
            .collect()
    }

    /// Widen an oversized may-alias set, never SSA equality. Union by member
    /// count bounds migrations; existing/future fields and users share the
    /// same weak class. Member sites lose singleton permissions such as strong
    /// updates. The frame proof can still use their joined lifetime and show
    /// non-overlap by walking the solved graph. The class shares an
    /// allocation scope; copies and slot watches still carry every possible
    /// partition across activations. No allocation origin is discarded.
    fn unify(&mut self, left: Object, right: Object) {
        self.unions.push((left, right));
        if self.merging {
            return;
        }
        self.merging = true;
        self.merge_pending();
        self.merging = false;
    }

    // A migrated field may itself overflow a weak set. Queue that union until
    // this migration finishes: reentering it would invalidate its current root.
    fn merge_pending(&mut self) {
        while let Some((left, right)) = self.unions.pop() {
            let mut into = self.representative(left);
            let mut from = self.representative(right);
            if into == from || self.sentinels[into] || self.sentinels[from] || !self.charge() {
                continue;
            }
            debug_assert_eq!(self.scope(into), self.scope(from));
            if (self.members[into].len(), std::cmp::Reverse(into))
                < (self.members[from].len(), std::cmp::Reverse(from))
            {
                std::mem::swap(&mut into, &mut from);
            }
            debug_assert!(!self.sentinels[into] && !self.sentinels[from]);
            let first_users: Vec<_> = if self.members[into].len() == 1 {
                self.users[into].iter().copied().collect()
            } else {
                Vec::new()
            };
            if self.members[into].len() == 1
                && let Some(twin) = self.twins[into]
            {
                self.unions.push((into, twin));
            }
            self.parents[from] = into;
            let members = std::mem::take(&mut self.members[from]);
            for member in members {
                if !self.charge() {
                    return;
                }
                if let Some(twin) = self.twins[member] {
                    self.unions.push((into, twin));
                }
                self.members[into].push(member);
            }
            let previously_open = self.objects[into].open;
            self.objects[into].open |= self.objects[from].open;
            if !self.migrate_users(from, into) {
                return;
            }
            for value in first_users {
                if !self.charge() {
                    return;
                }
                self.make_weak(value, into);
            }
            let slots: Vec<_> = self
                .slots
                .range((from, Slot::Field(String::new()))..(from + 1, Slot::Field(String::new())))
                .map(|((_, slot), node)| (slot.clone(), *node))
                .collect();
            for (slot, node) in slots {
                if !self.charge() {
                    return;
                }
                self.slots.remove(&(from, slot.clone()));
                if let Some(other) = self.slots.get(&(into, slot.clone())).copied() {
                    self.copy(node, other);
                    self.copy(other, node);
                } else {
                    self.slots.insert((into, slot), node);
                }
                if previously_open {
                    self.open(node);
                    self.insert(node, OUTSIDE);
                    self.payload(node, ValueFact::Unknown(Unknown::OpenWriterSet));
                }
            }
            if !previously_open && self.objects[into].open {
                // Force the open event to poison all slots after migration,
                // including slots newly inherited from a closed member.
                self.objects[into].open = false;
                self.pending.push_back(Event::Open(into));
            }
        }
    }

    pub(super) fn open(&mut self, value: Node) {
        if self.is_inert(value) || !self.charge() || self.values[value].opened {
            return;
        }
        self.values[value].opened = true;
        for &object in &self.values[value].objects {
            self.pending.push_back(Event::Open(object));
        }
    }

    /// An opaque writer can replace a module slot, as well as mutate objects
    /// already in it. This is distinct from changing an SSA reference itself.
    pub(super) fn replaceable(&mut self, value: Node) {
        self.open(value);
        self.insert(value, OUTSIDE);
        self.payload(value, ValueFact::Unknown(Unknown::OpenWriterSet));
    }

    pub(super) fn payload(&mut self, value: Node, payload: ValueFact) {
        if self.inert.is_some() || !self.charge() {
            return;
        }
        let Some(index) = self.values[value].payload else {
            self.payloads.push(Payload {
                fact: payload,
                changes: 1,
                queued: true,
            });
            self.values[value].payload = NonZeroUsize::new(self.payloads.len());
            self.pending.push_back(Event::Payload(value));
            return;
        };
        let state = &mut self.payloads[index.get() - 1];
        let mut joined = state.fact.join(payload);
        // Numeric hulls otherwise have input-sized height on a scalar cycle.
        // Widen numbers independently; retain tags and their presence facts.
        if state.changes >= self.alias_limit.max(1)
            && let ValueFact::Known { tags, numbers } = &mut joined
            && tags.intersects(Tags::NUMBER)
        {
            *numbers = super::super::facts::Facts::TOP;
        }
        if state.fact != joined {
            state.fact = joined;
            state.changes += 1;
            if !state.queued {
                state.queued = true;
                self.pending.push_back(Event::Payload(value));
            }
        }
    }

    fn edge(&mut self) -> bool {
        if !self.charge() {
            return false;
        }
        if self.edges >= self.edge_limit {
            self.failure = Some(Reason::EdgeBudget);
            return false;
        }
        self.edges += 1;
        true
    }

    /// A queued object event visits every edge present when it runs. The
    /// placement solve can wait for that event. A new edge only has to
    /// catch up with objects whose events already ran.
    fn objects_for_new_edge(&self, node: Node) -> &IdSet {
        let value = &self.values[node];
        if self.inert.is_some() {
            &value.seen
        } else {
            &value.objects
        }
    }

    pub(super) fn copy(&mut self, from: Node, into: Node) {
        if from == into
            || self.is_inert(from)
            || self.is_inert(into)
            || self.values[from].copies.contains(into)
            || !self.edge()
        {
            return;
        }
        self.values[from].copies.insert(into);
        let objects = self.objects_for_new_edge(from).clone();
        for object in objects {
            self.insert(into, object);
        }
        if let Some(payload) = self.payload_fact(from) {
            self.payload(into, payload);
        }
    }

    /// `into` holds the number `from` holds, as a double.
    pub(super) fn number_view(&mut self, from: Node, into: Node) {
        if self.inert.is_some()
            || self
                .number_views
                .get(&from)
                .is_some_and(|views| views.contains(&into))
            || !self.edge()
        {
            return;
        }
        self.number_views.entry(from).or_default().insert(into);
        if let Some(payload) = self.payload_fact(from) {
            self.payload(into, payload.as_number());
        }
    }

    pub(super) fn load(&mut self, base: Node, slot: Slot, into: Node) {
        if !self.is_inert(into) {
            self.watch(base, Watch::Load { slot, into });
        }
    }

    pub(super) fn store(&mut self, base: Node, slot: Slot, from: Node) {
        if self.is_inert(from) {
            return;
        }
        let from = if let Some(origin) = self.event {
            // The placement solve only needs the reference and the store's
            // origin. The other solves also read facts on the store version.
            let version = if self.inert.is_some() {
                from
            } else {
                let version = self.node();
                self.copy(from, version);
                version
            };
            self.stores.push(super::events::Store {
                origin,
                base,
                slot: slot.clone(),
                version,
            });
            version
        } else {
            from
        };
        self.watch(base, Watch::Store { slot, from });
    }

    fn watch(&mut self, base: Node, watch: Watch) {
        if self.is_inert(base) || !self.edge() {
            return;
        }
        let objects = self.objects_for_new_edge(base).clone();
        for object in objects {
            self.apply(object, &watch);
        }
        if let Some(index) = self.values[base].watches {
            self.watches[index.get() - 1].push(watch);
        } else {
            self.watches.push(vec![watch]);
            self.values[base].watches = NonZeroUsize::new(self.watches.len());
        }
    }

    fn slot_node(&mut self, object: Object, slot: &Slot) -> (Node, bool) {
        match self.slots.entry((object, slot.clone())) {
            Entry::Occupied(entry) => (*entry.get(), false),
            Entry::Vacant(entry) => {
                let node = Self::push_node(&mut self.values);
                entry.insert(node);
                (node, true)
            }
        }
    }

    fn apply(&mut self, object: Object, watch: &Watch) {
        let object = self.representative(object);
        if !self.charge() {
            return;
        }
        // The universal outside object is a sink, never a summary with slots
        // of its own. A load from it is any outside value. A store into it
        // opens what it stores and roots it outside (`escapes`), so a
        // load that named the stored object would add no fact; collecting
        // them in one slot would only merge everything stored outside.
        if object == OUTSIDE {
            match *watch {
                Watch::Load { into, .. } => {
                    self.insert(into, OUTSIDE);
                    self.payload(into, ValueFact::Unknown(Unknown::OpenWriterSet));
                }
                Watch::Store { from, .. } => {
                    self.open(from);
                    if !self.is_inert(from) && self.escaped.insert(from) {
                        self.escapes.push(from);
                    }
                }
            }
            return;
        }
        let slot = match watch {
            Watch::Load { slot, .. } | Watch::Store { slot, .. } => slot,
        };
        let (field, created) = self.slot_node(object, slot);
        if created {
            if matches!(slot, Slot::Field(_)) {
                // Heap fields are weak summaries until a singleton memory
                // version proves initialization. A later store cannot erase
                // an earlier uninitialized read from that summary.
                self.payload(field, ValueFact::Unknown(Unknown::NotAnalysed));
            }
            if let Some(twin) = self.twins[object]
                .map(|twin| self.representative(twin))
                .filter(|twin| *twin != object)
            {
                let (other, _) = self.slot_node(twin, slot);
                self.copy(field, other);
                self.copy(other, field);
            }
            if self.objects[object].open {
                // An outside object's unseen writers can return any value.
                self.insert(field, OUTSIDE);
                self.payload(field, ValueFact::Unknown(Unknown::OpenWriterSet));
                self.open(field);
            }
        }
        match *watch {
            Watch::Load { into, .. } => self.copy(field, into),
            Watch::Store { from, .. } => self.copy(from, field),
        }
    }

    pub(super) fn solve(&mut self) {
        self.propagate();
        if self.seal_collection_payloads {
            self.seal_collection_stores();
            self.propagate();
        }
        // The worklist peaks while constraints are built; once drained, its
        // capacity is only held memory for the readers that follow.
        self.pending.shrink_to_fit();
    }

    pub(super) fn require_collection_payloads(&mut self) {
        self.seal_collection_payloads = true;
    }

    fn seal_collection_stores(&mut self) {
        // Quiescence distinguishes a writer with no provable payload from
        // a slot that has no writer. Propagate that loss of proof through
        // the same worklist, including copies and subsequent stores.
        for at in 0..self.stores.len() {
            if !self.charge() {
                return;
            }
            let store = &self.stores[at];
            if matches!(store.slot, Slot::Keys | Slot::Values)
                && self.values[store.version].payload.is_none()
            {
                self.payload(store.version, ValueFact::Unknown(Unknown::RecursiveValue));
            }
        }
    }

    fn propagate(&mut self) {
        while let Some(event) = self.pending.pop_front() {
            if !self.charge() {
                self.pending.clear();
                return;
            }
            match event {
                Event::Object(value, object) => {
                    let object = self.representative(object);
                    if !self.values[value].seen.insert(object) {
                        continue;
                    }
                    let copies = self.values[value].copies.clone();
                    for into in copies {
                        self.insert(into, object);
                    }
                    if let Some(index) = self.values[value].watches {
                        let index = index.get() - 1;
                        // Applying a watch adds slot and copy edges. It
                        // never registers another watch.
                        let watches = std::mem::take(&mut self.watches[index]);
                        for watch in &watches {
                            self.apply(object, watch);
                        }
                        self.watches[index] = watches;
                    }
                }
                Event::Payload(value) => {
                    let index = self.values[value].payload.expect("queued payload");
                    let state = &mut self.payloads[index.get() - 1];
                    state.queued = false;
                    let payload = state.fact;
                    let copies = self.values[value].copies.clone();
                    for into in copies {
                        self.payload(into, payload);
                    }
                    let views: Vec<_> = self
                        .number_views
                        .get(&value)
                        .into_iter()
                        .flatten()
                        .copied()
                        .collect();
                    for into in views {
                        self.payload(into, payload.as_number());
                    }
                }
                Event::Open(object) => {
                    let object = self.representative(object);
                    if self.objects[object].open {
                        continue;
                    }
                    self.objects[object].open = true;
                    let fields: Vec<_> = self
                        .slots
                        .range(
                            (object, Slot::Field(String::new()))
                                ..(object + 1, Slot::Field(String::new())),
                        )
                        .map(|(_, node)| *node)
                        .collect();
                    for field in fields {
                        self.open(field);
                        self.insert(field, OUTSIDE);
                        self.payload(field, ValueFact::Unknown(Unknown::OpenWriterSet));
                    }
                }
            }
        }
    }

    /// A recent and an older abstract instance may share a weak field summary.
    /// This loses precision; it does not license a strong update or slot reuse.
    pub(super) fn join_instances(&mut self, recent: Object, older: Object) {
        // Called before constraints are built, so every later field creation
        // connects the pair in O(log slots), without rescanning other sites.
        debug_assert!(
            self.slots
                .range(
                    (recent, Slot::Field(String::new()))..(older + 1, Slot::Field(String::new()))
                )
                .next()
                .is_none()
        );
        self.twins[recent] = Some(older);
        self.twins[older] = Some(recent);
        if self.is_widened(recent) {
            self.unify(recent, older);
        }
    }
}
