//! The cycle collector's own roots, and the obligation they put on what they
//! reach.
//!
//! The collector buffers a heap object as a candidate when its count falls
//! and stays above zero, and later walks every reference that object holds.
//! A walk can outlive the program's last read: a heap object in a garbage
//! cycle stays buffered until the next collection and is walked then. So an
//! object such a candidate can reach must not live in a frame that may have
//! returned by the time of the walk (Elsman, PLDI 2023).
//!
//! Only some objects can be candidates, and the rule is the runtime's:
//!
//! - **heap storage:** a frame object's header is immortal, so its count
//!   never changes and it is never buffered;
//! - **a cyclic descriptor:** an acyclic one is never buffered on its own,
//!   which [`Cycles::buffers_allocation`] answers from the producer;
//! - **a collector at all:** `NoGc` has none.
//!
//! A root is an allocation meeting all three. Everything it reaches through
//! slots, at any depth and through acyclic containers too (trial deletion
//! walks through them), carries `RuntimeRootContract` and so stays on the
//! heap.
//!
//! Heap is a property of the *site*, because placement is: one emitted
//! operation serves every context of its site, and it is frame only if every
//! context proves frame (`super::placement`). So a context the analysis proves
//! frame is still a heap object, and a root, when another context of its site
//! is not. That is a fixpoint: a site the roots reach becomes heap, and its
//! other contexts become roots in turn. It only moves sites from frame to
//! heap, each object is visited once and each site turns at most once, so the
//! worklist is linear in objects, slots and allocations.

use std::collections::VecDeque;

use super::graph::{Graph, Object, Slot};
use crate::hir::{
    Callee, Cycles, Func, HirType, Memory, OpKind, Program, ValueId, runtime, verify,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// One analysed context of an allocation site, as the worklist reads it.
pub(super) struct Candidate<'a> {
    /// Every object of this context's allocation: its recent and older
    /// instances.
    pub objects: &'a [Object],
    /// The site this context belongs to, as an index shared by every
    /// context of one `SiteId`.
    pub site: usize,
    /// Whether a heap object made here carries a cyclic descriptor.
    pub buffered: bool,
    /// Whether this context's own proof already keeps it off the frame.
    pub heap: bool,
}

/// How an allocation came to be reached by a collector root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Held {
    /// Itself a heap object the collector buffers, and so a root; with the
    /// other root that reached it first, which is why a site proved frame
    /// turned heap.
    Root { reached: Option<usize> },
    /// Reached from the objects of this allocation (an index into the
    /// candidates), itself a root.
    By(usize),
    /// The graph failed, so no reach is proved: every allocation is held.
    Unproved,
}

/// The worklist's own account, published in the report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RootWork {
    /// Allocations that became roots.
    pub roots: usize,
    /// Objects the walk visited, each once.
    pub visited: usize,
    /// Sites that turned from frame to heap because a root reached them.
    pub turned: usize,
}

/// Whether the allocation can carry a header the active collector buffers.
pub(super) fn buffered(
    provider: Memory,
    cycles: Option<&Cycles>,
    function: &Func,
    value: ValueId,
) -> bool {
    provider == Memory::ReferenceCounting
        && cycles.map_or_else(
            || function.value(value).ty.may_hold_a_reference(),
            |cycles| cycles.buffers_allocation(function, value),
        )
}

/// The descriptor answers for `program`, or `None` when an operation names a
/// value the function does not have: the cycle graph reads every operation,
/// used or not, and an unreadable one leaves no answer to trust. Without one,
/// every reference allocation is buffered, the conservative answer.
pub(super) fn descriptors(program: &crate::hir::Program) -> Option<Cycles> {
    program
        .funcs
        .iter()
        .all(|func| {
            let limit = func.values.len();
            func.values.iter().all(|op| {
                let mut valid = true;
                verify::reads(&op.kind).each(|operand| valid &= (operand.0 as usize) < limit);
                valid
            })
        })
        .then(|| program.cycles())
}

/// Late native passes can remove descriptor sources and copy existing ones.
/// A new buffered producer would make the earlier collector reach proof
/// incomplete. The emission query must stay inside that proof's envelope.
pub(in crate::hir) struct CycleSeal {
    cycles: Cycles,
    buffered: FxHashMap<String, FxHashSet<ValueId>>,
    replay: Option<Replay>,
}

#[derive(Default)]
struct Replay {
    first_failure: Option<verify::Invalid>,
}

#[cfg(test)]
thread_local! {
    static CHECKPOINT_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn allocations(program: &Program) -> impl Iterator<Item = (&Func, ValueId)> {
    program.funcs.iter().flat_map(|func| {
        func.blocks
            .iter()
            .flat_map(|block| block.ops.iter().copied())
            .filter(move |&value| {
                let Some(op) = func.values.get(value.0 as usize) else {
                    return false;
                };
                match &op.kind {
                    OpKind::ObjectNew { .. } | OpKind::ArrayNew { .. } => true,
                    OpKind::Call {
                        callee: Callee::External(name),
                        ..
                    } => runtime::allocation_descriptor(name).is_some_and(|descriptor| {
                        !matches!(
                            descriptor,
                            runtime::AllocationDescriptor::Unmanaged
                                | runtime::AllocationDescriptor::FromPayload
                        )
                    }),
                    _ => false,
                }
            })
            .map(move |value| (func, value))
    })
}

/// A collector failure whose replay could not run, named by why instead of
/// by the pass that would have been attributed.
fn unattributed(failure: verify::Invalid, refused: &'static str) -> verify::Invalid {
    match failure {
        verify::Invalid::CollectorDescriptorExpanded { layout, site, .. } => {
            verify::Invalid::CollectorDescriptorExpanded {
                pass: refused,
                layout,
                site,
            }
        }
        verify::Invalid::CollectorDescriptorUnproved { .. } => {
            verify::Invalid::CollectorDescriptorUnproved { pass: refused }
        }
        other => other,
    }
}

impl CycleSeal {
    pub(in crate::hir) fn of(program: &Program) -> Option<Self> {
        let cycles = descriptors(program)?;
        let mut buffered: FxHashMap<String, FxHashSet<ValueId>> = FxHashMap::default();
        for (func, value) in allocations(program) {
            if cycles.buffers_allocation(func, value) {
                if let Some(sites) = buffered.get_mut(&func.name) {
                    sites.insert(value);
                } else {
                    buffered.insert(func.name.clone(), FxHashSet::from_iter([value]));
                }
            }
        }
        Some(Self {
            cycles,
            buffered,
            replay: None,
        })
    }

    pub(in crate::hir) const fn cycles(&self) -> &Cycles {
        &self.cycles
    }

    /// An entry or region copy retains the source arena's value identities.
    pub(in crate::hir) fn copy_body(&mut self, from: &str, into: &str) {
        if from != into
            && let Some(sites) = self.buffered.get(from)
        {
            self.buffered.insert(into.to_owned(), sites.clone());
        }
    }

    /// A CFG rewrite publishes the old and new identity of each operation it
    /// copied into an arena. A new identity inherits the original permission.
    pub(in crate::hir) fn follow(
        &mut self,
        from: &str,
        into: &str,
        copied: impl IntoIterator<Item = (ValueId, ValueId)>,
    ) {
        let Some(sites) = self.buffered.get(from) else {
            return;
        };
        let mapped: Vec<_> = copied
            .into_iter()
            .filter_map(|(old, new)| sites.contains(&old).then_some(new))
            .collect();
        if !mapped.is_empty() {
            self.buffered
                .entry(into.to_owned())
                .or_default()
                .extend(mapped);
        }
    }

    /// Rebuild the input to the late passes only when the emitter query fails.
    /// Attribute the failure only when both the input HIR and the final
    /// descriptor error are reproduced. A rebuild that cannot run names why,
    /// and the failure carries that name instead of a pass.
    pub(in crate::hir) fn prepare<T>(
        mut seal: Option<Self>,
        program: &mut Program,
        rebuild: impl FnOnce() -> Result<(Program, Option<Self>), &'static str>,
        mut late: impl FnMut(&mut Program, Option<&mut Self>, bool) -> T,
    ) -> (T, Option<verify::Invalid>) {
        const REPLAY_MISMATCH: &str = "expansion not reproduced on rerun";
        let fingerprint = seal
            .as_ref()
            .map(|_| crate::hir::replay::fingerprint(program));
        let result = late(program, seal.as_mut(), false);
        let Some(failure) = seal.and_then(|seal| seal.check(program, REPLAY_MISMATCH)) else {
            return (result, None);
        };
        let (mut original, replay) = match rebuild() {
            Ok(input) => input,
            Err(refused) => return (result, Some(unattributed(failure, refused))),
        };
        if Some(crate::hir::replay::fingerprint(&mut original)) != fingerprint {
            return (
                result,
                Some(verify::Invalid::CollectorDescriptorUnproved {
                    pass: "pre-late HIR differs on rerun",
                }),
            );
        }
        let Some(mut replay) = replay else {
            return (result, Some(failure));
        };
        replay.replay = Some(Replay::default());
        late(&mut original, Some(&mut replay), true);
        let attribution = (replay.check(&original, REPLAY_MISMATCH).as_ref() == Some(&failure))
            .then(|| replay.replay.and_then(|replay| replay.first_failure))
            .flatten();
        (result, Some(attribution.unwrap_or(failure)))
    }

    pub(in crate::hir) fn checkpoint(&mut self, program: &Program, pass: &'static str) {
        if self
            .replay
            .as_ref()
            .is_some_and(|replay| replay.first_failure.is_none())
        {
            #[cfg(test)]
            CHECKPOINT_RUNS.set(CHECKPOINT_RUNS.get() + 1);
            let first_failure = self.check(program, pass);
            self.replay = Some(Replay { first_failure });
        }
    }

    #[cfg(test)]
    pub(in crate::hir) fn checkpoint_runs() -> usize {
        CHECKPOINT_RUNS.get()
    }

    pub(in crate::hir) fn check(
        &self,
        program: &Program,
        pass: &'static str,
    ) -> Option<verify::Invalid> {
        let Some(emission) = descriptors(program) else {
            return Some(verify::Invalid::CollectorDescriptorUnproved { pass });
        };
        for (index, layout) in program.layouts.iter().enumerate() {
            if emission.cyclic[index]
                && (!self.cycles.cyclic.get(index).copied().unwrap_or(false)
                    || layout
                        .types
                        .iter()
                        .any(|ty| self.cycles.layout_of.get(ty) != emission.layout_of.get(ty)))
            {
                let site = allocations(program).find_map(|(func, value)| {
                    let HirType::Managed(crate::hir::ManagedType::Object(ty)) =
                        &func.value(value).ty
                    else {
                        return None;
                    };
                    (emission.layout_of.get(ty) == Some(&index))
                        .then(|| format!("{}:%{}", func.name, value.0))
                });
                return Some(verify::Invalid::CollectorDescriptorExpanded {
                    pass,
                    layout: layout.name.clone(),
                    site,
                });
            }
        }
        for (func, value) in allocations(program) {
            if emission.buffers_allocation(func, value)
                && (!self.cycles.buffers_allocation(func, value)
                    || !self
                        .buffered
                        .get(&func.name)
                        .is_some_and(|sites| sites.contains(&value)))
            {
                return Some(verify::Invalid::CollectorDescriptorExpanded {
                    pass,
                    layout: format!("{:?}", func.value(value).ty),
                    site: Some(format!("{}:%{}", func.name, value.0)),
                });
            }
        }
        None
    }
}

/// Which candidates a collector root reaches, by index. `None` without a
/// collector; every allocation held when the graph failed. Each object class
/// is visited at most once, so the walk's work is at most one unit per object:
/// the caller charges that bound before its fail-closed point, and the walk
/// itself charges nothing.
pub(super) fn obligate(
    graph: &Graph,
    provider: Memory,
    candidates: &[Candidate<'_>],
) -> (Vec<Option<Held>>, RootWork) {
    let mut work = RootWork::default();
    if provider != Memory::ReferenceCounting {
        return (vec![None; candidates.len()], work);
    }
    if graph.failure.is_some() {
        return (vec![Some(Held::Unproved); candidates.len()], work);
    }
    let sites = candidates.iter().map(|c| c.site + 1).max().unwrap_or(0);
    let mut contexts_of: Vec<Vec<usize>> = vec![Vec::new(); sites];
    let mut heap = vec![false; sites];
    for (at, candidate) in candidates.iter().enumerate() {
        contexts_of[candidate.site].push(at);
        heap[candidate.site] |= candidate.heap;
    }
    let mut owner: Vec<Option<usize>> = vec![None; graph.objects.len()];
    for (at, candidate) in candidates.iter().enumerate() {
        for object in candidate.objects {
            owner[*object] = Some(at);
        }
    }
    let mut walk = Walk {
        reached: vec![None; graph.objects.len()],
        pending: VecDeque::new(),
        rooted: vec![false; candidates.len()],
    };
    for (site, contexts) in contexts_of.iter().enumerate() {
        if heap[site] {
            for &at in contexts {
                walk.root(graph, candidates, at, &mut work);
            }
        }
    }
    let mut held: Vec<Option<Held>> = vec![None; candidates.len()];
    while let Some(class) = walk.pending.pop_front() {
        work.visited += 1;
        let Some(root) = walk.reached[class] else {
            continue;
        };
        for member in graph.class_members(class).to_vec() {
            let Some(at) = owner[member] else {
                continue;
            };
            held[at].get_or_insert(Held::By(root));
            let site = candidates[at].site;
            if !std::mem::replace(&mut heap[site], true) {
                work.turned += 1;
                for &other in &contexts_of[site] {
                    walk.root(graph, candidates, other, &mut work);
                }
            }
        }
        let children: Vec<Object> = graph
            .slots
            .range((class, Slot::Field(String::new()))..(class + 1, Slot::Field(String::new())))
            .flat_map(|(_, node)| graph.values[*node].objects.iter().copied())
            .collect();
        for child in children {
            walk.reach(graph, child, root);
        }
    }
    debug_assert!(work.visited <= graph.objects.len(), "{work:?}");
    for (at, held) in held.iter_mut().enumerate() {
        if walk.rooted[at] {
            let reached = match held {
                Some(Held::By(root)) if *root != at => Some(*root),
                _ => None,
            };
            *held = Some(Held::Root { reached });
        }
    }
    (held, work)
}

struct Walk {
    /// By representative object: the root allocation that first reached it.
    reached: Vec<Option<usize>>,
    pending: VecDeque<Object>,
    /// By candidate: whether its objects were already seeded as a root.
    rooted: Vec<bool>,
}

impl Walk {
    /// Seed a heap context's objects, when its descriptor is buffered.
    fn root(
        &mut self,
        graph: &Graph,
        candidates: &[Candidate<'_>],
        at: usize,
        work: &mut RootWork,
    ) {
        if !candidates[at].buffered || std::mem::replace(&mut self.rooted[at], true) {
            return;
        }
        work.roots += 1;
        for object in candidates[at].objects {
            self.reach(graph, *object, at);
        }
    }

    fn reach(&mut self, graph: &Graph, object: Object, root: usize) {
        let class = graph.representative(object);
        if self.reached[class].is_none() {
            self.reached[class] = Some(root);
            self.pending.push_back(class);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::memory::graph::{Instance, ObjectInfo};

    fn object(graph: &mut Graph, site: usize) -> (usize, Object) {
        let node = graph.node();
        let object = graph.object(
            ObjectInfo {
                label: format!("object-{site}"),
                site: Some(site),
                context: 0,
                instance: Instance::Recent,
                open: false,
            },
            node,
        );
        (node, object)
    }

    /// A buffered heap root reaches through an acyclic container: a walk
    /// that stopped at an object the collector does not buffer on its own
    /// would leave `leaf` in the frame. An unrelated object stays free.
    #[test]
    fn a_root_reaches_through_acyclic_containers_and_nothing_else() {
        let mut graph = Graph::new(10_000, 1_000);
        let (root_value, root) = object(&mut graph, 0);
        let (array_value, array) = object(&mut graph, 1);
        let (leaf_value, leaf) = object(&mut graph, 2);
        let (_, free) = object(&mut graph, 3);
        graph.store(root_value, Slot::Field("rows".to_owned()), array_value);
        graph.store(array_value, Slot::Elements, leaf_value);
        graph.solve();
        let candidate = |objects, site, buffered, heap| Candidate {
            objects,
            site,
            buffered,
            heap,
        };
        let roots = [root];
        let arrays = [array];
        let leaves = [leaf];
        let frees = [free];
        let candidates = [
            candidate(&roots, 0, true, true),
            candidate(&arrays, 1, false, true),
            candidate(&leaves, 2, true, false),
            candidate(&frees, 3, true, false),
        ];
        let (held, work) = obligate(&graph, Memory::ReferenceCounting, &candidates);
        assert_eq!(held[0], Some(Held::Root { reached: None }));
        assert_eq!(held[1], Some(Held::By(0)));
        assert_eq!(held[2], Some(Held::Root { reached: Some(0) }));
        assert_eq!(held[3], None);
        assert_eq!(work.roots, 2, "the root and the leaf it turned: {work:?}");
        assert_eq!(work.turned, 1);
        let (none, _) = obligate(&graph, Memory::NoGc, &candidates);
        assert!(none.iter().all(Option::is_none));
    }

    #[test]
    fn a_cycle_of_frame_candidates_only_buffers_if_a_heap_root_reaches_it() {
        let mut graph = Graph::new(10_000, 1_000);
        let (root_value, root) = object(&mut graph, 0);
        let (left_value, left) = object(&mut graph, 1);
        let (right_value, right) = object(&mut graph, 2);
        let peer = Slot::Field("peer".to_owned());
        graph.store(left_value, peer.clone(), right_value);
        graph.store(right_value, peer.clone(), left_value);
        graph.store(root_value, peer, left_value);
        graph.solve();
        let objects = [[root], [left], [right]];
        let mut candidates: Vec<_> = objects
            .iter()
            .enumerate()
            .map(|(site, objects)| Candidate {
                objects,
                site,
                buffered: true,
                heap: false,
            })
            .collect();
        let (held, work) = obligate(&graph, Memory::ReferenceCounting, &candidates);
        assert!(held.iter().all(Option::is_none));
        assert_eq!(work.roots, 0);

        candidates[0].heap = true;
        let (held, work) = obligate(&graph, Memory::ReferenceCounting, &candidates);
        assert_eq!(held[0], Some(Held::Root { reached: None }));
        assert_eq!(
            held[1..],
            [
                Some(Held::Root { reached: Some(0) }),
                Some(Held::Root { reached: Some(0) })
            ]
        );
        assert_eq!(work.turned, 2);
    }

    /// Placement is per site: a context proved frame is a heap object when
    /// another context of its site is heap, so it roots what it holds.
    #[test]
    fn a_heap_context_makes_every_context_of_its_site_a_root() {
        let mut graph = Graph::new(10_000, 1_000);
        let (_, heap) = object(&mut graph, 0);
        let (frame_value, frame) = object(&mut graph, 1);
        let (child_value, child) = object(&mut graph, 2);
        graph.store(frame_value, Slot::Field("child".to_owned()), child_value);
        graph.solve();
        let heaps = [heap];
        let frames = [frame];
        let children = [child];
        let candidates = [
            Candidate {
                objects: &heaps,
                site: 0,
                buffered: true,
                heap: true,
            },
            Candidate {
                objects: &frames,
                site: 0,
                buffered: true,
                heap: false,
            },
            Candidate {
                objects: &children,
                site: 1,
                buffered: false,
                heap: false,
            },
        ];
        let (held, _) = obligate(&graph, Memory::ReferenceCounting, &candidates);
        assert_eq!(held[2], Some(Held::By(1)));
        // Neither context holds the other: both are roots, and neither was
        // reached.
        assert_eq!(held[0], Some(Held::Root { reached: None }));
        assert_eq!(held[1], Some(Held::Root { reached: None }));
    }

    /// Movement is monotone: running the worklist on its own answer adds
    /// nothing, and no held allocation is released by more roots.
    #[test]
    fn the_worklist_only_moves_sites_to_the_heap() {
        let mut graph = Graph::new(10_000, 1_000);
        let objects: Vec<_> = (0..6).map(|site| object(&mut graph, site)).collect();
        for pair in objects.windows(2) {
            graph.store(pair[0].0, Slot::Elements, pair[1].0);
        }
        graph.solve();
        let singles: Vec<[Object; 1]> = objects.iter().map(|(_, object)| [*object]).collect();
        let mut heap = vec![false; 6];
        heap[2] = true;
        loop {
            let candidates: Vec<_> = singles
                .iter()
                .enumerate()
                .map(|(site, objects)| Candidate {
                    objects,
                    site,
                    buffered: true,
                    heap: heap[site],
                })
                .collect();
            let (held, _) = obligate(&graph, Memory::ReferenceCounting, &candidates);
            let next: Vec<_> = heap
                .iter()
                .zip(&held)
                .map(|(heap, held)| *heap || held.is_some())
                .collect();
            for (before, after) in heap.iter().zip(&next) {
                assert!(!before || *after, "a site returned from heap to frame");
            }
            if next == heap {
                break;
            }
            heap = next;
        }
        assert_eq!(heap, [false, false, true, true, true, true]);
    }
}
