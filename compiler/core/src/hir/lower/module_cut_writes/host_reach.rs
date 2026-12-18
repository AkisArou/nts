//! Authored code reachable across opaque host edges during module evaluation.

use nts_diagnostics::Location;
use nts_semantic_schema::{
    BuiltinBinding, CallTarget, Library, MemberKind, PropertyRecord, SymbolId, TypeKind,
    value_transfers::{Carrier, Place},
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::super::table_methods::table_payload_types;
use super::super::{Copy, Diagnostic, FuncBuilder, HirType, NodeId, TypeId, syntax};
use super::{
    AuthoredBody, CutEffect, EffectResult, Effects, Fallback, HostWrite, RefusedBody,
    RegisteredCallback,
};
use crate::hir::ValueId;

#[derive(Clone, Debug)]
pub(in crate::hir::lower) struct Call {
    site: NodeId,
    arguments: Vec<NodeId>,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Callable {
    Closure(RegisteredCallback),
    Function(NodeId),
    Member {
        owner: NodeId,
        member: NodeId,
        instance: TypeId,
    },
}

impl Callable {
    fn declaration(self, probe: &FuncBuilder) -> NodeId {
        match self {
            Self::Closure(callback) => probe.closures[callback.index].node,
            Self::Function(declaration)
            | Self::Member {
                member: declaration,
                ..
            } => declaration,
        }
    }
}

#[derive(Debug, Default)]
struct Reach {
    values: FxHashSet<(ReachedValue, Option<usize>)>,
    callables: Vec<Callable>,
    seen: FxHashSet<Callable>,
    calls: Vec<ResultCall>,
    call_ids: FxHashMap<ResultCall, usize>,
    top: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct ReachedValue {
    place: Option<Place>,
    ty: TypeId,
}

impl From<Carrier> for ReachedValue {
    fn from(carrier: Carrier) -> Self {
        Self {
            place: Some(carrier.place),
            ty: carrier.ty,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct ResultCall {
    site: NodeId,
    declaration: NodeId,
    caller: Option<usize>,
}

#[derive(Default)]
struct Pending {
    values: Vec<(ReachedValue, Option<usize>)>,
    call: Option<usize>,
}

impl Pending {
    fn push(&mut self, value: ReachedValue) {
        self.push_in(value, self.call);
    }

    fn push_in(&mut self, value: ReachedValue, call: Option<usize>) {
        self.values.push((value, call));
    }

    fn extend(&mut self, values: impl IntoIterator<Item = ReachedValue>) {
        let call = self.call;
        self.values
            .extend(values.into_iter().map(|value| (value, call)));
    }

    fn pop(&mut self) -> Option<ReachedValue> {
        let (value, call) = self.values.pop()?;
        self.call = call;
        Some(value)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Surface {
    Value,
    Invocation,
}

type HostWrites = FxHashMap<u32, HostWrite>;

#[derive(Debug, Default)]
struct Boundary {
    callables: Vec<Callable>,
    top: bool,
    writes: std::cell::OnceCell<Result<HostWrites, Fallback>>,
}

impl From<Reach> for Boundary {
    fn from(reach: Reach) -> Self {
        Self {
            callables: reach.callables,
            top: reach.top,
            writes: std::cell::OnceCell::new(),
        }
    }
}

impl Reach {
    fn insert(&mut self, callable: Callable) {
        if self.seen.insert(callable) {
            self.callables.push(callable);
        }
    }

    fn result_call(&mut self, probe: &FuncBuilder, frame: ResultCall) -> Result<usize, Fallback> {
        if let Some(&known) = self.call_ids.get(&frame) {
            return Ok(known);
        }
        let mut caller = frame.caller;
        while let Some(index) = caller {
            let outer = self.calls[index];
            if outer.site == frame.site && outer.declaration == frame.declaration {
                return Err(Fallback::new(
                    probe.location(frame.site),
                    "unresolved recursive non-host callable result",
                ));
            }
            caller = outer.caller;
        }
        let index = self.calls.len();
        self.calls.push(frame);
        self.call_ids.insert(frame, index);
        Ok(index)
    }
}

/// Source transfers, and the roots of the two flow-insensitive host sets.
/// Transfers run backwards from a receiving occurrence to its suppliers.
/// Top transfers also seed the independent widening inventory.
#[derive(Debug)]
pub(in crate::hir::lower) struct Summary {
    calls: FxHashMap<Location, Call>,
    closures: FxHashMap<NodeId, Vec<Callable>>,
    dispatch: std::cell::RefCell<FxHashMap<NodeId, Result<Vec<Callable>, Fallback>>>,
    escaped: Result<Boundary, Fallback>,
    widened: Result<Boundary, Fallback>,
}

impl Summary {
    fn collect(probe: &FuncBuilder, effects: &Effects) -> Self {
        let mut summary = Self {
            calls: FxHashMap::default(),
            closures: FxHashMap::default(),
            dispatch: std::cell::RefCell::default(),
            escaped: Ok(Boundary::default()),
            widened: Ok(Boundary::default()),
        };
        for (index, info) in effects.shared.closures.iter().enumerate() {
            if info.source.has_authored_captures()
                || info.source.wraps()
                || info.source == super::ClosureSource::Bound
            {
                summary
                    .closures
                    .entry(info.node)
                    .or_default()
                    .push(Callable::Closure(RegisteredCallback {
                        index,
                        registry: None,
                    }));
            }
        }
        let mut escapes = Vec::new();
        let mut registered = Reach::default();
        let mut closed_array_globals = FxHashMap::default();
        for (index, _) in (0..=u32::MAX).zip(&probe.snapshot.nodes) {
            let at = NodeId(index);
            if !probe.declared_in_program_source(at) {
                continue;
            }
            match probe.kind_of(at) {
                Some(syntax::FUNCTION_DECLARATION) if has_block(probe, at) => {
                    summary
                        .closures
                        .entry(at)
                        .or_default()
                        .push(Callable::Function(at));
                }
                Some(syntax::BINARY_EXPRESSION) => {
                    if let [left, operator, right] = probe.node(at).children.as_slice()
                        && probe.kind_of(*operator) == Some(syntax::EQUALS_TOKEN)
                        && is_host_store(probe, *left)
                    {
                        escapes.push(Seed::at(probe, *right));
                    }
                }
                Some(
                    syntax::CALL_EXPRESSION
                    | syntax::NEW_EXPRESSION
                    | syntax::TAGGED_TEMPLATE_EXPRESSION,
                ) => {
                    summary.invocation(
                        probe,
                        at,
                        &mut escapes,
                        &mut registered,
                        &mut closed_array_globals,
                    );
                }
                _ => {}
            }
        }
        let transfers = probe.snapshot.value_transfers.as_ref();
        let widening = transfers
            .into_iter()
            .flat_map(|transfers| &transfers.into)
            .filter(|(target, _)| is_top(probe, target.ty))
            .flat_map(|(_, sources)| sources)
            .filter(|source| source.from.is_none_or(|value| !is_top(probe, value.ty)))
            .map(|source| Seed {
                at: source.site,
                value: source.from,
            });
        let thrown = transfers
            .into_iter()
            .flat_map(|transfers| &transfers.thrown)
            .map(|source| Seed {
                at: source.site,
                value: source.from,
            });
        summary.widened = summary
            .resolve(probe, widening.chain(thrown))
            .map_err(|why| {
                Fallback::new(why.site, format!("opaque top-type widening: {}", why.rule))
            })
            .map(Into::into);
        summary.escaped = summary
            .resolve(probe, escapes.into_iter())
            .map_err(|why| Fallback::new(why.site, format!("opaque host escape: {}", why.rule)))
            .map(|mut escaped| {
                for callable in registered.callables {
                    escaped.insert(callable);
                }
                escaped.into()
            });
        summary
    }

    fn invocation(
        &mut self,
        probe: &FuncBuilder,
        at: NodeId,
        escapes: &mut Vec<Seed>,
        registered: &mut Reach,
        closed_array_globals: &mut FxHashMap<SymbolId, bool>,
    ) {
        let Some(site) = probe.invocation(at) else {
            return;
        };
        let member = site.member(probe);
        let arguments = site.arguments(probe);
        // Keep source operands because their ABI adapters in replay HIR
        // may no longer carry checked types.
        let call = Call {
            site: at,
            arguments: member
                .iter()
                .map(|member| member.receiver)
                .chain(arguments.iter().copied())
                .collect(),
        };
        let target = probe.snapshot.call_targets.get(&at);
        if target.is_some_and(|target| {
            let external = target.callee.map_or(target.declaration.is_some(), |decl| {
                !probe.declared_in_program_source(decl)
                    || probe.node(decl).flags & syntax::NODE_FLAGS_AMBIENT != 0
            });
            if !external || !standard_es_declaration(probe, target) {
                return external;
            }
            !(array_container_transfer(probe, site.callee)
                || Self::array_brand_test(probe, site.callee, closed_array_globals)
                || standard_callable_delegate(probe, at).is_some()
                || (site.construct
                    && probe.table_constructor_does_not_publish(at, &arguments, |contents| {
                        super::source_facts::ordinary_array(probe, contents)
                    }))
                || (!site.construct
                    && member.is_some_and(|member| {
                        probe.table_call_does_not_publish(
                            at,
                            member.receiver,
                            member.key,
                            &arguments,
                        )
                    })))
        }) {
            if probe.cut_unpublished_intrinsic(site.callee).as_deref()
                == Some("FinalizationRegistry")
                && let Some(&callback) = call.arguments.first()
                && let Some(index) = self.literal_closure(probe, callback)
            {
                registered.insert(Callable::Closure(RegisteredCallback {
                    index,
                    registry: Some(at),
                }));
            } else {
                escapes.extend(
                    call.arguments
                        .iter()
                        .map(|&argument| Seed::at(probe, argument)),
                );
            }
        }
        self.calls.insert(probe.location(at), call);
    }

    /// The provided Array.isArray only tests the argument's brand.
    fn array_brand_test(
        probe: &FuncBuilder,
        callee: NodeId,
        closed_array_globals: &mut FxHashMap<SymbolId, bool>,
    ) -> bool {
        probe
            .builtin_global_member(callee)
            .is_some_and(|(global, name)| {
                global.library == Library::Es
                    && global.name == "Array"
                    && name == "isArray"
                    && global.bindings.is_empty()
                    && *closed_array_globals
                        .entry(global.symbol)
                        .or_insert_with(|| probe.cut_unpublished_global(&global))
            })
    }

    fn literal_closure(&self, probe: &FuncBuilder, at: NodeId) -> Option<usize> {
        let at = probe.through_assertions(at);
        self.closures
            .get(&at)?
            .iter()
            .find_map(|callable| match *callable {
                Callable::Closure(callback) if probe.closures[callback.index].node == at => {
                    Some(callback.index)
                }
                _ => None,
            })
    }

    fn resolve(
        &self,
        probe: &FuncBuilder,
        seeds: impl Iterator<Item = Seed>,
    ) -> Result<Reach, Fallback> {
        let mut reach = Reach::default();
        let mut resolving = FxHashSet::default();
        for seed in seeds {
            self.follow(probe, seed, Surface::Value, &mut reach, &mut resolving)?;
        }
        Ok(reach)
    }

    fn checked_dispatch(
        &self,
        probe: &FuncBuilder,
        at: NodeId,
        resolving: &mut FxHashSet<NodeId>,
    ) -> Result<Vec<Callable>, Fallback> {
        if let Some(result) = self.dispatch.borrow().get(&at) {
            return result.clone();
        }
        let unresolved =
            || Fallback::new(probe.location(at), "unresolved non-host callable identity");
        if !resolving.insert(at) {
            return Err(unresolved());
        }
        let result = (|| {
            let site = probe.invocation(at).ok_or_else(unresolved)?;
            let mut reach = Reach::default();
            let callee = standard_callable_delegate(probe, at).unwrap_or(site.callee);
            self.follow(
                probe,
                Seed::at(probe, callee),
                Surface::Invocation,
                &mut reach,
                resolving,
            )?;
            if reach.top || reach.callables.is_empty() {
                return Err(unresolved());
            }
            Ok(reach.callables)
        })();
        resolving.remove(&at);
        self.dispatch.borrow_mut().insert(at, result.clone());
        result
    }

    #[expect(
        clippy::too_many_lines,
        reason = "enumerates every checked type's value and call surfaces"
    )]
    fn follow(
        &self,
        probe: &FuncBuilder,
        seed: Seed,
        surface: Surface,
        reach: &mut Reach,
        resolving: &mut FxHashSet<NodeId>,
    ) -> EffectResult {
        let Some(value) = seed.value else {
            return Err(Fallback::new(
                probe.location(seed.at),
                "host reach cannot resolve the transferred value's type",
            ));
        };
        let mut pending = Pending::default();
        pending.push(value.into());
        while let Some(ReachedValue { place, ty }) = pending.pop() {
            if !reach
                .values
                .insert((ReachedValue { place, ty }, pending.call))
            {
                continue;
            }
            let record = &probe.snapshot.types[ty.0 as usize];
            if is_top(probe, ty) {
                reach.top = true;
                continue;
            }
            let transfers = probe.snapshot.value_transfers.as_ref().ok_or_else(|| {
                Fallback::new(
                    probe.location(seed.at),
                    "host reach lacks checked value transfers",
                )
            })?;
            let sources = place.and_then(|place| transfers.into.get(&Carrier { place, ty }));
            if let Some(place) = place
                && pending.call.is_some()
            {
                Self::result_arguments(probe, Carrier { place, ty }, reach, &mut pending)?;
            }
            if let Some(receiver @ Place::Receiver(_)) = place {
                pending.extend(transfers.carriers_at(receiver).map(ReachedValue::from));
            }
            let scalar = scalar(&record.kind);
            for source in sources
                .into_iter()
                .flatten()
                .filter(|source| !scalar || source.unchecked || source.from.is_some())
            {
                let supplied = source.from.ok_or_else(|| {
                    let rule = if probe.kind_of(source.site) == Some(syntax::FOR_OF_STATEMENT) {
                        "host reach cannot resolve an iterator element supplier"
                    } else if matches!(
                        probe.kind_of(source.site),
                        Some(
                            syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION
                        )
                    ) {
                        "host reach cannot resolve a member supplier"
                    } else {
                        "host reach cannot resolve the transferred value's type"
                    };
                    Fallback::new(probe.location(source.site), rule)
                })?;
                pending.push(supplied.into());
            }
            if let Some(Place::UnresolvedResult(at)) = place {
                if probe
                    .snapshot
                    .call_targets
                    .get(&at)
                    .and_then(|target| target.callee)
                    .is_some_and(|declaration| {
                        probe.kind_of(declaration) == Some(syntax::METHOD_DECLARATION)
                            && probe.implementation_of(declaration) != declaration
                    })
                {
                    // Capture uses the selected implementation when it proves
                    // dispatch. A closure wrapper for the signature cannot
                    // make a replaced or overridden method exact.
                    return Err(Fallback::new(
                        probe.location(at),
                        "unresolved non-host callable identity for an overload method",
                    ));
                }
                for callable in self.checked_dispatch(probe, at, resolving)? {
                    let declaration = callable.declaration(probe);
                    let frame = reach.result_call(
                        probe,
                        ResultCall {
                            site: at,
                            declaration,
                            caller: pending.call,
                        },
                    )?;
                    pending.push_in(result_place(probe, declaration, ty), Some(frame));
                }
                continue;
            }
            if let Some(Place::IteratorElement(at)) = place
                && sources.is_none()
            {
                Self::iterator_suppliers(probe, at, ty, &mut pending)?;
                continue;
            }
            if scalar {
                continue;
            }
            if let Some(place @ (Place::Expression(_) | Place::Binding(_))) = place {
                let at = place.owner();
                let declared = probe
                    .node(at)
                    .symbol
                    .and_then(|symbol| probe.referenced_declaration(symbol));
                for owner in std::iter::once(at).chain(declared) {
                    if let Some(callables) = self.closures.get(&owner) {
                        for &callable in callables {
                            reach.insert(callable);
                            if surface == Surface::Value
                                && let TypeKind::Function(signature) = record.kind
                            {
                                let result =
                                    probe.snapshot.signatures[signature.0 as usize].return_type;
                                pending.push(result_place(
                                    probe,
                                    callable.declaration(probe),
                                    result,
                                ));
                            }
                        }
                    }
                }
            }
            if surface == Surface::Invocation {
                match &record.kind {
                    TypeKind::Function(_) => continue,
                    TypeKind::Union(arms) | TypeKind::Intersection(arms) => {
                        pending.extend(arms.iter().map(|&ty| ReachedValue { place, ty }));
                        continue;
                    }
                    _ => {
                        return Err(Fallback::new(
                            probe.location(seed.at),
                            "unresolved non-host callable identity",
                        ));
                    }
                }
            }
            if let Some(payloads) = table_payload_types(probe.snapshot, ty) {
                if payloads.is_empty() || payloads.iter().any(|&ty| is_top(probe, ty)) {
                    return Err(Fallback::new(
                        probe.location(seed.at),
                        "host reach cannot resolve a table's payload types",
                    ));
                }
                pending.extend(payloads.iter().enumerate().map(|(ordinal, &payload)| {
                    ReachedValue {
                        place: place.map(|place| {
                            nts_semantic_schema::value_transfers::payload_place(
                                probe.snapshot,
                                ty,
                                place.owner(),
                                ordinal,
                            )
                        }),
                        ty: payload,
                    }
                }));
                continue;
            }
            match &record.kind {
                TypeKind::Object { properties } => {
                    Self::members(probe, ty, properties, &mut pending, reach);
                }
                TypeKind::Function(signature) => {
                    let result = probe.snapshot.signatures[signature.0 as usize].return_type;
                    pending.push(ReachedValue {
                        place: None,
                        ty: result,
                    });
                }
                TypeKind::Array(element) => pending.push(ReachedValue {
                    place: place.map(|place| Place::Element(place.owner())),
                    ty: *element,
                }),
                TypeKind::Tuple(tuple) => {
                    pending.extend(tuple.elements.iter().map(|&ty| ReachedValue {
                        place: place.map(|place| Place::Element(place.owner())),
                        ty,
                    }));
                }
                TypeKind::Union(arms) | TypeKind::Intersection(arms) => {
                    pending.extend(arms.iter().map(|&ty| ReachedValue { place, ty }));
                }
                TypeKind::TypeParameter {
                    constraint: Some(bound),
                    ..
                } => pending.push(ReachedValue { place, ty: *bound }),
                TypeKind::Conditional {
                    true_type: Some(yes),
                    false_type: Some(no),
                    ..
                } => {
                    pending.extend([*yes, *no].map(|ty| ReachedValue { place, ty }));
                }
                TypeKind::Structured => {
                    pending.extend(
                        probe
                            .snapshot
                            .type_arguments
                            .get(&ty)
                            .into_iter()
                            .flatten()
                            .map(|&ty| ReachedValue { place: None, ty }),
                    );
                }
                TypeKind::Unsupported { .. }
                | TypeKind::Conditional { .. }
                | TypeKind::IndexedAccess { .. }
                | TypeKind::TypeParameter {
                    constraint: None, ..
                }
                | TypeKind::Evolving => {
                    if sources
                        .is_none_or(|sources| sources.iter().all(|source| source.from.is_none()))
                    {
                        return Err(Fallback::new(
                            probe.location(seed.at),
                            format!("host reach cannot resolve checked type {:?}", record.kind),
                        ));
                    }
                }
                TypeKind::Any
                | TypeKind::Unknown
                | TypeKind::NonPrimitive
                | TypeKind::Never
                | TypeKind::Void
                | TypeKind::Undefined
                | TypeKind::Null
                | TypeKind::Boolean
                | TypeKind::Number
                | TypeKind::BigInt
                | TypeKind::String
                | TypeKind::Symbol
                | TypeKind::UniqueSymbol
                | TypeKind::Literal(_)
                | TypeKind::TemplateLiteral { .. } => {}
            }
        }
        Ok(())
    }

    fn result_arguments(
        probe: &FuncBuilder,
        value: Carrier,
        reach: &Reach,
        pending: &mut Pending,
    ) -> EffectResult {
        let (owner, parameter) = match value.place {
            Place::Receiver(owner) => (owner, None),
            Place::Binding(parameter) | Place::Element(parameter)
                if probe.kind_of(parameter) == Some(syntax::PARAMETER) =>
            {
                let Some(owner) = probe.syntactic_parent(parameter) else {
                    return Ok(());
                };
                (owner, Some(parameter))
            }
            _ => return Ok(()),
        };
        let mut caller = pending.call;
        while let Some(index) = caller {
            let frame = reach.calls[index];
            if frame.declaration == owner {
                return Self::supply_result_argument(probe, value, frame, parameter, pending);
            }
            caller = frame.caller;
        }
        Ok(())
    }

    fn supply_result_argument(
        probe: &FuncBuilder,
        value: Carrier,
        frame: ResultCall,
        parameter: Option<NodeId>,
        pending: &mut Pending,
    ) -> EffectResult {
        let unresolved = || Self::unresolved_result_argument(probe, frame.site);
        let invocation = probe.invocation(frame.site).ok_or_else(unresolved)?;
        let arguments = invocation.arguments(probe);
        let explicit = standard_callable_delegate(probe, frame.site).is_some();
        let mut supply = |at| {
            let value = Seed::at(probe, at).value.ok_or_else(unresolved)?;
            pending.push_in(value.into(), frame.caller);
            Ok(())
        };
        let Some(parameter) = parameter else {
            let receiver = if explicit {
                arguments.first().copied()
            } else {
                invocation.member(probe).map(|member| member.receiver)
            };
            return receiver.map_or(Ok(()), supply);
        };
        let rest =
            nts_semantic_schema::walk::child(probe.snapshot, parameter, "dotDotDotToken").is_some();
        if rest && matches!(value.place, Place::Binding(_)) {
            return Ok(());
        }
        let ordinal = super::super::parameters::parameters_of(probe, frame.declaration)
            .into_iter()
            .filter(|&parameter| {
                nts_semantic_schema::walk::child(probe.snapshot, parameter, "name")
                    .and_then(|name| nts_semantic_schema::walk::text_of(probe.snapshot, name))
                    != Some("this")
            })
            .position(|candidate| candidate == parameter)
            .ok_or_else(unresolved)?;
        let apply = explicit
            && probe
                .member_access(invocation.callee)
                .is_some_and(|(_, name)| name == "apply");
        let declared = type_at(probe, parameter).or_else(|| {
            probe
                .name_node(parameter)
                .and_then(|name| type_at(probe, name))
        });
        if let Some(declared) = declared
            && let TypeKind::Union(arms) = &probe.snapshot.types[declared.0 as usize].kind
            && arms.contains(&value.ty)
        {
            // A checked arm of a formal only accepts the corresponding
            // projected call-site suppliers. The original argument still
            // describes the entire value at the call.
            let ordinal = ordinal + usize::from(explicit);
            let slot = Place::Argument(frame.site, ordinal);
            let input = Carrier {
                place: slot,
                ty: value.ty,
            };
            let transfers = probe
                .snapshot
                .value_transfers
                .as_ref()
                .ok_or_else(unresolved)?;
            if transfers.into.contains_key(&input) {
                pending.push_in(input.into(), frame.caller);
                return Ok(());
            }
            let selected = probe
                .snapshot
                .call_targets
                .get(&frame.site)
                .and_then(|target| probe.snapshot.signatures.get(target.signature.0 as usize))
                .and_then(|signature| signature.parameters.get(ordinal));
            if !apply && !rest && selected.is_some_and(|parameter| parameter.ty == declared) {
                return Ok(());
            }
            return Err(unresolved());
        }
        if apply {
            return arguments.get(1).map_or(Ok(()), |&list| {
                Self::supply_apply_argument(probe, list, ordinal, rest, frame, pending)
            });
        }
        let arguments = arguments.get(usize::from(explicit)..).unwrap_or_default();
        let first_spread = arguments
            .iter()
            .position(|&argument| probe.kind_of(argument) == Some(syntax::SPREAD_ELEMENT));
        if rest || first_spread.is_some_and(|first| first <= ordinal) {
            let start = first_spread.map_or(ordinal, |first| first.min(ordinal));
            for &argument in arguments.get(start..).unwrap_or_default() {
                supply(argument)?;
            }
        } else if let Some(&argument) = arguments.get(ordinal) {
            supply(argument)?;
        }
        Ok(())
    }

    fn unresolved_result_argument(probe: &FuncBuilder, site: NodeId) -> Fallback {
        Fallback::new(
            probe.location(site),
            "host reach cannot resolve a non-host result's actual argument",
        )
    }

    fn supply_apply_argument(
        probe: &FuncBuilder,
        list: NodeId,
        ordinal: usize,
        rest: bool,
        frame: ResultCall,
        pending: &mut Pending,
    ) -> EffectResult {
        let unresolved = || Self::unresolved_result_argument(probe, frame.site);
        let ty = type_at(probe, list).ok_or_else(unresolved)?;
        let elements = match &probe.snapshot.types[ty.0 as usize].kind {
            TypeKind::Array(element) => std::slice::from_ref(element),
            TypeKind::Tuple(tuple) if rest => tuple.elements.get(ordinal..).unwrap_or_default(),
            TypeKind::Tuple(tuple) => tuple
                .elements
                .get(ordinal)
                .map_or(&[][..], std::slice::from_ref),
            TypeKind::Undefined | TypeKind::Null => &[],
            _ => return Err(unresolved()),
        };
        for &ty in elements {
            pending.push_in(
                Carrier {
                    place: Place::Element(list),
                    ty,
                }
                .into(),
                frame.caller,
            );
        }
        Ok(())
    }

    fn iterator_suppliers(
        probe: &FuncBuilder,
        iterable: NodeId,
        element: TypeId,
        pending: &mut Pending,
    ) -> EffectResult {
        let unresolved = || Self::unresolved_iterator_supplier(probe, iterable);
        let transfers = probe
            .snapshot
            .value_transfers
            .as_ref()
            .ok_or_else(unresolved)?;
        let ty = type_at(probe, iterable).ok_or_else(unresolved)?;
        let checked_array = array_element(probe, ty).is_some();
        let mut inputs = vec![(
            Carrier {
                place: Place::Expression(iterable),
                ty,
            },
            false,
        )];
        let mut visited = FxHashSet::default();
        while let Some((input, unchecked)) = inputs.pop() {
            if !visited.insert((input, unchecked)) {
                continue;
            }
            let at = input.place.owner();
            if let Some(sources) = transfers.into.get(&input) {
                for source in sources {
                    let unchecked = unchecked || source.unchecked;
                    if let Some(from) = source.from {
                        inputs.push((from, unchecked));
                    } else if unchecked || !checked_array {
                        return Err(unresolved());
                    }
                }
            }
            if let Some(supplier) = Self::storage_iterator_supplier(probe, input, iterable)? {
                pending.push(supplier.into());
                continue;
            }
            if let TypeKind::Union(arms) = &probe.snapshot.types[input.ty.0 as usize].kind {
                inputs.extend(
                    arms.iter()
                        .filter(|&&ty| {
                            !nts_semantic_schema::value_transfers::is_absence(
                                &probe.snapshot.types[ty.0 as usize].kind,
                            )
                        })
                        .map(|&ty| (Carrier { ty, ..input }, unchecked)),
                );
                continue;
            }
            if super::super::provided(probe.snapshot, input.ty)
                .and_then(crate::hir::builtin::typed_array_element)
                .is_some()
                || matches!(
                    probe.snapshot.types[input.ty.0 as usize].kind,
                    TypeKind::String
                        | TypeKind::Literal(nts_semantic_schema::LiteralValue::String(_))
                )
            {
                continue;
            }
            let generator = if matches!(input.place, Place::Result(_))
                && nts_semantic_schema::walk::child(probe.snapshot, at, "asteriskToken").is_some()
            {
                Some(at)
            } else {
                probe
                    .snapshot
                    .well_known_symbols
                    .get(&nts_semantic_schema::WellKnownSymbol::Iterator)
                    .and_then(|&key| {
                        super::super::interfaces::property(
                            probe.snapshot,
                            input.ty,
                            &nts_semantic_schema::PropertyKey::Symbol(key),
                        )
                    })
                    .and_then(|property| property.declaration)
                    .filter(|&decl| {
                        nts_semantic_schema::walk::child(probe.snapshot, decl, "asteriskToken")
                            .is_some()
                    })
            };
            if let Some(generator) = generator {
                let yielded = Carrier {
                    place: Place::IteratorElement(generator),
                    ty: element,
                };
                if transfers.into.contains_key(&yielded) {
                    pending.push(yielded.into());
                    continue;
                }
            }
            // A checked narrowing to an array already supplies its element
            // contract. Earlier erased storage can contribute known array
            // suppliers without reopening the narrowed value as opaque.
            if !transfers.into.contains_key(&input) && (unchecked || !checked_array) {
                return Err(unresolved());
            }
        }
        Ok(())
    }

    fn unresolved_iterator_supplier(probe: &FuncBuilder, iterable: NodeId) -> Fallback {
        Fallback::new(
            probe.location(iterable),
            "host reach cannot resolve an iterator element supplier",
        )
    }

    fn storage_iterator_supplier(
        probe: &FuncBuilder,
        input: Carrier,
        iterable: NodeId,
    ) -> Result<Option<Carrier>, Fallback> {
        let at = input.place.owner();
        let ty = if let Some(ty) = array_element(probe, input.ty) {
            ty
        } else if nts_semantic_schema::value_transfers::checked_table_view(probe.snapshot, at)
            .is_some()
        {
            let [ty] = table_payload_types(probe.snapshot, input.ty).unwrap_or_default() else {
                return Err(Self::unresolved_iterator_supplier(probe, iterable));
            };
            if is_top(probe, *ty) {
                return Err(Self::unresolved_iterator_supplier(probe, iterable));
            }
            *ty
        } else {
            return Ok(None);
        };
        Ok(Some(Carrier {
            place: Place::Element(at),
            ty,
        }))
    }

    fn members(
        probe: &FuncBuilder,
        ty: TypeId,
        properties: &[PropertyRecord],
        pending: &mut Pending,
        reach: &mut Reach,
    ) {
        pending.extend(
            probe
                .snapshot
                .base_types
                .get(&ty)
                .into_iter()
                .flatten()
                .map(|&ty| ReachedValue { place: None, ty }),
        );
        pending.extend(
            probe
                .snapshot
                .index_signatures
                .get(&ty)
                .into_iter()
                .flatten()
                .map(|index| ReachedValue {
                    place: None,
                    ty: index.value,
                }),
        );
        for property in properties {
            let place = property.declaration.map(|declaration| {
                if probe.kind_of(declaration) == Some(syntax::GET_ACCESSOR) {
                    Place::Result(declaration)
                } else {
                    Place::Binding(declaration)
                }
            });
            pending.push(ReachedValue {
                place,
                ty: property.ty,
            });
            if !matches!(property.kind, MemberKind::Field)
                && let Some(declaration) = property.declaration
            {
                Self::member(probe, declaration, ty, reach);
            }
        }
    }

    fn member(probe: &FuncBuilder, declaration: NodeId, instance: TypeId, reach: &mut Reach) {
        let siblings = probe
            .name_node(declaration)
            .and_then(|name| probe.node(name).symbol)
            .map(|symbol| {
                probe.snapshot.symbols[symbol.0 as usize]
                    .declarations
                    .as_slice()
            })
            .filter(|declarations| !declarations.is_empty())
            .unwrap_or(std::slice::from_ref(&declaration));
        for &member in siblings {
            if !probe.declared_in_program_source(member) || !has_block(probe, member) {
                continue;
            }
            if let Some(owner) = probe.syntactic_parent(member) {
                reach.insert(Callable::Member {
                    owner,
                    member,
                    instance,
                });
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Seed {
    at: NodeId,
    value: Option<Carrier>,
}

impl Seed {
    fn at(probe: &FuncBuilder, at: NodeId) -> Self {
        if probe.kind_of(at) == Some(syntax::SPREAD_ELEMENT)
            && let Some(&operand) = probe.children(at).first()
        {
            return Self {
                at,
                value: type_at(probe, operand).map(|ty| {
                    array_element(probe, ty).map_or(
                        Carrier {
                            place: Place::Expression(operand),
                            ty,
                        },
                        |ty| Carrier {
                            place: Place::Element(operand),
                            ty,
                        },
                    )
                }),
            };
        }
        let value = |node| {
            type_at(probe, node).map(|ty| Carrier {
                place: Place::Expression(node),
                ty,
            })
        };
        Self {
            at,
            value: value(at).or_else(|| value(probe.through_assertions(at))),
        }
    }
}

fn type_at(probe: &FuncBuilder, node: NodeId) -> Option<TypeId> {
    probe.snapshot.node_types.get(&node).copied()
}

fn result_place(probe: &FuncBuilder, callable: NodeId, expected: TypeId) -> ReachedValue {
    let ty = super::super::super::generics::declared_signature(probe.snapshot, callable)
        .map_or(expected, |signature| signature.return_type);
    ReachedValue {
        place: Some(Place::Result(callable)),
        ty,
    }
}

fn is_host_store(probe: &FuncBuilder, at: NodeId) -> bool {
    probe.snapshot.ambient_values.contains_key(&at)
        || probe.member_reference(at).is_some_and(|member| {
            probe.builtin_binding_at(probe.through_assertions(member.receiver))
                == Some(BuiltinBinding::GlobalThis)
        })
}

/// A checked ECMAScript array insert transfers values into its receiver.
/// The receiver's element contract follows those values if the array reaches
/// a host boundary, including through an alias or a returned array.
fn standard_es_declaration(probe: &FuncBuilder, target: &CallTarget) -> bool {
    target
        .declaration
        .and_then(|decl| {
            probe
                .snapshot
                .declaration_sources
                .get(decl.source.0 as usize)
        })
        .is_some_and(|source| Library::of_path(source.path.as_str()) == Some(Library::Es))
}

fn standard_callable_delegate(probe: &FuncBuilder, at: NodeId) -> Option<NodeId> {
    let checked =
        nts_semantic_schema::value_transfers::standard_callable_wrapper(probe.snapshot, at)?;
    probe
        .through_call_or_apply(at)
        .filter(|&callee| callee == checked)
}

fn array_container_transfer(probe: &FuncBuilder, callee: NodeId) -> bool {
    probe.member_access(callee).is_some_and(|(receiver, name)| {
        matches!(name.as_str(), "push" | "unshift" | "splice" | "fill")
            && type_at(probe, receiver).is_some_and(|ty| {
                matches!(
                    &probe.snapshot.types[ty.0 as usize].kind,
                    TypeKind::Array(_) | TypeKind::Tuple(_),
                )
            })
    })
}

fn array_element(probe: &FuncBuilder, ty: TypeId) -> Option<TypeId> {
    if let TypeKind::Array(element) = probe.snapshot.types.get(ty.0 as usize)?.kind {
        Some(element)
    } else {
        None
    }
}

fn is_top(probe: &FuncBuilder, ty: TypeId) -> bool {
    matches!(
        &probe.snapshot.types[ty.0 as usize].kind,
        TypeKind::Any | TypeKind::Unknown | TypeKind::NonPrimitive
    )
}

fn scalar(kind: &TypeKind) -> bool {
    matches!(
        kind,
        TypeKind::Never
            | TypeKind::Void
            | TypeKind::Undefined
            | TypeKind::Null
            | TypeKind::Boolean
            | TypeKind::Number
            | TypeKind::BigInt
            | TypeKind::String
            | TypeKind::Symbol
            | TypeKind::UniqueSymbol
            | TypeKind::Literal(_)
            | TypeKind::TemplateLiteral { .. }
    )
}

fn has_block(probe: &FuncBuilder, at: NodeId) -> bool {
    probe
        .node(at)
        .children
        .last()
        .is_some_and(|&child| probe.kind_of(child) == Some(syntax::BLOCK))
}

impl<'a> Effects<'a> {
    fn summary(&self, probe: &FuncBuilder) -> &'a Summary {
        self.shared.module.host_reach.get_or_init(|| {
            let program = self
                .shared
                .builder(probe.snapshot, probe.foreign, Copy::default());
            Summary::collect(&program, self)
        })
    }

    pub(super) fn native_host_call(&mut self, probe: &FuncBuilder, site: Location) -> EffectResult {
        let call = self.summary(probe).calls.get(&site).ok_or_else(|| {
            Fallback::new(site, "native host call has no checked source operands")
        })?;
        self.host_call(probe, call)
    }

    /// Resolve a source function value whose ABI erased its closure identity.
    /// Reaching an erased or noncallable supplier leaves the dispatch open.
    pub(super) fn typed_closure_call(
        &mut self,
        probe: &FuncBuilder,
        location: Location,
    ) -> EffectResult {
        let summary = self.summary(probe);
        let site = summary
            .calls
            .get(&location)
            .map(|call| call.site)
            .ok_or_else(|| {
                Fallback::new(
                    location,
                    "unresolved non-host dispatch has no checked callee",
                )
            })?;
        for callable in summary.checked_dispatch(probe, site, &mut FxHashSet::default())? {
            if self.host_bodies.insert(callable) {
                self.invoke_callable(probe, callable)?;
            }
        }
        Ok(())
    }

    pub(super) fn host_call(&mut self, probe: &FuncBuilder, call: &Call) -> EffectResult {
        let summary = self.summary(probe);
        let arguments =
            summary.resolve(probe, call.arguments.iter().map(|&at| Seed::at(probe, at)))?;
        let escaped = summary.escaped.as_ref().map_err(Clone::clone)?;
        let include_escaped = !self.escaped_host_bodies;
        let include_widened = !self.widened_host_bodies && (arguments.top || escaped.top);
        let location = probe.location(call.site);
        self.escaped_host_bodies |= include_escaped;
        self.widened_host_bodies |= include_widened;
        self.visit_host_callables(probe, location, &arguments.callables)?;
        if include_escaped {
            self.include_boundary(probe, location, escaped, true)?;
        }
        if include_widened {
            self.include_boundary(
                probe,
                location,
                summary.widened.as_ref().map_err(Clone::clone)?,
                false,
            )?;
        }
        Ok(())
    }

    fn include_boundary(
        &mut self,
        probe: &FuncBuilder,
        location: Location,
        boundary: &Boundary,
        escaped: bool,
    ) -> EffectResult {
        if self.replaying_host_summary {
            return self.visit_host_callables(probe, location, &boundary.callables);
        }
        let writes = boundary
            .writes
            .get_or_init(|| {
                // Close a boundary under calls using a dedicated walk. A host
                // invocation in one of these bodies can reach both boundaries.
                // That walk follows them in place and never re-enters this cache.
                let mut effects = Self::new(self.shared, self.lowered);
                effects.replaying_host_summary = true;
                effects.escaped_host_bodies = escaped;
                effects.widened_host_bodies = !escaped;
                effects.visit_host_callables(probe, location, &boundary.callables)?;
                Ok(effects.host_writes)
            })
            .as_ref()
            .map_err(Clone::clone)?;
        for (&global, witness) in writes {
            self.written.insert(global);
            self.host_writes.entry(global).or_insert(HostWrite {
                call: location,
                ..*witness
            });
        }
        Ok(())
    }

    fn visit_host_callables(
        &mut self,
        probe: &FuncBuilder,
        location: Location,
        callables: &[Callable],
    ) -> EffectResult {
        for &callable in callables {
            if self.host_bodies.insert(callable) {
                let context = self
                    .host_context
                    .replace((location, probe.location(callable.declaration(probe))));
                let result = self.invoke_callable(probe, callable);
                self.host_context = context;
                result.map_err(|why| {
                    Fallback::new(why.site, format!("host-reachable callable: {}", why.rule))
                })?;
            }
        }
        Ok(())
    }

    fn invoke_callable(&mut self, probe: &FuncBuilder, callable: Callable) -> EffectResult {
        let body = match callable {
            Callable::Closure(callback) => {
                return self.closure(
                    probe,
                    callback,
                    false,
                    probe.location(callable.declaration(probe)),
                );
            }
            Callable::Function(declaration) => AuthoredBody::Function(declaration),
            Callable::Member {
                owner,
                member,
                instance,
            } => AuthoredBody::Member {
                owner,
                member,
                instance: Some(instance),
            },
        };
        self.refused_body(
            probe,
            &RefusedBody {
                body,
                copy: Copy::default(),
                retyped_symbols: std::collections::BTreeMap::default(),
                member_retyped: FxHashSet::default(),
            },
        )
    }
}

impl FuncBuilder<'_> {
    /// The checked global object is supplied by the host. Executable lowering
    /// retains its refusal for a read for which it has no runtime binding.
    pub(in crate::hir::lower) fn probe_host_global_read(
        &mut self,
        at: NodeId,
        receiver: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !self.probing_cut_writes()
            || self.builtin_binding_at(self.through_assertions(receiver))
                != Some(BuiltinBinding::GlobalThis)
        {
            return None;
        }
        Some((|| {
            self.evaluate_selected_member_key(at)?;
            Ok(self.opaque_host_call(at, &[]))
        })())
    }

    /// The direct-call resolver has selected a native declaration. Failure to
    /// represent its ABI need not stop the replay of its argument expressions
    /// or the statements that follow it.
    pub(in crate::hir::lower) fn probe_host_call_without_abi(
        &mut self,
        at: NodeId,
        declaration: Option<NodeId>,
        arguments: &[NodeId],
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !self.probing_cut_writes()
            || declaration
                .is_none_or(|decl| self.node(decl).flags & syntax::NODE_FLAGS_AMBIENT == 0)
        {
            return None;
        }
        Some((|| {
            for &argument in arguments {
                self.lower_for_its_effects(argument)?;
            }
            let result = self.opaque_host_call(at, arguments);
            if self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&self.origin(at));
            }
            Ok(result)
        })())
    }

    fn opaque_host_call(&mut self, at: NodeId, arguments: &[NodeId]) -> ValueId {
        let ty = self.type_of(at).unwrap_or(HirType::Erased);
        let value = self.unknown_cut_value(at, ty);
        self.probed_cut_effects.insert(
            value,
            vec![CutEffect::Host(Call {
                site: at,
                arguments: arguments.to_vec(),
            })],
        );
        value
    }
}
