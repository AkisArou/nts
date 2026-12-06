//! Escaping outcomes are a column of the existing shared call index.
//! A return type or entry name never proves `NoRaise`. Only accepted placed
//! producers, their actual bodies and the helper contract can close an edge.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::super::{Callee, EntryUnwind, HirType, Op, OpKind, Program, ValueId, regions, runtime};
use super::graph::{Graph, Node};

/// A direct-call view of the outcomes that can skip an ownership handoff.
/// Indirect producers are unsealed, so no dispatch precision is assumed.
pub(in crate::hir) struct DirectEffects<'p> {
    by_name: BTreeMap<&'p str, usize>,
    skips_handoff: Vec<bool>,
    exit: Exit,
}

impl<'p> DirectEffects<'p> {
    pub(in crate::hir) fn of(program: &'p Program) -> Self {
        let by_name: BTreeMap<_, _> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(at, func)| (func.name.as_str(), at))
            .collect();
        let edges = program
            .funcs
            .iter()
            .map(|func| {
                func.blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .filter_map(|id| {
                        if let OpKind::Call {
                            callee: Callee::Direct(name),
                            ..
                        } = &func.value(*id).kind
                        {
                            by_name.get(name.as_str()).copied()
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .collect::<Vec<_>>();
        let exit = Exit::of(program);
        let (skips_handoff, _, _) = propagate(program, &edges, &by_name, exit, Query::Handoff);
        Self {
            by_name,
            skips_handoff,
            exit,
        }
    }

    pub(in crate::hir) fn may_skip_handoff(&self, op: &Op) -> bool {
        if let OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } = &op.kind
        {
            return self
                .by_name
                .get(name.as_str())
                .is_none_or(|at| self.skips_handoff[*at]);
        }
        Query::Handoff.includes(intrinsic(op, &self.by_name, self.exit))
    }
}

/// What an uncaught exception does to the program, by its product contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hir) enum Exit {
    /// The host can resume or its contract is missing. Keep the transfer.
    Unknown,
    /// Every entry is terminal: `nts_uncaught` ends the process, so no
    /// surviving caller observes its payload or anything live at the call,
    /// and nothing reenters through it (`regions::helper` reads it the same way).
    ///
    /// No program code runs after it: `nts_uncaught` (`runtime/c/nts_runtime.c`)
    /// jumps to a landing only where one is pushed, and only Node-API entries
    /// push one (a resuming product); otherwise it reads the payload's message,
    /// prints and calls `exit(1)`. The opt-in census `atexit` hook writes
    /// allocator counters without running program code. Native products dispatch
    /// neither process exit listeners nor uncaught exception listeners
    /// (`runtime/node/process/process.c` and `bindings.node.mjs`) and have no
    /// finalization callbacks. If the runtime starts running compiled code
    /// during uncaught exit, the product must keep the transfer.
    Terminates,
}

impl Exit {
    #[must_use]
    pub(in crate::hir) fn of(program: &Program) -> Self {
        if program.entry_unwind == Some(EntryUnwind::Terminal) {
            Self::Terminates
        } else {
            Self::Unknown
        }
    }

    pub(in crate::hir) fn terminates(self, kind: &OpKind) -> bool {
        self == Self::Terminates && is_uncaught(kind)
    }
}

pub(in crate::hir) fn is_uncaught(kind: &OpKind) -> bool {
    matches!(kind, OpKind::Call { callee: Callee::External(name), .. } if name == "nts_uncaught")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Continues,
    Escapes,
    Terminates,
}

#[derive(Clone, Copy)]
enum Query {
    Escape,
    MemoryReport,
    Handoff,
}

impl Query {
    fn includes(self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::Continues => false,
            Outcome::Escapes => true,
            // A terminal call skips the remaining work of the caller.
            Outcome::Terminates => matches!(self, Self::Handoff),
        }
    }
}

/// This operation's own outcome, excluding complete exceptional successors.
/// The call index propagates outcomes from direct body calls.
fn intrinsic(op: &Op, by_name: &BTreeMap<&str, usize>, exit: Exit) -> Outcome {
    if exit.terminates(&op.kind) {
        return Outcome::Terminates;
    }
    let escapes = match &op.kind {
        OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } => !by_name.contains_key(name.as_str()),
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => runtime::has_exceptional_outcome(name),
        OpKind::Binary { .. } | OpKind::Unary { .. } => op.ty == HirType::BigInt,
        OpKind::Param(_)
        | OpKind::BlockParam(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstFloat(_)
        | OpKind::ConstBool(_)
        | OpKind::ConstNull
        | OpKind::ConstUndefined
        | OpKind::ConstString(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::ClosureStatic
        | OpKind::ObjectNew { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::Erase { .. }
        | OpKind::Unerase { .. }
        | OpKind::Convert(_)
        | OpKind::FieldView { .. }
        | OpKind::NativeStringView { .. }
        | OpKind::OptionalPayload(_)
        | OpKind::Optional { .. }
        | OpKind::OptionalDefined(_)
        | OpKind::GlobalGet(_)
        | OpKind::GlobalSet { .. }
        | OpKind::FieldGet { .. }
        | OpKind::FieldSet { .. }
        | OpKind::ArrayGet { .. }
        | OpKind::ArraySet { .. }
        | OpKind::Length(_)
        | OpKind::StringUnitAt { .. }
        | OpKind::TagOf { .. }
        | OpKind::InstanceOf { .. }
        | OpKind::CellReady { .. }
        | OpKind::NativeMalloc { .. }
        | OpKind::Retain(_)
        | OpKind::Release(_) => false,
        // Includes suspension/reentry and future implicit producers. An
        // unrecognised producer never grants a proved-empty event set. A
        // dispatch slot alone does not seal incoming implementations.
        _ => true,
    };
    if escapes {
        Outcome::Escapes
    } else {
        Outcome::Continues
    }
}

pub(super) fn escaping(
    program: &Program,
    edges: &[Vec<usize>],
    by_name: &BTreeMap<&str, usize>,
    exit: Exit,
    report_presence: bool,
) -> (Vec<bool>, Vec<bool>, usize) {
    let query = if report_presence {
        Query::MemoryReport
    } else {
        Query::Escape
    };
    propagate(program, edges, by_name, exit, query)
}

/// Each column promotes once and visits a caller edge at most twice across
/// the two columns. The caller supplies the edges of its existing call index.
fn propagate(
    program: &Program,
    edges: &[Vec<usize>],
    by_name: &BTreeMap<&str, usize>,
    exit: Exit,
    query: Query,
) -> (Vec<bool>, Vec<bool>, usize) {
    let report_presence = matches!(query, Query::MemoryReport);
    let mut work = edges.len();
    let mut callers = vec![Vec::new(); edges.len()];
    for (from, targets) in edges.iter().enumerate() {
        for &to in targets {
            callers[to].push(from);
            work += 1;
        }
    }
    let mut raises = vec![false; edges.len()];
    let mut reenters = vec![false; edges.len()];
    let mut pending = VecDeque::new();
    for (at, function) in program.funcs.iter().enumerate() {
        let mut unknown = function.abstract_declaration || function.blocks.is_empty();
        let mut reentry = unknown;
        for &id in function.blocks.iter().flat_map(|block| &block.ops) {
            work += 1;
            let op = function.values.get(id.0 as usize);
            let Some(op) = op else {
                unknown = true;
                reentry = true;
                continue;
            };
            let outcome = intrinsic(op, by_name, exit);
            unknown |= query.includes(outcome);
            reentry |= match &op.kind {
                OpKind::Call {
                    callee: Callee::Direct(name),
                    ..
                } => !by_name.contains_key(name.as_str()),
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } => {
                    outcome != Outcome::Terminates && {
                        let known = regions::helper(name, program.entry_unwind).is_some()
                            || (report_presence
                                && regions::presence_access(name, args.len(), &op.ty).is_some());
                        !known || runtime::has_exceptional_outcome(name)
                    }
                }
                OpKind::Call { .. }
                | OpKind::Await { .. }
                | OpKind::Suspend { .. }
                | OpKind::PromiseSubscribe { .. } => true,
                _ => Query::Escape.includes(outcome),
            };
        }
        raises[at] = unknown;
        reenters[at] = reentry;
        if unknown || reentry {
            pending.push_back(at);
        }
    }
    while let Some(child) = pending.pop_front() {
        for &parent in &callers[child] {
            work += 1;
            let changed =
                (raises[child] && !raises[parent]) || (reenters[child] && !reenters[parent]);
            raises[parent] |= raises[child];
            reenters[parent] |= reenters[child];
            if changed {
                pending.push_back(parent);
            }
        }
    }
    raises.truncate(program.funcs.len());
    reenters.truncate(program.funcs.len());
    (raises, reenters, work)
}

pub(super) struct Index {
    pub edges: Vec<Vec<usize>>,
    pub slots: BTreeMap<u32, usize>,
    pub erased_summary_seeds: BTreeSet<Node>,
}

/// Both liveness fences and the event graph read this table of witnesses.
pub(super) type Fences = Vec<BTreeMap<ValueId, String>>;

/// Use the report's solved aliases for the receiver's outside provenance.
/// Erasure is tracked on the existing copy edges, including instantiated
/// summaries and heap slots. Tainting object identities would also open
/// independent typed aliases, including every static closure's shared object.
fn closed_receivers<'a>(
    program: &Program,
    graph: &mut Graph,
    contexts: impl Iterator<Item = (usize, &'a BTreeMap<ValueId, Node>)>,
    mut erased: BTreeSet<Node>,
) -> Option<BTreeSet<(usize, ValueId)>> {
    let mut dispatches = Vec::new();
    for (function, values) in contexts {
        if !graph.charge_many(values.len()) {
            return None;
        }
        let body = &program.funcs[function];
        for (&id, &node) in values {
            let op = body.value(id);
            if op.ty == HirType::Erased {
                erased.insert(node);
            }
            if let OpKind::Call {
                callee: Callee::Closure { .. } | Callee::Virtual { .. },
                args,
                ..
            } = &op.kind
            {
                dispatches.push((function, id, args.first().and_then(|arg| values.get(arg))));
            }
        }
    }
    let mut pending: Vec<_> = erased.iter().copied().collect();
    while let Some(node) = pending.pop() {
        if !graph.charge_many(graph.flow_from(node).0.len()) {
            return None;
        }
        for &into in graph.flow_from(node).0 {
            if erased.insert(into) {
                pending.push(into);
            }
        }
    }
    let mut closed = BTreeSet::new();
    let mut open = BTreeSet::new();
    for (function, id, receiver) in dispatches {
        let objects = receiver.map_or(0, |node| graph.values[*node].objects.len());
        if !graph.charge_many(objects + 1) {
            return None;
        }
        let confined = receiver.is_some_and(|node| {
            objects != 0
                && !erased.contains(node)
                && graph.values[*node].objects.iter().all(|&object| {
                    !graph.is_widened(object) && !graph.objects[graph.representative(object)].open
                })
        });
        if confined {
            closed.insert((function, id));
        } else {
            open.insert((function, id));
        }
    }
    closed.retain(|call| !open.contains(call));
    Some(closed)
}

/// Native field chains load or store at verified offsets. A failed open
/// chain traps. View tagging writes a descriptor, and a slot is a constant.
/// These have no escaping continuation on either native backend.
fn report_intrinsic(op: &Op, by_name: &BTreeMap<&str, usize>, exit: Exit) -> Outcome {
    match op.kind {
        OpKind::SharedFieldGet { .. }
        | OpKind::OpenFieldGet { .. }
        | OpKind::OpenFieldSet { .. }
        | OpKind::ViewOfClass { .. }
        | OpKind::DispatchSlot(_) => Outcome::Continues,
        _ => intrinsic(op, by_name, exit),
    }
}

fn dispatch_slot(kind: &OpKind) -> Option<u32> {
    match kind {
        OpKind::Call {
            callee: Callee::Virtual { slot, .. } | Callee::Closure { slot },
            ..
        } => Some(*slot),
        _ => None,
    }
}

impl Index {
    pub(super) fn fences<'a>(
        self,
        program: &Program,
        by_name: &BTreeMap<&str, usize>,
        incomplete: &BTreeSet<u32>,
        graph: &mut Graph,
        contexts: impl Iterator<Item = (usize, &'a BTreeMap<ValueId, Node>)>,
    ) -> Option<Fences> {
        let closed = if self.slots.is_empty() {
            BTreeSet::new()
        } else {
            closed_receivers(program, graph, contexts, self.erased_summary_seeds)?
        };
        let exit = Exit::of(program);
        let mut pending = VecDeque::new();
        let mut raises = vec![false; self.edges.len()];
        let mut fences = vec![BTreeMap::new(); program.funcs.len()];
        let mut calls = Vec::new();
        for (at, body) in program.funcs.iter().enumerate() {
            let mut escapes = body.abstract_declaration || body.blocks.is_empty();
            for &id in body.blocks.iter().flat_map(|block| &block.ops) {
                if !graph.charge() {
                    return None;
                }
                let op = body.value(id);
                if let Some(slot) = dispatch_slot(&op.kind) {
                    if let Some(&target) = self.slots.get(&slot)
                        && !incomplete.contains(&slot)
                        && closed.contains(&(at, id))
                    {
                        calls.push((at, id, target));
                        continue;
                    }
                } else if let OpKind::Call {
                    callee: Callee::Direct(name),
                    ..
                } = &op.kind
                {
                    if let Some(&target) = by_name.get(name.as_str()) {
                        calls.push((at, id, target));
                        continue;
                    }
                } else if !Query::Escape.includes(report_intrinsic(op, by_name, exit)) {
                    continue;
                }
                escapes = true;
                fences[at].insert(id, witness(op, false));
            }
            if escapes {
                raises[at] = true;
                pending.push_back(at);
            }
        }
        if !graph.charge_many(self.edges.len()) {
            return None;
        }
        let mut callers = vec![Vec::new(); self.edges.len()];
        for (from, targets) in self.edges.into_iter().enumerate() {
            if !graph.charge_many(targets.len()) {
                return None;
            }
            for to in targets {
                callers[to].push(from);
            }
        }
        // A body or slot changes from sealed to escaping at most once, even
        // when they form a recursive component.
        while let Some(child) = pending.pop_front() {
            if !graph.charge_many(callers[child].len()) {
                return None;
            }
            for &parent in &callers[child] {
                if !raises[parent] {
                    raises[parent] = true;
                    pending.push_back(parent);
                }
            }
        }
        for (at, id, target) in calls {
            if raises[target] {
                fences[at].insert(id, witness(program.funcs[at].value(id), true));
            }
        }
        Some(fences)
    }
}

fn witness(op: &Op, closed_dispatch: bool) -> String {
    match &op.kind {
        OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } => format!("unsealed body outcome: {name}"),
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } if runtime::raising(name).is_some() => {
            format!("escaping call outcome: {name}")
        }
        OpKind::Call { callee, .. } if closed_dispatch => {
            format!("unsealed dispatch body outcome: {callee:?}")
        }
        OpKind::Call { callee, .. } => format!("unsealed call outcome: {callee:?}"),
        _ => "unsealed producer outcome".to_owned(),
    }
}
