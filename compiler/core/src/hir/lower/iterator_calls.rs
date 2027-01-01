//! The ordinary methods called implicitly by an iterable walk, and by `+`
//! converting an object to a primitive. Source call analysis and lowering
//! share these identities; a loop or an operator has no call expression from
//! which either could recover them later.

use nts_semantic_schema::{NodeId, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};
use std::rc::Rc;

use super::{
    Callee, Diagnostic, FuncBuilder, HirType, ManagedType, OpKind, Origin, RAISING_SUFFIX, Reached,
    Terminator, ValueId, abstract_generator_kind, declaration_initializer, for_each_parts,
    members_filling, syntax,
};

#[derive(Clone)]
pub(super) struct Target {
    pub declaration: NodeId,
    pub symbol: u32,
}

#[derive(Clone)]
pub(super) struct Method {
    pub receiver: TypeId,
    pub key: super::MemberKey,
    pub targets: Vec<Target>,
}

impl Method {
    pub(super) fn resolve(
        probe: &FuncBuilder<'_>,
        receiver: TypeId,
        key: &super::MemberKey,
    ) -> Option<Self> {
        let owner = probe.hierarchy.declaring(receiver, key)?;
        let mut declarations = if probe.hierarchy.overridden(receiver, key) {
            members_filling(probe.snapshot, probe, probe.hierarchy, owner, key)
        } else {
            // A library's interface, `Iterator<number>`, records no declaration
            // of its own. The bodies a program gives it are its literals'.
            probe
                .member_declaration(owner, &key.key)
                .map(|declaration| probe.implementation_of(declaration))
                .into_iter()
                .collect()
        };
        for literal in probe
            .hierarchy
            .literal_methods
            .owners()
            .filter(|owner| probe.hierarchy.descends_from(*owner, receiver))
        {
            declarations.extend(
                probe
                    .hierarchy
                    .literal_methods
                    .method_declarations(probe, literal, key),
            );
        }
        if declarations.is_empty() {
            return None;
        }
        let mut targets: Vec<_> = declarations
            .into_iter()
            .filter_map(|declaration| {
                let symbol = probe
                    .name_node(declaration)
                    .and_then(|name| probe.node(name).symbol)
                    .map(|symbol| symbol.0)
                    .or_else(|| {
                        probe
                            .snapshot
                            .symbols
                            .iter()
                            .position(|record| record.declarations.contains(&declaration))
                            .and_then(|at| u32::try_from(at).ok())
                    })?;
                Some(Target {
                    declaration,
                    symbol,
                })
            })
            .collect();
        targets.sort_by_key(|target| target.declaration);
        targets.dedup_by_key(|target| target.declaration);
        Some(Self {
            receiver,
            key: key.to_owned(),
            targets,
        })
    }

    pub(super) fn can_raise(&self, throwing: &FxHashSet<u32>) -> bool {
        self.targets
            .iter()
            .any(|target| throwing.contains(&target.symbol))
    }
}

struct Site {
    methods: Vec<Rc<Method>>,
    /// Whether the site also calls a method no body was found for, which may
    /// throw as any other may.
    unknown: bool,
    steps: usize,
    close: Option<Rc<super::iterator_close::Selection>>,
    normal_close: bool,
}

#[derive(Default)]
struct GeneratorFamily {
    named: Vec<Target>,
    /// The `function*` expressions that make one: closures, which no symbol
    /// names. Their raising bodies are built with every other closure's.
    anonymous: Vec<NodeId>,
    /// Whether another body no symbol names makes one, a member under a
    /// computed key.
    has_untracked_body: bool,
}

#[derive(Default)]
pub(super) struct Plan {
    sites: FxHashMap<NodeId, Site>,
    generator_families: FxHashMap<TypeId, GeneratorFamily>,
    generator_steps: FxHashMap<NodeId, TypeId>,
    generator_requests: FxHashMap<NodeId, (TypeId, Option<NodeId>)>,
    generator_throws: FxHashSet<NodeId>,
    injected_families: FxHashSet<TypeId>,
    generator_close_guards: FxHashSet<NodeId>,
    /// Array patterns over a value of no known type, which step whichever
    /// generator arrives ([`super::pattern_stepping`]).
    arrivals: FxHashSet<NodeId>,
    methods: FxHashMap<(TypeId, super::MemberKey), Option<Rc<Method>>>,
    /// Written iterator result types consumed by `AsyncFromSyncIterator`.
    awaited_results: FxHashSet<TypeId>,
}

impl Plan {
    pub(super) fn new(probe: &FuncBuilder<'_>, generators: &FxHashMap<NodeId, usize>) -> Self {
        let mut plan = Self::default();
        plan.collect_generator_families(probe, generators);
        let mut closes = FxHashMap::default();
        for at in 0..probe.snapshot.nodes.len() {
            let Ok(at) = u32::try_from(at) else { break };
            let at = NodeId(at);
            if !plan.generator_families.is_empty()
                && plan.record_generator_step(probe, generators, at)
            {
                continue;
            }
            let conversions = plan.conversion_methods(probe, at);
            if !conversions.is_empty() {
                plan.sites.insert(
                    at,
                    Site {
                        steps: conversions.len(),
                        methods: conversions,
                        unknown: false,
                        close: None,
                        normal_close: false,
                    },
                );
                continue;
            }
            let Some(input) = input_of(probe, at) else {
                continue;
            };
            let (input, forced) = probe.sequence_source(input);
            if forced.is_some() {
                continue;
            }
            let Some(HirType::Managed(ManagedType::Object(receiver))) = probe.type_of(input) else {
                continue;
            };
            if abstract_generator_kind(probe.snapshot, receiver).is_some() {
                continue;
            }
            let Some(key) = probe
                .well_known_property_key(receiver, nts_semantic_schema::WellKnownSymbol::Iterator)
            else {
                continue;
            };
            let iterator =
                plan.resolve_method(probe, receiver, &super::MemberKey::method(key.clone()));
            let frame = probe
                .member_declaration(receiver, &key)
                .is_some_and(|declaration| generators.contains_key(&declaration));
            let mut site = Site {
                unknown: iterator.is_none(),
                steps: usize::from(iterator.is_some()),
                methods: iterator.into_iter().collect(),
                close: None,
                normal_close: false,
            };
            if let Some(HirType::Managed(ManagedType::Object(receiver))) =
                probe.member_returns(receiver, &key)
                && abstract_generator_kind(probe.snapshot, receiver).is_none()
            {
                let next = plan.resolve_method(probe, receiver, &super::MemberKey::named("next"));
                site.unknown |= next.is_none();
                site.methods.extend(next.iter().cloned());
                site.steps = site.methods.len();
                if !frame
                    && !super::iterator_close::guarded_regions(probe, at).is_empty()
                    && let Some(selection) = closes
                        .entry(receiver)
                        .or_insert_with(|| {
                            super::iterator_close::Selection::resolve(probe, receiver).map(Rc::new)
                        })
                        .clone()
                {
                    site.methods.extend(selection.methods());
                    site.normal_close = super::iterator_close::may_leave_without_throw(probe, at);
                    site.close = Some(selection);
                }
                if !frame && awaits_result(probe, at) {
                    plan.record_awaited_results(probe, receiver, next.as_deref(), &site);
                }
            }
            plan.sites.insert(at, site);
        }
        plan
    }

    fn collect_generator_families(
        &mut self,
        probe: &FuncBuilder<'_>,
        generators: &FxHashMap<NodeId, usize>,
    ) {
        for &declaration in generators.keys() {
            let Some(ty) = probe.declared_result_type(declaration) else {
                continue;
            };
            let ty = probe.generator_in_context(declaration, ty);
            if abstract_generator_kind(probe.snapshot, ty) != Some(super::GeneratorKind::Sync) {
                continue;
            }
            let family = self.generator_families.entry(ty).or_default();
            if probe.kind_of(declaration) == Some(syntax::FUNCTION_EXPRESSION) {
                family.anonymous.push(declaration);
            } else if let Some(symbol) = probe
                .name_node(declaration)
                .and_then(|name| probe.node(name).symbol)
                .map(|symbol| symbol.0)
            {
                family.named.push(Target {
                    declaration,
                    symbol,
                });
            } else {
                family.has_untracked_body = true;
            }
        }
        for family in self.generator_families.values_mut() {
            family.named.sort_by_key(|target| target.declaration);
        }
    }

    fn record_generator_step(
        &mut self,
        probe: &FuncBuilder<'_>,
        generators: &FxHashMap<NodeId, usize>,
        at: NodeId,
    ) -> bool {
        if super::pattern_stepping::steps_an_arrival(probe, at) {
            self.arrivals.insert(at);
            self.generator_close_guards.insert(at);
            return true;
        }
        let request = generator_request_receiver(probe, at);
        let Some(input) = request
            .map(|(receiver, _)| receiver)
            .or_else(|| input_of(probe, at))
        else {
            return false;
        };
        let (input, forced) = probe.sequence_source(input);
        let Some(HirType::Managed(ManagedType::Object(ty))) = probe.type_of(input) else {
            return false;
        };
        if forced.is_some() || !self.generator_families.contains_key(&ty) {
            return false;
        }
        let constructor = probe
            .snapshot
            .call_targets
            .get(&input)
            .and_then(|target| target.callee)
            .filter(|callee| generators.contains_key(callee));
        if let Some((_, injects)) = request {
            self.generator_requests.insert(at, (ty, constructor));
            if injects {
                self.generator_throws.insert(at);
                self.injected_families.insert(ty);
            }
            return true;
        }
        let Some(targets) = self.generator_targets(ty) else {
            return true;
        };
        let anonymous = &self.generator_families[&ty].anonymous;
        if targets
            .iter()
            .map(|target| target.declaration)
            .chain(anonymous.iter().copied())
            .any(|body| super::generator_iteration::generator_close_runs_code(probe.snapshot, body))
        {
            self.generator_close_guards.insert(at);
        }
        // A generator constructor written here already has a source call edge
        // to the precise body. A step through any other value uses its family.
        if probe
            .snapshot
            .call_targets
            .get(&input)
            .is_none_or(|target| {
                target.callee.is_none_or(|callee| {
                    !probe
                        .node(callee)
                        .modifiers
                        .contains(nts_semantic_schema::DeclarationModifiers::GENERATOR)
                })
            })
        {
            self.generator_steps.insert(at, ty);
        }
        true
    }

    pub(super) fn generator_close_guard(&self, at: NodeId) -> bool {
        self.generator_close_guards.contains(&at)
    }

    pub(super) fn generator_request(&self, at: NodeId) -> bool {
        self.generator_requests.contains_key(&at)
    }

    pub(super) fn generator_throw_request(&self, at: NodeId) -> bool {
        self.generator_throws.contains(&at)
    }

    pub(super) fn receives_generator_throw(&self, declared: TypeId) -> bool {
        self.injected_families.contains(&declared)
    }

    pub(super) fn injected_yield(&self, probe: &FuncBuilder<'_>, at: NodeId) -> bool {
        if self.injected_families.is_empty() || probe.kind_of(at) != Some(syntax::YIELD_EXPRESSION)
        {
            return false;
        }
        let mut child = at;
        while let Some(parent) = probe.node(child).parent {
            let kind = probe.kind_of(parent);
            if super::names_a_body(kind) {
                break;
            }
            if matches!(kind, Some(syntax::TRY_STATEMENT | syntax::FOR_OF_STATEMENT)) {
                return probe
                    .enclosing_callable(parent)
                    .and_then(|body| {
                        Some(probe.generator_in_context(body, probe.declared_result_type(body)?))
                    })
                    .is_some_and(|ty| self.receives_generator_throw(ty));
            }
            child = parent;
        }
        false
    }

    /// Delegation has its own throw protocol. Until a synchronous delegation
    /// can forward the request, refuse the newly supported caller of it.
    pub(super) fn throw_can_reach_delegation(
        &self,
        probe: &FuncBuilder<'_>,
        declared: TypeId,
    ) -> bool {
        self.generator_families
            .get(&declared)
            .is_some_and(|family| {
                family
                    .named
                    .iter()
                    .map(|target| target.declaration)
                    .chain(family.anonymous.iter().copied())
                    .any(|body| delegates(probe, body))
            })
    }

    /// An untracked body may raise, so its family cannot certify a raising dispatch.
    pub(super) fn generator_targets(&self, ty: TypeId) -> Option<&[Target]> {
        let family = self.generator_families.get(&ty)?;
        (!family.has_untracked_body).then_some(family.named.as_slice())
    }

    /// Whether a `function*` expression makes a generator of this type.
    pub(super) fn an_anonymous_generator_makes(&self, ty: TypeId) -> bool {
        self.generator_families
            .get(&ty)
            .is_some_and(|family| !family.anonymous.is_empty())
    }

    /// Whether the step at `at` may resume a `function*` expression's body.
    pub(super) fn steps_an_anonymous_generator(&self, at: NodeId) -> bool {
        if self.arrivals.contains(&at) {
            return self
                .generator_families
                .values()
                .any(|family| !family.anonymous.is_empty());
        }
        let family = match self.generator_requests.get(&at) {
            Some((_, Some(_))) => None,
            Some((ty, None)) => Some(ty),
            None => self.generator_steps.get(&at),
        };
        family.is_some_and(|ty| self.an_anonymous_generator_makes(*ty))
    }

    fn generator_targets_at(&self, at: NodeId) -> impl Iterator<Item = &Target> {
        let (targets, constructor) =
            if let Some(&(ty, constructor)) = self.generator_requests.get(&at) {
                let targets = if constructor.is_some() {
                    self.generator_families
                        .get(&ty)
                        .map(|family| family.named.as_slice())
                } else {
                    self.generator_targets(ty)
                };
                (targets, constructor)
            } else {
                (
                    self.generator_steps
                        .get(&at)
                        .and_then(|&ty| self.generator_targets(ty)),
                    None,
                )
            };
        targets
            .unwrap_or_default()
            .iter()
            .filter(move |target| constructor.is_none_or(|node| node == target.declaration))
            .chain(self.arriving_targets(at))
    }

    /// Every generator an array pattern at `at` may step, in type order.
    fn arriving_targets(&self, at: NodeId) -> impl Iterator<Item = &Target> {
        let mut families: Vec<TypeId> = if self.arrivals.contains(&at) {
            self.generator_families.keys().copied().collect()
        } else {
            Vec::new()
        };
        families.sort_unstable_by_key(|ty| ty.0);
        families
            .into_iter()
            .filter_map(|ty| self.generator_targets(ty))
            .flatten()
    }

    pub(super) fn awaits_result(&self, ty: TypeId) -> bool {
        self.awaited_results.contains(&ty)
    }

    fn record_awaited_results(
        &mut self,
        probe: &FuncBuilder<'_>,
        receiver: TypeId,
        next: Option<&Method>,
        site: &Site,
    ) {
        // A protocol lookup can be unresolved. Close methods can still be
        // recorded, but they do not supply the result of `next`.
        if let Some(next) = next {
            self.awaited_results
                .extend(probe.member_return_type(receiver, &next.key.key));
            self.awaited_results.extend(
                next.targets
                    .iter()
                    .filter_map(|target| probe.declared_result_type(target.declaration)),
            );
        }
        if let Some(close) = &site.close {
            self.awaited_results.extend(close.return_types(probe));
        }
    }

    /// The calls an operator converting its operands to primitives may make:
    /// `OrdinaryToPrimitive` (ECMA-262 7.1.1.1) asks an object's `valueOf`, then
    /// its `toString`, and where the operand's class declares either in the
    /// program that is an ordinary method call no call expression spells. Both
    /// are listed whichever answers first, which is what "may call" means;
    /// Both are implicit edges from the operation that may call them.
    fn conversion_methods(&mut self, probe: &FuncBuilder<'_>, at: NodeId) -> Vec<Rc<Method>> {
        let mut methods = Vec::new();
        for operand in super::primitive_conversion::conversion_inputs(probe, at) {
            let Some(HirType::Managed(ManagedType::Object(receiver))) = probe.type_of(operand)
            else {
                continue;
            };
            for key in ["valueOf", "toString"] {
                if let Some(method) =
                    self.resolve_method(probe, receiver, &super::MemberKey::named(key))
                    && !method.targets.is_empty()
                {
                    methods.push(method);
                }
            }
        }
        methods
    }

    fn resolve_method(
        &mut self,
        probe: &FuncBuilder<'_>,
        receiver: TypeId,
        key: &super::MemberKey,
    ) -> Option<Rc<Method>> {
        self.methods
            .entry((receiver, key.to_owned()))
            .or_insert_with(|| Method::resolve(probe, receiver, key).map(Rc::new))
            .clone()
    }

    pub(super) fn closes_at(&self, at: NodeId) -> Option<Rc<super::iterator_close::Selection>> {
        self.sites.get(&at).and_then(|site| site.close.clone())
    }

    pub(super) fn close_can_raise(&self, at: NodeId) -> bool {
        self.sites.get(&at).is_some_and(|site| site.normal_close)
    }

    pub(super) fn close_calls_value(&self, at: NodeId) -> bool {
        self.closes_at(at).is_some_and(|close| close.calls_value())
    }

    pub(super) fn at(&self, at: NodeId) -> &[Rc<Method>] {
        self.sites
            .get(&at)
            .map_or(&[], |site| site.methods.as_slice())
    }

    pub(super) fn potential_calls(&self, at: NodeId) -> impl Iterator<Item = Reached> + '_ {
        let count = self.sites.get(&at).map_or(0, |site| {
            if site.normal_close {
                site.methods.len()
            } else {
                site.steps
            }
        });
        self.at(at)
            .iter()
            .take(count)
            .flat_map(|method| &method.targets)
            .chain(self.generator_targets_at(at))
            .map(|target| Reached::Body(target.symbol))
            .chain(
                (self.sites.get(&at).is_some_and(|site| site.unknown)
                    || self.steps_an_anonymous_generator(at))
                .then_some(Reached::Elsewhere),
            )
    }

    pub(super) fn raising_callees(&self, at: NodeId, throwing: &FxHashSet<u32>) -> Vec<NodeId> {
        self.at(at)
            .iter()
            .flat_map(|method| &method.targets)
            .chain(self.generator_targets_at(at))
            .filter(|target| throwing.contains(&target.symbol))
            .map(|target| target.declaration)
            .collect()
    }
}

fn generator_request_receiver(probe: &FuncBuilder<'_>, at: NodeId) -> Option<(NodeId, bool)> {
    let (receiver, key) = probe.member_access_key(probe.call_site(at)?.callee)?;
    let injects = key.is_name("throw");
    (key.is_name("next") || key.is_name("return") || injects).then_some((receiver, injects))
}

fn delegates(probe: &FuncBuilder<'_>, body: NodeId) -> bool {
    let mut pending = probe.children(body);
    while let Some(at) = pending.pop() {
        let kind = probe.kind_of(at);
        if kind == Some(syntax::YIELD_EXPRESSION)
            && probe
                .children(at)
                .iter()
                .any(|child| probe.kind_of(*child) == Some(syntax::ASTERISK_TOKEN))
        {
            return true;
        }
        if !super::names_a_body(kind) {
            pending.extend(probe.children(at));
        }
    }
    false
}

fn awaits_result(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    if probe.kind_of(at) == Some(syntax::FOR_OF_STATEMENT) {
        return for_each_parts(probe, at).is_some_and(|(awaits, _)| awaits);
    }
    if probe.kind_of(at) != Some(syntax::YIELD_EXPRESSION) {
        return false;
    }
    let mut at = at;
    while let Some(parent) = probe.node(at).parent {
        if super::names_a_body(probe.kind_of(parent)) {
            return probe
                .node(parent)
                .modifiers
                .contains(nts_semantic_schema::DeclarationModifiers::ASYNC);
        }
        at = parent;
    }
    false
}

/// Only contexts that actually create a Walk. Ordinary mentions of an iterable
/// are not calls to its protocol. Generator-pattern admission is separate.
fn input_of(probe: &FuncBuilder<'_>, at: NodeId) -> Option<NodeId> {
    match probe.kind_of(at)? {
        syntax::FOR_OF_STATEMENT => for_each_parts(probe, at).map(|(_, [_, source, _])| source),
        syntax::VARIABLE_DECLARATION => {
            let name = probe
                .children(at)
                .into_iter()
                .find(|child| probe.kind_of(*child) == Some(syntax::ARRAY_BINDING_PATTERN))?;
            if !bare_rest(probe, name) {
                return None;
            }
            declaration_initializer(&probe.children(at), name, |node| probe.kind_of(node))
        }
        syntax::PARAMETER => {
            let name = probe
                .children(at)
                .into_iter()
                .find(|child| probe.kind_of(*child) == Some(syntax::ARRAY_BINDING_PATTERN))?;
            bare_rest(probe, name).then_some(at)
        }
        syntax::YIELD_EXPRESSION => {
            let children = probe.children(at);
            children
                .iter()
                .any(|child| probe.kind_of(*child) == Some(syntax::ASTERISK_TOKEN))
                .then(|| {
                    children
                        .iter()
                        .copied()
                        .find(|child| probe.kind_of(*child) != Some(syntax::ASTERISK_TOKEN))
                })?
        }
        // `new Set(items)` and `new Map(entries)` walk what they are given.
        syntax::NEW_EXPRESSION
            if probe
                .invocation(at)
                .and_then(|site| probe.builtin_global_reference(site.callee))
                .is_some_and(|global| matches!(global.name.as_str(), "Set" | "Map")) =>
        {
            match probe.arguments_of(at).as_slice() {
                [contents] => Some(*contents),
                _ => None,
            }
        }
        _ if probe.call_site(at).is_some() => {
            let callee = probe.call_site(at)?.callee;
            if probe.kind_of(callee) != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
                return None;
            }
            let parts = probe.children(callee);
            let [object, member] = parts.as_slice() else {
                return None;
            };
            if probe
                .builtin_global_reference(*object)
                .is_none_or(|global| global.name != "Array")
                || probe
                    .node(*member)
                    .text
                    .as_ref()
                    .and_then(|text| text.as_utf8())
                    != Some("from")
            {
                return None;
            }
            let arguments = probe.arguments_of(at);
            matches!(arguments.len(), 1 | 2).then(|| arguments[0])
        }
        _ => None,
    }
}

fn bare_rest(probe: &FuncBuilder<'_>, pattern: NodeId) -> bool {
    if probe.kind_of(pattern) != Some(syntax::ARRAY_BINDING_PATTERN) {
        return false;
    }
    let elements = probe.children(pattern);
    let [element] = elements.as_slice() else {
        return false;
    };
    probe.kind_of(*element) == Some(syntax::BINDING_ELEMENT)
        && probe
            .children(*element)
            .iter()
            .any(|at| probe.kind_of(*at) == Some(syntax::DOT_DOT_DOT_TOKEN))
}

impl FuncBuilder<'_> {
    /// A protocol step supplies zero source arguments. An authored rest
    /// parameter still occupies one machine argument, a fresh empty array.
    pub(super) fn implicit_next_rest(
        &self,
        at: NodeId,
        receiver: TypeId,
        key: &super::MemberKey,
    ) -> Result<Option<HirType>, Diagnostic> {
        let Some(method) = self
            .iterators
            .methods
            .get(&(receiver, key.clone()))
            .cloned()
            .flatten()
            .or_else(|| Method::resolve(self, receiver, key).map(Rc::new))
        else {
            return Ok(None);
        };
        let params: Vec<_> = method
            .targets
            .iter()
            .map(|target| self.parameters_declared_by(target.declaration))
            .collect();
        if !params.iter().flatten().any(|(_, _, rest)| *rest) {
            return Ok(None);
        }
        let rest = |params: &[(Option<TypeId>, bool, bool)]| match params {
            [(Some(ty), _, true)] => self.packed_rest_array(*ty),
            _ => None,
        };
        let first = params.first().and_then(|params| rest(params));
        if let Some(first) = first
            && params
                .iter()
                .all(|params| rest(params).as_ref() == Some(&first))
        {
            return Ok(Some(first));
        }
        Err(self.unsupported(
            at,
            "a walk whose next() implementations disagree about the packed rest parameter",
        ))
    }

    pub(super) fn potential_implicit_calls(
        &self,
        at: NodeId,
    ) -> impl Iterator<Item = Reached> + '_ {
        self.printers
            .potential_calls(at)
            .chain(self.value_of.potential_calls(at))
            .chain(self.iterators.potential_calls(at))
    }

    pub(super) fn implicit_iterator_callees(&self, at: NodeId) -> Vec<NodeId> {
        self.iterators.raising_callees(at, self.throwing)
    }

    pub(super) fn implicit_method(
        &mut self,
        at: NodeId,
        receiver: TypeId,
        key: &super::MemberKey,
    ) -> Result<(Callee, bool), Diagnostic> {
        let method = self
            .iterators
            .methods
            .get(&(receiver, key.to_owned()))
            .cloned()
            .flatten()
            .or_else(|| Method::resolve(self, receiver, key).map(Rc::new));
        let member = &key.key;
        let caught = self.raises || !self.exits.is_empty();
        // No body found is not a body that cannot throw.
        if caught
            && method
                .as_ref()
                .is_none_or(|method| method.targets.is_empty())
        {
            return Err(self.unsupported(
                at,
                &format!(
                    "a `{member}` called for a walk or a conversion inside a `try`, whose body \
                     is not known, so neither is whether it throws"
                ),
            ));
        }
        let raises = caught
            && method
                .as_ref()
                .is_some_and(|method| method.can_raise(self.throwing));
        if raises
            && let Some(method) = &method
            && method.targets.iter().any(|target| {
                self.throwing.contains(&target.symbol)
                    && !self.raising.contains(&target.declaration)
            })
        {
            return Err(self.unsupported(
                at,
                &format!("an implicit iterator `{member}` call whose raising entry is unavailable"),
            ));
        }
        let suffix = if raises { RAISING_SUFFIX } else { "" };
        Ok((self.method_callee(at, receiver, key, suffix)?, raises))
    }

    /// Whether `callee`, which calls `key` through `receiver`, reaches no body:
    /// no class and no literal of the program has one for it. `receiver` is an
    /// interface then, the library's own included, which nothing implements.
    pub(super) fn is_unimplemented(
        &self,
        receiver: TypeId,
        key: &super::MemberKey,
        callee: &Callee,
    ) -> bool {
        (matches!(callee, Callee::Direct(_)) || self.hierarchy.faces.contains(&receiver))
            && Method::resolve(self, receiver, key).is_none_or(|method| {
                !method
                    .targets
                    .iter()
                    .any(|target| self.has_a_body(target.declaration))
            })
    }

    /// Poll before any result is consumed, then use the language's own throw
    /// boundary so enclosing finally/iterator actions run in lexical order.
    pub(super) fn implicit_raise_test(
        &mut self,
        at: NodeId,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        self.implicit_descriptor_raise_test(at, origin, None)
    }

    pub(super) fn implicit_descriptor_raise_test(
        &mut self,
        at: NodeId,
        origin: &Origin,
        entries: Option<std::sync::Arc<[String]>>,
    ) -> Result<(), Diagnostic> {
        self.implicit_callback_raise_test(at, origin, entries, None)
    }

    pub(super) fn implicit_print_raise_test(
        &mut self,
        at: NodeId,
        origin: &Origin,
        entries: Option<std::sync::Arc<[String]>>,
        formatter: ValueId,
    ) -> Result<(), Diagnostic> {
        self.implicit_callback_raise_test(at, origin, entries, Some(formatter))
    }

    fn implicit_callback_raise_test(
        &mut self,
        at: NodeId,
        origin: &Origin,
        entries: Option<std::sync::Arc<[String]>>,
        formatter: Option<ValueId>,
    ) -> Result<(), Diagnostic> {
        if formatter.is_none() && entries.as_ref().is_some_and(|entries| entries.is_empty()) {
            return Ok(());
        }
        let flag_type = HirType::Int {
            bits: 32,
            signed: true,
        };
        let flag = self.runtime_call("nts_raising", Vec::new(), flag_type.clone(), origin.clone());
        let zero = self.push(OpKind::ConstInt(0), flag_type, origin.clone());
        let raised = self.push(
            OpKind::Binary {
                op: super::BinOp::Ne,
                lhs: flag,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let took = self.new_block();
        let carry_on = self.new_block();
        self.terminate(Terminator::Branch {
            cond: raised,
            then_target: took,
            then_args: Vec::new(),
            else_target: carry_on,
            else_args: Vec::new(),
        });
        self.switch_to(took);
        let taken = self.runtime_call(
            "nts_raise_take",
            Vec::new(),
            HirType::Erased,
            origin.clone(),
        );
        let mut conversion_errors = Vec::new();
        self.lower_arm(|this| {
            let thrown = if formatter.is_some() {
                this.expand_print_failure(at, taken, origin, &mut conversion_errors)?
            } else {
                taken
            };
            this.throw_erased(at, thrown)
        })?;
        if let Some(entries) = entries {
            self.arrivals
                .pending_printer_checks
                .push(super::printed::Check {
                    function: String::new(),
                    flag,
                    taken,
                    entries,
                    formatter,
                    conversion_errors,
                    array_elements_may_throw: false,
                });
        }
        self.switch_to(carry_on);
        Ok(())
    }

    fn expand_print_failure(
        &mut self,
        at: NodeId,
        thrown: ValueId,
        origin: &Origin,
        tests: &mut Vec<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        // Materialize the payload before unwinding so the ordinary throw and
        // both TypeErrors run finally with the same incoming bindings.
        let tag = self.primitive_tag(at, thrown);
        let unwind = self.new_block();
        let payload = self.push_block_param(unwind, HirType::Erased, origin.clone());
        for (marker, message) in [
            (
                crate::hir::tags::OBJECT_PRIMITIVE_ERROR,
                "Cannot convert object to primitive value",
            ),
            (
                crate::hir::tags::SYMBOL_TEXT_ERROR,
                "Cannot convert a Symbol value to a string",
            ),
        ] {
            let failed = self.compare_tag(tag, super::BinOp::Eq, marker, origin);
            tests.push(failed);
            let report = self.new_block();
            let next = self.new_block();
            self.branch_empty(failed, report, next);
            self.switch_to(report);
            let message = self.push(
                OpKind::ConstString(message.into()),
                HirType::Managed(ManagedType::String),
                origin.clone(),
            );
            let error = self.provided_error(at, "TypeError", message)?;
            self.primitive_jump(at, unwind, error)?;
            self.switch_to(next);
        }
        self.primitive_jump(at, unwind, thrown)?;
        self.switch_to(unwind);
        Ok(payload)
    }
}
