//! Primitive result sources in the placed call graph. Caller edges supply
//! parameters, while the actual definitions of normal returns supply results.

use nts_diagnostics::Location;
use rustc_hash::{FxHashMap, FxHashSet};

use super::super::reachable::Reachable;
use super::{
    FuncBuilder, NodeId, primitive_native_result, primitive_suppliers, region_primitive,
    source_zero_argument_call,
};
use crate::hir::{Block, BlockId, Callee, HirType, Op, OpKind, Terminator, ValueId};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::hir::lower::module_cut_writes) struct PlacedBody(usize);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    Unknown,
    Value(PlacedBody, ValueId),
    Return(PlacedBody),
    Authored(NodeId),
}

#[derive(Clone, Copy)]
enum Definition {
    Unknown,
    Primitive,
    BlockParameter,
    Authored(Location),
    Argument(u32),
    Forwarded(ValueId),
    Call(PlacedBody),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Producers {
    primitive: bool,
    unknown: bool,
}

impl Producers {
    fn leaf(primitive: bool) -> Self {
        Self {
            primitive,
            unknown: !primitive,
        }
    }

    fn join(&mut self, other: Self) -> bool {
        let previous = *self;
        self.primitive |= other.primitive;
        self.unknown |= other.unknown;
        *self != previous
    }

    fn proved(self) -> bool {
        self.primitive && !self.unknown
    }
}

#[derive(Default)]
struct Body {
    values: Vec<Definition>,
    incoming: FxHashMap<ValueId, Vec<Source>>,
    returns: Vec<Source>,
    unproved_return: bool,
    arguments: Vec<Vec<Source>>,
    arity: Option<usize>,
    opaque_entry: bool,
    entered_calls: FxHashSet<ValueId>,
}

impl Body {
    fn record_inputs(
        &mut self,
        body: PlacedBody,
        params: &[ValueId],
        args: &[ValueId],
        rejected_at: Option<usize>,
    ) {
        for (index, &param) in params.iter().enumerate() {
            let source = match args.get(index) {
                Some(&arg) if rejected_at != Some(index) => Source::Value(body, arg),
                _ => Source::Unknown,
            };
            self.incoming.entry(param).or_default().push(source);
        }
    }
}

struct Conversion {
    site: Location,
    placed: Source,
    authored: Source,
}

#[derive(Default)]
pub(in crate::hir::lower::module_cut_writes) struct PlacedSources {
    bodies: Vec<Body>,
    names: FxHashMap<String, PlacedBody>,
    conversions: Vec<Conversion>,
    open_entry: bool,
}

impl PlacedSources {
    pub(in crate::hir::lower::module_cut_writes) fn anonymous(&mut self) -> PlacedBody {
        let body = PlacedBody(self.bodies.len());
        self.bodies.push(Body::default());
        body
    }

    pub(in crate::hir::lower::module_cut_writes) fn named(&mut self, name: &str) -> PlacedBody {
        if let Some(&body) = self.names.get(name) {
            return body;
        }
        let body = self.anonymous();
        self.names.insert(name.to_owned(), body);
        body
    }

    pub(in crate::hir::lower::module_cut_writes) fn opaque_entry(&mut self, name: &str) {
        let body = self.named(name);
        self.bodies[body.0].opaque_entry = true;
    }

    pub(in crate::hir::lower::module_cut_writes) fn source_entry(
        &mut self,
        name: &str,
        args: &[NodeId],
    ) {
        let body = self.named(name);
        self.add_entry(body, args.len(), args.iter().copied().map(Source::Authored));
    }

    pub(in crate::hir::lower::module_cut_writes) fn open_entry(&mut self) {
        self.open_entry = true;
    }

    pub(in crate::hir::lower::module_cut_writes) fn observe(
        &mut self,
        body: PlacedBody,
        values: &[Op],
        blocks: &[Block],
        reachable: &Reachable,
        raising_exits: &[BlockId],
    ) {
        // A wider literal input can reach more calls and returns. Each call
        // occurrence contributes its argument origins only once.
        if self.bodies[body.0].values.is_empty() {
            let definitions = values
                .iter()
                .map(|op| self.definition(values, op))
                .collect();
            self.bodies[body.0].values = definitions;
        }
        for value in reachable.placed(blocks) {
            if let OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } = &values[value.0 as usize].kind
                && self.bodies[body.0].entered_calls.insert(value)
            {
                let callee = self.named(name);
                self.direct_entry(callee, body, args);
            }
        }
        let entry = &mut self.bodies[body.0];
        entry.incoming.clear();
        entry.returns.clear();
        entry.unproved_return = false;
        let raising_exits: FxHashSet<_> = raising_exits.iter().copied().collect();
        for (index, block) in (0..=u32::MAX).zip(blocks) {
            let block_id = BlockId(index);
            if !reachable.reaches(block_id) {
                continue;
            }
            // Keep each incoming SSA value independently of the branch's
            // abstract fact. An opaque entry must not inherit a primitive
            // proof from a replayed caller's argument through a join.
            let mut incoming = |target, args: &[ValueId], rejected_at| {
                if reachable.reaches(target) {
                    entry.record_inputs(body, &blocks[target.0 as usize].params, args, rejected_at);
                }
            };
            for &value in &block.ops {
                if let OpKind::Await {
                    rejects_to: Some(rejection),
                    ..
                } = &values[value.0 as usize].kind
                {
                    incoming(
                        rejection.handler,
                        &rejection.args,
                        Some(rejection.reason_at),
                    );
                }
            }
            match block.terminator {
                Terminator::Jump { target, ref args } => incoming(target, args, None),
                Terminator::Branch {
                    then_target,
                    ref then_args,
                    else_target,
                    ref else_args,
                    ..
                } => {
                    incoming(then_target, then_args, None);
                    incoming(else_target, else_args, None);
                }
                Terminator::Return(Some(value)) if !raising_exits.contains(&block_id) => {
                    entry.returns.push(Source::Value(body, value));
                }
                Terminator::Return(None) if !raising_exits.contains(&block_id) => {
                    entry.unproved_return = true;
                }
                _ => {}
            }
        }
    }

    fn definition(&mut self, values: &[Op], op: &Op) -> Definition {
        match &op.kind {
            OpKind::Param(index) => Definition::Argument(*index),
            OpKind::BlockParam(_) => Definition::BlockParameter,
            OpKind::Call {
                callee: Callee::Native(target),
                ..
            } if primitive_native_result(target, &op.ty) => Definition::Primitive,
            OpKind::Call {
                callee: Callee::Direct(name),
                ..
            } => Definition::Call(self.named(name)),
            OpKind::Erase { value, .. } => Definition::Forwarded(*value),
            OpKind::Convert(value)
                if numeric_representation(&op.ty)
                    && numeric_representation(&values[value.0 as usize].ty) =>
            {
                Definition::Forwarded(*value)
            }
            OpKind::ConstInt(_)
            | OpKind::ConstFloat(_)
            | OpKind::ConstBool(_)
            | OpKind::ConstString(_)
            | OpKind::ConstNull
            | OpKind::ConstUndefined
            | OpKind::Unary { .. }
            | OpKind::Binary { .. }
            | OpKind::GlobalGet(_)
            | OpKind::FieldGet { .. }
            | OpKind::Call {
                callee: Callee::External(_),
                ..
            } => Definition::Authored(op.origin.location),
            _ => Definition::Unknown,
        }
    }

    fn direct_entry(&mut self, target: PlacedBody, caller: PlacedBody, args: &[ValueId]) {
        self.add_entry(
            target,
            args.len(),
            args.iter().map(|&arg| Source::Value(caller, arg)),
        );
    }

    fn add_entry(&mut self, target: PlacedBody, arity: usize, args: impl Iterator<Item = Source>) {
        let body = &mut self.bodies[target.0];
        if body.arity.is_some_and(|old| old != arity) {
            body.opaque_entry = true;
            return;
        }
        body.arity = Some(arity);
        body.arguments.resize_with(arity, Vec::new);
        for (sources, arg) in body.arguments.iter_mut().zip(args) {
            sources.push(arg);
        }
    }

    pub(in crate::hir::lower::module_cut_writes) fn defer(
        &mut self,
        site: Location,
        body: PlacedBody,
        value: ValueId,
        authored: NodeId,
    ) {
        self.conversions.push(Conversion {
            site,
            placed: Source::Value(body, value),
            authored: Source::Authored(authored),
        });
    }

    pub(in crate::hir::lower::module_cut_writes) fn first_unproved(
        &self,
        probe: &FuncBuilder,
        mut primitive_initializer: impl FnMut(NodeId) -> bool,
    ) -> Option<Location> {
        if self.conversions.is_empty() {
            return None;
        }
        let roots = self
            .conversions
            .iter()
            .flat_map(|conversion| [conversion.placed, conversion.authored])
            .collect();
        let producers = self.producers(probe, roots, &mut primitive_initializer);
        self.conversions.iter().find_map(|conversion| {
            (!producers[&conversion.placed].proved() && !producers[&conversion.authored].proved())
                .then_some(conversion.site)
        })
    }

    pub(in crate::hir::lower::module_cut_writes) fn proves_value(
        &self,
        probe: &FuncBuilder,
        body: PlacedBody,
        value: ValueId,
    ) -> bool {
        let root = Source::Value(body, value);
        self.producers(probe, vec![root], &mut |_| false)[&root].proved()
    }

    fn producers(
        &self,
        probe: &FuncBuilder,
        mut pending: Vec<Source>,
        primitive_initializer: &mut impl FnMut(NodeId) -> bool,
    ) -> FxHashMap<Source, Producers> {
        let wanted: FxHashSet<_> = self
            .bodies
            .iter()
            .flat_map(|body| &body.values)
            .filter_map(|value| match value {
                Definition::Authored(location) => Some(*location),
                _ => None,
            })
            .collect();
        let mut authored = FxHashMap::<Location, Vec<NodeId>>::default();
        for (index, node) in (0..=u32::MAX).zip(&probe.snapshot.nodes) {
            if wanted.contains(&node.origin.location) {
                authored
                    .entry(node.origin.location)
                    .or_default()
                    .push(NodeId(index));
            }
        }
        let mut facts = FxHashMap::default();
        let mut source_facts = FxHashMap::default();
        let mut users = FxHashMap::<Source, Vec<Source>>::default();
        let mut changed = Vec::new();
        while let Some(source) = pending.pop() {
            let std::collections::hash_map::Entry::Vacant(slot) = facts.entry(source) else {
                continue;
            };
            let mut origins = Vec::new();
            let dependencies = match source {
                Source::Authored(node) => {
                    let dependencies = self.authored_dependencies(probe, node, &mut origins);
                    if matches!(dependencies, Dependencies::Unknown) && primitive_initializer(node)
                    {
                        Dependencies::Primitive
                    } else {
                        dependencies
                    }
                }
                _ => self.dependencies(source),
            };
            let leaf = match dependencies {
                Dependencies::Primitive => Some(true),
                Dependencies::Authored(location) => {
                    Some(*source_facts.entry(location).or_insert_with(|| {
                        authored.get(&location).is_some_and(|nodes| {
                            nodes.iter().any(|&node| region_primitive(probe, node))
                        })
                    }))
                }
                Dependencies::Unknown => Some(false),
                _ => None,
            };
            if let Some(primitive) = leaf {
                slot.insert(Producers::leaf(primitive));
                changed.push(source);
            } else {
                slot.insert(Producers::default());
                for dependency in dependencies.sources() {
                    users.entry(dependency).or_default().push(source);
                    pending.push(dependency);
                }
            }
        }
        // A cycle contributes only producers reached from outside the cycle.
        // Each fact gains each bit at most once, even across a return cycle.
        while let Some(source) = changed.pop() {
            let incoming = facts[&source];
            for user in users.get(&source).into_iter().flatten() {
                if facts
                    .get_mut(user)
                    .expect("every dependency user was visited")
                    .join(incoming)
                {
                    changed.push(*user);
                }
            }
        }
        facts
    }

    fn authored_dependencies<'a>(
        &self,
        probe: &FuncBuilder,
        node: NodeId,
        origins: &'a mut Vec<Source>,
    ) -> Dependencies<'a> {
        if let Some(suppliers) = primitive_suppliers(probe, node) {
            if suppliers.is_empty() {
                return Dependencies::Primitive;
            }
            origins.extend(suppliers.into_iter().map(Source::Authored));
            return Dependencies::All(origins);
        }
        // A lexical supplier may be an earlier call, outside the replay's
        // entry census. Only a selected body with no inputs can share the
        // same normal-return facts across those calls.
        if let Some(name) = source_zero_argument_call(probe, node)
            && let Some(&body) = self.names.get(&name)
            && self.bodies[body.0].arity == Some(0)
        {
            return Dependencies::One(Source::Return(body));
        }
        Dependencies::Unknown
    }

    fn dependencies(&self, source: Source) -> Dependencies<'_> {
        let (body, value) = match source {
            Source::Unknown | Source::Authored(_) => return Dependencies::Unknown,
            Source::Value(body, value) => (body, value),
            Source::Return(body) => {
                let body = &self.bodies[body.0];
                return if body.returns.is_empty() || body.unproved_return {
                    Dependencies::Unknown
                } else {
                    Dependencies::All(&body.returns)
                };
            }
        };
        let entry = &self.bodies[body.0];
        match entry
            .values
            .get(value.0 as usize)
            .copied()
            .unwrap_or(Definition::Unknown)
        {
            Definition::Unknown => Dependencies::Unknown,
            Definition::Primitive => Dependencies::Primitive,
            Definition::BlockParameter => entry
                .incoming
                .get(&value)
                .map_or(Dependencies::Unknown, |sources| Dependencies::All(sources)),
            Definition::Authored(location) => Dependencies::Authored(location),
            Definition::Forwarded(value) => Dependencies::One(Source::Value(body, value)),
            Definition::Call(body) => Dependencies::One(Source::Return(body)),
            Definition::Argument(index) => {
                if self.open_entry || entry.opaque_entry {
                    Dependencies::Unknown
                } else {
                    entry
                        .arguments
                        .get(index as usize)
                        .filter(|sources| !sources.is_empty())
                        .map_or(Dependencies::Unknown, |sources| Dependencies::All(sources))
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Dependencies<'a> {
    Unknown,
    Primitive,
    Authored(Location),
    One(Source),
    All(&'a [Source]),
}

impl Dependencies<'_> {
    fn sources(&self) -> impl Iterator<Item = Source> + '_ {
        match self {
            Self::One(source) => std::slice::from_ref(source),
            Self::All(sources) => sources,
            _ => &[],
        }
        .iter()
        .copied()
    }
}

fn numeric_representation(ty: &HirType) -> bool {
    matches!(ty, HirType::Int { .. } | HirType::Float { .. })
}
