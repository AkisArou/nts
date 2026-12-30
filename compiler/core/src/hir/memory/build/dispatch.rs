//! Calls through a dispatch slot, linked in work proportional to the calls and
//! the slot's implementations.
//!
//! A virtual or closure call can reach every implementation of its slot. Each
//! implementation gets its own context from its first callers, up to
//! `Limits::contexts_per_function`, and one merged context after that. Linking
//! every call to every implementation's merged context made the edges calls ×
//! implementations: 770 calls × 160 closures in #1507's 32-copy reproducer,
//! where every receiver came from outside the program, so no arriving identity
//! could narrow the set.
//!
//! Past the bound, the calls of one slot and arity share one dispatch summary:
//! each call copies its arguments into the summary's parameters and its result
//! out of the summary's result once, and the summary reaches each saturated
//! implementation's merged context (or applies its parametric summary) once.
//! Below the bound nothing changes: a call still gets its own context of each
//! implementation that has room, and recursion still links the ancestor.
//!
//! A call joins the summary once any implementation of its slot is saturated,
//! so it also reaches implementations that saturate after it. That is a sound
//! over-approximation, and only past the bound. The memory report reads the
//! exact caller relation after charging for its projection.

#[cfg(test)]
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use super::super::graph::Node;
use super::super::summary::Summary;
use super::{Builder, ValueId};

/// A slot's calls of one arity: the arguments a call spells are its signature.
type DispatchKey = (u32, usize);

/// The builder's dispatch state.
pub(super) struct Dispatch {
    /// Calls past the context bound, per slot and arity.
    slots: BTreeMap<DispatchKey, DispatchSummary>,
    /// Per implementation: calls that applied its parametric summary
    /// themselves, bounded as contexts are.
    summary_calls: Vec<usize>,
}

impl Dispatch {
    pub(super) fn new(functions: usize) -> Self {
        Self {
            slots: BTreeMap::new(),
            summary_calls: vec![0; functions],
        }
    }

    fn call_rows(&self) -> impl Iterator<Item = (usize, usize, ValueId)> + '_ {
        self.slots.values().flat_map(|summary| {
            summary.members.iter().flat_map(|&(context, call)| {
                summary
                    .fallbacks
                    .iter()
                    .map(move |&FallbackContext(child)| {
                        #[cfg(test)]
                        PROJECTED_CALLS.set(PROJECTED_CALLS.get() + 1);
                        (context, child, call)
                    })
            })
        })
    }

    fn call_row_count(&self) -> usize {
        self.slots.values().fold(0, |count, summary| {
            count.saturating_add(
                summary
                    .members
                    .len()
                    .saturating_mul(summary.fallbacks.len()),
            )
        })
    }
}

struct DispatchSummary {
    /// Implementations whose own contexts (or per-call summaries) still have
    /// room, in the slot's order. Each leaves once, when it saturates.
    open: Vec<usize>,
    /// Some implementation has no body to link.
    unavailable: bool,
    parameters: Vec<Node>,
    result: Node,
    /// Calls past the bound: their context and call.
    members: Vec<(usize, ValueId)>,
    /// Merged contexts the summary reaches, in link order.
    fallbacks: Vec<FallbackContext>,
    /// Some implementation's parametric summary is applied to it.
    summarized: bool,
    /// Field writes of the parametric summaries applied to it.
    writes: BTreeSet<String>,
}

#[derive(Clone, Copy, Eq)]
#[cfg_attr(not(test), derive(PartialEq))]
struct FallbackContext(usize);

#[cfg(test)]
thread_local! {
    static FALLBACK_COMPARISONS: Cell<usize> = const { Cell::new(0) };
    static PROJECTED_CALLS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
impl PartialEq for FallbackContext {
    fn eq(&self, other: &Self) -> bool {
        // A membership scan spends comparisons outside the graph's budget.
        FALLBACK_COMPARISONS.set(FALLBACK_COMPARISONS.get() + 1);
        self.0 == other.0
    }
}

impl DispatchSummary {
    /// Some implementation is past the bound and reached through the summary.
    fn engaged(&self) -> bool {
        !self.fallbacks.is_empty() || self.summarized
    }
}

/// One implementation's way in from a call of a given arity.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Entry {
    Unavailable,
    /// A parametric summary whose parameters the call supplies.
    Summarized,
    Context,
}

impl Builder<'_> {
    fn entry(&self, target: usize, arity: usize) -> Entry {
        if self.program.funcs[target].blocks.is_empty() {
            return Entry::Unavailable;
        }
        match &self.summaries[target] {
            Some(summary)
                if summary
                    .parameters
                    .iter()
                    .all(|slot| (*slot as usize) < arity) =>
            {
                Entry::Summarized
            }
            _ => Entry::Context,
        }
    }

    fn summary_of(&self, target: usize) -> Summary {
        self.summaries[target]
            .clone()
            .expect("a summarized implementation has its summary")
    }

    /// The memory report reads callers and effects per call: give it the
    /// relation the summaries stand for, after the graph is solved.
    pub(super) fn settle_dispatch_summaries(&mut self) {
        let rows = self.dispatch.call_row_count();
        if !self.graph.charge_many(rows) {
            return;
        }
        self.calls.reserve(rows);
        self.calls.extend(self.dispatch.call_rows());
        for summary in self
            .dispatch
            .slots
            .values()
            .filter(|summary| !summary.writes.is_empty())
        {
            let mut applied = rustc_hash::FxHashSet::default();
            for &(context, _) in &summary.members {
                // Charge the same prefix of call effects if the budget runs
                // out. Several calls by this activation have the same writes.
                if !self.graph.charge_many(summary.writes.len()) {
                    return;
                }
                if applied.insert(context) {
                    self.contexts[context]
                        .effects
                        .writes
                        .extend(summary.writes.iter().cloned());
                }
            }
        }
    }

    /// A virtual or closure call whose slot has known implementations.
    pub(super) fn dispatch_call(
        &mut self,
        context: usize,
        id: ValueId,
        slot: u32,
        args: &[ValueId],
    ) {
        let key = (slot, args.len());
        if !self.dispatch.slots.contains_key(&key) {
            self.open_dispatch_summary(key);
        }
        if self.contents_failed() || !self.dispatch.slots.contains_key(&key) {
            return;
        }
        if self.dispatch.slots[&key].unavailable {
            self.opaque(context, id, args, "call body unavailable");
        }
        self.recursive_dispatch(context, id, key, args);
        let open = std::mem::take(&mut self.dispatch.slots.get_mut(&key).expect("opened").open);
        let mut still_open = Vec::with_capacity(open.len());
        let mut saturated = Vec::new();
        for target in open {
            if self.contents_failed() || !self.graph.charge() {
                return;
            }
            match self.entry(target, args.len()) {
                Entry::Unavailable => {}
                Entry::Summarized => {
                    if self.dispatch.summary_calls[target] < self.limits.contexts_per_function {
                        self.dispatch.summary_calls[target] += 1;
                        self.summary_used[target] = true;
                        let summary = self.summary_of(target);
                        self.apply_summary(context, id, args, &summary);
                        still_open.push(target);
                    } else {
                        saturated.push(target);
                    }
                }
                Entry::Context => {
                    let child = self.context(target, Some(context), Some(id));
                    if self.fallback_contexts[target] == Some(child) {
                        saturated.push(target);
                    } else {
                        self.link_call(context, id, args, child, true);
                        still_open.push(target);
                    }
                }
            }
        }
        self.dispatch.slots.get_mut(&key).expect("opened").open = still_open;
        for target in saturated {
            self.link_saturated(key, target);
        }
        if self.dispatch.slots[&key].engaged() {
            self.join_dispatch_summary(context, id, key, args);
        }
    }

    fn open_dispatch_summary(&mut self, key: DispatchKey) {
        let targets = self.targets.get(key.0).cloned().unwrap_or_default();
        if !self.graph.charge_many(targets.len().saturating_add(key.1)) {
            return;
        }
        let unavailable = targets
            .iter()
            .any(|&target| self.program.funcs[target].blocks.is_empty());
        let open = targets
            .into_iter()
            .filter(|&target| !self.program.funcs[target].blocks.is_empty())
            .collect();
        let parameters = (0..key.1).map(|_| self.graph.node()).collect();
        let result = self.graph.node();
        self.dispatch.slots.insert(
            key,
            DispatchSummary {
                open,
                unavailable,
                parameters,
                result,
                members: Vec::new(),
                fallbacks: Vec::new(),
                summarized: false,
                writes: BTreeSet::new(),
            },
        );
    }

    /// Recursion through the slot links the ancestor activation, as a direct
    /// recursive call does, even for an implementation past the bound.
    fn recursive_dispatch(
        &mut self,
        context: usize,
        id: ValueId,
        key: DispatchKey,
        args: &[ValueId],
    ) {
        let Some(targets) = self.targets.get(key.0) else {
            return;
        };
        let callers: Vec<_> = self.contexts[context]
            .ancestors
            .iter()
            .copied()
            .chain([context])
            .collect();
        if !self.graph.charge_many(callers.len()) {
            return;
        }
        let mut recursive = BTreeSet::new();
        for caller in callers {
            let function = self.contexts[caller].function;
            if targets.binary_search(&function).is_ok()
                && !self.dispatch.slots[&key].open.contains(&function)
                && self.entry(function, args.len()) == Entry::Context
            {
                recursive.insert(function);
            }
        }
        for function in recursive {
            let child = self.context(function, Some(context), Some(id));
            if self.fallback_contexts[function] != Some(child) {
                self.link_call(context, id, args, child, true);
            }
        }
    }

    /// An implementation past the bound joins the summary once.
    fn link_saturated(&mut self, key: DispatchKey, target: usize) {
        let parameters = self.dispatch.slots[&key].parameters.clone();
        let result = self.dispatch.slots[&key].result;
        match self.entry(target, key.1) {
            Entry::Unavailable => {}
            Entry::Summarized => {
                self.summary_used[target] = true;
                let summary = self.summary_of(target);
                let erased_seeds = self
                    .outcome_index
                    .as_mut()
                    .map(|index| &mut index.erased_summary_seeds);
                summary.instantiate(&mut self.graph, &parameters, result, erased_seeds);
                let entry = self.dispatch.slots.get_mut(&key).expect("opened");
                entry.writes.extend(summary.writes.iter().cloned());
                entry.summarized = true;
            }
            Entry::Context => {
                let Some(child) = self.fallback_contexts[target] else {
                    unreachable!("a saturated implementation has its merged context");
                };
                let fallback = FallbackContext(child);
                // Each target leaves open once per slot and arity and owns
                // its fallback context, so appending preserves uniqueness.
                debug_assert_eq!(self.contexts[child].function, target);
                for (parameter, slot) in self.parameters[target].clone() {
                    let value = self.value(child, parameter);
                    if let Some(receiver) = self.dispatched_receiver(target, slot) {
                        self.graph.copy(receiver, value);
                    } else if let Some(&argument) = parameters.get(slot as usize) {
                        self.graph.copy(argument, value);
                    } else {
                        self.outside(
                            child,
                            value,
                            format!("{}:missing-parameter:{slot}", self.contexts[child].key),
                        );
                    }
                }
                self.graph.copy(self.contexts[child].result, result);
                self.dispatch
                    .slots
                    .get_mut(&key)
                    .expect("opened")
                    .fallbacks
                    .push(fallback);
            }
        }
    }

    fn join_dispatch_summary(
        &mut self,
        context: usize,
        id: ValueId,
        key: DispatchKey,
        args: &[ValueId],
    ) {
        let summary = &self.dispatch.slots[&key];
        let parameters = summary.parameters.clone();
        let result = summary.result;
        for (&arg, parameter) in args.iter().zip(parameters) {
            self.graph.copy(self.value(context, arg), parameter);
        }
        self.graph.copy(result, self.value(context, id));
        self.dispatch
            .slots
            .get_mut(&key)
            .expect("opened")
            .members
            .push((context, id));
    }

    /// One call's own activation of an implementation; a `dispatched` one
    /// reached it through its slot.
    pub(super) fn link_call(
        &mut self,
        context: usize,
        id: ValueId,
        args: &[ValueId],
        child: usize,
        dispatched: bool,
    ) {
        self.calls.push((context, child, id));
        let target = self.contexts[child].function;
        let parameters = self.parameters[target].clone();
        for (parameter, slot) in parameters {
            if let Some(receiver) = dispatched
                .then(|| self.dispatched_receiver(target, slot))
                .flatten()
            {
                self.graph.copy(receiver, self.value(child, parameter));
            } else if let Some(arg) = args.get(slot as usize) {
                self.graph
                    .copy(self.value(context, *arg), self.value(child, parameter));
            } else {
                let value = self.value(child, parameter);
                self.outside(
                    child,
                    value,
                    format!("{}:missing-parameter:{slot}", self.contexts[child].key),
                );
            }
        }
        self.graph
            .copy(self.contexts[child].result, self.value(context, id));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::tests::{function, origin};
    use super::super::{Builder, Limits, Purpose, solved};
    use super::{FALLBACK_COMPARISONS, FallbackContext, PROJECTED_CALLS};
    use crate::hir::facts::Facts;
    use crate::hir::{
        Block, BlockId, Callee, HirType, Layout, ManagedType, OpKind, Param, ParamShape, Program,
        Terminator, TypeId, ValueId,
    };

    fn object() -> HirType {
        HirType::Managed(ManagedType::Object(TypeId(1)))
    }

    /// `module#init` allocates one object per call and passes it through
    /// slot 0, which every implementation returns. A leaf implementation has a
    /// parametric summary under the memory report; the others need a context.
    fn program(calls: usize, implementations: usize, leaf: bool, closure: bool) -> Program {
        let callee = if closure {
            Callee::Closure { slot: 0 }
        } else {
            Callee::Virtual {
                slot: 0,
                declared: "method".to_owned(),
            }
        };
        let mut kinds = Vec::new();
        for call in 0..calls {
            kinds.push(OpKind::ObjectNew {
                frame: false,
                region: None,
            });
            kinds.push(OpKind::Call {
                callee: callee.clone(),
                args: vec![ValueId(u32::try_from(2 * call).expect("test value"))],
                frame: None,
            });
        }
        let mut root = function("module#init".to_owned(), kinds);
        for value in &mut root.values {
            value.ty = object();
        }
        let mut program = Program::default();
        program.funcs.push(root);
        for at in 0..implementations {
            let name = format!("impl-{at}");
            let mut body = function(name.clone(), vec![OpKind::Param(0), OpKind::BlockParam(0)]);
            body.values[0].ty = object();
            body.values[1].ty = object();
            body.params.push(Param {
                name: "receiver".to_owned(),
                ty: object(),
                origin: origin(),
                shape: ParamShape::Ordinary,
                known: Facts::TOP,
                written: None,
            });
            body.return_type = object();
            if leaf {
                body.blocks[0].ops = vec![ValueId(0)];
                body.blocks[0].terminator = Terminator::Return(Some(ValueId(0)));
            } else {
                body.blocks = vec![
                    Block {
                        params: Vec::new(),
                        ops: vec![ValueId(0)],
                        terminator: Terminator::Jump {
                            target: BlockId(1),
                            args: vec![ValueId(0)],
                        },
                    },
                    Block {
                        params: vec![ValueId(1)],
                        ops: Vec::new(),
                        terminator: Terminator::Return(Some(ValueId(1))),
                    },
                ];
            }
            program.funcs.push(body);
            program.layouts.push(Layout {
                types: Vec::new(),
                name: format!("layout-{at}"),
                interfaces: Vec::new(),
                fields: Vec::new(),
                methods: [(0, name)].into(),
                base: None,
            });
        }
        program
    }

    fn root(build: &Builder<'_>) -> usize {
        build
            .contexts
            .iter()
            .position(|context| context.function == 0)
            .expect("module#init has its context")
    }

    fn objects(build: &Builder<'_>, node: usize) -> BTreeSet<usize> {
        build.graph.values[node].objects.iter().copied().collect()
    }

    fn allocation(call: usize) -> ValueId {
        ValueId(u32::try_from(2 * call).expect("test value"))
    }

    fn call(call: usize) -> ValueId {
        ValueId(u32::try_from(2 * call + 1).expect("test value"))
    }

    #[test]
    fn dispatch_work_is_linear_in_calls_plus_implementations() {
        for purpose in [Purpose::Contents, Purpose::MemoryReport] {
            for leaf in [false, true] {
                let mut per_item = Vec::new();
                let mut fallback_comparisons = Vec::new();
                for n in [16, 64, 256] {
                    let program = program(n, n, leaf, true);
                    FALLBACK_COMPARISONS.set(0);
                    let build = solved(&program, Limits::default(), purpose);
                    let comparisons = FALLBACK_COMPARISONS.get();
                    assert!(
                        build.graph.failure.is_none(),
                        "n={n}: {:?}",
                        build.graph.failure
                    );
                    // The memory report reads the exact caller relation, one
                    // row per call past the bound and merged context: that is
                    // the size of its output, paid only by the census.
                    let expanded = if purpose == Purpose::MemoryReport {
                        build.dispatch.call_row_count()
                    } else {
                        0
                    };
                    assert_eq!(
                        expanded,
                        if purpose == Purpose::MemoryReport && !leaf {
                            (n - Limits::default().contexts_per_function) * n
                        } else {
                            0
                        }
                    );
                    let linked = build.graph.work - expanded;
                    // Thousandths of a unit per call and implementation.
                    let work = linked * 1000 / (2 * n);
                    println!(
                        "memory-cost-control\tdispatch\tpurpose={purpose:?}\tleaf={leaf}\tn={n}\twork={}\treport-rows={expanded}\tedges={}\tcontexts={}\tfallback-comparisons={comparisons}",
                        build.graph.work,
                        build.graph.edges,
                        build.contexts.len()
                    );
                    per_item.push(work);
                    fallback_comparisons.push(comparisons);
                }
                // Pairwise links made this n²: 16 times the work per item
                // from 16 to 256.
                assert!(
                    4 * per_item[2] <= 5 * per_item[0],
                    "purpose={purpose:?} leaf={leaf}: work per call and implementation grows: {per_item:?}"
                );
                assert_eq!(
                    fallback_comparisons, [0; 3],
                    "purpose={purpose:?} leaf={leaf}: saturation scanned previous fallbacks at 16, 64 or 256 targets"
                );
            }
        }
    }

    #[test]
    fn calls_below_the_bound_keep_their_own_activations() {
        for purpose in [Purpose::Contents, Purpose::MemoryReport] {
            for leaf in [false, true] {
                for closure in [false, true] {
                    let bound = Limits::default().contexts_per_function;
                    let calls = 2 * bound;
                    let program = program(calls, 2, leaf, closure);
                    let build = solved(&program, Limits::default(), purpose);
                    assert!(build.graph.failure.is_none(), "{:?}", build.graph.failure);
                    let root = root(&build);
                    let members: BTreeSet<usize> = (bound..calls)
                        .flat_map(|at| objects(&build, build.value(root, allocation(at))))
                        .collect();
                    for at in 0..calls {
                        let own = objects(&build, build.value(root, allocation(at)));
                        let result = objects(&build, build.value(root, call(at)));
                        assert!(!own.is_empty());
                        if at < bound {
                            assert_eq!(
                                result, own,
                                "{purpose:?} leaf={leaf} call {at} is below the bound"
                            );
                        } else {
                            // Past the bound, the calls share one summary.
                            assert!(own.is_subset(&result));
                            assert_eq!(
                                result, members,
                                "{purpose:?} leaf={leaf} call {at} shares the summary"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_memory_report_expands_each_summary_call_to_every_merged_context() {
        let bound = Limits::default().contexts_per_function;
        let calls = 2 * bound;
        let implementations = 3;
        let program = program(calls, implementations, false, false);
        let build = solved(&program, Limits::default(), Purpose::MemoryReport);
        assert!(build.graph.failure.is_none(), "{:?}", build.graph.failure);
        let root = root(&build);
        let fallbacks = &build.dispatch.slots[&(0, 1)].fallbacks;
        let expected: Vec<_> = (1..=implementations)
            .map(|target| build.fallback_contexts[target].expect("saturated implementation"))
            .collect();
        assert!(fallbacks.iter().map(|fallback| fallback.0).eq(expected));
        let expanded: Vec<_> = build.dispatch.call_rows().collect();
        assert_eq!(expanded.len(), (calls - bound) * implementations);
        for target in 1..=implementations {
            let merged = build.fallback_contexts[target].expect("saturated implementation");
            let (parameter, _) = build.parameters[target][0];
            let received = objects(&build, build.value(merged, parameter));
            for at in 0..calls {
                let edge = (root, merged, call(at));
                // The accessor and the settled call list agree: site, then
                // summary, then each merged context.
                assert_eq!(expanded.contains(&edge), at >= bound, "call {at}");
                assert_eq!(build.calls.contains(&edge), at >= bound, "call {at}");
                let argument = objects(&build, build.value(root, allocation(at)));
                assert_eq!(
                    argument.is_subset(&received),
                    at >= bound,
                    "call {at}'s argument reaches the merged context only past the bound"
                );
            }
        }
    }

    #[test]
    fn dispatch_rejects_an_unaffordable_product_before_visiting_any_row() {
        for n in [64_u32, 128, 256] {
            let program = program(1, 1, false, false);
            let mut build = Builder::new(&program, Limits::default(), Purpose::MemoryReport);
            build.open_dispatch_summary((0, 1));
            let summary = build.dispatch.slots.get_mut(&(0, 1)).expect("open slot");
            summary
                .members
                .extend((0..n).map(|call| (0, ValueId(call))));
            summary
                .fallbacks
                .extend((0..n as usize).map(FallbackContext));
            let rows = n as usize * n as usize;
            build.graph.work_limit = build.graph.work + rows - 1;
            PROJECTED_CALLS.set(0);
            build.settle_dispatch_summaries();
            assert!(build.graph.failure.is_some());
            assert_eq!(
                PROJECTED_CALLS.get(),
                0,
                "N={n} projected rows before charge"
            );
            assert_eq!(build.calls, []);

            build.graph.failure = None;
            build.graph.work_limit += 1;
            build.settle_dispatch_summaries();
            assert!(build.graph.failure.is_none());
            assert_eq!(PROJECTED_CALLS.get(), rows, "N={n} admitted rows");
            assert_eq!(build.calls.len(), rows);
        }
    }
}
