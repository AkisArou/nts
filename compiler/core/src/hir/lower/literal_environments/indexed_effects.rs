//! Refuse a literal member when its captured effect can invalidate a later
//! trapping indexed read whose consumer can observe absence.

use std::cell::OnceCell;

use nts_diagnostics::Location;
use rustc_hash::{FxHashMap, FxHashSet};

use super::super::{
    ClosureInfo, FuncBuilder, Hierarchy, Lowered, LoweringSnapshot, NodeId, syntax,
};
use crate::hir::{
    BlockId, Callee, Func, HirType, ManagedType, Op, OpKind, ValueId, carried_source,
    carried_values, escape, is_closure_type, is_member_environment,
};
use nts_semantic_schema::NodeKind;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Effect {
    ArrayExtent,
    BufferExtent,
    FieldWrite(u32),
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Allocation {
    function: usize,
    value: ValueId,
}

#[derive(Clone, Copy)]
struct Site {
    block: BlockId,
    offset: usize,
    value: ValueId,
}

#[derive(Default)]
struct Body {
    calls: Vec<Site>,
    mutations: Vec<(ValueId, Effect)>,
    positions: Vec<Option<Site>>,
    dominators: OnceCell<Vec<Option<BlockId>>>,
}

impl Body {
    fn of(func: &Func) -> Self {
        let mut result = Self {
            positions: vec![None; func.values.len()],
            ..Self::default()
        };
        for (index, block) in func.blocks.iter().enumerate() {
            let block_id = BlockId(u32::try_from(index).expect("HIR block id"));
            for (offset, &value) in block.ops.iter().enumerate() {
                let site = Site {
                    block: block_id,
                    offset,
                    value,
                };
                result.positions[value.0 as usize] = Some(site);
                let op = func.value(value);
                if matches!(op.kind, OpKind::Call { .. }) {
                    result.calls.push(site);
                }
                result.mutations.extend(mutation(op));
            }
        }
        result
    }

    fn precedes(&self, func: &Func, store: ValueId, read: ValueId) -> bool {
        let Some((store, read)) =
            self.positions[store.0 as usize].zip(self.positions[read.0 as usize])
        else {
            return false;
        };
        if store.block == read.block {
            return store.offset < read.offset;
        }
        let dominators = self.dominators.get_or_init(|| {
            crate::hir::verify::dominators(func, &crate::hir::verify::reachable_blocks(func))
        });
        let mut block = read.block;
        while let Some(parent) = dominators[block.0 as usize] {
            if parent == store.block {
                return true;
            }
            block = parent;
        }
        false
    }
}

/// A call site that can enter a function.
#[derive(Clone, Copy)]
struct Edge {
    caller: usize,
    site: Site,
}

/// One literal member's search.
///
/// Each function has one frame, bound by every call site in the program that
/// can enter it. A route from a root down to the member is a path up these
/// edges, so following every edge up covers every route at once, recursive
/// routes included, and visits each function once rather than once per route.
///
/// Each query is a worklist over (function, value) facts that runs until no
/// new fact appears, so a fact that arrives only along a recursive back edge
/// is always part of the answer: a revisited fact adds nothing that its first
/// visit has not already added. A query that ends without a match has
/// explored the whole backward closure of every fact it visited, so each of
/// those facts is a negative answer of its own; the walk keeps them, and a
/// later query stops at them. Every fact is therefore explored at most once
/// per question for the whole member, whatever the number of queries.
struct Walk<'w, 'a> {
    boundary: &'w Boundary<'a>,
    budget: Budget,
    /// Effects already shown to reach no read after the member.
    unobserved: FxHashSet<(Effect, Option<Allocation>)>,
    /// Values shown not to derive from a capture of the member.
    uncaptured: FxHashSet<(usize, ValueId)>,
    /// Values shown not to read a field of a storage.
    unread: FxHashSet<(Option<Allocation>, u32, usize, ValueId)>,
}

impl<'a> Walk<'_, 'a> {
    fn func(&self, function: usize) -> &'a Func {
        &self.boundary.funcs[function]
    }

    /// Every binding of parameter `at`: `None` when it can arrive unbound.
    fn bindings(&self, function: usize, at: u32) -> Vec<Option<(usize, ValueId)>> {
        let incoming = self.boundary.callers_of(function);
        let mut bound: Vec<_> = incoming
            .iter()
            .map(|edge| {
                let OpKind::Call { args, .. } = &self.func(edge.caller).value(edge.site.value).kind
                else {
                    return None;
                };
                Some((edge.caller, *args.get(at as usize)?))
            })
            .collect();
        if incoming.is_empty() || self.func(function).exported {
            bound.push(None);
        }
        bound
    }

    fn allocation(&self, function: usize, value: ValueId, buffer: bool) -> Option<Allocation> {
        self.allocation_within(function, value, buffer, 32)
    }

    fn allocation_within(
        &self,
        function: usize,
        value: ValueId,
        buffer: bool,
        depth: u8,
    ) -> Option<Allocation> {
        let (function, value) = self.source(function, value, depth)?;
        let local = Allocation { function, value };
        match &self.func(function).value(value).kind {
            OpKind::ArrayNew { .. } | OpKind::ObjectNew { .. } if !buffer => Some(local),
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } => match name.as_str() {
                "nts_buffer_new"
                | "nts_buffer_new_resizable"
                | "nts_buffer_slice"
                | "nts_buffer_transfer" => Some(local),
                "nts_view_new"
                | "nts_dataview_over"
                | "nts_dataview_part"
                | "nts_view_buffer"
                | "nts_dataview_buffer"
                    if buffer =>
                {
                    self.allocation_within(function, *args.first()?, true, depth.checked_sub(1)?)
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// The one value `value` can originate from, through parameters and
    /// proven field stores; `None` when there are several or one is unknown.
    fn source(&self, function: usize, value: ValueId, depth: u8) -> Option<(usize, ValueId)> {
        let mut origin = None;
        let mut pending = vec![(function, value, depth)];
        let mut seen = FxHashSet::default();
        while let Some((function, value, depth)) = pending.pop() {
            let depth = depth.checked_sub(1)?;
            if !seen.insert((function, value)) {
                continue;
            }
            let func = self.func(function);
            for source in carried_values(func, value) {
                let kind = &func.value(source).kind;
                if carried_source(kind).is_some() || matches!(kind, OpKind::BlockParam(_)) {
                    continue;
                }
                match *kind {
                    OpKind::Param(at) => {
                        for binding in self.bindings(function, at) {
                            let (caller, argument) = binding?;
                            pending.push((caller, argument, depth));
                        }
                    }
                    OpKind::FieldGet { object, field } => {
                        let (owner, stored) =
                            self.project(function, object, field, source, depth)?;
                        pending.push((owner, stored, depth));
                    }
                    _ => {
                        if origin
                            .replace((function, source))
                            .is_some_and(|other| other != (function, source))
                        {
                            return None;
                        }
                    }
                }
            }
        }
        origin
    }

    /// The value stored in `field` of `object` when `at` reads it, if the
    /// object is a local allocation whose field is written once, before every
    /// call through which control reaches `function`.
    fn project(
        &self,
        function: usize,
        object: ValueId,
        field: u32,
        at: ValueId,
        depth: u8,
    ) -> Option<(usize, ValueId)> {
        let (owner, base) = self.source(function, object, depth)?;
        let body = self.func(owner);
        if !matches!(body.value(base).kind, OpKind::ObjectNew { .. }) {
            return None;
        }
        let managed = |ty: &HirType, is: fn(super::TypeId) -> bool| matches!(ty, HirType::Managed(ManagedType::Object(ty)) if is(*ty));
        let capture_slot = managed(&self.func(function).value(at).ty, is_member_environment)
            || managed(&body.value(base).ty, is_member_environment)
            || managed(&body.value(base).ty, is_closure_type);
        let aliases = |value| carried_values(body, value).any(|source| source == base);
        let mut store = None;
        for (index, op) in body.values.iter().enumerate() {
            match op.kind {
                OpKind::FieldSet {
                    object,
                    field: written,
                    value,
                } if aliases(object) && !aliases(value) => {
                    if written == field {
                        let at = ValueId(u32::try_from(index).ok()?);
                        if store.replace((at, value)).is_some() {
                            return None;
                        }
                    }
                }
                OpKind::FieldGet { object, .. } if aliases(object) => {}
                _ if !capture_slot
                    && carried_source(&op.kind).is_none()
                    && crate::hir::operands_of(&op.kind).into_iter().any(aliases) =>
                {
                    return None;
                }
                _ => {}
            }
        }
        if !capture_slot && body.blocks.iter().any(|block| {
            matches!(block.terminator, crate::hir::Terminator::Return(Some(value)) if aliases(value))
        }) {
            return None;
        }
        let (store, value) = store?;
        let facts = self.boundary.body(owner);
        self.owner_sites(function, owner, at)?
            .into_iter()
            .all(|read| facts.precedes(body, store, read))
            .then_some((owner, value))
    }

    /// The positions in `owner` from which control reaches `at` in
    /// `function`: `at` itself in the owner, or each call site in it on a
    /// route up from `function`. A recursive owner has activations on both
    /// sides of its own calls, so every route through it is followed.
    fn owner_sites(&self, function: usize, owner: usize, at: ValueId) -> Option<Vec<ValueId>> {
        let recursive = self.boundary.recursive(owner);
        let mut reads = Vec::new();
        if function == owner {
            reads.push(at);
            if !recursive {
                return Some(reads);
            }
        }
        let mut pending = vec![function];
        let mut seen = FxHashSet::from_iter([function]);
        while let Some(current) = pending.pop() {
            for edge in self.boundary.callers_of(current) {
                if edge.caller == owner {
                    reads.push(edge.site.value);
                    if !recursive {
                        continue;
                    }
                }
                if seen.insert(edge.caller) {
                    pending.push(edge.caller);
                }
            }
        }
        (!reads.is_empty()).then_some(reads)
    }

    fn reads_field(
        &mut self,
        function: usize,
        value: ValueId,
        storage: Option<Allocation>,
        field: u32,
    ) -> bool {
        let mut pending = vec![(function, value)];
        let mut seen = FxHashSet::default();
        while let Some((function, value)) = pending.pop() {
            if self.unread.contains(&(storage, field, function, value))
                || !seen.insert((function, value))
            {
                continue;
            }
            let func = self.func(function);
            for source in carried_values(func, value) {
                let kind = &func.value(source).kind;
                match kind {
                    OpKind::FieldGet { object, field: at } if *at == field => {
                        if may_alias(storage, self.allocation(function, *object, false)) {
                            return true;
                        }
                    }
                    OpKind::Param(at) => {
                        pending.extend(self.bindings(function, *at).into_iter().flatten());
                    }
                    _ => pending.extend(
                        crate::hir::operands_of(kind)
                            .into_iter()
                            .map(|operand| (function, operand)),
                    ),
                }
            }
        }
        self.unread.extend(
            seen.into_iter()
                .map(|(function, value)| (storage, field, function, value)),
        );
        false
    }

    /// Does `value` in `function` derive from a capture of `member`?
    fn captured(&mut self, function: usize, value: ValueId, member: usize, depth: u8) -> bool {
        let mut pending = vec![(function, value, depth)];
        let mut seen = FxHashSet::default();
        while let Some((function, value, depth)) = pending.pop() {
            let Some(depth) = depth.checked_sub(1) else {
                return true;
            };
            if self.uncaptured.contains(&(function, value)) || !seen.insert((function, value)) {
                continue;
            }
            let func = self.func(function);
            for source in carried_values(func, value) {
                let op = func.value(source);
                match &op.kind {
                    OpKind::Param(at) => pending.extend(
                        self.bindings(function, *at)
                            .into_iter()
                            .flatten()
                            .map(|(caller, argument)| (caller, argument, depth)),
                    ),
                    OpKind::FieldGet { object, field } => {
                        let receiver = func.value(*object);
                        if function == member
                            && matches!(receiver.kind, OpKind::Param(0))
                            && (matches!(op.ty, HirType::Managed(ManagedType::Object(ty)) if is_member_environment(ty))
                                || matches!(receiver.ty, HirType::Managed(ManagedType::Object(ty)) if is_closure_type(ty)))
                        {
                            return true;
                        }
                        pending.push((function, *object, depth));
                        if let Some((owner, stored)) =
                            self.project(function, *object, *field, source, depth)
                            && let Some((owner, origin)) = self.source(owner, stored, depth)
                        {
                            pending.push((owner, origin, depth));
                        }
                    }
                    OpKind::Call {
                        callee: Callee::External(name),
                        args,
                        ..
                    } if matches!(name.as_str(), "nts_view_buffer" | "nts_dataview_buffer") => {
                        if let Some(&owner) = args.first() {
                            pending.push((function, owner, depth));
                        }
                    }
                    _ => {}
                }
            }
        }
        self.uncaptured.extend(seen);
        false
    }

    fn affected_read(
        &mut self,
        function: usize,
        value: ValueId,
        effect: Effect,
        storage: Option<Allocation>,
    ) -> bool {
        if !self.boundary.reads[function].contains(&value) {
            return false;
        }
        let func = self.func(function);
        let OpKind::ArrayGet { array, index, .. } = func.value(value).kind else {
            return false;
        };
        match effect {
            Effect::ArrayExtent => {
                matches!(
                    func.value(array).ty,
                    HirType::Managed(ManagedType::Array(_))
                ) && may_alias(storage, self.allocation(function, array, false))
            }
            Effect::BufferExtent => {
                matches!(func.value(array).ty, HirType::Managed(ManagedType::View(_)))
                    && may_alias(storage, self.allocation(function, array, true))
            }
            Effect::FieldWrite(field) => {
                self.reads_field(function, index, storage, field)
                    || self.reads_field(function, array, storage, field)
            }
            Effect::Unknown => true,
        }
    }

    /// Can an affected read run in `function` from `start` on, or in
    /// anything it calls? `scanned` holds the positions this search has
    /// already covered.
    fn observes(
        &mut self,
        function: usize,
        start: (BlockId, usize),
        effect: Effect,
        storage: Option<Allocation>,
        scanned: &mut FxHashSet<(usize, BlockId, usize)>,
    ) -> Result<bool, ()> {
        let mut pending = vec![(function, start.0, start.1)];
        while let Some((function, block, skip)) = pending.pop() {
            if !scanned.insert((function, block, skip)) {
                continue;
            }
            self.budget.visit()?;
            let func = self.func(function);
            let body = &func.blocks[block.0 as usize];
            for &value in body.ops.iter().skip(skip) {
                if self.affected_read(function, value, effect, storage) {
                    return Ok(true);
                }
                if let OpKind::Call { callee, .. } = &func.value(value).kind {
                    pending.extend(
                        self.boundary
                            .targets(callee)
                            .iter()
                            .filter(|target| self.boundary.reaches_read.contains(target))
                            .map(|&target| (target, BlockId(0), 0)),
                    );
                }
            }
            pending.extend(
                body.terminator
                    .successors()
                    .into_iter()
                    .map(|block| (function, block, 0)),
            );
        }
        Ok(false)
    }

    /// Can a read after any call that reaches `member` observe `effect`?
    /// Every edge up from it is followed, so in a recursive caller the
    /// continuation after each recursive call is scanned as well.
    fn observes_after(
        &mut self,
        member: usize,
        effect: Effect,
        storage: Option<Allocation>,
    ) -> Result<bool, ()> {
        if self.unobserved.contains(&(effect, storage)) {
            return Ok(false);
        }
        let mut pending = vec![member];
        let mut seen = FxHashSet::from_iter([member]);
        let mut scanned = FxHashSet::default();
        while let Some(function) = pending.pop() {
            for edge in self.boundary.callers_of(function) {
                if self.boundary.reaches_read.contains(&edge.caller)
                    && self.observes(
                        edge.caller,
                        (edge.site.block, edge.site.offset + 1),
                        effect,
                        storage,
                        &mut scanned,
                    )?
                {
                    return Ok(true);
                }
                if seen.insert(edge.caller) {
                    pending.push(edge.caller);
                }
            }
        }
        self.unobserved.insert((effect, storage));
        Ok(false)
    }

    /// Can `member`, or anything it calls, change captured storage that a
    /// later read observes?
    fn effects_reach_read(&mut self, member: usize) -> Result<bool, ()> {
        let mut pending = vec![member];
        let mut seen = FxHashSet::from_iter([member]);
        while let Some(function) = pending.pop() {
            self.budget.visit()?;
            if !self.boundary.may_mutate(function) {
                continue;
            }
            let facts = self.boundary.body(function);
            let func = self.func(function);
            for &(value, effect) in &facts.mutations {
                if self.captured(function, value, member, 32) {
                    let storage =
                        self.allocation(function, value, matches!(effect, Effect::BufferExtent));
                    if self.observes_after(member, effect, storage)? {
                        return Ok(true);
                    }
                }
            }
            for site in &facts.calls {
                self.budget.visit()?;
                let op = func.value(site.value);
                let OpKind::Call { callee, args, .. } = &op.kind else {
                    continue;
                };
                let targets = self.boundary.targets(callee);
                if targets.is_empty() {
                    let harmless = match callee {
                        Callee::External(name) => {
                            mutation(op).is_some()
                                || crate::hir::runtime::stores_nothing(name)
                                || (crate::hir::runtime::parameters(name).is_some()
                                    && !args.iter().any(|&value| {
                                        let ty = &func.value(value).ty;
                                        (ty.is_managed() || *ty == HirType::Erased)
                                            && self.captured(function, value, member, 32)
                                    }))
                        }
                        _ => false,
                    };
                    if !harmless && self.observes_after(member, Effect::Unknown, None)? {
                        return Ok(true);
                    }
                }
                pending.extend(targets.iter().filter(|&&target| seen.insert(target)));
            }
        }
        Ok(false)
    }
}

/// The graph answers which bodies can run and which call sites enter them.
/// Both, and each body's local operation positions, are built once per
/// program and never change while this pass runs.
struct Boundary<'a> {
    funcs: &'a [Func],
    named: FxHashMap<&'a str, usize>,
    slots: FxHashMap<u32, Vec<usize>>,
    graph: escape::CallGraph,
    /// Whether a component can call itself: several members or a self call.
    cyclic: Vec<bool>,
    /// Whether a component can mutate anything.
    mutates: Vec<bool>,
    /// Every call site that can enter a function.
    callers_at: Vec<OnceCell<Vec<Edge>>>,
    bodies: Vec<OnceCell<Body>>,
    reads: Vec<FxHashSet<ValueId>>,
    reaches_read: FxHashSet<usize>,
    /// The search budget for one member, in proportion to the program.
    budget: usize,
}

// A member whose search cannot complete is refused. Each function's frame
// and each of its positions is visited once per distinct effect, so the
// budget grows with the program rather than with its routes.
const VISITS_PER_UNIT: usize = 4;
struct Budget(usize);

impl Budget {
    fn visit(&mut self) -> Result<(), ()> {
        self.0 = self.0.checked_sub(1).ok_or(())?;
        Ok(())
    }
}

impl<'a> Boundary<'a> {
    fn new(lowered: &'a Lowered, reads: Vec<FxHashSet<ValueId>>) -> Option<Self> {
        let funcs = &lowered.program.funcs;
        let mut pending: Vec<_> = reads
            .iter()
            .enumerate()
            .filter_map(|(at, reads)| (!reads.is_empty()).then_some(at))
            .collect();
        if pending.is_empty() {
            return None;
        }
        let named = funcs
            .iter()
            .enumerate()
            .map(|(at, func)| (func.name.as_str(), at))
            .collect();
        let slots = lowered.program.slot_targets();
        let graph = escape::CallGraph::of(&lowered.program, &named, &slots);
        let mut reaches_read = FxHashSet::default();
        while let Some(function) = pending.pop() {
            if reaches_read.insert(function) {
                pending.extend(&graph.callers[function]);
            }
        }
        let cyclic = graph
            .members
            .iter()
            .map(|members| members.len() > 1 || graph.callers[members[0]].contains(&members[0]))
            .collect();
        let size: usize = funcs
            .iter()
            .map(|func| func.values.len() + func.blocks.len())
            .sum();
        let mut boundary = Self {
            funcs,
            named,
            slots,
            graph,
            cyclic,
            mutates: Vec::new(),
            callers_at: (0..funcs.len()).map(|_| OnceCell::new()).collect(),
            bodies: (0..funcs.len()).map(|_| OnceCell::new()).collect(),
            reads,
            reaches_read,
            budget: VISITS_PER_UNIT * size,
        };
        boundary.mutates = boundary.component_mutations();
        Some(boundary)
    }

    /// Whether each component can mutate anything: a mutation or an unknown
    /// call in any member, or in any component it calls. A component calls
    /// only itself and components numbered before it, so one pass in order
    /// reaches the fixpoint, and a mutation anywhere in a recursive
    /// component holds for every member of it.
    fn component_mutations(&self) -> Vec<bool> {
        let components = &self.graph.components;
        let mut mutates = vec![false; self.graph.members.len()];
        for (component, members) in self.graph.members.iter().enumerate() {
            mutates[component] = members.iter().any(|&member| {
                let body = self.body(member);
                !body.mutations.is_empty()
                    || body.calls.iter().any(|site| {
                        let OpKind::Call { callee, .. } =
                            &self.funcs[member].value(site.value).kind
                        else {
                            return false;
                        };
                        let targets = self.targets(callee);
                        if targets.is_empty() {
                            return !matches!(callee, Callee::External(name) if crate::hir::runtime::stores_nothing(name));
                        }
                        targets.iter().any(|&target| {
                            let called = components[target];
                            called != component && (called > component || mutates[called])
                        })
                    })
            });
        }
        mutates
    }

    fn may_mutate(&self, function: usize) -> bool {
        self.mutates[self.graph.components[function]]
    }

    /// Can several activations of `function` be on one stack?
    fn recursive(&self, function: usize) -> bool {
        self.cyclic[self.graph.components[function]]
    }

    fn body(&self, function: usize) -> &Body {
        self.bodies[function].get_or_init(|| Body::of(&self.funcs[function]))
    }

    fn targets(&self, callee: &Callee) -> &[usize] {
        escape::bodies_reached(callee, &self.named, &self.slots).unwrap_or_default()
    }

    /// Every call site in the program that can enter `function`.
    fn callers_of(&self, function: usize) -> &[Edge] {
        self.callers_at[function].get_or_init(|| {
            let mut edges = Vec::new();
            for &caller in &self.graph.callers[function] {
                for &site in &self.body(caller).calls {
                    if let OpKind::Call { callee, .. } = &self.funcs[caller].value(site.value).kind
                        && self.targets(callee).contains(&function)
                    {
                        edges.push(Edge { caller, site });
                    }
                }
            }
            edges
        })
    }

    /// Can the member's captured effects reach a read that observes them?
    /// `Err` when the search cannot complete within its budget.
    fn effects_reach_read(&self, member: usize) -> Result<bool, ()> {
        Walk {
            boundary: self,
            budget: Budget(self.budget),
            unobserved: FxHashSet::default(),
            uncaptured: FxHashSet::default(),
            unread: FxHashSet::default(),
        }
        .effects_reach_read(member)
    }
}

fn may_alias(left: Option<Allocation>, right: Option<Allocation>) -> bool {
    left.zip(right).is_none_or(|(left, right)| left == right)
}

fn mutation(op: &Op) -> Option<(ValueId, Effect)> {
    match &op.kind {
        OpKind::FieldSet { object, field, .. } => Some((*object, Effect::FieldWrite(*field))),
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => {
            let effect = if matches!(name.as_str(), "nts_buffer_resize" | "nts_buffer_transfer") {
                Effect::BufferExtent
            } else if name.starts_with("nts_array_pop")
                || name.starts_with("nts_array_shift")
                || name.starts_with("nts_array_splice")
                || crate::hir::sets_length(name)
            {
                Effect::ArrayExtent
            } else {
                return None;
            };
            Some((*args.first()?, effect))
        }
        _ => None,
    }
}

fn observed_reads(probe: &FuncBuilder<'_>, lowered: &Lowered) -> Vec<FxHashSet<ValueId>> {
    let funcs = &lowered.program.funcs;
    let checked_reads: FxHashSet<_> = funcs
        .iter()
        .flat_map(|func| &func.values)
        .filter(|op| {
            matches!(op.kind, OpKind::ArrayGet { checked: true, .. }) && op.ty != HirType::Erased
        })
        .map(|op| op.origin.location)
        .collect();
    if checked_reads.is_empty() {
        return Vec::new();
    }
    let destinations: FxHashSet<Location> = probe
        .snapshot
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| {
            node.kind == NodeKind::Syntax(syntax::ELEMENT_ACCESS_EXPRESSION)
                && checked_reads.contains(&node.origin.location)
        })
        .filter_map(|(at, _)| {
            let node = NodeId(u32::try_from(at).ok()?);
            probe
                .indexed_read_destination_admits_absence(node)
                .then(|| probe.origin(node).location)
        })
        .collect();
    funcs
        .iter()
        .map(|func| {
            let observed: FxHashSet<_> = lowered
                .arrivals
                .indexed_absence
                .get(&func.name)
                .into_iter()
                .flatten()
                .flat_map(|&value| carried_values(func, value))
                .collect();
            func.values
                .iter()
                .enumerate()
                .filter_map(|(at, op)| {
                    let value = ValueId(u32::try_from(at).ok()?);
                    (matches!(op.kind, OpKind::ArrayGet { checked: true, .. })
                        && op.ty != HirType::Erased
                        && (observed.contains(&value)
                            || destinations.contains(&op.origin.location)))
                    .then_some(value)
                })
                .collect()
        })
        .collect()
}

/// Find the literal that owns the authored body. A callable field can be
/// written as a method or as a function expression in a property initializer.
fn is_literal_member(probe: &FuncBuilder<'_>, mut node: NodeId) -> bool {
    while let Some(parent) = probe.syntactic_parent(node) {
        match probe.kind_of(parent) {
            Some(syntax::OBJECT_LITERAL_EXPRESSION) => return true,
            Some(
                syntax::PROPERTY_ASSIGNMENT
                | syntax::PARENTHESIZED_EXPRESSION
                | syntax::AS_EXPRESSION
                | syntax::TYPE_ASSERTION_EXPRESSION
                | syntax::SATISFIES_EXPRESSION,
            ) => node = parent,
            _ => break,
        }
    }
    false
}

pub(in crate::hir::lower) fn refuse_indexed_reads(
    snapshot: &LoweringSnapshot<'_>,
    hierarchy: &Hierarchy,
    closures: &[ClosureInfo],
    lowered: &mut Lowered,
) {
    let mut probe = FuncBuilder::probe(snapshot);
    probe.hierarchy = hierarchy;
    // Both receiver environments and stored closures use the authored
    // body's origin, including when lowering makes specialized copies.
    let sites: FxHashMap<_, _> = closures
        .iter()
        .filter(|info| {
            info.source.has_authored_captures()
                && !info.captures.is_empty()
                && is_literal_member(&probe, info.node)
        })
        .map(|info| (probe.origin(info.node).location, info.node))
        .collect();
    if sites.is_empty() {
        return;
    }
    let member_node = |func: &Func| {
        if func.abstract_declaration {
            return None;
        }
        sites.get(&func.origin.location).copied()
    };
    let funcs = &lowered.program.funcs;
    let members: Vec<_> = funcs
        .iter()
        .enumerate()
        .filter_map(|(at, func)| Some((at, member_node(func)?)))
        .collect();
    if members.is_empty() {
        return;
    }
    let reads = observed_reads(&probe, lowered);
    let Some(boundary) = Boundary::new(lowered, reads) else {
        return;
    };
    let mut invalid = FxHashSet::default();
    for (function, node) in members {
        if !invalid.contains(&node)
            && boundary.may_mutate(function)
            && boundary.effects_reach_read(function).unwrap_or(true)
        {
            invalid.insert(node);
        }
    }
    let mut kept = Vec::new();
    for func in std::mem::take(&mut lowered.program.funcs) {
        if let Some(node) = member_node(&func).filter(|node| invalid.contains(node)) {
            let diagnostic = probe.unsupported(
                node,
                "an indexed read after a captured literal member changes its index or storage (see #1296)",
            );
            super::super::note_uncompiled(
                snapshot,
                &mut lowered.program,
                node,
                Some(&func.name),
                &diagnostic,
            );
            if lowered.refused_at.insert(node) {
                lowered.diagnostics.push(diagnostic);
            }
        } else {
            kept.push(func);
        }
    }
    lowered.program.funcs = kept;
}
