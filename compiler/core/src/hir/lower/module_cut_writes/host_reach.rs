//! Authored code reachable across opaque host edges during module evaluation.

use nts_diagnostics::Location;
use nts_semantic_schema::{
    BuiltinBinding, CallTarget, Library, MemberKind, PropertyRecord, SymbolId, TypeKind,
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
    types: FxHashSet<TypeId>,
    callables: Vec<Callable>,
    seen: FxHashSet<Callable>,
    top: bool,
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
}

/// Source transfers, and the roots of the two flow-insensitive host sets.
/// Type transfers run backwards from a receiving type to its value suppliers.
/// Top transfers are collected separately so that reaching an erased slot
/// does not make every other erased slot an alias of it in this graph.
#[derive(Debug)]
pub(in crate::hir::lower) struct Summary {
    calls: FxHashMap<Location, Call>,
    closures: FxHashMap<TypeId, Vec<Callable>>,
    escaped: Result<Boundary, Fallback>,
    widened: Result<Boundary, Fallback>,
}

impl Summary {
    fn collect(probe: &FuncBuilder, effects: &Effects) -> Self {
        let mut summary = Self {
            calls: FxHashMap::default(),
            closures: FxHashMap::default(),
            escaped: Ok(Boundary::default()),
            widened: Ok(Boundary::default()),
        };
        for (index, info) in effects.shared.closures.iter().enumerate() {
            if (info.source.has_authored_captures()
                || info.source.wraps()
                || info.source == super::ClosureSource::Bound)
                && let Some(ty) = callable_type(probe, info.node)
            {
                summary
                    .closures
                    .entry(ty)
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
                    if let Some(ty) = callable_type(probe, at) {
                        summary
                            .closures
                            .entry(ty)
                            .or_default()
                            .push(Callable::Function(at));
                    }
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
        let transfers = probe.hierarchy.access_families.transfers();
        let widening = transfers
            .into
            .iter()
            .filter(|(target, _)| is_top(probe, **target))
            .flat_map(|(_, sources)| sources)
            .filter(|source| source.ty.is_none_or(|ty| !is_top(probe, ty)))
            .map(|source| Seed {
                at: source.site,
                ty: source.ty,
            });
        let thrown = transfers.thrown.iter().map(|(&ty, &at)| Seed { at, ty });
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
                || (!site.construct
                    && member.is_some_and(|member| {
                        probe.table_call_does_not_publish(member.receiver, member.key, &arguments)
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
        let ty = callable_type(probe, at)?;
        self.closures
            .get(&ty)?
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
        for seed in seeds {
            self.follow(probe, seed, Surface::Value, &mut reach)?;
        }
        Ok(reach)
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
    ) -> EffectResult {
        let Some(ty) = seed.ty else {
            return Err(Fallback::new(
                probe.location(seed.at),
                "host reach cannot resolve the transferred value's type",
            ));
        };
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            if !reach.types.insert(ty) {
                continue;
            }
            let record = &probe.snapshot.types[ty.0 as usize];
            // A checked scalar carries no authored callable. Following its
            // suppliers after narrowing would connect a data field to every
            // unrelated object ever widened to the same erased contract.
            if scalar(&record.kind) {
                continue;
            }
            if is_top(probe, ty) {
                reach.top = true;
                continue;
            }
            let sources = probe.hierarchy.access_families.transfers().into.get(&ty);
            if let Some(sources) = sources {
                pending.extend(sources.iter().filter_map(|source| source.ty));
            }
            if let Some(callables) = self.closures.get(&ty) {
                for &callable in callables {
                    reach.insert(callable);
                }
            }
            if surface == Surface::Invocation {
                match &record.kind {
                    TypeKind::Function(_) => continue,
                    TypeKind::Union(arms) | TypeKind::Intersection(arms) => {
                        pending.extend(arms.iter().copied());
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
                pending.extend(payloads.iter().copied());
                pending.extend(probe.hierarchy.access_families.reaching(ty));
                continue;
            }
            match &record.kind {
                TypeKind::Object { properties } => {
                    Self::members(probe, ty, properties, &mut pending, reach);
                }
                TypeKind::Function(signature) => {
                    pending.push(probe.snapshot.signatures[signature.0 as usize].return_type);
                }
                TypeKind::Array(element) => pending.push(*element),
                TypeKind::Tuple(tuple) => pending.extend(tuple.elements.iter().copied()),
                TypeKind::Union(arms) | TypeKind::Intersection(arms) => {
                    pending.extend(arms.iter().copied());
                }
                TypeKind::TypeParameter {
                    constraint: Some(bound),
                    ..
                } => pending.push(*bound),
                TypeKind::Conditional {
                    true_type: Some(yes),
                    false_type: Some(no),
                    ..
                } => {
                    pending.extend([*yes, *no]);
                }
                TypeKind::Structured => {
                    pending.extend(
                        probe
                            .snapshot
                            .type_arguments
                            .get(&ty)
                            .into_iter()
                            .flatten()
                            .copied(),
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
                        .is_none_or(|sources| sources.iter().all(|source| source.ty.is_none()))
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

    fn members(
        probe: &FuncBuilder,
        ty: TypeId,
        properties: &[PropertyRecord],
        pending: &mut Vec<TypeId>,
        reach: &mut Reach,
    ) {
        pending.extend(probe.hierarchy.access_families.reaching(ty));
        pending.extend(
            probe
                .snapshot
                .base_types
                .get(&ty)
                .into_iter()
                .flatten()
                .copied(),
        );
        pending.extend(
            probe
                .snapshot
                .index_signatures
                .get(&ty)
                .into_iter()
                .flatten()
                .map(|index| index.value),
        );
        for property in properties {
            pending.push(property.ty);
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
    ty: Option<TypeId>,
}

impl Seed {
    fn at(probe: &FuncBuilder, at: NodeId) -> Self {
        if probe.kind_of(at) == Some(syntax::SPREAD_ELEMENT)
            && let Some(&operand) = probe.children(at).first()
        {
            return Self {
                at,
                ty: type_at(probe, operand).map(|ty| array_element(probe, ty).unwrap_or(ty)),
            };
        }
        Self {
            at,
            ty: type_at(probe, at).or_else(|| type_at(probe, probe.through_assertions(at))),
        }
    }
}

fn type_at(probe: &FuncBuilder, node: NodeId) -> Option<TypeId> {
    probe.snapshot.node_types.get(&node).copied()
}

fn callable_type(probe: &FuncBuilder, node: NodeId) -> Option<TypeId> {
    type_at(probe, node).or_else(|| type_at(probe, probe.name_node(node)?))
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
            .and_then(|call| probe.invocation(call.site))
            .ok_or_else(|| {
                Fallback::new(
                    location,
                    "unresolved non-host dispatch has no checked callee",
                )
            })?;
        let mut reach = Reach::default();
        summary.follow(
            probe,
            Seed::at(probe, site.callee),
            Surface::Invocation,
            &mut reach,
        )?;
        if reach.top || reach.callables.is_empty() {
            return Err(Fallback::new(
                location,
                "unresolved non-host callable identity",
            ));
        }
        for callable in reach.callables {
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
