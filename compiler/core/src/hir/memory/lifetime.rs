//! Lifetime propagation uses a scope lattice, not a set of every path by
//! which each root reaches each object. A bound moves toward an ancestor or
//! outside; selective contexts bound the height. Proofs form a shared DAG.
//!
//! A weak alias class usually shares an allocation scope. A value can name
//! classes from several scopes up to the graph's partition bound. Widening
//! beyond that bound joins those scopes. Every holding edge into any member
//! reaches the representative, and each member publishes the joined bound.
//!
//! The runtime's own roots are not a bound: what the cycle collector may walk
//! is decided once homes are known (`roots`), and only obligates.

use std::collections::{BTreeMap, BTreeSet, VecDeque, btree_map::Entry};

use super::Reason;
use super::graph::{Graph, Node, Object, ObjectInfo, Slot};
use super::report::Proof;

pub(super) struct Context<'a> {
    pub parent: Option<usize>,
    pub ancestors: &'a [usize],
    pub key: &'a str,
    pub fallback: bool,
    /// The interval this context's result is held for in its caller (its
    /// label, `<caller>:%<call>`), or why none is proved.
    pub interval: std::result::Result<&'a str, &'a str>,
}

#[derive(Debug, Clone)]
pub(super) enum Exposure {
    Returned(usize),
    Outside(String),
    Unknown(Reason),
}

/// A scope an object dies within. `Interval(child)` is one arrival of
/// `child`'s call in its caller: from the call to where every value the
/// caller read out of its result is dead. It lies between the child's frame
/// and the caller's: Frame(child) < Interval(child) < Frame(caller), and
/// exists only where the caller's hold ends are proved (`Context::interval`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Bound {
    Frame(usize),
    Interval(usize),
    Outside(Reason),
}

/// The scopes at or above `bound`, innermost first: each frame, then its
/// proved interval, then the next caller's frame.
fn upward<'c>(bound: &Bound, contexts: &'c [Context<'c>]) -> impl Iterator<Item = Bound> + 'c {
    let (start, frame) = match bound {
        Bound::Frame(at) => (Some(*at), true),
        Bound::Interval(at) => (Some(*at), false),
        Bound::Outside(_) => (None, false),
    };
    start
        .into_iter()
        .flat_map(move |at| std::iter::once(at).chain(contexts[at].ancestors.iter().rev().copied()))
        .enumerate()
        .flat_map(move |(depth, at)| {
            let interval = contexts[at].interval.is_ok().then_some(Bound::Interval(at));
            (depth > 0 || frame)
                .then_some(Bound::Frame(at))
                .into_iter()
                .chain(interval)
        })
}

/// The typed step behind each proof, parallel to `Result::proofs`. Readers
/// follow these, never a proof's printed edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    /// The object's own allocation scope, or the external storage contract.
    Scope(Object),
    /// A root exposure, by its index in the roots handed to `analyze`.
    Exposure(usize),
    /// Stored into `slot` of `parent`, whose own witness is the next cause.
    Stored { parent: Object, slot: Slot },
    /// A weak class joined its members' scopes.
    Joined(Object),
}

pub(super) struct Result {
    pub bounds: Vec<Bound>,
    pub witnesses: Vec<usize>,
    /// Rendered only for a report. The witness IDs and typed steps also
    /// account for the work of the production placement proof.
    pub proofs: Vec<Proof>,
    pub steps: Vec<Step>,
}

/// Whether any live name, including a container's contents, may reach either
/// instance of the site. Reaching either instance's class counts as a hit.
/// A failed walk supplies no absence proof.
pub(super) fn reaches_site(
    graph: &mut Graph,
    live: impl IntoIterator<Item = Node>,
    recent: Object,
    older: Object,
) -> Option<bool> {
    if !graph.charge_many(2) {
        return None;
    }
    let recent = graph.representative(recent);
    let older = graph.representative(older);
    walk_slots(graph, live, Seeds::Included, |_, class| {
        Some(class == older || class == recent)
    })
}

/// Sites reachable from names live on a loop feedback edge.
pub(super) fn held_sites(
    graph: &mut Graph,
    live: impl IntoIterator<Item = Node>,
) -> Option<BTreeSet<usize>> {
    sites_in_slots(graph, live, Seeds::Included, |_| true)
}

/// Sites of this context held through at least one slot of an incoming
/// object. A borrowed argument itself is harmless. It still counts if the
/// walk encounters it again through a slot, including on a cycle.
pub(super) fn sites_held_by_incoming(
    graph: &mut Graph,
    incoming: impl IntoIterator<Item = Node>,
    context: usize,
) -> Option<BTreeSet<usize>> {
    sites_in_slots(graph, incoming, Seeds::ThroughSlots, |info| {
        info.context == context
    })
}

fn sites_in_slots(
    graph: &mut Graph,
    roots: impl IntoIterator<Item = Node>,
    seeds: Seeds,
    includes: impl Fn(&ObjectInfo) -> bool,
) -> Option<BTreeSet<usize>> {
    let mut held = BTreeSet::new();
    walk_slots(graph, roots, seeds, |graph, class| {
        let count = graph.class_members(class).len();
        if !graph.charge_many(count.saturating_sub(1)) {
            return None;
        }
        for &member in graph.class_members(class) {
            let info = &graph.objects[member];
            if includes(info) {
                held.extend(info.site);
            }
        }
        Some(false)
    })?;
    Some(held)
}

#[derive(Clone, Copy)]
pub(super) enum Seeds {
    Included,
    ThroughSlots,
}

/// Visit holding edges in the solved graph. The visitor can stop the walk
/// early. Expansion is deduplicated separately from visiting, so a seed
/// skipped at depth zero can still be visited through a slot.
pub(super) fn walk_slots(
    graph: &mut Graph,
    roots: impl IntoIterator<Item = Node>,
    seeds: Seeds,
    mut found: impl FnMut(&mut Graph, Object) -> Option<bool>,
) -> Option<bool> {
    // An entry records expansion. Its value records whether the visitor has
    // also seen the class through a path allowed by the seed policy.
    let mut visited = BTreeMap::new();
    let roots = objects_at(graph, roots)?;
    let mut pending = match seeds {
        Seeds::Included => roots,
        Seeds::ThroughSlots => {
            let mut children = Vec::new();
            for object in roots {
                let class = graph.representative(object);
                if let Entry::Vacant(entry) = visited.entry(class) {
                    entry.insert(false);
                    push_slots(graph, class, &mut children)?;
                }
            }
            children
        }
    };
    while let Some(object) = pending.pop() {
        if !graph.charge() {
            return None;
        }
        let class = graph.representative(object);
        let expand = match visited.entry(class) {
            Entry::Occupied(mut entry) => {
                if std::mem::replace(entry.get_mut(), true) {
                    continue;
                }
                false
            }
            Entry::Vacant(entry) => {
                entry.insert(true);
                true
            }
        };
        if found(graph, class)? {
            return Some(true);
        }
        if expand {
            push_slots(graph, class, &mut pending)?;
        }
    }
    Some(false)
}

fn objects_at(graph: &mut Graph, nodes: impl IntoIterator<Item = Node>) -> Option<Vec<Object>> {
    let mut objects = Vec::new();
    for node in nodes {
        if !graph.charge_many(graph.values[node].objects.len().saturating_add(1)) {
            return None;
        }
        objects.extend(graph.values[node].objects.iter().copied());
    }
    Some(objects)
}

fn push_slots(graph: &mut Graph, object: Object, pending: &mut Vec<Object>) -> Option<()> {
    let mut work = 0usize;
    for (_, node) in graph
        .slots
        .range((object, Slot::Field(String::new()))..(object + 1, Slot::Field(String::new())))
    {
        let aliases = &graph.values[*node].objects;
        work = work.saturating_add(aliases.len().saturating_add(1));
        if work > graph.work_limit.saturating_sub(graph.work) {
            graph.failure.get_or_insert(Reason::WorkBudget);
            return None;
        }
        pending.extend(aliases.iter().copied());
    }
    graph.charge_many(work).then_some(())
}

fn joined(old: &Bound, incoming: &Bound, contexts: &[Context<'_>]) -> Option<Bound> {
    match (old, incoming) {
        // The first deterministic witness suffices. Improving a diagnostic
        // must not add another lattice dimension or requeue an outside node.
        // Missing outcome is a separate, sticky lack of proof. Preserve it
        // even when an earlier known outside root already forbids a home.
        // This adds one promotion, not one dimension per call-site witness.
        (Bound::Outside(old), Bound::Outside(Reason::MissingOutcome(_)))
            if !matches!(old, Reason::MissingOutcome(_)) =>
        {
            Some(incoming.clone())
        }
        (Bound::Outside(_), _) => None,
        (_, Bound::Outside(_)) => Some(incoming.clone()),
        (old, incoming) if old == incoming => None,
        (Bound::Frame(a) | Bound::Interval(a), Bound::Frame(b) | Bound::Interval(b)) => {
            // The least scope at or above both: the first of `old`'s upward
            // scopes that is also one of `incoming`'s.
            let above: Vec<_> = upward(incoming, contexts).collect();
            match upward(old, contexts).find(|scope| above.contains(scope)) {
                Some(scope) if scope == *old => None,
                Some(scope) => Some(scope),
                None => {
                    // A merged context without a common caller chain lost its
                    // lineage to the budget; otherwise the two entries are
                    // unrelated.
                    if contexts[*a].fallback || contexts[*b].fallback {
                        Some(Bound::Outside(Reason::ContextBudget))
                    } else {
                        Some(Bound::Outside(Reason::Outside(format!(
                            "no activation holds both {} and {}",
                            contexts[*a].key, contexts[*b].key
                        ))))
                    }
                }
            }
        }
    }
}

fn spelling(bound: &Bound, contexts: &[Context<'_>]) -> String {
    match bound {
        Bound::Frame(at) => format!("frame {}", contexts[*at].key),
        Bound::Interval(at) => format!("interval {}", contexts[*at].interval.unwrap_or("?")),
        Bound::Outside(why) => format!("outside {why:?}"),
    }
}

struct State<'a> {
    contexts: &'a [Context<'a>],
    roots: &'a [(Node, Exposure)],
    result: Result,
    observe: bool,
    pending: VecDeque<Object>,
    queued: Vec<bool>,
}

impl State<'_> {
    fn raise(
        &mut self,
        object: Object,
        incoming: &Bound,
        cause: Option<usize>,
        step: Step,
        graph: &Graph,
    ) {
        let object = graph.representative(object);
        let Some(bound) = joined(&self.result.bounds[object], incoming, self.contexts) else {
            return;
        };
        let id = self.result.steps.len();
        if self.observe {
            let mut causes = vec![self.result.witnesses[object]];
            causes.extend(cause);
            let edge = match &step {
                Step::Exposure(root) => {
                    let exposure = &self.roots[*root].1;
                    match (exposure, incoming) {
                        (Exposure::Returned(at), Bound::Frame(_)) => format!(
                            "{exposure:?}; interval refused: {}",
                            self.contexts[*at].interval.err().unwrap_or_default()
                        ),
                        _ => format!("{exposure:?}"),
                    }
                }
                Step::Stored { slot, .. } => format!("stored in {slot:?}"),
                Step::Scope(_) | Step::Joined(_) => unreachable!("only edges raise a bound"),
            };
            self.result.proofs.push(Proof {
                id,
                object: graph.label(object),
                bound: spelling(&bound, self.contexts),
                causes,
                edge,
            });
        }
        self.result.steps.push(step);
        self.result.bounds[object] = bound;
        self.result.witnesses[object] = id;
        if !self.queued[object] {
            self.queued[object] = true;
            self.pending.push_back(object);
        }
    }
}

/// One failure authority for every published lifetime column. A partial
/// positive lattice seed cannot serve as a final witness after invalidation.
pub(super) fn failed(graph: &Graph, reason: &Reason) -> Result {
    let proofs = if graph.records_payload_facts() {
        (0..graph.objects.len())
            .map(|id| Proof {
                id,
                object: graph.label(id),
                bound: format!("outside {reason:?}"),
                causes: Vec::new(),
                edge: "Unknown: a required memory dependency failed".to_owned(),
            })
            .collect()
    } else {
        Vec::new()
    };
    Result {
        bounds: vec![Bound::Outside(reason.clone()); graph.objects.len()],
        witnesses: (0..graph.objects.len()).collect(),
        proofs,
        steps: (0..graph.objects.len()).map(Step::Scope).collect(),
    }
}

impl<'a> State<'a> {
    fn of(graph: &mut Graph, contexts: &'a [Context<'a>], roots: &'a [(Node, Exposure)]) -> Self {
        let bounds: Vec<_> = graph
            .objects
            .iter()
            .map(|object| {
                if object.site.is_some() {
                    Bound::Frame(object.context)
                } else {
                    Bound::Outside(Reason::Outside("external or immortal storage".to_owned()))
                }
            })
            .collect();
        let observe = graph.records_payload_facts();
        let proofs = if observe {
            bounds
                .iter()
                .enumerate()
                .map(|(id, bound)| Proof {
                    id,
                    object: graph.label(id),
                    bound: spelling(bound, contexts),
                    causes: Vec::new(),
                    edge: "allocation scope or external storage contract".to_owned(),
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut state = Self {
            contexts,
            roots,
            result: Result {
                bounds,
                witnesses: (0..graph.objects.len()).collect(),
                proofs,
                steps: (0..graph.objects.len()).map(Step::Scope).collect(),
            },
            observe,
            pending: (0..graph.objects.len())
                .filter(|object| graph.representative(*object) == *object)
                .collect(),
            queued: vec![true; graph.objects.len()],
        };
        state.join_classes(graph);
        state
    }

    /// A weak class starts where its widest member does. Escapes need no
    /// join: every edge into a member already names the representative.
    fn join_classes(&mut self, graph: &mut Graph) {
        for class in 0..graph.objects.len() {
            if graph.representative(class) != class || !graph.is_widened(class) {
                continue;
            }
            let members = graph.class_members(class).to_vec();
            let mut bound = self.result.bounds[class].clone();
            for &member in members.iter().filter(|&&member| member != class) {
                if !graph.charge() {
                    return;
                }
                if let Some(wider) = joined(&bound, &self.result.bounds[member], self.contexts) {
                    bound = wider;
                }
            }
            let id = self.result.steps.len();
            if self.observe {
                let causes = std::iter::once(self.result.witnesses[class])
                    .chain(
                        members
                            .into_iter()
                            .filter(|&member| member != class)
                            .map(|member| self.result.witnesses[member]),
                    )
                    .collect();
                self.result.proofs.push(Proof {
                    id,
                    object: graph.label(class),
                    bound: spelling(&bound, self.contexts),
                    causes,
                    edge: "weak alias class: the join of its members' scopes".to_owned(),
                });
            }
            self.result.steps.push(Step::Joined(class));
            self.result.bounds[class] = bound;
            self.result.witnesses[class] = id;
        }
    }

    /// Each member publishes its class's bound and witness.
    fn publish_members(mut self, graph: &Graph) -> Result {
        for object in 0..graph.objects.len() {
            let class = graph.representative(object);
            if class != object {
                self.result.bounds[object] = self.result.bounds[class].clone();
                self.result.witnesses[object] = self.result.witnesses[class];
            }
        }
        self.result
    }
}

pub(super) fn analyze(
    graph: &mut Graph,
    contexts: &[Context<'_>],
    roots: &[(usize, Exposure)],
) -> Result {
    if let Some(reason) = &graph.failure {
        return failed(graph, reason);
    }
    if contexts.is_empty() {
        return Result {
            bounds: Vec::new(),
            witnesses: Vec::new(),
            proofs: Vec::new(),
            steps: Vec::new(),
        };
    }
    let mut state = State::of(graph, contexts, roots);
    'roots: for (root, (node, exposure)) in roots.iter().enumerate() {
        let bound = match exposure {
            Exposure::Outside(why) => Bound::Outside(Reason::Outside(why.clone())),
            Exposure::Unknown(why) => Bound::Outside(why.clone()),
            Exposure::Returned(at) if contexts[*at].fallback => {
                Bound::Outside(Reason::ContextBudget)
            }
            Exposure::Returned(at) => match (contexts[*at].parent, contexts[*at].interval) {
                (None, _) => Bound::Outside(Reason::Returned(contexts[*at].key.to_owned())),
                (Some(_), Ok(_)) => Bound::Interval(*at),
                (Some(parent), Err(_)) => Bound::Frame(parent),
            },
        };
        let objects: Vec<_> = graph.values[*node].objects.iter().copied().collect();
        for object in objects {
            if !graph.charge() {
                break 'roots;
            }
            state.raise(object, &bound, None, Step::Exposure(root), graph);
        }
    }
    'work: while let Some(object) = state.pending.pop_front() {
        state.queued[object] = false;
        if !graph.charge() {
            break;
        }
        let bound = state.result.bounds[object].clone();
        let cause = state.result.witnesses[object];
        let children: Vec<_> = graph
            .slots
            .range((object, Slot::Field(String::new()))..(object + 1, Slot::Field(String::new())))
            .flat_map(|((_, slot), node)| {
                graph.values[*node]
                    .objects
                    .iter()
                    .map(move |child| (*child, slot.clone()))
            })
            .collect();
        let parent = object;
        for (child, slot) in children {
            if !graph.charge() {
                break 'work;
            }
            state.raise(
                child,
                &bound,
                Some(cause),
                Step::Stored { parent, slot },
                graph,
            );
        }
    }
    if let Some(reason) = &graph.failure {
        failed(graph, reason)
    } else {
        state.publish_members(graph)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::memory::graph::{Instance, ObjectInfo};

    fn object(graph: &mut Graph, context: usize, index: usize) -> (usize, usize) {
        let node = graph.node();
        let object = graph.object(
            ObjectInfo {
                label: format!("object-{index}"),
                site: Some(index),
                context,
                instance: Instance::Recent,
                open: false,
            },
            node,
        );
        (node, object)
    }

    #[test]
    fn placement_keeps_the_same_lifetime_witnesses_without_rendering_them() {
        let contexts = [Context {
            parent: None,
            ancestors: &[],
            key: "entry",
            fallback: false,
            interval: Err("test"),
        }];
        let solve = |observe: bool| {
            let mut graph = Graph::new(10_000, 1_000);
            if !observe {
                graph.omit_scalar_payloads();
            }
            let (parent, _) = object(&mut graph, 0, 0);
            let (child, _) = object(&mut graph, 0, 1);
            graph.store(parent, Slot::Elements, child);
            graph.solve();
            let before = graph.work;
            let result = analyze(&mut graph, &contexts, &[(parent, Exposure::Returned(0))]);
            (result, graph.work - before)
        };
        let (report, report_work) = solve(true);
        let (placement, placement_work) = solve(false);
        assert_eq!(placement_work, report_work);
        assert_eq!(placement.bounds, report.bounds);
        assert_eq!(placement.witnesses, report.witnesses);
        assert_eq!(placement.steps, report.steps);
        assert_eq!(report.proofs.len(), report.steps.len());
        assert!(placement.proofs.is_empty());
    }

    #[test]
    fn returning_a_callers_reference_does_not_extend_that_callers_frame() {
        let contexts = [
            Context {
                parent: None,
                ancestors: &[],
                key: "caller",
                fallback: false,
                interval: Err("test"),
            },
            Context {
                parent: Some(0),
                ancestors: &[0],
                key: "callee",
                fallback: false,
                interval: Err("test"),
            },
        ];
        let mut graph = Graph::new(10_000, 1_000);
        let (inherited_value, inherited) = object(&mut graph, 0, 0);
        let (fresh_value, fresh) = object(&mut graph, 1, 1);
        graph.solve();
        let result = analyze(
            &mut graph,
            &contexts,
            &[
                (inherited_value, Exposure::Returned(1)),
                (fresh_value, Exposure::Returned(1)),
            ],
        );
        assert_eq!(result.bounds[inherited], Bound::Frame(0));
        assert_eq!(result.bounds[fresh], Bound::Frame(0));
        assert!(
            result
                .proofs
                .iter()
                .all(|proof| proof.causes.iter().all(|cause| *cause < proof.id))
        );
    }

    /// Joining the members' allocation scopes alone would leave `kept` in its
    /// frame: a member must reach every escape of its class.
    #[test]
    fn a_weak_class_member_reaches_every_escape_of_its_class() {
        let contexts = [
            Context {
                parent: None,
                ancestors: &[],
                key: "caller",
                fallback: false,
                interval: Err("test"),
            },
            Context {
                parent: Some(0),
                ancestors: &[0],
                key: "callee",
                fallback: false,
                interval: Err("test"),
            },
        ];
        let module = Bound::Outside(Reason::Outside("module slot 0".to_owned()));
        for (kept_context, escape, expected) in [
            (1, None, Bound::Frame(1)),
            (0, None, Bound::Frame(0)),
            (1, Some(Exposure::Returned(1)), Bound::Frame(0)),
            (
                1,
                Some(Exposure::Outside("module slot 0".to_owned())),
                module.clone(),
            ),
        ] {
            let mut graph = Graph::new(10_000, 1_000);
            graph.alias_limit = 1;
            let (kept_value, kept) = object(&mut graph, kept_context, 0);
            let (escaping_value, escaping) = object(&mut graph, 1, 1);
            let either = graph.node();
            graph.copy(kept_value, either);
            graph.copy(escaping_value, either);
            graph.solve();
            assert!(graph.is_widened(kept) && graph.is_widened(escaping));
            let roots: Vec<_> = escape
                .iter()
                .map(|exposure| (escaping_value, exposure.clone()))
                .collect();
            let result = analyze(&mut graph, &contexts, &roots);
            assert!(graph.failure.is_none());
            assert_eq!(result.bounds[kept], expected, "{escape:?}");
            assert_eq!(result.bounds[escaping], expected, "{escape:?}");
            assert_eq!(result.witnesses[kept], result.witnesses[escaping]);
        }
    }

    #[test]
    fn incoming_walk_charges_each_member_once_and_fails_closed() {
        let mut work = Vec::new();
        for n in [32, 64, 128] {
            let mut graph = Graph::new(1_000_000, 10_000);
            graph.alias_limit = 1;
            let join = graph.node();
            for site in 0..n {
                let (node, _) = object(&mut graph, 0, site);
                graph.copy(node, join);
            }
            // Direct incoming aliases are skipped until a holding slot
            // reaches them. The cycle reaches every member of the class.
            graph.store(join, Slot::Elements, join);
            graph.solve();
            assert_eq!(graph.failure, None);
            let before = graph.work;
            let held = sites_held_by_incoming(&mut graph, std::iter::repeat_n(join, n), 0);
            assert_eq!(held, Some((0..n).collect()));
            let cost = graph.work - before;
            work.push(cost);
            graph.work_limit = graph.work + cost - 1;
            assert_eq!(
                sites_held_by_incoming(&mut graph, std::iter::repeat_n(join, n), 0),
                None
            );
            assert_eq!(graph.failure, Some(Reason::WorkBudget));
        }
        assert_eq!(work[1] - work[0], (work[2] - work[1]) / 2, "{work:?}");
    }

    #[test]
    fn many_roots_of_a_long_graph_take_linear_work_and_shared_proofs() {
        let contexts = [Context {
            parent: None,
            ancestors: &[],
            key: "entry",
            fallback: false,
            interval: Err("test"),
        }];
        for n in [64, 128, 256] {
            let mut graph = Graph::new(100_000, 10_000);
            let objects: Vec<_> = (0..n).map(|at| object(&mut graph, 0, at)).collect();
            for pair in objects.windows(2) {
                graph.store(pair[0].0, Slot::Elements, pair[1].0);
            }
            graph.solve();
            let roots: Vec<_> = (0..n)
                .map(|at| (objects[0].0, Exposure::Outside(format!("root-{at}"))))
                .collect();
            let start = graph.work;
            let result = analyze(&mut graph, &contexts, &roots);
            assert!(graph.failure.is_none());
            assert!(
                graph.work - start <= 4 * n + 6,
                "n={n}, work={}",
                graph.work - start
            );
            assert!(result.proofs.len() <= 3 * n + 1);
            assert!(
                objects
                    .iter()
                    .all(|(_, at)| matches!(result.bounds[*at], Bound::Outside(_)))
            );
        }
    }

    fn intervals() -> [Context<'static>; 4] {
        [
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
                key: "a",
                fallback: false,
                interval: Ok("caller:%1"),
            },
            Context {
                parent: Some(0),
                ancestors: &[0],
                key: "b",
                fallback: false,
                interval: Ok("caller:%2"),
            },
            Context {
                parent: Some(1),
                ancestors: &[0, 1],
                key: "a/c",
                fallback: false,
                interval: Err("its caller can suspend"),
            },
        ]
    }

    /// An interval lies between its call's frame and its caller's: two
    /// arrivals' intervals meet only in the caller's frame, and what dies
    /// inside the call stays inside its interval.
    #[test]
    fn an_interval_lies_between_its_calls_frame_and_its_callers() {
        let contexts = intervals();
        let cases = [
            (
                Bound::Interval(1),
                Bound::Interval(2),
                Some(Bound::Frame(0)),
            ),
            (
                Bound::Frame(3),
                Bound::Interval(1),
                Some(Bound::Interval(1)),
            ),
            (Bound::Interval(1), Bound::Frame(3), None),
            (
                Bound::Frame(1),
                Bound::Interval(1),
                Some(Bound::Interval(1)),
            ),
            (Bound::Interval(1), Bound::Frame(1), None),
            (Bound::Interval(1), Bound::Frame(0), Some(Bound::Frame(0))),
            (Bound::Frame(0), Bound::Interval(1), None),
            // A refused interval is no scope: the call's frame meets its
            // caller's next.
            (Bound::Frame(3), Bound::Frame(2), Some(Bound::Frame(0))),
            (Bound::Frame(3), Bound::Frame(1), Some(Bound::Frame(1))),
            (Bound::Interval(2), Bound::Frame(3), Some(Bound::Frame(0))),
        ];
        for (old, incoming, expected) in cases {
            assert_eq!(
                joined(&old, &incoming, &contexts),
                expected,
                "{old:?} joined with {incoming:?}"
            );
        }
    }

    /// A returned result is held for its proved interval; where the interval
    /// is refused it is held for the caller's frame, and the proof says why.
    #[test]
    fn a_returned_result_is_held_for_its_interval_or_its_callers_frame() {
        let contexts = intervals();
        let mut graph = Graph::new(10_000, 1_000);
        let (proved_value, proved) = object(&mut graph, 1, 0);
        let (refused_value, refused) = object(&mut graph, 3, 1);
        let (held_value, held) = object(&mut graph, 3, 2);
        graph.store(proved_value, Slot::Field("child".to_owned()), held_value);
        graph.solve();
        let result = analyze(
            &mut graph,
            &contexts,
            &[
                (proved_value, Exposure::Returned(1)),
                (refused_value, Exposure::Returned(3)),
            ],
        );
        assert_eq!(result.bounds[proved], Bound::Interval(1));
        assert_eq!(result.bounds[held], Bound::Interval(1));
        assert_eq!(result.bounds[refused], Bound::Frame(1));
        let refusal = &result.proofs[result.witnesses[refused]];
        assert!(
            refusal
                .edge
                .ends_with("interval refused: its caller can suspend"),
            "{refusal:?}"
        );
        assert_eq!(
            result.proofs[result.witnesses[proved]].bound,
            "interval caller:%1"
        );
    }
}
