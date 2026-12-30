//! Program requirements before provider selection or lowering. All decisions
//! use checked snapshot facts; this pass performs no I/O or native queries.

use std::collections::HashMap;

use nts_diagnostics::{Digest, Location};
use nts_semantic_schema::{
    BuiltinBinding, Library, NodeData, NodeId, NodeKind, SemanticSnapshot, SnapshotError, SymbolId,
    TypeId, TypeKind,
    reachability::{self, Demand, Edge},
    syntax, walk,
};

use super::{FeatureBindings, GlobalMeaning, InvalidGlobals, Use};
use crate::hir::lower::{assigns, checked_boolean, decided_boolean, function_typed, hoists_out_of};

/// One canonical library global, independent of aliases and value/type uses.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FeatureId {
    pub library: Library,
    pub name: String,
}

impl FeatureId {
    fn order(&self) -> (&str, &str, &str) {
        match &self.library {
            Library::Es => ("es", "", &self.name),
            Library::Dom => ("web", "", &self.name),
            Library::Node => ("node", "", &self.name),
            Library::Package(package) => ("package", package, &self.name),
        }
    }
}

/// Erased annotations and availability observations never require a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FeatureUse {
    TypeOnly,
    Probe,
    Runtime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureWitness {
    pub node: NodeId,
    pub location: Location,
    pub meaning: GlobalMeaning,
    pub use_kind: FeatureUse,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachedFeature {
    pub feature: FeatureId,
    pub witnesses: Vec<FeatureWitness>,
}

impl ReachedFeature {
    /// What the program takes of this feature at run time, from its runtime
    /// witnesses, in the terms a provider's claim and coverage are judged by
    /// (`members` qualified as the compiler's table qualifies them: `now` is
    /// static, `prototype.getTime` an instance operation):
    ///
    /// - the global called, `Date()`, is [`Use::Call`]; constructed,
    ///   `new Date()`, [`Use::Construct`];
    /// - a member read off the global, `Date.now` or `Date["now"]`, is a
    ///   static member; one reached on a value the feature types,
    ///   `d.getTime`, an instance member. A method read but not called,
    ///   `const f = Math.floor`, is also an extracted member: a named method
    ///   is not an extractable value. A data member read, `Math.PI`, and a
    ///   write, `Math.floor = f`, demand the member alone;
    /// - the value wrappers lowering sees through -- parentheses, `as`, `!`,
    ///   `satisfies`, `<T>` ([`walk::through_value_wrappers`]) -- change none
    ///   of these: `(Math as Math).floor(n)` is `Math.floor(n)`;
    /// - the global as a value of its own -- passed, stored, or read with a
    ///   key computed at run time -- is [`Use::Value`], and an open surface
    ///   when it is an object, since anything on it may then be reached
    ///   (`Infinity` or `undefined` as a value has no surface to open);
    /// - the right of `instanceof` tests membership and demands none of these;
    /// - a well-known symbol naming a member, `[Symbol.iterator]() {}`, is a
    ///   key the compiler resolves, not a member taken from the global. Read
    ///   anywhere else, it is a member like any other.
    #[must_use]
    pub fn demand(&self, snapshot: &SemanticSnapshot) -> FeatureDemand {
        let runtime = self.runtime_references(snapshot);
        let mut demand = FeatureDemand::default();
        for &node in &runtime {
            if let Some((access, receiver, name)) = member_named_by(snapshot, node) {
                // On the global itself, the global's own reference names it.
                if !runtime.contains(&within_value_wrappers(snapshot, receiver)) {
                    demand.member(format!("prototype.{name}"), taken(snapshot, access));
                }
                continue;
            }
            let (site, parent) = outside_value_wrappers(snapshot, node);
            let kind = walk::kind_of(snapshot, parent);
            let first = walk::children(snapshot, parent).first() == Some(&site);
            match kind {
                Some(syntax::CALL_EXPRESSION) if first => {
                    demand.uses.insert(Use::Call);
                }
                Some(syntax::NEW_EXPRESSION) if first => {
                    demand.uses.insert(Use::Construct);
                }
                Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION)
                    if walk::child(snapshot, parent, "expression") == Some(site) =>
                {
                    match key_of(snapshot, parent) {
                        // `[Symbol.iterator]() {}`: a well-known symbol naming
                        // a member is a key the compiler resolves itself.
                        Some(_) if names_a_member_by_a_well_known_symbol(snapshot, parent) => {}
                        Some(name) => demand.member(name.to_owned(), taken(snapshot, parent)),
                        None => demand.open_surface = true,
                    }
                }
                Some(syntax::BINARY_EXPRESSION)
                    if walk::child(snapshot, parent, "right") == Some(site)
                        && walk::child(snapshot, parent, "operatorToken")
                            .and_then(|operator| walk::kind_of(snapshot, operator))
                            == Some(syntax::INSTANCEOF_KEYWORD) => {}
                _ => {
                    demand.uses.insert(Use::Value);
                    demand.open_surface |= !holds_a_primitive(snapshot, site);
                }
            }
        }
        demand
    }

    fn runtime_references(&self, snapshot: &SemanticSnapshot) -> Vec<NodeId> {
        // The program's own references: a declaration's name, and anything a
        // declaration file says, describe the feature rather than use it.
        self.witnesses
            .iter()
            .filter(|witness| {
                witness.use_kind == FeatureUse::Runtime
                    && !definition_name(snapshot, witness.node)
                    && snapshot
                        .sources
                        .get(witness.location.file.0 as usize)
                        .is_some_and(|source| !reachability::is_declaration_file(&source.uri))
            })
            .map(|witness| witness.node)
            .collect()
    }

    /// The reached calls that can use an ordinary source entry. The member
    /// path is the same one used by the provider manifest. An empty path
    /// names the feature's own callable export.
    #[must_use]
    pub fn direct_calls(&self, snapshot: &SemanticSnapshot) -> Vec<(NodeId, String)> {
        let runtime: rustc_hash::FxHashSet<_> =
            self.runtime_references(snapshot).into_iter().collect();
        let invocation = |callee| {
            let (site, parent) = outside_value_wrappers(snapshot, callee);
            (walk::kind_of(snapshot, parent) == Some(syntax::CALL_EXPRESSION)
                && walk::child(snapshot, parent, "expression") == Some(site))
            .then_some(parent)
        };
        let mut calls = Vec::new();
        for &node in &runtime {
            if let Some((access, receiver, name)) = member_named_by(snapshot, node) {
                if !runtime.contains(&within_value_wrappers(snapshot, receiver))
                    && let Some(call) = invocation(access)
                {
                    calls.push((call, format!("prototype.{name}")));
                }
                continue;
            }
            let (site, parent) = outside_value_wrappers(snapshot, node);
            if walk::child(snapshot, parent, "expression") == Some(site)
                && let Some(name) = key_of(snapshot, parent)
                && let Some(call) = invocation(parent)
            {
                calls.push((call, name.to_owned()));
            } else if let Some(call) = invocation(node) {
                calls.push((call, String::new()));
            }
        }
        calls.sort_unstable();
        calls.dedup();
        calls
    }

    #[must_use]
    pub fn requires_provider(&self) -> bool {
        self.witnesses
            .iter()
            .any(|witness| witness.use_kind == FeatureUse::Runtime)
    }
}

/// What a program takes of one feature ([`ReachedFeature::demand`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeatureDemand {
    pub uses: std::collections::BTreeSet<Use>,
    pub members: std::collections::BTreeSet<String>,
    pub extracted_members: std::collections::BTreeSet<String>,
    pub open_surface: bool,
}

impl FeatureDemand {
    fn member(&mut self, name: String, taken: bool) {
        if taken {
            self.extracted_members.insert(name.clone());
        }
        self.members.insert(name);
    }
}

/// The member access `node` stands for -- the access itself, `x.name` or
/// `x["name"]`, or its name: the checker gives both the member's symbol --
/// with its receiver and constant name.
fn member_named_by(snapshot: &SemanticSnapshot, node: NodeId) -> Option<(NodeId, NodeId, &str)> {
    let slot = |access: NodeId| match walk::kind_of(snapshot, access) {
        Some(syntax::PROPERTY_ACCESS_EXPRESSION) => Some("name"),
        Some(syntax::ELEMENT_ACCESS_EXPRESSION) => Some("argumentExpression"),
        _ => None,
    };
    let access = if slot(node).is_some() {
        node
    } else {
        let access = walk::parent(snapshot, node)?;
        if walk::child(snapshot, access, slot(access)?) != Some(node) {
            return None;
        }
        access
    };
    Some((
        access,
        walk::child(snapshot, access, "expression")?,
        key_of(snapshot, access)?,
    ))
}

/// An access's member name, where the program states it: `.name`, or a
/// string-literal key. `None` for a key computed at run time.
fn key_of(snapshot: &SemanticSnapshot, access: NodeId) -> Option<&str> {
    match walk::kind_of(snapshot, access)? {
        syntax::PROPERTY_ACCESS_EXPRESSION => {
            return walk::text_of(snapshot, walk::child(snapshot, access, "name")?);
        }
        syntax::ELEMENT_ACCESS_EXPRESSION => {}
        _ => return None,
    }
    let key = walk::child(snapshot, access, "argumentExpression")?;
    if !matches!(
        walk::kind_of(snapshot, key),
        Some(syntax::STRING_LITERAL | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL)
    ) {
        return None;
    }
    walk::text_of(snapshot, key)
}

/// Whether `access` is a computed member name, `[Symbol.iterator]`, that the
/// checker types as one of the well-known symbols.
fn names_a_member_by_a_well_known_symbol(snapshot: &SemanticSnapshot, access: NodeId) -> bool {
    let (site, parent) = outside_value_wrappers(snapshot, access);
    walk::kind_of(snapshot, parent) == Some(syntax::COMPUTED_PROPERTY_NAME)
        && snapshot.node_types.get(&site).is_some_and(|ty| {
            snapshot
                .well_known_symbols
                .values()
                .any(|known| known == ty)
        })
}

/// Whether the checker types `node` as a primitive, or a union of them: a
/// value with no members of its own for the program to reach.
fn holds_a_primitive(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    let kind = |ty: TypeId| snapshot.types.get(ty.0 as usize).map(|record| &record.kind);
    let primitive = |ty: TypeId| {
        matches!(
            kind(ty),
            Some(
                TypeKind::Undefined
                    | TypeKind::Void
                    | TypeKind::Null
                    | TypeKind::Boolean
                    | TypeKind::Number
                    | TypeKind::BigInt
                    | TypeKind::String
                    | TypeKind::Symbol
                    | TypeKind::UniqueSymbol
                    | TypeKind::Literal(_)
            )
        )
    };
    snapshot
        .node_types
        .get(&node)
        .is_some_and(|&ty| match kind(ty) {
            Some(TypeKind::Union(parts)) => parts.iter().all(|&part| primitive(part)),
            _ => primitive(ty),
        })
}

/// Whether `access` reads a function-typed member as a value.
fn taken(snapshot: &SemanticSnapshot, access: NodeId) -> bool {
    if !function_typed(snapshot, access) {
        return false;
    }
    let (site, parent) = outside_value_wrappers(snapshot, access);
    match walk::kind_of(snapshot, parent) {
        Some(syntax::CALL_EXPRESSION | syntax::NEW_EXPRESSION) => {
            walk::child(snapshot, parent, "expression") != Some(site)
        }
        _ => !is_write_target(snapshot, site, parent),
    }
}

/// Follow destinations through a possible destructuring pattern to its
/// assignment or iteration head. Property keys, defaults, and iteration
/// sources still evaluate their values.
fn is_write_target(snapshot: &SemanticSnapshot, mut site: NodeId, mut parent: NodeId) -> bool {
    for _ in 0..snapshot.nodes.len() {
        if site == parent {
            break;
        }
        match walk::kind_of(snapshot, parent) {
            Some(syntax::BINARY_EXPRESSION) => {
                return binary_operator(snapshot, parent) == Some(syntax::EQUALS_TOKEN)
                    && walk::child(snapshot, parent, "left") == Some(site);
            }
            Some(syntax::FOR_IN_STATEMENT | syntax::FOR_OF_STATEMENT) => {
                return walk::child(snapshot, parent, "initializer") == Some(site);
            }
            Some(syntax::ARRAY_LITERAL_EXPRESSION | syntax::OBJECT_LITERAL_EXPRESSION) => {}
            Some(syntax::PROPERTY_ASSIGNMENT)
                if walk::child(snapshot, parent, "initializer") == Some(site) => {}
            Some(syntax::SPREAD_ELEMENT | syntax::SPREAD_ASSIGNMENT)
                if walk::child(snapshot, parent, "expression") == Some(site) => {}
            _ => return false,
        }
        (site, parent) = outside_value_wrappers(snapshot, parent);
    }
    false
}

/// The value inside `node`'s wrappers ([`walk::through_value_wrappers`]).
fn within_value_wrappers(snapshot: &SemanticSnapshot, node: NodeId) -> NodeId {
    walk::through_value_wrappers(snapshot, node).unwrap_or(node)
}

/// `node`'s outermost value wrapper and the expression that uses it: the
/// parents that [`walk::through_value_wrappers`] sees through to `node`'s own
/// value, then the first that it does not.
fn outside_value_wrappers(snapshot: &SemanticSnapshot, node: NodeId) -> (NodeId, NodeId) {
    let value = within_value_wrappers(snapshot, node);
    let mut site = node;
    for _ in 0..snapshot.nodes.len() {
        let Some(parent) = walk::parent(snapshot, site) else {
            break;
        };
        if within_value_wrappers(snapshot, parent) != value {
            return (site, parent);
        }
        site = parent;
    }
    (site, site)
}

/// A supported availability expression and the target/profile's answer. An
/// unresolved binding or dynamic key is unknown, never an absent provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvailabilityProbe {
    pub node: NodeId,
    pub feature: Option<FeatureId>,
    pub available: Option<bool>,
}

/// Requirements and the reach plan that produced them form one sealed result.
/// Only the checked walk constructs it; callers can inspect, but cannot remove
/// witnesses while retaining a plan that validates against the checked inputs.
///
/// ```compile_fail,E0616
/// use nts_core::hir::features::ReachedFeatures;
/// fn truncate(mut reached: ReachedFeatures) {
///     reached.features.clear();
/// }
/// ```
///
/// ```compile_fail,E0616
/// use nts_core::hir::features::ReachedFeatures;
/// fn truncate(mut reached: ReachedFeatures) {
///     reached.probes.clear();
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReachedFeatures {
    /// Canonically sorted, with each feature appearing once for the program.
    features: Vec<ReachedFeature>,
    probes: Vec<AvailabilityProbe>,
    plan: FeatureReachPlan,
}

/// The checked revision and target/profile supplied by the capture/resolver.
/// A new checking revision gets a new identity even if source bytes are equal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReachContext {
    pub revision: Digest,
    pub profile: Digest,
}

/// The single reached definition to be consumed by resolution and lowering.
/// Arena IDs are licensed only for this snapshot, product roots and profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureReachPlan {
    snapshot: Digest,
    roots: Vec<SymbolId>,
    root_nodes: Vec<NodeId>,
    context: ReachContext,
    reached: Vec<NodeId>,
    demanded: Vec<(NodeId, Demand)>,
    guards: Vec<(NodeId, bool)>,
    work: ReachWork,
}

/// Counts at the actual graph, statement-index and membership operations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReachWork {
    pub graph_edges: usize,
    pub statement_index_visits: usize,
    pub statement_membership_checks: usize,
    pub normalization_visits: usize,
    pub probe_role_checks: usize,
    pub binding_cache_misses: usize,
    pub owner_hops: usize,
    pub alias_hops: usize,
}
impl ReachedFeatures {
    #[must_use]
    pub fn features(&self) -> &[ReachedFeature] {
        &self.features
    }
    #[must_use]
    pub fn probes(&self) -> &[AvailabilityProbe] {
        &self.probes
    }
    #[must_use]
    pub const fn plan(&self) -> &FeatureReachPlan {
        &self.plan
    }
}
impl FeatureReachPlan {
    #[must_use]
    pub const fn work(&self) -> ReachWork {
        self.work
    }
    #[must_use]
    pub fn validates(
        &self,
        snapshot: &SemanticSnapshot,
        roots: &[SymbolId],
        nodes: &[NodeId],
        context: ReachContext,
    ) -> bool {
        let mut roots = roots.to_vec();
        roots.sort_unstable();
        roots.dedup();
        let mut nodes = nodes.to_vec();
        nodes.sort_unstable();
        nodes.dedup();
        snapshot
            .digest()
            .is_ok_and(|digest| self.snapshot == Digest(digest))
            && self.roots == roots
            && self.root_nodes == nodes
            && self.context == context
    }
    #[must_use]
    pub fn reached(&self, node: NodeId) -> bool {
        self.reached.binary_search(&node).is_ok()
    }
    #[must_use]
    pub fn demanded(&self, node: NodeId) -> bool {
        self.demand(node) != Demand::Definition
    }
    #[must_use]
    pub fn demand(&self, node: NodeId) -> Demand {
        self.demanded
            .binary_search_by_key(&node, |(node, _)| *node)
            .ok()
            .map_or(Demand::Definition, |at| self.demanded[at].1)
    }
    #[must_use]
    pub fn folded_guard(&self, node: NodeId) -> Option<bool> {
        self.guards
            .binary_search_by_key(&node, |(node, _)| *node)
            .ok()
            .map(|at| self.guards[at].1)
    }
}

/// What module evaluation runs, as lowering plans it
/// (`lower::module_roles`): the modules `module#init` evaluates at startup,
/// and, for each `import()`, the modules its first call evaluates. A module
/// only an `import()` reaches runs when a reached `import()` asks for it,
/// never at startup, so a product's requirements start from
/// [`Self::startup`] and [`reached_features`] follows the rest.
#[derive(Debug, Clone, Default)]
pub struct ModuleEvaluation {
    first_node: usize,
    startup: Vec<NodeId>,
    on_import: rustc_hash::FxHashMap<NodeId, Vec<NodeId>>,
}

impl ModuleEvaluation {
    /// The program's module evaluation. Declaration files are no module
    /// that runs: they declare what another provides.
    #[must_use]
    pub fn of(snapshot: &SemanticSnapshot) -> Self {
        Self::from_node(snapshot, 0)
    }

    /// The evaluation edges from a privately checked source domain.
    #[must_use]
    pub fn from_node(snapshot: &SemanticSnapshot, first_node: usize) -> Self {
        let roles = crate::hir::lower::module_roles(snapshot, first_node);
        let runs = |at: &usize| {
            let module = &snapshot.modules[*at];
            ((module.root.0 as usize) >= first_node
                && snapshot
                    .sources
                    .get(module.file.0 as usize)
                    .is_some_and(|source| !reachability::is_declaration_file(&source.uri)))
            .then_some(module.root)
        };
        Self {
            first_node,
            startup: roles.at_startup().filter_map(|at| runs(&at)).collect(),
            on_import: roles
                .on_import(snapshot)
                .map(|(call, modules)| (call, modules.iter().filter_map(runs).collect()))
                .collect(),
        }
    }

    /// The roots of the modules evaluated at startup: what an executable
    /// runs, and a library or addon on load, before anything calls it.
    #[must_use]
    pub fn startup(&self) -> &[NodeId] {
        &self.startup
    }
}

/// Compute requirements from the build's roots over the checked declaration
/// graph. `available` is one immutable target/profile decision per feature,
/// not the compiler's source-level table and not a provider chosen by a use.
/// Unknown guards retain both arms. Results and witnesses have stable ordering
/// independent of root/discovery order. A reached `import()` evaluates its
/// module ([`ModuleEvaluation`]); `nodes` are the evaluation that needs no
/// call to start, usually [`ModuleEvaluation::startup`]. `invalid` says what an
/// invalid global identity does to the walk ([`InvalidGlobals`]).
pub fn reached_features(
    snapshot: &SemanticSnapshot,
    roots: impl IntoIterator<Item = SymbolId>,
    nodes: impl IntoIterator<Item = NodeId>,
    context: ReachContext,
    available: impl Fn(&FeatureId) -> Option<bool>,
    invalid: InvalidGlobals,
) -> Result<ReachedFeatures, SnapshotError> {
    let roots = ordered(roots);
    let nodes = ordered(nodes);
    let evaluation = ModuleEvaluation::of(snapshot);
    let mut walk = walk_features(
        snapshot,
        roots.iter().copied(),
        nodes.iter().copied(),
        &evaluation,
        available,
        invalid,
    )?;
    walk.probes.sort_by_key(|probe| probe.node.0);
    walk.guards.sort_unstable_by_key(|(node, _)| *node);
    Ok(ReachedFeatures {
        features: walk.features,
        probes: walk.probes,
        plan: FeatureReachPlan {
            snapshot: Digest(snapshot.digest()?),
            roots,
            root_nodes: nodes,
            context,
            reached: ordered(walk.reached.nodes),
            demanded: ordered(walk.reached.node_demands),
            guards: walk.guards,
            work: walk.work,
        },
    })
}

/// Requirements consumed immediately by the capture selecting source providers.
/// The result has no plan to replay on a different snapshot or profile.
pub fn reached_requirements(
    snapshot: &SemanticSnapshot,
    roots: impl IntoIterator<Item = SymbolId>,
    evaluation: &ModuleEvaluation,
    nodes: impl IntoIterator<Item = NodeId>,
) -> Result<Vec<ReachedFeature>, SnapshotError> {
    let roots = ordered(roots);
    let nodes = ordered(nodes);
    walk_features(
        snapshot,
        roots,
        nodes,
        evaluation,
        |_| None,
        InvalidGlobals::Skip,
    )
    .map(|walk| walk.features)
}

struct FeatureWalk {
    features: Vec<ReachedFeature>,
    probes: Vec<AvailabilityProbe>,
    reached: reachability::Reachability,
    guards: Vec<(NodeId, bool)>,
    work: ReachWork,
}

fn walk_features(
    snapshot: &SemanticSnapshot,
    roots: impl IntoIterator<Item = SymbolId>,
    nodes: impl IntoIterator<Item = NodeId>,
    evaluation: &ModuleEvaluation,
    available: impl Fn(&FeatureId) -> Option<bool>,
    invalid: InvalidGlobals,
) -> Result<FeatureWalk, SnapshotError> {
    let first_node = evaluation.first_node;
    let contexts = contexts(snapshot, first_node)?;
    let mut facts = Facts::new(snapshot, &contexts, available, invalid, first_node)?;
    // Branches are selected before their edges reach a declaration. Guard
    // answers never depend on the accumulated requirements.
    let mut failure = None;
    let reached = reachability::from_roots_with(
        snapshot,
        roots,
        nodes,
        &evaluation.on_import,
        |from, edge, demanded| {
            if failure.is_some() {
                return None;
            }
            match facts.follow(from, edge, demanded) {
                Ok(follow) => follow,
                Err(error) => {
                    failure = Some(error);
                    None
                }
            }
        },
    );
    if let Some(error) = failure {
        return Err(error);
    }
    let mut features: HashMap<FeatureId, Vec<FeatureWitness>> = HashMap::new();
    let mut probes = Vec::new();
    for &node in &reached.nodes {
        let record = &snapshot.nodes[node.0 as usize];
        let context = facts.context(node);
        let probe = facts.probe(node)?;
        if let Some(probe) = probe {
            probes.push(probe);
        }
        let Some(symbol) = record.symbol else {
            continue;
        };
        let use_kind = if context.type_only {
            FeatureUse::TypeOnly
        } else if facts.probe_operand(node)? {
            FeatureUse::Probe
        } else {
            FeatureUse::Runtime
        };
        let Some(binding) = facts.attribution.get(symbol, context.meaning)? else {
            continue;
        };
        features
            .entry(FeatureId {
                library: binding.library().clone(),
                name: binding.name().into(),
            })
            .or_default()
            .push(FeatureWitness {
                node,
                location: record.origin.location,
                meaning: context.meaning,
                use_kind,
            });
    }
    facts.work.owner_hops = facts.attribution.work().owner_hops;
    facts.work.alias_hops = facts.attribution.work().alias_hops;
    facts.profile_guards.extend(facts.guards);
    Ok(FeatureWalk {
        features: ordered_features(features),
        probes,
        reached,
        guards: facts
            .profile_guards
            .into_iter()
            .filter_map(|(node, value)| value.map(|value| (node, value)))
            .collect(),
        work: facts.work,
    })
}

#[derive(Clone, Copy)]
struct Context {
    type_only: bool,
    meaning: GlobalMeaning,
    reference_demand: Demand,
    probe_root: Option<NodeId>,
}

// Syntax parents supply occurrence roles, not declaration graph predecessors:
// the same helper reached first through `typeof helper` in an annotation must
// still be followed when a later executable reference calls it.
fn contexts(snapshot: &SemanticSnapshot, first_node: usize) -> Result<Vec<Context>, SnapshotError> {
    let mut contexts = vec![None; snapshot.nodes.len() - first_node];
    for index in first_node..snapshot.nodes.len() {
        let mut pending = Vec::new();
        let mut at = Some(NodeId(
            u32::try_from(index).map_err(|_| invalid("node arena is too large"))?,
        ));
        while let Some(id) = at {
            if contexts
                .get(id.0 as usize - first_node)
                .is_some_and(Option::is_some)
            {
                break;
            }
            let node = snapshot
                .nodes
                .get(id.0 as usize)
                .ok_or_else(|| invalid("unknown syntax parent"))?;
            pending.push(id);
            if pending.len() > snapshot.nodes.len() {
                return Err(invalid("cyclic syntax parents"));
            }
            at = node.parent;
        }
        let mut context = at
            .and_then(|id| contexts[id.0 as usize - first_node])
            .unwrap_or(Context {
                type_only: false,
                meaning: GlobalMeaning::Value,
                reference_demand: Demand::Value,
                probe_root: None,
            });
        while let Some(id) = pending.pop() {
            context = child_context(snapshot, id, context);
            contexts[id.0 as usize - first_node] = Some(context);
        }
    }
    Ok(contexts.into_iter().flatten().collect())
}

fn child_context(snapshot: &SemanticSnapshot, id: NodeId, mut context: Context) -> Context {
    let node = &snapshot.nodes[id.0 as usize];
    let (reference_demand, probe_root) = reference_context(snapshot, id, context);
    context.reference_demand = reference_demand;
    context.probe_root = probe_root;
    if let NodeKind::Syntax(kind) = node.kind {
        let type_node =
            syntax::is_type_node(kind) && kind != syntax::EXPRESSION_WITH_TYPE_ARGUMENTS;
        if type_node
            || matches!(
                kind,
                syntax::INTERFACE_DECLARATION | syntax::TYPE_ALIAS_DECLARATION
            )
        {
            context.type_only = true;
            context.meaning = GlobalMeaning::Type;
        }
        if let Some(parent) = node.parent {
            let parent_node = &snapshot.nodes[parent.0 as usize];
            if walk::child(snapshot, parent, "typeArguments") == Some(id)
                || walk::child(snapshot, parent, "typeParameters") == Some(id)
            {
                context.type_only = true;
                context.meaning = GlobalMeaning::Type;
            }
            // TypeQuery is the schema's normalized TS `typeof` type.
            if parent_node.kind == NodeKind::Syntax(syntax::TYPE_QUERY)
                && walk::child(snapshot, parent, "exprName") == Some(id)
            {
                context.meaning = GlobalMeaning::Value;
            }
        }
        if matches!(
            kind,
            syntax::IMPORT_CLAUSE | syntax::IMPORT_SPECIFIER | syntax::EXPORT_SPECIFIER
        ) && small(node.data) == 1
        {
            context.type_only = true;
            context.meaning = GlobalMeaning::Type;
        }
        if kind == syntax::HERITAGE_CLAUSE && small(node.data) == 1 {
            context.type_only = true; // implements, never class extends
            context.meaning = GlobalMeaning::Type;
        }
    } else if let Some(parent) = node.parent
        && ["typeArguments", "typeParameters"]
            .iter()
            .any(|slot| walk::child(snapshot, parent, slot) == Some(id))
    {
        context.type_only = true;
        context.meaning = GlobalMeaning::Type;
    }
    context
}

fn reference_context(
    snapshot: &SemanticSnapshot,
    id: NodeId,
    inherited: Context,
) -> (Demand, Option<NodeId>) {
    let node = &snapshot.nodes[id.0 as usize];
    let mut context = inherited;
    context.reference_demand = Demand::Value;
    context.probe_root = None;
    if let Some(parent) = node.parent {
        let kind = walk::kind_of(snapshot, parent);
        if kind == Some(syntax::NEW_EXPRESSION)
            && walk::child(snapshot, parent, "expression") == Some(id)
        {
            context.reference_demand = Demand::Construct;
        }
        if matches!(
            kind,
            Some(
                syntax::PARENTHESIZED_EXPRESSION
                    | syntax::AS_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
                    | syntax::SATISFIES_EXPRESSION
            )
        ) {
            context.reference_demand = inherited.reference_demand;
        }
        if kind == Some(syntax::TYPE_OF_EXPRESSION)
            || kind == Some(syntax::BINARY_EXPRESSION)
                && binary_operator(snapshot, parent) == Some(syntax::IN_KEYWORD)
                && walk::child(snapshot, parent, "left") == Some(id)
        {
            context.probe_root = Some(parent);
        } else if matches!(
            kind,
            Some(syntax::PARENTHESIZED_EXPRESSION | syntax::PROPERTY_ACCESS_EXPRESSION)
        ) {
            context.probe_root = inherited.probe_root;
        }
    }
    (context.reference_demand, context.probe_root)
}

struct Facts<'a, A> {
    snapshot: &'a SemanticSnapshot,
    available: A,
    availability: HashMap<FeatureId, Option<bool>>,
    guards: HashMap<NodeId, Option<bool>>,
    profile_guards: HashMap<NodeId, Option<bool>>,
    jump_tests: HashMap<NodeId, bool>,
    completions: HashMap<NodeId, u8>,
    indexed_lists: std::collections::HashSet<NodeId>,
    live_statements: std::collections::HashSet<NodeId>,
    work: ReachWork,
    contexts: &'a [Context],
    first_node: usize,
    normalized: Vec<NodeId>,
    bindings: HashMap<NodeId, Option<FeatureId>>,
    probes: HashMap<NodeId, Option<AvailabilityProbe>>,
    attribution: FeatureBindings<'a>,
}

impl<'a, A: Fn(&FeatureId) -> Option<bool>> Facts<'a, A> {
    fn new(
        snapshot: &'a SemanticSnapshot,
        contexts: &'a [Context],
        available: A,
        invalid: InvalidGlobals,
        first_node: usize,
    ) -> Result<Self, SnapshotError> {
        let (normalized, normalization_visits) = normalized_operands(snapshot, first_node)?;
        Ok(Self {
            snapshot,
            available,
            availability: HashMap::new(),
            guards: HashMap::new(),
            profile_guards: HashMap::new(),
            jump_tests: HashMap::new(),
            completions: HashMap::new(),
            indexed_lists: std::collections::HashSet::new(),
            live_statements: std::collections::HashSet::new(),
            work: ReachWork {
                normalization_visits,
                ..ReachWork::default()
            },
            contexts,
            first_node,
            normalized,
            bindings: HashMap::new(),
            probes: HashMap::new(),
            attribution: FeatureBindings::judging(snapshot, invalid),
        })
    }

    fn context(&self, node: NodeId) -> Context {
        self.contexts[node.0 as usize - self.first_node]
    }

    fn normalized(&self, node: NodeId) -> NodeId {
        self.normalized[node.0 as usize - self.first_node]
    }

    fn follow(
        &mut self,
        from: NodeId,
        edge: Edge,
        demanded: Demand,
    ) -> Result<Option<Demand>, SnapshotError> {
        self.work.graph_edges += 1;
        let snapshot = self.snapshot;
        let Edge::Syntax(to) = edge else {
            // An `import()`'s specifier names its module, and reaching the
            // name is not evaluating it: whether the call evaluates the
            // module is its `Edge::Evaluates` (`ModuleEvaluation`).
            if matches!(edge, Edge::Declaration(_)) && specifies_a_dynamic_import(snapshot, from) {
                return Ok(None);
            }
            if matches!(edge, Edge::Declaration(_))
                && !matches!(
                    walk::kind_of(snapshot, from),
                    Some(
                        syntax::IDENTIFIER
                            | syntax::PROPERTY_ACCESS_EXPRESSION
                            | syntax::ELEMENT_ACCESS_EXPRESSION
                            | syntax::STRING_LITERAL
                            | syntax::SHORTHAND_PROPERTY_ASSIGNMENT
                            | syntax::QUALIFIED_NAME
                    )
                )
            {
                return Ok(None);
            }
            return Ok((!self.context(from).type_only
                && !self.probe_operand(from)?
                && !definition_name(snapshot, from))
            .then_some(
                if matches!(edge, Edge::Call(_))
                    && walk::kind_of(snapshot, from) == Some(syntax::NEW_EXPRESSION)
                    || self.context(from).reference_demand == Demand::Construct
                {
                    if demanded == Demand::Value {
                        Demand::Value
                    } else {
                        Demand::Construct
                    }
                } else {
                    Demand::Value
                },
            ));
        };
        let kind = walk::kind_of(snapshot, from);
        if kind == Some(syntax::PROPERTY_DECLARATION)
            && demanded == Demand::Definition
            && !snapshot.nodes[from.0 as usize]
                .modifiers
                .contains(nts_semantic_schema::DeclarationModifiers::STATIC)
            && walk::child(snapshot, from, "initializer") == Some(to)
        {
            return Ok(None);
        }
        if function_like(kind)
            && (demanded == Demand::Definition
                || demanded == Demand::Construct
                    && matches!(
                        kind,
                        Some(
                            syntax::METHOD_DECLARATION
                                | syntax::GET_ACCESSOR
                                | syntax::SET_ACCESSOR
                                | syntax::ARROW_FUNCTION
                        )
                    ))
            && ["body", "parameters"]
                .iter()
                .any(|slot| walk::child(snapshot, from, slot) == Some(to))
        {
            return Ok(None);
        }
        if snapshot.nodes[from.0 as usize].kind == NodeKind::List
            && snapshot.nodes[from.0 as usize]
                .parent
                .is_some_and(|parent| walk::child(snapshot, parent, "statements") == Some(from))
        {
            self.index_statements(from)?;
            self.work.statement_membership_checks += 1;
            if !self.live_statements.contains(&to) {
                return Ok(None);
            }
        }
        if !self.branch_selected(from, to)? {
            return Ok(None);
        }
        Ok(Some(child_demand(snapshot, from, to, demanded)))
    }

    fn branch_selected(&mut self, from: NodeId, to: NodeId) -> Result<bool, SnapshotError> {
        let snapshot = self.snapshot;
        let kind = walk::kind_of(snapshot, from);
        if matches!(kind, Some(syntax::WHILE_STATEMENT | syntax::FOR_STATEMENT)) {
            let slot = if kind == Some(syntax::FOR_STATEMENT) {
                "condition"
            } else {
                "expression"
            };
            if ["statement", "incrementor"]
                .iter()
                .any(|slot| walk::child(snapshot, from, slot) == Some(to))
                && let Some(condition) = walk::child(snapshot, from, slot)
                && self.profile_guard(condition)? == Some(false)
            {
                return Ok(false);
            }
        }
        let (answer, yes, no) = match kind {
            Some(syntax::IF_STATEMENT) => (self.if_guard(from)?, "thenStatement", "elseStatement"),
            Some(syntax::CONDITIONAL_EXPRESSION) => {
                let answer = match walk::child(snapshot, from, "condition") {
                    Some(condition) => self.guard(condition)?,
                    None => None,
                };
                (answer, "whenTrue", "whenFalse")
            }
            Some(syntax::BINARY_EXPRESSION)
                if matches!(
                    binary_operator(snapshot, from),
                    Some(syntax::AMPERSAND_AMPERSAND_TOKEN | syntax::BAR_BAR_TOKEN)
                ) =>
            {
                if walk::child(snapshot, from, "right") == Some(to)
                    && let Some(left) = walk::child(snapshot, from, "left")
                {
                    let short = binary_operator(snapshot, from) == Some(syntax::BAR_BAR_TOKEN);
                    if self.guard(left)? == Some(short)
                        && (!self.in_jump_test(from)? || self.profile_guard(left)? == Some(short))
                    {
                        return Ok(false);
                    }
                }
                return Ok(true);
            }
            _ => return Ok(true),
        };
        if let Some(answer) = answer
            && walk::child(snapshot, from, if answer { no } else { yes }) == Some(to)
        {
            return Ok(false);
        }
        Ok(true)
    }

    fn if_guard(&mut self, statement: NodeId) -> Result<Option<bool>, SnapshotError> {
        let Some(condition) = walk::child(self.snapshot, statement, "expression") else {
            return Ok(None);
        };
        let Some(answer) = self.guard(condition)? else {
            return Ok(None);
        };
        let dead = if answer {
            "elseStatement"
        } else {
            "thenStatement"
        };
        Ok((!walk::child(self.snapshot, statement, dead)
            .is_some_and(|arm| hoists_out_of(self.snapshot, arm)))
        .then_some(answer))
    }

    /// An undecided statement test can lower its connectives as jumps.
    /// Lowering visits both sides of those connectives when it builds the
    /// jumps, even if a nested left operand settles the runtime value.
    fn in_jump_test(&mut self, mut node: NodeId) -> Result<bool, SnapshotError> {
        let snapshot = self.snapshot;
        let mut path = Vec::new();
        // The syntax contexts already checked parents for cycles. Cache the
        // path so several connectives can share the enclosing test's answer.
        let answer = loop {
            if let Some(&answer) = self.jump_tests.get(&node) {
                break answer;
            }
            path.push(node);
            let Some(parent) = walk::parent(snapshot, node) else {
                break false;
            };
            match walk::kind_of(snapshot, parent) {
                Some(syntax::IF_STATEMENT) => {
                    break walk::child(snapshot, parent, "expression") == Some(node)
                        && self.if_guard(parent)?.is_none()
                        && !assigns(snapshot, node);
                }
                Some(syntax::WHILE_STATEMENT) => {
                    break walk::child(snapshot, parent, "expression") == Some(node)
                        && !assigns(snapshot, node);
                }
                Some(syntax::FOR_STATEMENT) => {
                    break walk::child(snapshot, parent, "condition") == Some(node)
                        && !assigns(snapshot, node);
                }
                Some(syntax::PARENTHESIZED_EXPRESSION) => {}
                Some(syntax::PREFIX_UNARY_EXPRESSION)
                    if small(snapshot.nodes[parent.0 as usize].data)
                        & syntax::prefix_operator::MASK
                        == syntax::prefix_operator::EXCLAMATION => {}
                Some(syntax::BINARY_EXPRESSION)
                    if matches!(
                        binary_operator(snapshot, parent),
                        Some(syntax::AMPERSAND_AMPERSAND_TOKEN | syntax::BAR_BAR_TOKEN)
                    ) => {}
                _ => break false,
            }
            node = parent;
        };
        self.jump_tests
            .extend(path.into_iter().map(|node| (node, answer)));
        Ok(answer)
    }

    fn index_statements(&mut self, list: NodeId) -> Result<(), SnapshotError> {
        if !self.indexed_lists.insert(list) {
            return Ok(());
        }
        for &statement in &self.snapshot.nodes[list.0 as usize].children {
            self.work.statement_index_visits += 1;
            self.live_statements.insert(statement);
            if self.completion(statement)? & NORMAL == 0 {
                break;
            }
        }
        Ok(())
    }

    fn completion(&mut self, root: NodeId) -> Result<u8, SnapshotError> {
        let mut pending = vec![(root, false)];
        let mut active = std::collections::HashSet::new();
        while let Some((node, finish)) = pending.pop() {
            if self.completions.contains_key(&node) {
                continue;
            }
            if finish {
                let answer = self.completion_answer(node)?;
                self.completions.insert(node, answer);
                active.remove(&node);
            } else {
                if !active.insert(node) {
                    return Err(invalid("cyclic statement completion"));
                }
                pending.push((node, true));
                let snapshot = self.snapshot;
                let slots: &[&str] = match walk::kind_of(snapshot, node) {
                    Some(syntax::BLOCK) => &["statements"],
                    Some(syntax::IF_STATEMENT) => &["thenStatement", "elseStatement"],
                    Some(
                        syntax::WHILE_STATEMENT | syntax::FOR_STATEMENT | syntax::DO_STATEMENT,
                    ) => &["statement"],
                    _ => &[],
                };
                for slot in slots {
                    if let Some(child) = walk::child(snapshot, node, slot) {
                        pending.push((child, false));
                    }
                }
                if snapshot.nodes[node.0 as usize].kind == NodeKind::List {
                    pending.extend(
                        snapshot.nodes[node.0 as usize]
                            .children
                            .iter()
                            .map(|child| (*child, false)),
                    );
                }
            }
        }
        Ok(self.completions[&root])
    }

    fn completion_answer(&mut self, node: NodeId) -> Result<u8, SnapshotError> {
        let snapshot = self.snapshot;
        let flow = |slot| {
            walk::child(snapshot, node, slot).map_or(NORMAL, |child| self.completions[&child])
        };
        match walk::kind_of(snapshot, node) {
            Some(syntax::RETURN_STATEMENT | syntax::THROW_STATEMENT) => Ok(ABRUPT),
            Some(syntax::BREAK_STATEMENT) => Ok(BREAK),
            Some(syntax::CONTINUE_STATEMENT) => Ok(CONTINUE),
            Some(syntax::BLOCK) => Ok(flow("statements")),
            Some(syntax::IF_STATEMENT) => {
                let yes = flow("thenStatement");
                let no = flow("elseStatement");
                let answer = self.if_guard(node)?;
                Ok(match answer {
                    Some(true) => yes,
                    Some(false) => no,
                    None => yes | no,
                })
            }
            Some(syntax::WHILE_STATEMENT | syntax::FOR_STATEMENT | syntax::DO_STATEMENT) => {
                let body = flow("statement");
                let slot = if walk::kind_of(snapshot, node) == Some(syntax::FOR_STATEMENT) {
                    "condition"
                } else {
                    "expression"
                };
                let condition = match walk::child(snapshot, node, slot) {
                    Some(condition)
                        if walk::kind_of(snapshot, node) != Some(syntax::DO_STATEMENT)
                            && walk::kind_of(snapshot, self.normalized(condition))
                                == Some(syntax::TRUE_KEYWORD) =>
                    {
                        Some(true)
                    }
                    // Loop lowering visits the body even when the checker
                    // knows the condition. Keep its exit possible as well.
                    Some(condition) => self.profile_guard(condition)?,
                    None => Some(true),
                };
                if condition == Some(false)
                    && walk::kind_of(snapshot, node) != Some(syntax::DO_STATEMENT)
                {
                    return Ok(NORMAL);
                }
                let mut answer = body & ABRUPT;
                if body & BREAK != 0
                    || condition != Some(true)
                        && (walk::kind_of(snapshot, node) != Some(syntax::DO_STATEMENT)
                            || body & (NORMAL | CONTINUE) != 0)
                {
                    answer |= NORMAL;
                }
                Ok(answer)
            }
            _ if snapshot.nodes[node.0 as usize].kind == NodeKind::List => {
                let mut answer = NORMAL;
                for child in &snapshot.nodes[node.0 as usize].children {
                    if answer & NORMAL == 0 {
                        break;
                    }
                    answer = (answer & !NORMAL) | self.completions[child];
                }
                Ok(answer)
            }
            // An unmodelled control form may hide or override break,
            // continue, return or throw (notably try/finally). Absence of a
            // model is never evidence that an enclosing loop cannot exit.
            _ => Ok(NORMAL | ABRUPT | BREAK | CONTINUE),
        }
    }

    fn binding(&mut self, node: NodeId) -> Result<Option<FeatureId>, SnapshotError> {
        let node = self.normalized(node);
        if let Some(binding) = self.bindings.get(&node) {
            return Ok(binding.clone());
        }
        self.work.binding_cache_misses += 1;
        let binding = match self.snapshot.nodes[node.0 as usize].symbol {
            Some(symbol) => self
                .attribution
                .global(symbol, GlobalMeaning::Value)?
                .map(|binding| FeatureId {
                    library: binding.library().clone(),
                    name: binding.name().into(),
                }),
            None => None,
        };
        self.bindings.insert(node, binding.clone());
        Ok(binding)
    }

    fn probe(&mut self, node: NodeId) -> Result<Option<AvailabilityProbe>, SnapshotError> {
        if let Some(probe) = self.probes.get(&node) {
            return Ok(probe.clone());
        }
        let probe = self.probe_fact(node)?;
        self.probes.insert(node, probe.clone());
        Ok(probe)
    }

    fn probe_fact(&mut self, node: NodeId) -> Result<Option<AvailabilityProbe>, SnapshotError> {
        let snapshot = self.snapshot;
        let key = match walk::kind_of(snapshot, node) {
            Some(syntax::TYPE_OF_EXPRESSION) => walk::child(snapshot, node, "expression"),
            Some(syntax::BINARY_EXPRESSION)
                if binary_operator(snapshot, node) == Some(syntax::IN_KEYWORD) =>
            {
                let Some(right) = walk::child(snapshot, node, "right") else {
                    return Ok(None);
                };
                let right = self.normalized(right);
                let receiver = snapshot.nodes[right.0 as usize]
                    .symbol
                    .and_then(|symbol| snapshot.symbols.get(symbol.0 as usize));
                if receiver.is_none_or(|symbol| symbol.builtin != Some(BuiltinBinding::GlobalThis))
                {
                    return Ok(None);
                }
                walk::child(snapshot, node, "left")
                    .filter(|key| walk::kind_of(snapshot, *key) == Some(syntax::STRING_LITERAL))
            }
            _ => return Ok(None),
        };
        let Some(key) = key else { return Ok(None) };
        let feature = self.binding(key)?;
        let available = feature.as_ref().and_then(|feature| {
            *self
                .availability
                .entry(feature.clone())
                .or_insert_with(|| (self.available)(feature))
        });
        Ok(Some(AvailabilityProbe {
            node,
            feature,
            available,
        }))
    }

    fn probe_operand(&mut self, node: NodeId) -> Result<bool, SnapshotError> {
        self.work.probe_role_checks += 1;
        let Some(root) = self.context(node).probe_root else {
            return Ok(false);
        };
        let Some(binding) = self.binding(node)? else {
            return Ok(false);
        };
        Ok(self
            .probe(root)?
            .is_some_and(|probe| probe.feature == Some(binding)))
    }

    fn guard(&mut self, root: NodeId) -> Result<Option<bool>, SnapshotError> {
        if let Some(&answer) = self.guards.get(&root) {
            return Ok(answer);
        }
        let answer = match checked_guard(self.snapshot, root) {
            Some(answer) => Some(answer),
            None => self.profile_guard(root)?,
        };
        self.guards.insert(root, answer);
        Ok(answer)
    }

    /// Decisions that depend on the target's answer to an availability probe.
    fn profile_guard(&mut self, root: NodeId) -> Result<Option<bool>, SnapshotError> {
        let mut pending = vec![(root, false)];
        let mut active = std::collections::HashSet::new();
        while let Some((node, finish)) = pending.pop() {
            if self.profile_guards.contains_key(&node) {
                continue;
            }
            if finish {
                let answer = self.profile_guard_answer(node)?;
                self.profile_guards.insert(node, answer);
                active.remove(&node);
            } else {
                if !active.insert(node) {
                    return Err(invalid("cyclic guard syntax"));
                }
                pending.push((node, true));
                pending.extend(
                    self.snapshot.nodes[node.0 as usize]
                        .children
                        .iter()
                        .map(|child| (*child, false)),
                );
            }
        }
        Ok(self.profile_guards[&root])
    }

    fn profile_guard_answer(&mut self, node: NodeId) -> Result<Option<bool>, SnapshotError> {
        let snapshot = self.snapshot;
        let value = |slot| {
            walk::child(snapshot, node, slot)
                .and_then(|child| self.profile_guards.get(&child).copied().flatten())
        };
        let operator = binary_operator(snapshot, node);
        let composed = match walk::kind_of(snapshot, node) {
            Some(syntax::PARENTHESIZED_EXPRESSION) => value("expression"),
            Some(syntax::PREFIX_UNARY_EXPRESSION)
                if small(snapshot.nodes[node.0 as usize].data)
                    == syntax::prefix_operator::EXCLAMATION =>
            {
                value("operand").map(|value| !value)
            }
            Some(syntax::BINARY_EXPRESSION)
                if matches!(
                    operator,
                    Some(syntax::AMPERSAND_AMPERSAND_TOKEN | syntax::BAR_BAR_TOKEN)
                ) =>
            {
                let mut uses_profile = false;
                let answer = decided_boolean(snapshot, node, |leaf| {
                    if let Some(answer) = self.profile_guards.get(&leaf).copied().flatten() {
                        uses_profile = true;
                        Some(answer)
                    } else {
                        checked_boolean(snapshot, leaf)
                    }
                });
                answer.filter(|_| uses_profile)
            }
            Some(syntax::BINARY_EXPRESSION) if matches!(operator, Some(34..=37)) => {
                let Some(left) = walk::child(snapshot, node, "left") else {
                    return Ok(None);
                };
                let Some(right) = walk::child(snapshot, node, "right") else {
                    return Ok(None);
                };
                for (probe, literal) in [(left, right), (right, left)] {
                    if walk::kind_of(snapshot, probe) == Some(syntax::TYPE_OF_EXPRESSION)
                        && walk::kind_of(snapshot, literal) == Some(syntax::STRING_LITERAL)
                        && walk::text_of(snapshot, literal) == Some("undefined")
                    {
                        return Ok(self.probe(probe)?.and_then(|probe| probe.available).map(
                            |available| {
                                available
                                    == matches!(
                                        operator,
                                        Some(
                                            syntax::EXCLAMATION_EQUALS_TOKEN
                                                | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN
                                        )
                                    )
                            },
                        ));
                    }
                }
                None
            }
            Some(syntax::BINARY_EXPRESSION) => self.probe(node)?.and_then(|probe| probe.available),
            _ => None,
        };
        Ok(composed)
    }
}

fn checked_guard(snapshot: &SemanticSnapshot, node: NodeId) -> Option<bool> {
    decided_boolean(snapshot, node, |leaf| checked_boolean(snapshot, leaf))
}

fn binary_operator(snapshot: &SemanticSnapshot, node: NodeId) -> Option<u16> {
    walk::child(snapshot, node, "operatorToken").and_then(|token| walk::kind_of(snapshot, token))
}

fn small(data: NodeData) -> u8 {
    match data {
        NodeData::Children { small, .. } | NodeData::Flags { small } => small,
        NodeData::ListLength(_) => 0,
    }
}

fn invalid(message: &str) -> SnapshotError {
    SnapshotError::Project(message.into())
}

fn normalized_operands(
    snapshot: &SemanticSnapshot,
    first_node: usize,
) -> Result<(Vec<NodeId>, usize), SnapshotError> {
    let mut normalized = vec![None; snapshot.nodes.len() - first_node];
    let mut visits = 0;
    for index in first_node..snapshot.nodes.len() {
        let mut path = Vec::new();
        let mut at = NodeId(u32::try_from(index).map_err(|_| invalid("node arena is too large"))?);
        while normalized[at.0 as usize - first_node].is_none() {
            visits += 1;
            path.push(at);
            if path.len() > snapshot.nodes.len() {
                return Err(invalid("cyclic operand normalization"));
            }
            if walk::kind_of(snapshot, at) == Some(syntax::PARENTHESIZED_EXPRESSION)
                && let Some(child) = walk::child(snapshot, at, "expression")
            {
                at = child;
            } else {
                normalized[at.0 as usize - first_node] = Some(at);
            }
        }
        let target = normalized[at.0 as usize - first_node];
        for node in path {
            normalized[node.0 as usize - first_node] = target;
        }
    }
    Ok((normalized.into_iter().flatten().collect(), visits))
}

const NORMAL: u8 = 1;
const ABRUPT: u8 = 2;
const BREAK: u8 = 4;
const CONTINUE: u8 = 8;

fn function_like(kind: Option<u16>) -> bool {
    matches!(
        kind,
        Some(
            syntax::FUNCTION_DECLARATION
                | syntax::FUNCTION_EXPRESSION
                | syntax::ARROW_FUNCTION
                | syntax::METHOD_DECLARATION
                | syntax::CONSTRUCTOR
                | syntax::GET_ACCESSOR
                | syntax::SET_ACCESSOR
        )
    )
}
/// Whether `node` is the specifier of an `import(...)`.
fn specifies_a_dynamic_import(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    walk::parent(snapshot, node).is_some_and(|call| {
        crate::hir::lower::imports_dynamically(snapshot, call)
            && walk::children(snapshot, call).get(1) == Some(&node)
    })
}

fn definition_name(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    if snapshot.nodes[node.0 as usize]
        .symbol
        .and_then(|symbol| snapshot.symbols.get(symbol.0 as usize))
        .is_some_and(|symbol| symbol.declarations.contains(&node))
    {
        return true;
    }
    let Some(parent) = snapshot.nodes[node.0 as usize].parent else {
        return false;
    };
    walk::child(snapshot, parent, "name") == Some(node)
        && !matches!(
            walk::kind_of(snapshot, parent),
            Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT | syntax::PROPERTY_ACCESS_EXPRESSION)
        )
}
fn child_demand(snapshot: &SemanticSnapshot, from: NodeId, to: NodeId, demand: Demand) -> Demand {
    let kind = walk::kind_of(snapshot, from);
    if function_like(kind) {
        return if demand == Demand::Value
            && kind == Some(syntax::ARROW_FUNCTION)
            && walk::child(snapshot, from, "body") == Some(to)
            && walk::kind_of(snapshot, to) != Some(syntax::BLOCK)
        {
            Demand::Value
        } else {
            Demand::Definition
        };
    }
    if kind == Some(syntax::RETURN_STATEMENT) {
        return Demand::Value;
    }
    if matches!(kind, Some(syntax::CALL_EXPRESSION | syntax::NEW_EXPRESSION))
        && walk::child(snapshot, from, "arguments") == Some(to)
    {
        return Demand::Value;
    }
    if kind == Some(syntax::NEW_EXPRESSION)
        && demand == Demand::Value
        && walk::child(snapshot, from, "expression") == Some(to)
    {
        return Demand::Value;
    }
    if demand == Demand::Construct && kind == Some(syntax::PROPERTY_DECLARATION) {
        return Demand::Definition;
    }
    if snapshot.nodes[from.0 as usize].kind == NodeKind::List
        || matches!(
            kind,
            Some(
                syntax::VARIABLE_DECLARATION
                    | syntax::PARAMETER
                    | syntax::PROPERTY_DECLARATION
                    | syntax::CLASS_DECLARATION
                    | syntax::CLASS_EXPRESSION
                    | syntax::PROPERTY_ASSIGNMENT
                    | syntax::OBJECT_LITERAL_EXPRESSION
                    | syntax::ARRAY_LITERAL_EXPRESSION
                    | syntax::PARENTHESIZED_EXPRESSION
                    | syntax::AS_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
                    | syntax::SATISFIES_EXPRESSION
                    | syntax::CONDITIONAL_EXPRESSION
            )
        )
    {
        demand
    } else {
        Demand::Definition
    }
}

fn ordered<T: Ord>(values: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut values: Vec<_> = values.into_iter().collect();
    values.sort_unstable();
    values.dedup();
    values
}

fn ordered_features(features: HashMap<FeatureId, Vec<FeatureWitness>>) -> Vec<ReachedFeature> {
    let mut features: Vec<_> = features
        .into_iter()
        .map(|(feature, mut witnesses)| {
            witnesses.sort_by_key(|w| {
                (
                    w.location.file.0,
                    w.location.span.start,
                    w.location.span.end,
                    w.node.0,
                    w.use_kind,
                )
            });
            ReachedFeature { feature, witnesses }
        })
        .collect();
    features.sort_by(|left, right| left.feature.order().cmp(&right.feature.order()));
    features
}
