//! The ordinary methods called implicitly by an iterable walk, and by `+`
//! converting an object to a primitive. Source call analysis and lowering
//! share these identities; a loop or an operator has no call expression from
//! which either could recover them later.

use nts_semantic_schema::{NodeId, TypeId, TypeKind};
use rustc_hash::{FxHashMap, FxHashSet};
use std::cell::OnceCell;
use std::rc::Rc;

use super::{
    Callee, Diagnostic, FuncBuilder, HirType, ManagedType, OpKind, Origin, RAISING_SUFFIX, Reached,
    Terminator, ValueId, abstract_generator_kind, declaration_initializer, for_each_parts,
    members_filling, pattern_stepping::Arrival, syntax,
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

/// How a walk calls a member of the iterator protocol on an object:
/// `[Symbol.iterator]` or `next`.
#[derive(Clone)]
pub(super) enum Entry {
    /// A method, and whether this is its raising entry.
    Method(Callee, bool),
    /// A function the object holds in a field.
    Held(Held),
}

#[derive(Clone)]
pub(super) struct Held {
    field: u32,
    pub ty: HirType,
    /// Whether the slot may hold no function yet: JavaScript's `it[Symbol.iterator] =
    /// f` gives the object one when it runs.
    optional: bool,
}

/// Whether an object of type `receiver` holds its member `key` in a field, as
/// `{ next: f }` does and an object literal's method that captures. A value of
/// an interface may be an object of another layout, which holds it elsewhere.
fn holds_the_member(probe: &FuncBuilder<'_>, receiver: TypeId, key: &super::MemberKey) -> bool {
    (!probe.hierarchy.faces.contains(&receiver) || probe.hierarchy.stands_alone(receiver))
        && super::member_layouts::literal_member_is_storage(
            probe.snapshot,
            probe.hierarchy,
            receiver,
            &key.key,
        )
}

/// What calling `key` on a `receiver` answers, as the checker's type: what the
/// function the call names was built to answer.
///
/// That is the member's declared type where the declaration is what the function
/// was built from, a class's or an interface's of the program. Elsewhere the
/// body's own type says it ([`answers_as_written`]): `next() { return { value: 1,
/// done: false } }` written for an `Iterator<number>` answers a record laid out
/// `{ value, done }`, not the `IteratorResult<number>` that lists them the other
/// way round.
pub(super) fn answer_of(
    probe: &FuncBuilder<'_>,
    receiver: TypeId,
    key: &super::MemberKey,
    method: Option<&Method>,
) -> Option<TypeId> {
    method
        .and_then(|method| match written_answers(probe, method).as_slice() {
            [only] if answers_as_written(probe, receiver, key, method, *only) => Some(*only),
            _ => None,
        })
        .or_else(|| probe.member_return_type(receiver, &key.key))
}

/// The types the bodies of `method` answer, each once.
fn written_answers(probe: &FuncBuilder<'_>, method: &Method) -> Vec<TypeId> {
    let mut written: Vec<_> = method
        .targets
        .iter()
        .filter(|target| probe.has_a_body(target.declaration))
        .filter_map(|target| probe.declared_result_type(target.declaration))
        .collect();
    written.sort_unstable();
    written.dedup();
    written
}

/// Whether a call of `key` on a `receiver` answers `written`, the type of every
/// body it can reach, whatever the member's declaration says.
///
/// - A record no name declares is the body's alone. In a class too: the record
///   the class's type gives the method is a copy no body is built for.
/// - A library's interface has no declaration to build a function from, so the
///   one its call names is built from a body ([`declared_by_a_body`]).
fn answers_as_written(
    probe: &FuncBuilder<'_>,
    receiver: TypeId,
    key: &super::MemberKey,
    method: &Method,
    written: TypeId,
) -> bool {
    if crate::hir::instantiate::mentions_a_parameter(probe.snapshot, written) {
        return false;
    }
    let is_a_record = |ty| crate::hir::instantiate::is_an_anonymous_record(probe.snapshot, ty);
    let records = match probe
        .snapshot
        .types
        .get(written.0 as usize)
        .map(|ty| &ty.kind)
    {
        Some(TypeKind::Union(members)) => members.iter().any(|member| is_a_record(*member)),
        _ => is_a_record(written),
    };
    records || declared_by_a_body(probe, receiver, key, method)
}

/// Whether the function a call of `key` on a `receiver` names is one of the
/// bodies, or a declaration made from one: a literal's method, and a member of an
/// interface that states no contract, as `Iterator<number>`'s `next` does.
fn declared_by_a_body(
    probe: &FuncBuilder<'_>,
    receiver: TypeId,
    key: &super::MemberKey,
    method: &Method,
) -> bool {
    if !probe.hierarchy.faces.contains(&receiver) {
        return false;
    }
    let literal = probe
        .hierarchy
        .literal_methods
        .method_declarations(probe, receiver, key);
    method
        .targets
        .iter()
        .all(|target| literal.contains(&target.declaration))
        || super::interfaces::property(probe.snapshot, receiver, &key.key)
            .is_none_or(|member| super::interfaces::contract(probe, member).is_none())
}

/// The implicit calls of one node.
#[derive(Default)]
struct Site {
    /// What a walk or a conversion calls on its way: `[Symbol.iterator]`,
    /// `next`, `valueOf`.
    steps: Vec<Rc<Method>>,
    /// What closing a walk's iterator calls.
    closing: Vec<Rc<Method>>,
    /// Whether the site also calls a method no body was found for, which may
    /// throw as any other may.
    unknown: bool,
    /// Whether a step calls a function an object holds in a field, which may be
    /// any.
    held: bool,
    /// Each iterator type the site steps, with how it is closed where a close
    /// calls anything. A walk steps one; an array pattern over a value of
    /// unknown type steps whichever arrives.
    iterators: Vec<(TypeId, Option<Rc<super::iterator_close::Selection>>)>,
    /// Whether a close can replace a completion that is not a throw, so that
    /// what the close raises is seen.
    normal_close: bool,
}

impl Site {
    /// Add what `other`, one more source of the same node, calls.
    fn join(&mut self, other: Self) {
        self.steps.extend(other.steps);
        self.closing.extend(other.closing);
        self.unknown |= other.unknown;
        self.held |= other.held;
        for (receiver, close) in other.iterators {
            if !self.iterators.iter().any(|(known, _)| *known == receiver) {
                self.iterators.push((receiver, close));
            }
        }
        self.normal_close |= other.normal_close;
    }
}

/// How the iterator of a site is closed, found once for each iterator type.
type Closes = FxHashMap<TypeId, Option<Rc<super::iterator_close::Selection>>>;

#[derive(Default)]
struct GeneratorFamily {
    /// An abstract Generator type always carries a frame. Iterator types may
    /// also carry objects with their own iterator protocol.
    frame_only: bool,
    named: Vec<Target>,
    /// The `function*` expressions that make one: closures, which no symbol
    /// names. Their raising bodies are built with every other closure's.
    anonymous: Vec<NodeId>,
    /// Whether another body no symbol names makes one, a member under a
    /// computed key.
    has_untracked_body: bool,
}

enum GeneratorSource {
    Named(Target),
    Expression(NodeId),
    Family(TypeId),
}

struct GeneratorStep {
    source: GeneratorSource,
    request: bool,
}

#[derive(Default)]
pub(super) struct Plan {
    sites: FxHashMap<NodeId, Site>,
    generator_families: FxHashMap<TypeId, GeneratorFamily>,
    generator_steps: FxHashMap<NodeId, GeneratorStep>,
    raising_generator_expressions: OnceCell<FxHashSet<NodeId>>,
    generator_throws: FxHashSet<NodeId>,
    injected_families: FxHashSet<TypeId>,
    generator_close_guards: FxHashSet<NodeId>,
    /// Array patterns that step their source, with what it can be
    /// ([`super::pattern_stepping`]).
    arrivals: FxHashMap<NodeId, Arrival>,
    methods: FxHashMap<(TypeId, super::MemberKey), Option<Rc<Method>>>,
    /// Written iterator result types consumed by `AsyncFromSyncIterator`.
    awaited_results: FxHashSet<TypeId>,
}

impl Plan {
    pub(super) fn new(probe: &FuncBuilder<'_>, generators: &FxHashMap<NodeId, usize>) -> Self {
        let mut plan = Self::default();
        plan.collect_generator_families(probe, generators);
        let mut closes = Closes::default();
        let mut iterables = None;
        for at in 0..probe.snapshot.nodes.len() {
            let Ok(at) = u32::try_from(at) else { break };
            let at = NodeId(at);
            if let Some(arrival) = super::pattern_stepping::arrival(probe, at) {
                let site = plan.arrival_site(
                    probe,
                    generators,
                    (at, &arrival),
                    &mut iterables,
                    &mut closes,
                );
                plan.sites.insert(at, site);
                plan.arrivals.insert(at, arrival);
                plan.generator_close_guards.insert(at);
                continue;
            }
            if !generators.is_empty() && plan.record_generator_step(probe, generators, at) {
                continue;
            }
            let conversions = plan.conversion_methods(probe, at);
            if !conversions.is_empty() {
                plan.sites.insert(
                    at,
                    Site {
                        steps: conversions,
                        ..Site::default()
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
            let guarded = !super::iterator_close::guarded_regions(probe, at).is_empty();
            let Some((mut site, next)) =
                plan.protocol_site(probe, generators, receiver, guarded, &mut closes)
            else {
                continue;
            };
            site.normal_close = !site.closing.is_empty()
                && super::iterator_close::may_leave_without_throw(probe, at);
            if let [(iterator, _)] = site.iterators.as_slice()
                && awaits_result(probe, at)
            {
                plan.record_awaited_results(probe, *iterator, next.as_deref(), &site);
            }
            plan.sites.insert(at, site);
        }
        plan
    }

    /// What walking a `receiver` through its own `[Symbol.iterator]` calls, and
    /// its `next`: a loop's, a spread's or an array pattern's. `None` where the
    /// type declares none. `stops` says whether the walk may end before the
    /// iterator is done, and so close it.
    fn protocol_site(
        &mut self,
        probe: &FuncBuilder<'_>,
        generators: &FxHashMap<NodeId, usize>,
        receiver: TypeId,
        stops: bool,
        closes: &mut Closes,
    ) -> Option<(Site, Option<Rc<Method>>)> {
        let key = probe
            .well_known_property_key(receiver, nts_semantic_schema::WellKnownSymbol::Iterator)?;
        let member = super::MemberKey::method(key.clone());
        let held = holds_the_member(probe, receiver, &member);
        let iterator_method = (!held)
            .then(|| self.resolve_method(probe, receiver, &member))
            .flatten();
        let frame = probe
            .member_declaration(receiver, &key)
            .is_some_and(|declaration| generators.contains_key(&declaration));
        let mut site = Site {
            unknown: iterator_method.is_none() && !held,
            held,
            steps: iterator_method.iter().cloned().collect(),
            ..Site::default()
        };
        let answer = answer_of(probe, receiver, &member, iterator_method.as_deref());
        let Some(HirType::Managed(ManagedType::Object(iterator))) =
            answer.and_then(|ty| probe.represent_result(ty))
        else {
            return Some((site, None));
        };
        if abstract_generator_kind(probe.snapshot, iterator).is_some() {
            return Some((site, None));
        }
        let member = super::MemberKey::named("next");
        let held = holds_the_member(probe, iterator, &member);
        let next = (!held)
            .then(|| self.resolve_method(probe, iterator, &member))
            .flatten();
        site.held |= held;
        site.unknown |= next.is_none() && !held;
        site.steps.extend(next.iter().cloned());
        if frame {
            return Some((site, None));
        }
        let close = stops
            .then(|| {
                closes
                    .entry(iterator)
                    .or_insert_with(|| {
                        super::iterator_close::Selection::resolve(probe, iterator).map(Rc::new)
                    })
                    .clone()
            })
            .flatten();
        site.closing
            .extend(close.iter().flat_map(|selection| selection.methods()));
        site.iterators.push((iterator, close));
        Some((site, next))
    }

    /// What an array pattern that steps its source calls: the walk of each
    /// iterable of the program's own the source can be. A pattern without a rest
    /// closes what it did not finish, so a close is seen without a throw; one with
    /// a rest closes only on a throw's way out.
    fn arrival_site(
        &mut self,
        probe: &FuncBuilder<'_>,
        generators: &FxHashMap<NodeId, usize>,
        (at, arrival): (NodeId, &Arrival),
        own: &mut Option<Vec<TypeId>>,
        closes: &mut Closes,
    ) -> Site {
        let mut site = Site::default();
        let stops = super::pattern_stepping::may_end_first(probe, at);
        let iterables = if arrival.anything {
            own.get_or_insert_with(|| probe.own_iterables())
        } else {
            &arrival.iterables
        };
        for receiver in iterables {
            if let Some((walk, _)) = self.protocol_site(probe, generators, *receiver, stops, closes)
            {
                site.join(walk);
            }
        }
        // An iterable of unknown type this cannot walk stops by name where it
        // arrives, so nothing it calls is unknown.
        site.unknown &= !arrival.anything;
        site.normal_close =
            !site.closing.is_empty() && !super::pattern_stepping::ends_in_a_rest(probe, at);
        site
    }

    fn collect_generator_families(
        &mut self,
        probe: &FuncBuilder<'_>,
        generators: &FxHashMap<NodeId, usize>,
    ) {
        for &declaration in generators.keys() {
            if probe
                .node(declaration)
                .modifiers
                .contains(nts_semantic_schema::DeclarationModifiers::ASYNC)
            {
                continue;
            }
            let Some(ty) = probe.declared_result_type(declaration) else {
                continue;
            };
            let ty = probe.generator_in_context(declaration, ty);
            let family = self.generator_families.entry(ty).or_default();
            family.frame_only =
                abstract_generator_kind(probe.snapshot, ty) == Some(super::GeneratorKind::Sync);
            if probe.kind_of(declaration) == Some(syntax::FUNCTION_EXPRESSION) {
                family.anonymous.push(declaration);
            } else if let Some(symbol) = probe.member_symbol(declaration) {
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

    /// Record the generator bodies this site might resume. Where a walk's
    /// type can also carry a written iterator, its protocol is planned too.
    fn record_generator_step(
        &mut self,
        probe: &FuncBuilder<'_>,
        generators: &FxHashMap<NodeId, usize>,
        at: NodeId,
    ) -> bool {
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
        let frame_only = self
            .generator_families
            .get(&ty)
            .is_some_and(|family| family.frame_only);
        if forced.is_some() || (request.is_some() && !frame_only) {
            return false;
        }
        let Some(source) = self.generator_source(probe, generators, input, ty) else {
            return false;
        };
        let closes = request.is_none() && self.generator_close_may_run(probe, ty, &source);
        // The constructor call and the later resumption have different
        // exception boundaries, even when the frame is made at the walk.
        self.generator_steps.insert(
            at,
            GeneratorStep {
                source,
                request: request.is_some(),
            },
        );
        if request.is_some_and(|(_, injects)| injects) {
            self.generator_throws.insert(at);
            self.injected_families.insert(ty);
        }
        if closes {
            self.generator_close_guards.insert(at);
        }
        frame_only
    }

    fn generator_source(
        &self,
        probe: &FuncBuilder<'_>,
        generators: &FxHashMap<NodeId, usize>,
        input: NodeId,
        ty: TypeId,
    ) -> Option<GeneratorSource> {
        // A constructor can make a frame even where its signature or the
        // constant holding it declares Iterable rather than Generator.
        let input = probe.through_parentheses(input);
        let constructor = probe
            .const_initializer(input)
            .map_or(input, |(_, initializer)| {
                probe.through_parentheses(initializer)
            });
        if let Some(body) = probe
            .snapshot
            .call_targets
            .get(&constructor)
            .and_then(|target| target.callee)
            && generators.contains_key(&body)
            && !probe
                .node(body)
                .modifiers
                .contains(nts_semantic_schema::DeclarationModifiers::ASYNC)
        {
            if probe.kind_of(body) == Some(syntax::FUNCTION_EXPRESSION) {
                return Some(GeneratorSource::Expression(body));
            }
            if let Some(symbol) = probe.member_symbol(body) {
                return Some(GeneratorSource::Named(Target {
                    declaration: body,
                    symbol,
                }));
            }
        }
        self.generator_families
            .contains_key(&ty)
            .then_some(GeneratorSource::Family(ty))
    }

    fn generator_close_may_run(
        &self,
        probe: &FuncBuilder<'_>,
        ty: TypeId,
        source: &GeneratorSource,
    ) -> bool {
        let runs =
            |body| super::generator_iteration::generator_close_runs_code(probe.snapshot, body);
        if let Some(targets) = self.generator_targets(ty) {
            return targets
                .iter()
                .map(|target| target.declaration)
                .chain(self.generator_families[&ty].anonymous.iter().copied())
                .any(runs);
        }
        match source {
            GeneratorSource::Named(target) => runs(target.declaration),
            GeneratorSource::Expression(body) => runs(*body),
            GeneratorSource::Family(_) => false,
        }
    }

    pub(super) fn generator_close_guard(&self, at: NodeId) -> bool {
        self.generator_close_guards.contains(&at)
    }

    pub(super) fn generator_request(&self, at: NodeId) -> bool {
        self.generator_steps
            .get(&at)
            .is_some_and(|step| step.request)
    }

    pub(super) fn steps_a_generator(&self, probe: &FuncBuilder<'_>, at: NodeId) -> bool {
        self.generator_steps.contains_key(&at)
            || self.sites.get(&at).is_some_and(|site| {
                site.steps
                    .iter()
                    .flat_map(|method| &method.targets)
                    .any(|target| {
                        probe
                            .node(target.declaration)
                            .modifiers
                            .contains(nts_semantic_schema::DeclarationModifiers::GENERATOR)
                    })
            })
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

    /// Classify expressions with the same body walk and callee effects as
    /// declarations. Before those effects are available, the call graph treats
    /// an expression's resumption like any other call through a stored value.
    pub(super) fn classify_generator_expressions(&self, probe: &FuncBuilder<'_>) {
        self.raising_generator_expressions.get_or_init(|| {
            self.generator_families
                .values()
                .flat_map(|family| family.anonymous.iter().copied())
                .chain(
                    self.generator_steps
                        .values()
                        .filter_map(|step| match step.source {
                            GeneratorSource::Expression(body) => Some(body),
                            _ => None,
                        }),
                )
                .collect::<FxHashSet<_>>()
                .into_iter()
                .filter(|&body| probe.a_body_can_raise(body, probe.throwing))
                .collect()
        });
    }

    fn generator_expression_raises(&self, body: NodeId) -> bool {
        self.raising_generator_expressions
            .get()
            .is_none_or(|raising| raising.contains(&body))
    }

    pub(super) fn an_anonymous_generator_raises(&self, ty: TypeId) -> bool {
        self.generator_families.get(&ty).is_some_and(|family| {
            family
                .anonymous
                .iter()
                .any(|&body| self.generator_expression_raises(body))
        })
    }

    /// Whether the step at `at` may resume a `function*` expression's body.
    pub(super) fn steps_an_anonymous_generator(&self, at: NodeId) -> bool {
        if let Some(arrival) = self.arrivals.get(&at) {
            return arrival.steps_a_generator()
                && self.generator_families.values().any(|family| {
                    family.frame_only
                        && family
                            .anonymous
                            .iter()
                            .any(|&body| self.generator_expression_raises(body))
                });
        }
        self.generator_steps
            .get(&at)
            .is_some_and(|step| match step.source {
                GeneratorSource::Expression(body) => self.generator_expression_raises(body),
                GeneratorSource::Family(ty) => self.an_anonymous_generator_raises(ty),
                GeneratorSource::Named(_) => false,
            })
    }

    fn generator_targets_at(&self, at: NodeId) -> impl Iterator<Item = &Target> {
        let targets = self
            .generator_steps
            .get(&at)
            .and_then(|step| match &step.source {
                GeneratorSource::Named(target) => Some(std::slice::from_ref(target)),
                GeneratorSource::Family(ty) => self.generator_targets(*ty),
                GeneratorSource::Expression(_) => None,
            });
        targets
            .unwrap_or_default()
            .iter()
            .chain(self.arriving_targets(at))
    }

    /// Every generator an array pattern at `at` may step, in type order.
    fn arriving_targets(&self, at: NodeId) -> impl Iterator<Item = &Target> {
        let mut families: Vec<TypeId> = self
            .arrivals
            .get(&at)
            .filter(|arrival| arrival.steps_a_generator())
            .map(|_| {
                self.generator_families
                    .iter()
                    .filter_map(|(&ty, family)| family.frame_only.then_some(ty))
                    .collect()
            })
            .unwrap_or_default();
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
        for close in site
            .iterators
            .iter()
            .filter_map(|(_, close)| close.as_ref())
        {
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

    /// Whether a walk at `at` closes an iterator by calling something.
    pub(super) fn closes_at(&self, at: NodeId) -> bool {
        self.closes(at).next().is_some()
    }

    fn closes(&self, at: NodeId) -> impl Iterator<Item = &Rc<super::iterator_close::Selection>> {
        self.sites
            .get(&at)
            .into_iter()
            .flat_map(|site| &site.iterators)
            .filter_map(|(_, close)| close.as_ref())
    }

    /// How the walk at `at` closes an iterator of type `iterator`: `None` where
    /// a close calls nothing.
    pub(super) fn close_of(
        &self,
        at: NodeId,
        iterator: TypeId,
    ) -> Option<Rc<super::iterator_close::Selection>> {
        match self.sites.get(&at)?.iterators.as_slice() {
            [(_, only)] => only.clone(),
            several => several
                .iter()
                .find(|(known, _)| *known == iterator)
                .and_then(|(_, close)| close.clone()),
        }
    }

    /// Whether the calls of an `iterator` stepped at `at` were counted.
    pub(super) fn steps_at(&self, at: NodeId, iterator: TypeId) -> bool {
        self.sites
            .get(&at)
            .is_some_and(|site| site.iterators.iter().any(|(known, _)| *known == iterator))
    }

    pub(super) fn close_can_raise(&self, at: NodeId) -> bool {
        self.sites.get(&at).is_some_and(|site| site.normal_close)
    }

    pub(super) fn close_calls_value(&self, at: NodeId) -> bool {
        self.closes(at).any(|close| close.calls_value())
    }

    /// Whether a step at `at` calls a function an object holds in a field.
    pub(super) fn steps_a_held_function(&self, at: NodeId) -> bool {
        self.sites.get(&at).is_some_and(|site| site.held)
    }

    /// Every method the node calls implicitly.
    pub(super) fn at(&self, at: NodeId) -> impl Iterator<Item = &Rc<Method>> {
        self.sites
            .get(&at)
            .into_iter()
            .flat_map(|site| site.steps.iter().chain(&site.closing))
    }

    pub(super) fn potential_calls(&self, at: NodeId) -> impl Iterator<Item = Reached> + '_ {
        let site = self.sites.get(&at);
        site.into_iter()
            .flat_map(|site| {
                site.steps
                    .iter()
                    .chain(site.closing.iter().filter(|_| site.normal_close))
            })
            .flat_map(|method| &method.targets)
            .chain(self.generator_targets_at(at))
            .map(|target| Reached::Body(target.symbol))
            .chain(
                (site.is_some_and(|site| site.unknown || site.held)
                    || self.steps_an_anonymous_generator(at))
                .then_some(Reached::Elsewhere),
            )
    }

    /// The callees a raising body or a `try` has to be able to call at their
    /// raising entry: all but those of an iterable that arrives of unknown type,
    /// which the pattern stops at by name where it cannot
    /// ([`FuncBuilder::step_an_arrival`]).
    pub(super) fn required_raising_callees(
        &self,
        at: NodeId,
        throwing: &FxHashSet<u32>,
    ) -> Vec<NodeId> {
        if !self.steps_anything(at) {
            return self.raising_callees(at, throwing);
        }
        self.generator_targets_at(at)
            .filter(|target| throwing.contains(&target.symbol))
            .map(|target| target.declaration)
            .collect()
    }

    /// Whether `at` is an array pattern over a value of unknown type.
    pub(super) fn steps_anything(&self, at: NodeId) -> bool {
        self.arrivals
            .get(&at)
            .is_some_and(|arrival| arrival.anything)
    }

    pub(super) fn raising_callees(&self, at: NodeId, throwing: &FxHashSet<u32>) -> Vec<NodeId> {
        self.at(at)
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

    /// See [`Plan::required_raising_callees`].
    pub(super) fn required_iterator_callees(&self, at: NodeId) -> Vec<NodeId> {
        self.iterators.required_raising_callees(at, self.throwing)
    }

    /// How a walk at `at` calls `key` on a `receiver`: the function a field of
    /// it holds, or its method ([`Self::implicit_method`]). Emits nothing.
    pub(super) fn implicit_member(
        &mut self,
        at: NodeId,
        receiver: TypeId,
        key: &super::MemberKey,
    ) -> Result<Entry, Diagnostic> {
        if !holds_the_member(self, receiver, key) {
            return self
                .implicit_method(at, receiver, key)
                .map(|(callee, raises)| Entry::Method(callee, raises));
        }
        let layout = self.layout_of(at, receiver)?;
        let field = self.field_named(receiver, &layout, &key.key);
        let held = field.and_then(|field| {
            let slot = &layout.fields.get(field as usize)?.ty;
            let property = super::interfaces::property(self.snapshot, receiver, &key.key)?;
            self.member_return_type(receiver, &key.key)?;
            // An optional function is held erased, so that its slot can say there is
            // none.
            let optional = property.optional && *slot == HirType::Erased;
            let ty = if optional {
                self.represent(property.ty)?
            } else {
                slot.clone()
            };
            matches!(ty, HirType::Managed(ManagedType::Object(_))).then_some(Held {
                field,
                ty,
                optional,
            })
        });
        let Some(held) = held else {
            return Err(self.unsupported(
                at,
                &format!(
                    "a walk through a `{}` that is not always a function",
                    key.key
                ),
            ));
        };
        self.held_entry(at)?;
        Ok(Entry::Held(held))
    }

    /// What calling `key` on a `receiver` in a walk answers ([`answer_of`]).
    pub(super) fn implicit_answer(
        &self,
        receiver: TypeId,
        key: &super::MemberKey,
    ) -> Option<TypeId> {
        let method = self
            .known_method(receiver, key)
            .filter(|_| !holds_the_member(self, receiver, key));
        answer_of(self, receiver, key, method.as_deref())
    }

    /// Whether several literals of type `iterator` each write a `next()`, for the
    /// one function a walk of it calls: all but the first are refused where they
    /// are written, and a walk of theirs would call that one.
    pub(super) fn one_next_for_several_literals(&self, iterator: TypeId) -> bool {
        let next = super::MemberKey::named("next");
        let literals = &self.hierarchy.literal_methods;
        literals.has_multiple_allocations(iterator)
            && literals.method_declarations(self, iterator, &next).len() > 1
            && !holds_the_member(self, iterator, &next)
    }

    /// The types the bodies of `key` on a `receiver` answer, where there are
    /// several and no declaration says which of them a call reads; else none.
    pub(super) fn answers_no_declaration_settles(
        &self,
        receiver: TypeId,
        key: &super::MemberKey,
    ) -> Vec<TypeId> {
        self.known_method(receiver, key)
            .filter(|method| declared_by_a_body(self, receiver, key, method))
            .map(|method| written_answers(self, &method))
            .filter(|written| written.len() > 1)
            .unwrap_or_default()
    }

    fn known_method(&self, receiver: TypeId, key: &super::MemberKey) -> Option<Rc<Method>> {
        self.iterators
            .methods
            .get(&(receiver, key.to_owned()))
            .cloned()
            .flatten()
            .or_else(|| Method::resolve(self, receiver, key).map(Rc::new))
    }

    /// The function `object` holds as `held` says, for the walk at `at`. Where it
    /// holds none, that throws `missing` as a `TypeError`.
    pub(super) fn held_function(
        &mut self,
        at: NodeId,
        object: ValueId,
        held: &Held,
        missing: &str,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let slot = if held.optional {
            HirType::Erased
        } else {
            held.ty.clone()
        };
        let value = self.push(
            OpKind::FieldGet {
                object,
                field: held.field,
            },
            slot,
            origin.clone(),
        );
        if !held.optional {
            return Ok(value);
        }
        let absent = self.has_tag(value, crate::hir::tags::UNDEFINED, &origin);
        let (none, one) = self.split_on(absent);
        self.switch_to(none);
        self.lower_arm(|this| this.throw_provided_error(at, "TypeError", missing))?;
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }
        self.switch_to(one);
        if let HirType::Managed(ManagedType::Object(function)) = held.ty {
            self.layout_of(at, function)?;
        }
        Ok(self.push(OpKind::unerase(value), held.ty.clone(), origin))
    }

    pub(super) fn implicit_method(
        &mut self,
        at: NodeId,
        receiver: TypeId,
        key: &super::MemberKey,
    ) -> Result<(Callee, bool), Diagnostic> {
        let method = self.known_method(receiver, key);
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
            && self.has_no_body_for(receiver, key)
    }

    fn has_no_body_for(&self, receiver: TypeId, key: &super::MemberKey) -> bool {
        Method::resolve(self, receiver, key).is_none_or(|method| {
            !method
                .targets
                .iter()
                .any(|target| self.has_a_body(target.declaration))
        })
    }

    /// Whether no object of the program is a `ty`, an interface with a
    /// `[Symbol.iterator]`, so that only a built-in iterable can arrive as one.
    pub(super) fn only_a_builtin_is(&self, ty: TypeId) -> bool {
        self.well_known_property_key(ty, nts_semantic_schema::WellKnownSymbol::Iterator)
            .map(super::MemberKey::method)
            .is_some_and(|key| !holds_the_member(self, ty, &key) && self.has_no_body_for(ty, &key))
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
