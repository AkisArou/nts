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

#[derive(Clone, Copy)]
enum Effect {
    ArrayExtent,
    BufferExtent,
    FieldWrite(u32),
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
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
    may_mutate: OnceCell<bool>,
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

struct Incoming<'a> {
    caller: &'a Frame<'a>,
    site: Site,
    args: &'a [ValueId],
}

struct Frame<'a> {
    function: usize,
    body: &'a Func,
    facts: &'a Body,
    incoming: Option<Incoming<'a>>,
}

impl Frame<'_> {
    fn argument(&self, at: u32) -> Option<(&Frame<'_>, ValueId)> {
        let incoming = self.incoming.as_ref()?;
        Some((incoming.caller, *incoming.args.get(at as usize)?))
    }

    fn allocation(&self, value: ValueId, buffer: bool) -> Option<Allocation> {
        self.allocation_within(value, buffer, 32)
    }

    fn allocation_within(&self, value: ValueId, buffer: bool, depth: u8) -> Option<Allocation> {
        let (frame, value) = self.source(value, depth)?;
        let local = Allocation {
            function: frame.function,
            value,
        };
        match &frame.body.value(value).kind {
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
                    frame.allocation_within(*args.first()?, true, depth.checked_sub(1)?)
                }
                _ => None,
            },
            _ => None,
        }
    }

    fn source(&self, value: ValueId, depth: u8) -> Option<(&Frame<'_>, ValueId)> {
        let depth = depth.checked_sub(1)?;
        let mut sources = carried_values(self.body, value)
            .filter(|&source| {
                let kind = &self.body.value(source).kind;
                carried_source(kind).is_none() && !matches!(kind, OpKind::BlockParam(_))
            })
            .map(|source| match self.body.value(source).kind {
                OpKind::Param(at) => {
                    let (caller, arg) = self.argument(at)?;
                    caller.source(arg, depth)
                }
                OpKind::FieldGet { object, field } => self.project(object, field, source, depth),
                _ => Some((self, source)),
            });
        let first = sources.next()??;
        sources
            .all(|other| {
                other.is_some_and(|(frame, value)| std::ptr::eq(frame, first.0) && value == first.1)
            })
            .then_some(first)
    }

    fn project(
        &self,
        object: ValueId,
        field: u32,
        at: ValueId,
        depth: u8,
    ) -> Option<(&Frame<'_>, ValueId)> {
        let (owner, base) = self.source(object, depth)?;
        if !matches!(owner.body.value(base).kind, OpKind::ObjectNew { .. }) {
            return None;
        }
        let managed = |ty: &HirType, is: fn(super::TypeId) -> bool| matches!(ty, HirType::Managed(ManagedType::Object(ty)) if is(*ty));
        let capture_slot = managed(&self.body.value(at).ty, is_member_environment)
            || managed(&owner.body.value(base).ty, is_member_environment)
            || managed(&owner.body.value(base).ty, is_closure_type);
        let aliases = |value| carried_values(owner.body, value).any(|source| source == base);
        let mut store = None;
        for (index, op) in owner.body.values.iter().enumerate() {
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
        if !capture_slot && owner.body.blocks.iter().any(|block| {
            matches!(block.terminator, crate::hir::Terminator::Return(Some(value)) if aliases(value))
        }) {
            return None;
        }
        let (store, value) = store?;
        let mut at_owner = self;
        let mut read = at;
        while !std::ptr::eq(at_owner, owner) {
            let incoming = at_owner.incoming.as_ref()?;
            read = incoming.site.value;
            at_owner = incoming.caller;
        }
        owner
            .facts
            .precedes(owner.body, store, read)
            .then_some(())?;
        owner.source(value, depth)
    }

    fn reads_field(&self, value: ValueId, storage: Option<Allocation>, field: u32) -> bool {
        let mut pending = vec![value];
        let mut seen = FxHashSet::default();
        while let Some(value) = pending.pop() {
            if !seen.insert(value) {
                continue;
            }
            for source in carried_values(self.body, value) {
                let kind = &self.body.value(source).kind;
                match kind {
                    OpKind::FieldGet { object, field: at } if *at == field => {
                        if may_alias(storage, self.allocation(*object, false)) {
                            return true;
                        }
                    }
                    OpKind::Param(at) => {
                        if let Some((caller, argument)) = self.argument(*at)
                            && caller.reads_field(argument, storage, field)
                        {
                            return true;
                        }
                    }
                    _ => pending.extend(crate::hir::operands_of(kind)),
                }
            }
        }
        false
    }
}

fn may_alias(left: Option<Allocation>, right: Option<Allocation>) -> bool {
    left.zip(right).is_none_or(|(left, right)| left == right)
}

fn captured(frame: &Frame<'_>, value: ValueId, member: usize, depth: u8) -> bool {
    let Some(depth) = depth.checked_sub(1) else {
        return true;
    };
    carried_values(frame.body, value).any(|source| {
        let op = frame.body.value(source);
        match &op.kind {
            OpKind::Param(at) => frame.argument(*at).is_some_and(|(caller, argument)| {
                captured(caller, argument, member, depth)
            }),
            OpKind::FieldGet { object, field } => {
                let receiver = frame.body.value(*object);
                if frame.function == member
                    && matches!(receiver.kind, OpKind::Param(0))
                    && (matches!(op.ty, HirType::Managed(ManagedType::Object(ty)) if is_member_environment(ty))
                        || matches!(receiver.ty, HirType::Managed(ManagedType::Object(ty)) if is_closure_type(ty)))
                {
                    return true;
                }
                captured(frame, *object, member, depth)
                    || frame.project(*object, *field, source, depth).is_some_and(|(owner, value)| {
                        captured(owner, value, member, depth)
                    })
            }
            OpKind::Call { callee: Callee::External(name), args, .. }
                if matches!(name.as_str(), "nts_view_buffer" | "nts_dataview_buffer") =>
            {
                args.first().is_some_and(|&owner| captured(frame, owner, member, depth))
            }
            _ => false,
        }
    })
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

/// The graph answers which bodies can run. Cache their local operation
/// positions once. A walk keeps the actual argument/return continuation for
/// this call, so two calls of the same helper need not alias each other.
struct Boundary<'a> {
    funcs: &'a [Func],
    named: FxHashMap<&'a str, usize>,
    slots: FxHashMap<u32, Vec<usize>>,
    graph: escape::CallGraph,
    bodies: Vec<OnceCell<Body>>,
    reads: Vec<FxHashSet<ValueId>>,
    reaches_read: FxHashSet<usize>,
}

// The boundary can refuse a body when it cannot complete its proof. The
// budget covers the whole search for one literal member, including callers
// that reach it through different argument bindings.
const WALK_BUDGET: usize = 4096;
const CALL_DEPTH: usize = 32;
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
        Some(Self {
            funcs,
            named,
            slots,
            graph,
            reads,
            reaches_read,
            bodies: (0..funcs.len()).map(|_| OnceCell::new()).collect(),
        })
    }

    fn body(&self, function: usize) -> &Body {
        self.bodies[function].get_or_init(|| Body::of(&self.funcs[function]))
    }

    fn frame<'frame>(
        &'frame self,
        function: usize,
        incoming: Option<Incoming<'frame>>,
    ) -> Frame<'frame> {
        let body = &self.funcs[function];
        Frame {
            function,
            body,
            facts: self.body(function),
            incoming,
        }
    }

    fn targets(&self, callee: &Callee) -> &[usize] {
        escape::bodies_reached(callee, &self.named, &self.slots).unwrap_or_default()
    }

    /// A negative answer is independent of the actual arguments, so every
    /// invocation can reuse it. Positive answers still need the caller's
    /// binding to establish which captured storage may have changed.
    fn may_mutate(
        &self,
        function: usize,
        active: &mut FxHashSet<usize>,
        budget: &mut Budget,
    ) -> Result<bool, ()> {
        let body = self.body(function);
        if let Some(&known) = body.may_mutate.get() {
            return Ok(known);
        }
        budget.visit()?;
        if active.len() == CALL_DEPTH || !active.insert(function) {
            return Ok(true);
        }
        let result = (|| {
            if !body.mutations.is_empty() {
                return Ok(true);
            }
            for site in &body.calls {
                let OpKind::Call { callee, .. } = &self.funcs[function].value(site.value).kind
                else {
                    continue;
                };
                let targets = self.targets(callee);
                if targets.is_empty()
                    && !matches!(callee, Callee::External(name) if crate::hir::runtime::stores_nothing(name))
                {
                    return Ok(true);
                }
                for &target in targets {
                    if self.may_mutate(target, active, budget)? {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        })();
        active.remove(&function);
        body.may_mutate
            .set(result?)
            .expect("unvisited body summary");
        result
    }

    fn affected_read(
        &self,
        frame: &Frame<'_>,
        value: ValueId,
        effect: Effect,
        storage: Option<Allocation>,
    ) -> bool {
        if !self.reads[frame.function].contains(&value) {
            return false;
        }
        let OpKind::ArrayGet { array, index, .. } = frame.body.value(value).kind else {
            return false;
        };
        match effect {
            Effect::ArrayExtent => {
                matches!(
                    frame.body.value(array).ty,
                    HirType::Managed(ManagedType::Array(_))
                ) && may_alias(storage, frame.allocation(array, false))
            }
            Effect::BufferExtent => {
                matches!(
                    frame.body.value(array).ty,
                    HirType::Managed(ManagedType::View(_))
                ) && may_alias(storage, frame.allocation(array, true))
            }
            Effect::FieldWrite(field) => {
                frame.reads_field(index, storage, field) || frame.reads_field(array, storage, field)
            }
            Effect::Unknown => true,
        }
    }

    fn observes(
        &self,
        frame: &Frame<'_>,
        start: (BlockId, usize),
        effect: Effect,
        storage: Option<Allocation>,
        active: &mut FxHashSet<usize>,
        budget: &mut Budget,
    ) -> Result<bool, ()> {
        let mut pending = vec![start];
        let mut seen = FxHashSet::default();
        while let Some((block, skip)) = pending.pop() {
            if !seen.insert((block, skip)) {
                continue;
            }
            budget.visit()?;
            let body = &frame.body.blocks[block.0 as usize];
            for (offset, &value) in body.ops.iter().enumerate().skip(skip) {
                if self.affected_read(frame, value, effect, storage) {
                    return Ok(true);
                }
                if let OpKind::Call { callee, args, .. } = &frame.body.value(value).kind {
                    for &target in self.targets(callee) {
                        if !self.reaches_read.contains(&target) {
                            continue;
                        }
                        if active.len() == CALL_DEPTH || !active.insert(target) {
                            // A recursive arrival may bind different storage.
                            // This route cannot provide a distinctness proof.
                            return Err(());
                        }
                        let child = self.frame(
                            target,
                            Some(Incoming {
                                caller: frame,
                                site: Site {
                                    block,
                                    offset,
                                    value,
                                },
                                args,
                            }),
                        );
                        let found =
                            self.observes(&child, (BlockId(0), 0), effect, storage, active, budget);
                        active.remove(&target);
                        if found? {
                            return Ok(true);
                        }
                    }
                }
            }
            pending.extend(
                body.terminator
                    .successors()
                    .into_iter()
                    .map(|block| (block, 0)),
            );
        }
        Ok(false)
    }

    fn observes_after(
        &self,
        member: &Frame<'_>,
        effect: Effect,
        storage: Option<Allocation>,
        budget: &mut Budget,
    ) -> Result<bool, ()> {
        let mut frame = member;
        while let Some(incoming) = &frame.incoming {
            frame = incoming.caller;
            if self.reaches_read.contains(&frame.function)
                && self.observes(
                    frame,
                    (incoming.site.block, incoming.site.offset + 1),
                    effect,
                    storage,
                    &mut FxHashSet::from_iter([frame.function]),
                    budget,
                )?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn effects_reach_read(
        &self,
        frame: &Frame<'_>,
        member: &Frame<'_>,
        active: &mut FxHashSet<usize>,
        budget: &mut Budget,
    ) -> Result<bool, ()> {
        budget.visit()?;
        if !self.may_mutate(frame.function, &mut FxHashSet::default(), budget)? {
            return Ok(false);
        }
        for &(value, effect) in &frame.facts.mutations {
            if captured(frame, value, member.function, 32) {
                let storage = frame.allocation(value, matches!(effect, Effect::BufferExtent));
                if self.observes_after(member, effect, storage, budget)? {
                    return Ok(true);
                }
            }
        }
        for &site in &frame.facts.calls {
            budget.visit()?;
            let op = frame.body.value(site.value);
            let OpKind::Call { callee, args, .. } = &op.kind else {
                continue;
            };
            let targets = self.targets(callee);
            if targets.is_empty() {
                let harmless = match callee {
                    Callee::External(name) => {
                        mutation(op).is_some()
                            || crate::hir::runtime::stores_nothing(name)
                            || (crate::hir::runtime::parameters(name).is_some()
                                && !args.iter().any(|&value| {
                                    let ty = &frame.body.value(value).ty;
                                    (ty.is_managed() || *ty == HirType::Erased)
                                        && captured(frame, value, member.function, 32)
                                }))
                    }
                    _ => false,
                };
                if !harmless && self.observes_after(member, Effect::Unknown, None, budget)? {
                    return Ok(true);
                }
            }
            for &target in targets {
                if active.len() == CALL_DEPTH || !active.insert(target) {
                    return self.observes_after(member, Effect::Unknown, None, budget);
                }
                let child = self.frame(
                    target,
                    Some(Incoming {
                        caller: frame,
                        site,
                        args,
                    }),
                );
                let found = self.effects_reach_read(&child, member, active, budget);
                active.remove(&target);
                if found? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    fn at_invocation(
        &self,
        frame: &Frame<'_>,
        path: &[(Site, usize)],
        budget: &mut Budget,
    ) -> Result<bool, ()> {
        let Some((&(site, target), remaining)) = path.split_last() else {
            return self.effects_reach_read(
                frame,
                frame,
                &mut FxHashSet::from_iter([frame.function]),
                budget,
            );
        };
        let OpKind::Call { args, .. } = &frame.body.value(site.value).kind else {
            return Err(());
        };
        let child = self.frame(
            target,
            Some(Incoming {
                caller: frame,
                site,
                args,
            }),
        );
        self.at_invocation(&child, remaining, budget)
    }

    fn incoming_paths(
        &self,
        function: usize,
        path: &mut Vec<(Site, usize)>,
        active: &mut FxHashSet<usize>,
        budget: &mut Budget,
    ) -> Result<bool, ()> {
        budget.visit()?;
        let callers = &self.graph.callers[function];
        if (callers.is_empty() || self.funcs[function].exported)
            && !path.is_empty()
            && self.at_invocation(&self.frame(function, None), path, budget)?
        {
            return Ok(true);
        }
        for &caller in callers {
            if active.len() == CALL_DEPTH || !active.insert(caller) {
                return Err(());
            }
            let frame = self.frame(caller, None);
            for &site in &frame.facts.calls {
                budget.visit()?;
                if let OpKind::Call { callee, .. } = &frame.body.value(site.value).kind
                    && self.targets(callee).contains(&function)
                {
                    path.push((site, function));
                    let found = self.incoming_paths(caller, path, active, budget);
                    path.pop();
                    if found? {
                        return Ok(true);
                    }
                }
            }
            active.remove(&caller);
        }
        Ok(false)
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
        let mut budget = Budget(WALK_BUDGET);
        if !invalid.contains(&node)
            && boundary
                .may_mutate(function, &mut FxHashSet::default(), &mut budget)
                .unwrap_or(true)
            && boundary
                .incoming_paths(
                    function,
                    &mut Vec::new(),
                    &mut FxHashSet::from_iter([function]),
                    &mut budget,
                )
                .unwrap_or(true)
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
