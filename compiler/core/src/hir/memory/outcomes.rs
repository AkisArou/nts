//! Escaping outcomes are a column of the existing shared call index.
//! A return type or entry name never proves `NoRaise`. Only accepted placed
//! producers, their actual bodies and the helper contract can close an edge.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::super::{
    Block, Callee, EntryUnwind, Func, HirType, Memory, Op, OpKind, Program, Terminator, ValueId,
    operands_of_terminator, regions, runtime, verify,
};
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
        let (skips_handoff, _, _) =
            propagate(program, &edges, &by_name, exit, Query::Handoff, true);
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
    /// The product installs no landing. A terminal `nts_uncaught` call never
    /// returns, never jumps past its caller and keeps no payload beyond the
    /// call. Placement, regions and verification read the same contract.
    ///
    /// No program code runs after it: `nts_uncaught` (`runtime/c/nts_runtime.c`)
    /// writes the payload into a `NtsLanding` and jumps there when one is
    /// installed. Node-API entries install one and are resuming. Otherwise
    /// the runtime reads the payload's message,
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
        // BigInt's recoverable errors are explicit in HIR. An overflow
        // of the native representation calls nts_bigint_overflow, which
        // aborts through nts_refused even if a landing is installed.
        OpKind::Binary { .. }
        | OpKind::Unary { .. }
        | OpKind::Param(_)
        | OpKind::BlockParam(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstFloat(_)
        | OpKind::ConstBool(_)
        | OpKind::ConstNull
        | OpKind::RefusedString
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
        | OpKind::KeyIndex { .. }
        | OpKind::StringUnitAt { .. }
        | OpKind::StringFragment { .. }
        | OpKind::ConcatParts(_)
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
    foreign_counts: bool,
) -> (Vec<bool>, Vec<bool>, usize) {
    let query = if report_presence {
        Query::MemoryReport
    } else {
        Query::Escape
    };
    propagate(program, edges, by_name, exit, query, foreign_counts)
}

/// Each column promotes once and visits a caller edge at most twice across
/// the two columns. The caller supplies the edges of its existing call index.
fn propagate(
    program: &Program,
    edges: &[Vec<usize>],
    by_name: &BTreeMap<&str, usize>,
    exit: Exit,
    query: Query,
    foreign_counts: bool,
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
                        let known = regions::helper(name, program.entry_unwind, foreign_counts)
                            .is_some()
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

/// Who can supply an implementation for a compiled dispatch slot: the
/// product's contract, read beside [`Exit`].
///
/// A native product's slots are complete from the program's layout rows. Its
/// tables are emitted from `Program::layouts` with static descriptors, and an
/// object reaches the program only from compiled code. A C host and a Node
/// addon receive instances from compiled constructors. A foreign function
/// cannot return a class object, and a `declare class` has no native
/// constructor. A host-collected product (the JVM) is open: a host class may
/// extend a published class and override its slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hir) enum Supply {
    Program,
    Host,
}

impl Supply {
    pub(in crate::hir) fn of(provider: Memory) -> Self {
        if provider == Memory::HostGc {
            Self::Host
        } else {
            Self::Program
        }
    }
}

/// The one authority for what a dispatch slot can run. The call index's SCC,
/// the builder's dispatch links and the outcome fences all read it.
///
/// Built from the prepared layout rows and the interface defaults. A row
/// naming a body that is not in the program leaves its slot unfinished. A
/// signature row (an abstract declaration) is not executable: its layout is
/// never instantiated.
pub(super) struct Targets {
    /// The executable bodies of each slot, sorted.
    known: BTreeMap<u32, Vec<usize>>,
    /// Slots with a row naming a body the program does not contain.
    unfinished: BTreeSet<u32>,
    pub work: usize,
}

impl Targets {
    pub(super) fn of(program: &Program, by_name: &BTreeMap<&str, usize>) -> Self {
        let mut sets: BTreeMap<u32, BTreeSet<usize>> = BTreeMap::new();
        let mut unfinished = BTreeSet::new();
        // The layout walk and each occupied selector or default are visited once.
        let mut work = program.layouts.len();
        for (slot, name) in program.dispatch_entries() {
            work += 1;
            let Some(&target) = by_name.get(name) else {
                // A known subset is not a complete producer authority.
                unfinished.insert(slot);
                continue;
            };
            // Typed dispatch rows can name a signature. Only concrete
            // rows and defaults provide executable bodies for this slot.
            if !program.funcs[target].abstract_declaration {
                sets.entry(slot).or_default().insert(target);
            }
        }
        Self {
            known: sets
                .into_iter()
                .map(|(slot, set)| (slot, set.into_iter().collect()))
                .collect(),
            unfinished,
            work,
        }
    }

    /// Every executable body of a slot that has one.
    pub(super) fn get(&self, slot: u32) -> Option<&Vec<usize>> {
        self.known.get(&slot)
    }

    pub(super) fn slots(&self) -> impl Iterator<Item = (u32, &Vec<usize>)> {
        self.known.iter().map(|(slot, bodies)| (*slot, bodies))
    }

    /// A row names a body the program does not contain.
    pub(super) fn unfinished(&self, slot: u32) -> bool {
        self.unfinished.contains(&slot)
    }
}

pub(super) struct Index {
    pub edges: Vec<Vec<usize>>,
    pub slots: BTreeMap<u32, usize>,
    pub erased_summary_seeds: BTreeSet<Node>,
    pub foreign_counts: bool,
}

/// Both liveness fences and the event graph read this table of witnesses.
pub(super) type Fences = Vec<BTreeMap<ValueId, Fence>>;

pub(super) struct Fence {
    pub reason: String,
    pub retains_arguments: bool,
}

fn explicit_raise(op: &Op) -> bool {
    matches!(&op.kind, OpKind::Call { callee: Callee::External(name), .. }
        if matches!(runtime::memory_effect(name), Some(runtime::MemoryEffect::Raise)))
}

fn takes_raise(op: &Op) -> bool {
    matches!(&op.kind, OpKind::Call { callee: Callee::External(name), .. }
        if matches!(runtime::memory_effect(name), Some(runtime::MemoryEffect::TakeRaise)))
}

/// Count placed uses, including those outside the producer's block. A value
/// from a dominating block can be used without a block argument.
fn placed_uses(body: &Func, graph: &mut Graph) -> Option<Vec<usize>> {
    if !graph.charge_many(body.values.len()) {
        return None;
    }
    let mut uses = vec![0; body.values.len()];
    for block in &body.blocks {
        for id in &block.ops {
            let operands = verify::operands(&body.value(*id).kind);
            if !graph.charge_many(operands.len().saturating_add(1)) {
                return None;
            }
            for operand in operands {
                uses[operand.0 as usize] += 1;
            }
        }
        let operands = operands_of_terminator(&block.terminator);
        if !graph.charge_many(operands.len().saturating_add(1)) {
            return None;
        }
        for operand in operands {
            uses[operand.0 as usize] += 1;
        }
    }
    Some(uses)
}

fn literal(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::ConstInt(_)
            | OpKind::ConstFloat(_)
            | OpKind::ConstBool(_)
            | OpKind::ConstNull
            | OpKind::RefusedString
            | OpKind::ConstUndefined
            | OpKind::ConstString(_)
    )
}

/// A producer block that only builds and raises values from fresh storage and
/// literals. Track uses of each mutable identity and its wrappers, so no alias
/// can be published or written through an unexamined use. Detach can be shallow
/// because every edge the block installs is already closed.
fn closed_raise_block(
    body: &Func,
    block: &Block,
    uses: &[usize],
    exit: Option<EntryUnwind>,
    foreign_counts: bool,
    graph: &mut Graph,
) -> Option<bool> {
    let mut confined = BTreeMap::<ValueId, usize>::new();
    for &id in &block.ops {
        let op = body.value(id);
        let operands = verify::operands(&op.kind);
        if !graph.charge_many(operands.len().saturating_add(1)) {
            return None;
        }
        let closed = |value| confined.contains_key(&value) || literal(&body.value(value).kind);
        let carries = match &op.kind {
            kind if literal(kind) => false,
            OpKind::ObjectNew { frame: false, .. } => true,
            OpKind::FieldSet { object, value, .. }
                if matches!(
                    body.value(*object).kind,
                    OpKind::ObjectNew { frame: false, .. }
                ) && confined.contains_key(object)
                    && closed(*value) =>
            {
                false
            }
            OpKind::Erase { value, .. } if closed(*value) => true,
            OpKind::Call {
                callee: Callee::External(name),
                args,
                frame: None,
            } => match (regions::helper(name, exit, foreign_counts), args.as_slice()) {
                (Some(regions::Helper::Detaches { from: 0 }), [value]) if closed(*value) => true,
                (Some(regions::Helper::Raises), [value]) if closed(*value) => false,
                _ => return Some(false),
            },
            _ => return Some(false),
        };
        for operand in operands {
            if let Some(count) = confined.get_mut(&operand) {
                *count -= 1;
            }
        }
        if carries {
            confined.insert(id, uses[id.0 as usize]);
        }
    }
    let exit_is_closed = match &block.terminator {
        Terminator::Return(None) => true,
        Terminator::Return(Some(value)) => literal(&body.value(*value).kind),
        Terminator::Jump { args, .. } => args.is_empty(),
        _ => false,
    };
    Some(exit_is_closed && confined.values().all(|count| *count == 0))
}

#[derive(Clone, Copy, Default)]
struct RaiseEffects {
    raises: bool,
    retains_arguments: bool,
}

impl RaiseEffects {
    fn join(&mut self, other: Self) {
        self.raises |= other.raises;
        self.retains_arguments |= other.retains_arguments;
    }
}

/// Fold in Tarjan's component order (callees before callers). All members of
/// a component must independently close their local producers; a recursive
/// call supplies no proof of its own. A dependency on indirect dispatch has
/// already made argument retention unproved during the placed scan.
fn component_effects(
    edges: &[Vec<usize>],
    components: &[usize],
    local: &[RaiseEffects],
    graph: &mut Graph,
) -> Option<Vec<RaiseEffects>> {
    if !graph.charge_many(components.len().saturating_mul(3)) {
        return None;
    }
    let mut members = vec![Vec::new(); components.iter().max().map_or(0, |id| id + 1)];
    for (body, &component) in components.iter().enumerate() {
        members[component].push(body);
    }
    let mut effects = Vec::with_capacity(members.len());
    for (component, members) in members.into_iter().enumerate() {
        let mut summary = RaiseEffects::default();
        for body in members {
            summary.join(local[body]);
            if !graph.charge_many(edges[body].len()) {
                return None;
            }
            for &callee in &edges[body] {
                let target = components[callee];
                debug_assert!(target <= component);
                if target != component {
                    summary.join(effects[target]);
                }
            }
        }
        effects.push(summary);
    }
    Some(effects)
}

/// Use the solved aliases to exclude outside receiver provenance. A
/// virtual call on a typed object uses its concrete layout's slot even
/// when a local union passed the object through an erased representation.
/// A closure call through erasure still lacks that typed receiver contract.
/// A call is closed only when every context's receiver is.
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
                && let Some(&receiver) = args.first()
            {
                let typed_virtual = matches!(
                    (&op.kind, &body.value(receiver).ty),
                    (
                        OpKind::Call {
                            callee: Callee::Virtual { .. },
                            ..
                        },
                        HirType::Managed(super::super::ManagedType::Object(_))
                    )
                );
                dispatches.push((function, id, values.get(&receiver), typed_virtual));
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
    for (function, id, receiver, typed_virtual) in dispatches {
        let objects = receiver.map_or(0, |node| graph.values[*node].objects.len());
        if !graph.charge_many(objects + 1) {
            return None;
        }
        let confined = receiver.is_some_and(|node| {
            objects != 0
                && (typed_virtual || !erased.contains(node))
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

/// A virtual call on a typed object reads its receiver's compiled table. Its
/// slot's rows decide what it runs, wherever the receiver came from.
fn typed_virtual(body: &Func, op: &Op) -> bool {
    matches!(
        &op.kind,
        OpKind::Call { callee: Callee::Virtual { .. }, args, .. }
            if args.first().is_some_and(|receiver| matches!(
                body.value(*receiver).ty,
                HirType::Managed(super::super::ManagedType::Object(_))
            ))
    )
}

/// Inputs to [`Index::fences`] that its call index does not own.
pub(super) struct FenceInputs<'a> {
    pub by_name: &'a BTreeMap<&'a str, usize>,
    pub targets: &'a Targets,
    pub supply: Supply,
    pub components: &'a [usize],
}

impl Index {
    /// Whether a dispatch's outcome is its slot's joined body outcome. The
    /// slot's rows must be finished, and its receiver closed or, for a typed
    /// virtual call, from a product only the program supplies.
    fn seals(
        &self,
        inputs: &FenceInputs<'_>,
        slot: u32,
        typed: bool,
        closed: bool,
    ) -> Option<usize> {
        let &union = self.slots.get(&slot)?;
        // An open receiver is still an object of a compiled layout when only
        // the program supplies implementations.
        (!inputs.targets.unfinished(slot)
            && (closed || (typed && inputs.supply == Supply::Program)))
            .then_some(union)
    }

    pub(super) fn fences<'a>(
        mut self,
        program: &Program,
        inputs: &FenceInputs<'_>,
        graph: &mut Graph,
        contexts: impl Iterator<Item = (usize, &'a BTreeMap<ValueId, Node>)>,
    ) -> Option<Fences> {
        let by_name = inputs.by_name;
        let closed = if self.slots.is_empty() {
            BTreeSet::new()
        } else {
            closed_receivers(
                program,
                graph,
                contexts,
                std::mem::take(&mut self.erased_summary_seeds),
            )?
        };
        let exit = Exit::of(program);
        let mut local = vec![RaiseEffects::default(); self.edges.len()];
        let mut fences = Vec::with_capacity(program.funcs.len());
        let mut calls = Vec::new();
        for (at, body) in program.funcs.iter().enumerate() {
            let mut body_fences = BTreeMap::new();
            let mut escapes = body.abstract_declaration || body.blocks.is_empty();
            let mut retains = escapes;
            let mut uses = None;
            for block in &body.blocks {
                let mut raises_here = false;
                for &id in &block.ops {
                    if !graph.charge() {
                        return None;
                    }
                    let op = body.value(id);
                    // The pending slot can supply aliases to a supposedly
                    // fresh outcome. We do not prove how such aliases are used.
                    retains |= takes_raise(op);
                    if let Some(slot) = dispatch_slot(&op.kind) {
                        retains = true;
                        if let Some(target) = self.seals(
                            inputs,
                            slot,
                            typed_virtual(body, op),
                            closed.contains(&(at, id)),
                        ) {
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
                    if explicit_raise(op) {
                        raises_here = true;
                    } else {
                        retains = true;
                    }
                    escapes = true;
                    body_fences.insert(id, witness(op, false, true));
                }
                if raises_here && !retains {
                    if uses.is_none() {
                        uses = Some(placed_uses(body, graph)?);
                    }
                    retains = !closed_raise_block(
                        body,
                        block,
                        uses.as_deref().expect("placed uses"),
                        program.entry_unwind,
                        self.foreign_counts,
                        graph,
                    )?;
                }
            }
            local[at] = RaiseEffects {
                raises: escapes,
                retains_arguments: retains,
            };
            fences.push(body_fences);
        }
        if calls.is_empty() {
            return Some(fences);
        }
        let components = inputs.components;
        let effects = component_effects(&self.edges, components, &local, graph)?;
        for (at, id, target) in calls {
            let summary = effects[components[target]];
            if summary.raises {
                let op = program.funcs[at].value(id);
                let retains_arguments =
                    dispatch_slot(&op.kind).is_some() || summary.retains_arguments;
                fences[at].insert(id, witness(op, true, retains_arguments));
            }
        }
        Some(fences)
    }
}

fn witness(op: &Op, closed_dispatch: bool, retains_arguments: bool) -> Fence {
    let reason = match &op.kind {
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
    };
    Fence {
        reason,
        retains_arguments,
    }
}
