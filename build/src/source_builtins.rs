//! Select and bind checked source implementations before HIR lowering.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use crate::features::{
    Builtins, Demand, FeatureId, Platform, Profile, ProviderKey, ProviderKind, Requirements,
    ResolutionError, Target, Use,
};
use anyhow::{Context, Result, anyhow, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir::features::{ModuleEvaluation, reached_requirements};
use nts_frontend_ts::{
    Frontend,
    planning::{BundledProject, BundledSource},
};
use nts_semantic_schema::{
    ModuleId, NodeId, SemanticSnapshot, SymbolFlags, SymbolId, TypeId, TypeKind,
    schema::{SourceBuiltinCall, SourceBuiltinModule},
    syntax, walk,
};

macro_rules! ecmascript_source {
    ($path:literal) => {
        (
            $path,
            include_str!(concat!("../../runtime/ecmascript/", $path)),
        )
    };
}

const ECMASCRIPT_DATE: &[(&str, &str)] = &[
    ecmascript_source!("src/date/provider.ts"),
    ecmascript_source!("src/date/calendar.ts"),
    ecmascript_source!("src/date/format.ts"),
];

const INSPECT_PACKAGE: &str = "@nts/node-inspect";
const INSPECT_ENTRY: &str = "node/util/src/inspect-compiled.ts";
const INSPECT_SOURCES: SourceClosure = &[
    (
        INSPECT_ENTRY,
        include_str!("../../runtime/node/util/src/inspect-compiled.ts"),
    ),
    (
        "node/util/src/inspect-layout.ts",
        include_str!("../../runtime/node/util/src/inspect-layout.ts"),
    ),
    (
        "node/util/src/inspect-text.ts",
        include_str!("../../runtime/node/util/src/inspect-text.ts"),
    ),
    (
        "node/util/src/width-columns.ts",
        include_str!("../../runtime/node/util/src/width-columns.ts"),
    ),
    (
        "node/util/src/format-scan.ts",
        include_str!("../../runtime/node/util/src/format-scan.ts"),
    ),
    (
        "ecmascript/src/date/calendar.ts",
        include_str!("../../runtime/ecmascript/src/date/calendar.ts"),
    ),
    (
        "ecmascript/src/date/format.ts",
        include_str!("../../runtime/ecmascript/src/date/format.ts"),
    ),
];

/// The entry module of the `Temporal` namespace and its import closure, which
/// the frontend checks whole: a file missing here is a capture error.
const ECMASCRIPT_TEMPORAL: &[(&str, &str)] = &[
    ecmascript_source!("src/temporal/provider.ts"),
    ecmascript_source!("src/date/calendar.ts"),
    ecmascript_source!("src/date/format.ts"),
    ecmascript_source!("src/temporal/arithmetic-calendar.ts"),
    ecmascript_source!("src/temporal/calendar-context.ts"),
    ecmascript_source!("src/temporal/calendar-data.ts"),
    ecmascript_source!("src/temporal/calendar-date.ts"),
    ecmascript_source!("src/temporal/calendar-environment.ts"),
    ecmascript_source!("src/temporal/calendar-eras.ts"),
    ecmascript_source!("src/temporal/calendar-id.ts"),
    ecmascript_source!("src/temporal/calendar-identifier.ts"),
    ecmascript_source!("src/temporal/calendar-month-code.ts"),
    ecmascript_source!("src/temporal/calendar-month-index.ts"),
    ecmascript_source!("src/temporal/calendar-year.ts"),
    ecmascript_source!("src/temporal/date-duration.ts"),
    ecmascript_source!("src/temporal/date-fields.ts"),
    ecmascript_source!("src/temporal/date-time-duration.ts"),
    ecmascript_source!("src/temporal/date-time-fields.ts"),
    ecmascript_source!("src/temporal/duration.ts"),
    ecmascript_source!("src/temporal/exact.ts"),
    ecmascript_source!("src/temporal/hebrew-calendar.ts"),
    ecmascript_source!("src/temporal/instant-object.ts"),
    ecmascript_source!("src/temporal/instant.ts"),
    ecmascript_source!("src/temporal/iso-date.ts"),
    ecmascript_source!("src/temporal/iso-fields.ts"),
    ecmascript_source!("src/temporal/iso-parser.ts"),
    ecmascript_source!("src/temporal/iso-time.ts"),
    ecmascript_source!("src/temporal/lunisolar-calendar.ts"),
    ecmascript_source!("src/temporal/lunisolar-cycle.ts"),
    ecmascript_source!("src/temporal/lunisolar-data.ts"),
    ecmascript_source!("src/temporal/lunisolar-table.ts"),
    ecmascript_source!("src/temporal/month-code.ts"),
    ecmascript_source!("src/temporal/month-day-reference.ts"),
    ecmascript_source!("src/temporal/options.ts"),
    ecmascript_source!("src/temporal/plain-calendar.ts"),
    ecmascript_source!("src/temporal/plain-date-time.ts"),
    ecmascript_source!("src/temporal/plain-date.ts"),
    ecmascript_source!("src/temporal/plain-month-day.ts"),
    ecmascript_source!("src/temporal/plain-time.ts"),
    ecmascript_source!("src/temporal/plain-year-month.ts"),
    ecmascript_source!("src/temporal/relative-calendar.ts"),
    ecmascript_source!("src/temporal/umalqura-calendar.ts"),
    ecmascript_source!("src/temporal/zone-id.ts"),
    ecmascript_source!("src/temporal/zone-like.ts"),
    ecmascript_source!("src/temporal/zoned-arithmetic.ts"),
    ecmascript_source!("src/temporal/zoned-date-time.ts"),
    ecmascript_source!("src/temporal/zoned-difference.ts"),
    ecmascript_source!("src/temporal/zoned-time.ts"),
    ecmascript_source!("src/time/locale-source.ts"),
    ecmascript_source!("src/time/offset-zone-id.ts"),
    ecmascript_source!("src/time/provider.ts"),
    ecmascript_source!("src/time/zone-data.ts"),
    ecmascript_source!("src/time/zone-rules.ts"),
];

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    package: String,
    path: String,
    export: String,
    instance: bool,
}

type Calls = BTreeMap<NodeId, Entry>;

/// The entry module that supplies a library namespace, and what it claims.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Namespace {
    package: String,
    path: String,
    members: Vec<String>,
}

/// What one round of selection binds: calls to source functions, and library
/// namespaces, by their global symbol, to source modules.
#[derive(Debug, Default)]
struct Chosen {
    calls: Calls,
    namespaces: BTreeMap<SymbolId, Namespace>,
    inspections: BTreeSet<NodeId>,
}

impl Chosen {
    fn is_empty(&self) -> bool {
        self.calls.is_empty() && self.namespaces.is_empty() && self.inspections.is_empty()
    }

    /// The entry modules this round needs captured.
    fn entries(&self) -> BTreeSet<(&str, &str)> {
        let calls = self
            .calls
            .values()
            .map(|entry| (entry.package.as_str(), entry.path.as_str()));
        let namespaces = self
            .namespaces
            .values()
            .map(|entry| (entry.package.as_str(), entry.path.as_str()));
        calls.chain(namespaces).collect()
    }
}

struct Selection<'a> {
    builtins: &'a Builtins,
    features: BTreeMap<&'a str, Vec<&'a FeatureId>>,
    target: SourceTarget<'a>,
    sources: fn(&str, &str) -> Option<SourceClosure>,
}

struct ProviderPlan {
    root: Utf8PathBuf,
    pending: Chosen,
    implementations: BTreeMap<FeatureId, (String, String)>,
    exports: BTreeSet<(ModuleId, SymbolId)>,
    first_provider_node: usize,
    first_provider_symbol: usize,
}

type Round = Option<(BundledProject, ProviderPlan)>;

static CATALOGUE: std::sync::OnceLock<Result<Builtins, String>> = std::sync::OnceLock::new();

/// Provider selection is tied to the artifact's platform and profile.
#[derive(Debug, Clone, Copy)]
pub struct SourceTarget<'a> {
    pub profile: &'a str,
    pub platform: Platform<'a>,
}

impl<'a> SourceTarget<'a> {
    #[must_use]
    pub const fn host(backend: &'a str) -> Self {
        let jvm = matches!(backend.as_bytes(), b"jvm");
        let os = if jvm { "jvm" } else { std::env::consts::OS };
        Self {
            profile: if jvm { "jvm" } else { "native" },
            platform: Platform {
                id: os,
                backend,
                os,
                arch: Some(std::env::consts::ARCH),
                minimum_version: None,
            },
        }
    }
}

impl<'a> From<&'a crate::config::Target> for SourceTarget<'a> {
    fn from(target: &'a crate::config::Target) -> Self {
        Self {
            profile: &target.profile,
            platform: target.into(),
        }
    }
}

/// Startup always runs. Library entry modules and explicit entries can also
/// contribute externally callable roots.
#[derive(Debug, Clone, Copy, Default)]
struct SourceRoots<'a> {
    pub entry_uris: &'a [String],
    /// None selects every published name, an empty slice only startup.
    pub exported_names: Option<&'a [String]>,
}

impl SourceRoots<'_> {
    fn symbols(self, snapshot: &SemanticSnapshot) -> Vec<nts_semantic_schema::SymbolId> {
        if self.exported_names == Some(&[]) {
            return Vec::new();
        }
        let imported: BTreeSet<_> = snapshot
            .modules
            .iter()
            .flat_map(|module| module.imports.iter().map(|id| id.0 as usize))
            .collect();
        snapshot
            .modules
            .iter()
            .enumerate()
            .filter(|(index, module)| {
                let source = &snapshot.sources[module.file.0 as usize];
                source.bundled.is_none()
                    && if self.entry_uris.is_empty() {
                        !imported.contains(index)
                    } else {
                        self.entry_uris.contains(&source.uri)
                    }
            })
            .flat_map(|(_, module)| {
                module
                    .exports
                    .iter()
                    .filter(|(name, _)| {
                        self.exported_names.is_none_or(|names| names.contains(name))
                    })
                    .map(|(_, symbol)| *symbol)
            })
            .collect()
    }
}

/// Capture the program and the selected source implementations together.
///
/// # Errors
/// Capture failed or the selected provider does not export its claimed entry.
pub fn capture(
    source: &mut Frontend,
    config: &Utf8Path,
    target: SourceTarget<'_>,
    entry_uris: impl FnOnce(&SemanticSnapshot) -> Vec<String> + Send,
    exported_names: Option<&[String]>,
) -> Result<SemanticSnapshot> {
    let builtins = CATALOGUE
        .get_or_init(Builtins::load)
        .as_ref()
        .map_err(|error| anyhow!("the compiler's provider catalogue: {error}"))?;
    let selection = Selection {
        builtins,
        features: source_features(builtins),
        target,
        sources: source_closure,
    };
    selection.capture(source, config, entry_uris, exported_names)
}

impl Selection<'_> {
    fn capture(
        &self,
        source: &mut Frontend,
        config: &Utf8Path,
        entry_uris: impl FnOnce(&SemanticSnapshot) -> Vec<String> + Send,
        exported_names: Option<&[String]>,
    ) -> Result<SemanticSnapshot> {
        source.snapshot_with_source_providers(
            config,
            |snapshot| self.plan(snapshot, entry_uris, exported_names),
            |snapshot, plan| self.advance(snapshot, plan),
        )
    }

    fn plan(
        &self,
        snapshot: &SemanticSnapshot,
        entry_uris: impl FnOnce(&SemanticSnapshot) -> Vec<String>,
        exported_names: Option<&[String]>,
    ) -> Result<Round> {
        if !self.has_candidates(&snapshot.symbols) {
            return Ok(None);
        }
        let uris = entry_uris(snapshot);
        let roots = SourceRoots {
            entry_uris: &uris,
            exported_names,
        };
        let evaluation = ModuleEvaluation::of(snapshot);
        let mut implementations = BTreeMap::new();
        let chosen = self.select(
            snapshot,
            roots.symbols(snapshot),
            &evaluation,
            evaluation.startup().iter().copied(),
            &mut implementations,
        )?;
        if chosen.is_empty() {
            return Ok(None);
        }
        let root = provider_root(snapshot)?;
        let project = self.bundled(&root, &chosen, snapshot)?;
        Ok(Some((
            project,
            ProviderPlan {
                root,
                pending: chosen,
                implementations,
                exports: BTreeSet::new(),
                first_provider_node: snapshot.nodes.len(),
                first_provider_symbol: snapshot.symbols.len(),
            },
        )))
    }

    fn advance(&self, snapshot: &mut SemanticSnapshot, mut plan: ProviderPlan) -> Result<Round> {
        loop {
            let pending = std::mem::take(&mut plan.pending);
            plan.exports.extend(install(snapshot, &plan.root, pending)?);
            if !self.has_candidates(&snapshot.symbols[plan.first_provider_symbol..]) {
                return Ok(None);
            }
            let evaluation = ModuleEvaluation::from_node(snapshot, plan.first_provider_node);
            plan.pending = self.select(
                snapshot,
                plan.exports.iter().map(|(_, symbol)| *symbol),
                &evaluation,
                provider_initializers(snapshot, &plan.exports),
                &mut plan.implementations,
            )?;
            if plan.pending.is_empty() {
                return Ok(None);
            }
            let project = self.bundled(&plan.root, &plan.pending, snapshot)?;
            if project.sources.keys().any(|path| {
                !snapshot
                    .sources
                    .iter()
                    .any(|s| s.bundled.is_some() && s.display_path == *path)
            }) {
                return Ok(Some((project, plan)));
            }
        }
    }

    fn has_candidates(&self, symbols: &[nts_semantic_schema::SymbolRecord]) -> bool {
        symbols.iter().any(|symbol| {
            (symbol.flags.contains(SymbolFlags::GLOBAL_VALUE)
                || symbol.flags.contains(SymbolFlags::GLOBAL_TYPE))
                && symbol
                    .name
                    .public_name()
                    .is_some_and(|name| self.features.contains_key(name) || name == "console")
        })
    }

    fn select(
        &self,
        snapshot: &SemanticSnapshot,
        roots: impl IntoIterator<Item = SymbolId>,
        evaluation: &ModuleEvaluation,
        nodes: impl IntoIterator<Item = NodeId>,
        implementations: &mut BTreeMap<FeatureId, (String, String)>,
    ) -> Result<Chosen> {
        let profile = self
            .builtins
            .profile(self.target.profile)
            .map_err(|error| anyhow!("{error}"))?;
        let target = self
            .builtins
            .target(&self.target.platform, profile)
            .map_err(|error| anyhow!("{error}"))?;
        // Redeclared library values stay with lowering, which diagnoses their
        // uses independently of source-provider selection.
        let reached = reached_requirements(snapshot, roots, evaluation, nodes)?;
        let mut chosen = Chosen::default();
        for reached in &reached {
            let name = &reached.feature.name;
            if name == "console" && !has_inspect(snapshot) {
                chosen
                    .inspections
                    .extend(reached.direct_calls(snapshot).into_iter().filter_map(
                        |(site, member)| {
                            (member == "log" && inspects_aggregate(snapshot, site)).then_some(site)
                        },
                    ));
            }
            let key = feature_name(&reached.feature);
            let Some(feature) = self
                .features
                .get(name.as_str())
                .and_then(|ids| ids.iter().copied().find(|id| id.as_str() == key))
            else {
                continue;
            };
            let catalogue = (self.builtins, &target, profile);
            if let Some(global) = library_namespace(snapshot, &reached.feature) {
                if !implementations.contains_key(feature)
                    && let Some(namespace) = source_namespace(catalogue, feature)?
                    && takes_a_member(&reached.demand(snapshot).members, &namespace.members)
                {
                    implementations.insert(
                        feature.clone(),
                        (namespace.package.clone(), namespace.path.clone()),
                    );
                    chosen.namespaces.insert(global, namespace);
                }
                continue;
            }
            collect_calls(
                snapshot,
                reached,
                catalogue,
                feature,
                implementations,
                &mut chosen.calls,
            )?;
        }
        Ok(chosen)
    }

    fn bundled(
        &self,
        root: &Utf8Path,
        chosen: &Chosen,
        snapshot: &SemanticSnapshot,
    ) -> Result<BundledProject> {
        let mut sources = BTreeMap::new();
        if !chosen.inspections.is_empty() {
            for &(path, text) in INSPECT_SOURCES {
                sources.insert(
                    source_path(root, INSPECT_PACKAGE, path),
                    BundledSource {
                        provider: INSPECT_PACKAGE.to_owned(),
                        text: text.to_owned(),
                    },
                );
            }
        }
        for (package, path) in chosen.entries() {
            let closure = (self.sources)(package, path).with_context(|| {
                format!("source provider {package} has no bundled closure for {path}")
            })?;
            for &(path, text) in closure {
                sources.insert(
                    source_path(root, package, path),
                    BundledSource {
                        provider: package.to_owned(),
                        text: text.to_owned(),
                    },
                );
            }
        }
        let namespaces = chosen
            .namespaces
            .keys()
            .chain(snapshot.source_builtin_modules.keys())
            .filter_map(|global| snapshot.symbols[global.0 as usize].name.public_name())
            .map(str::to_owned)
            .collect();
        Ok(BundledProject {
            root: root.to_owned(),
            sources,
            namespaces,
        })
    }
}

fn has_inspect(snapshot: &SemanticSnapshot) -> bool {
    snapshot.sources.iter().any(|source| {
        source
            .bundled
            .as_ref()
            .is_some_and(|text| text.provider == INSPECT_PACKAGE)
    })
}

fn inspects_aggregate(snapshot: &SemanticSnapshot, site: NodeId) -> bool {
    let Some(arguments) = walk::child(snapshot, site, "arguments") else {
        return false;
    };
    let arguments = walk::children(snapshot, arguments);
    let format = arguments.len() > 1
        && arguments.first().is_some_and(|&first| {
            let first = walk::through_value_wrappers(snapshot, first).unwrap_or(first);
            let dynamic = snapshot
                .node_types
                .get(&first)
                .is_some_and(|ty| matches!(snapshot.types[ty.0 as usize].kind, TypeKind::String));
            dynamic
                || snapshot.nodes[first.0 as usize]
                    .text
                    .as_ref()
                    .is_some_and(|text| {
                        let units = text.utf16();
                        units
                            .windows(2)
                            .any(|pair| pair[0] == u16::from(b'%') && matches!(pair[1], 79 | 111))
                    })
        });
    format
        || arguments.into_iter().any(|argument| {
            let value = walk::through_value_wrappers(snapshot, argument).unwrap_or(argument);
            if snapshot.node_types.get(&value).is_some_and(|ty| {
                matches!(
                    snapshot.types[ty.0 as usize].kind,
                    TypeKind::Null | TypeKind::Undefined | TypeKind::Void
                )
            }) {
                return false;
            }
            [argument, value].into_iter().any(|node| {
                snapshot.node_types.get(&node).is_some_and(|ty| {
                    inspect_shape(snapshot, *ty)
                        || matches!(&snapshot.types[ty.0 as usize].kind, TypeKind::Union(members)
                            if members.iter().any(|ty| inspect_shape(snapshot, *ty)))
                })
            })
        })
}

fn inspect_shape(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    if snapshot.index_signatures.contains_key(&ty) {
        return true;
    }
    let provided = snapshot.provided_name(ty);
    if provided.is_some_and(|name| {
        name == "ArrayBuffer" || nts_core::hir::builtin::typed_array_kind(name).is_some()
    }) || matches!(
        provided,
        Some(
            "Map"
                | "Date"
                | "RegExp"
                | "ReadonlyMap"
                | "Set"
                | "ReadonlySet"
                | "Error"
                | "TypeError"
                | "RangeError"
                | "ReferenceError"
                | "SyntaxError"
                | "URIError"
                | "EvalError"
                | "AggregateError"
        )
    ) {
        return true;
    }
    let record = &snapshot.types[ty.0 as usize];
    match &record.kind {
        TypeKind::Array(_) | TypeKind::Tuple(_) | TypeKind::Function(_) => true,
        TypeKind::Object { .. } => !record.symbol.is_some_and(|symbol| {
            let symbol = &snapshot.symbols[symbol.0 as usize];
            symbol.flags.contains(SymbolFlags::CLASS) && symbol.declarations.is_empty()
        }),
        _ => false,
    }
}

/// Where the bundled sources sit in the captured program: beside its first
/// own root, under a folder no disk holds.
fn provider_root(snapshot: &SemanticSnapshot) -> Result<Utf8PathBuf> {
    let own = |source: &&nts_diagnostics::SourceFile| {
        source.bundled.is_none() && !nts_core::reachability::is_declaration_file(&source.uri)
    };
    let source = snapshot
        .sources
        .iter()
        .filter(own)
        .find(|source| source.root)
        .or_else(|| snapshot.sources.iter().find(own))
        .context("a program with a builtin use has no source of its own")?;
    Ok(source
        .display_path
        .parent()
        .context("builtin use has no source directory")?
        .join(".nts/builtin-providers"))
}

/// The global symbol of a feature the library declares as a namespace, as
/// `Temporal`: its members are classes and functions of their own, not
/// operations over a value the compiler lays out.
fn library_namespace(
    snapshot: &SemanticSnapshot,
    feature: &nts_core::hir::features::FeatureId,
) -> Option<SymbolId> {
    let at = snapshot.symbols.iter().position(|symbol| {
        symbol.flags.contains(SymbolFlags::MODULE)
            && symbol.flags.contains(SymbolFlags::GLOBAL_VALUE)
            && symbol.name.is_name(&feature.name)
            && symbol.value_library() == Some(&feature.library)
    })?;
    u32::try_from(at).ok().map(SymbolId)
}

/// Whether a program takes one of the claimed members of a namespace. A use
/// of any other member, or of the namespace alone, needs nothing of it.
fn takes_a_member(taken: &BTreeSet<String>, claimed: &[String]) -> bool {
    taken
        .iter()
        .any(|member| claimed.iter().any(|claimed| claimed == member))
}

/// The module that supplies `feature`, a library namespace, for this target.
fn source_namespace(
    (builtins, target, profile): (&Builtins, &Target, &Profile),
    feature: &FeatureId,
) -> Result<Option<Namespace>> {
    let requirements = BTreeMap::from([(feature.clone(), Demand::default())]);
    let Some((package, path, key)) =
        selected_source(builtins, target, profile, feature, &requirements)?
    else {
        return Ok(None);
    };
    let members = builtins
        .candidates
        .iter()
        .find(|candidate| candidate.key == key)
        .and_then(|candidate| candidate.claim.members.clone())
        .with_context(|| format!("the source provider of {feature} claims no members"))?;
    Ok(Some(Namespace {
        package,
        path,
        members: members.into_iter().collect(),
    }))
}

/// A reached feature's identity, as manifests name it.
#[must_use]
pub fn feature_name(feature: &nts_core::hir::features::FeatureId) -> String {
    use nts_semantic_schema::Library;
    match &feature.library {
        Library::Es => format!("es:{}", feature.name),
        Library::Dom => format!("web:{}", feature.name),
        Library::Node => format!("node:{}", feature.name),
        Library::Package(package) => format!("{package}:{}", feature.name),
    }
}

fn source_features(builtins: &Builtins) -> BTreeMap<&str, Vec<&FeatureId>> {
    let mut features: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for candidate in &builtins.candidates {
        if matches!(candidate.claim.kind, ProviderKind::Source(_))
            && let Some((_, name)) = candidate.key.feature.as_str().split_once(':')
        {
            features
                .entry(name)
                .or_default()
                .push(&candidate.key.feature);
        }
    }
    features
}

fn collect_calls(
    snapshot: &SemanticSnapshot,
    reached: &nts_core::hir::features::ReachedFeature,
    (builtins, target, profile): (&Builtins, &Target, &Profile),
    feature: &FeatureId,
    implementations: &mut BTreeMap<FeatureId, (String, String)>,
    calls: &mut Calls,
) -> Result<()> {
    let mut choices = BTreeMap::new();
    for (site, member) in reached.direct_calls(snapshot) {
        if snapshot.source_builtin_calls.contains_key(&site) {
            continue;
        }
        let entry = match choices.entry(member) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(slot) => {
                let choice = source_entry(
                    builtins,
                    target,
                    profile,
                    feature,
                    &reached.feature.name,
                    slot.key(),
                )?;
                slot.insert(choice)
            }
        };
        let Some(entry) = entry else { continue };
        let selected = (entry.package.clone(), entry.path.clone());
        ensure!(
            implementations
                .get(feature)
                .is_none_or(|first| first == &selected),
            "{feature} resolved to multiple source implementations in one program"
        );
        implementations.entry(feature.clone()).or_insert(selected);
        ensure!(
            snapshot.call_targets.contains_key(&site),
            "a call to {feature} has no checked signature"
        );
        calls.insert(site, entry.clone());
    }
    Ok(())
}

fn source_entry(
    builtins: &Builtins,
    target: &Target,
    profile: &Profile,
    feature: &FeatureId,
    global: &str,
    member: &str,
) -> Result<Option<Entry>> {
    let mut demand = Demand::default();
    let export = if member.is_empty() {
        demand.uses.insert(Use::Call);
        global.to_owned()
    } else {
        demand.members.insert(member.to_owned());
        format!("{global}${}", member.replace('.', "$"))
    };
    let requirements = BTreeMap::from([(feature.clone(), demand)]);
    Ok(
        selected_source(builtins, target, profile, feature, &requirements)?.map(
            |(package, path, _)| Entry {
                package,
                path,
                export,
                instance: member.starts_with("prototype."),
            },
        ),
    )
}

/// The package and entry path of the source provider these requirements
/// choose, or `None` where the target has none for them.
fn selected_source(
    builtins: &Builtins,
    target: &Target,
    profile: &Profile,
    feature: &FeatureId,
    requirements: &Requirements,
) -> Result<Option<(String, String, ProviderKey)>> {
    let plan = match builtins.resolve(target, profile, requirements) {
        Ok(plan) => plan,
        Err(ResolutionError::NoSolution { .. } | ResolutionError::UnsupportedTarget { .. }) => {
            return Ok(None);
        }
        Err(error) => return Err(anyhow!("{feature}: {}", crate::features::describe(&error))),
    };
    let selected = &plan.selected[feature];
    let ProviderKind::Source(path) = &selected.implementation else {
        return Ok(None);
    };
    let path = path
        .strip_prefix("./")
        .context("source provider path must be package-relative")?
        .to_owned();
    Ok(Some((
        selected.provider.package.clone(),
        path,
        selected.provider.clone(),
    )))
}

fn source_path(root: &Utf8Path, package: &str, path: &str) -> Utf8PathBuf {
    root.join(package).join(path)
}

type SourceClosure = &'static [(&'static str, &'static str)];

fn source_closure(package: &str, path: &str) -> Option<SourceClosure> {
    match (package, path) {
        ("@nts/ecmascript", "src/date/provider.ts") => Some(ECMASCRIPT_DATE),
        ("@nts/ecmascript", "src/temporal/provider.ts") => Some(ECMASCRIPT_TEMPORAL),
        _ => None,
    }
}

fn inspection_imports(
    snapshot: &SemanticSnapshot,
    root: &Utf8Path,
    modules: &BTreeMap<&Utf8PathBuf, usize>,
    sites: BTreeSet<NodeId>,
) -> Result<BTreeSet<(usize, ModuleId)>> {
    let mut imports = BTreeSet::new();
    if sites.is_empty() {
        return Ok(imports);
    }
    let path = source_path(root, INSPECT_PACKAGE, INSPECT_ENTRY);
    let module = *modules
        .get(&path)
        .with_context(|| format!("source provider omitted {path}"))?;
    let entry = ModuleId(u32::try_from(module)?);
    for node in sites {
        let source =
            &snapshot.sources[snapshot.nodes[node.0 as usize].origin.location.file.0 as usize];
        let caller = *modules
            .get(&source.display_path)
            .context("console call has no module")?;
        if caller != module {
            imports.insert((caller, entry));
        }
    }
    Ok(imports)
}

fn install(
    snapshot: &mut SemanticSnapshot,
    root: &Utf8Path,
    chosen: Chosen,
) -> Result<BTreeSet<(ModuleId, SymbolId)>> {
    let modules: BTreeMap<_, _> = snapshot
        .modules
        .iter()
        .enumerate()
        .map(|(index, module)| {
            (
                &snapshot.sources[module.file.0 as usize].display_path,
                index,
            )
        })
        .collect();
    let mut exports = BTreeMap::new();
    let mut imports = inspection_imports(snapshot, root, &modules, chosen.inspections)?;
    let mut roots = BTreeSet::new();
    for (node, binding) in chosen.calls {
        let (module, function, export) = if let Some(&entry) = exports.get(&binding) {
            entry
        } else {
            let entry = resolve_export(snapshot, root, &modules, &binding)?;
            exports.insert(binding.clone(), entry);
            entry
        };
        let entry_module = ModuleId(u32::try_from(module)?);
        roots.insert((entry_module, export));
        let source =
            &snapshot.sources[snapshot.nodes[node.0 as usize].origin.location.file.0 as usize];
        let caller = *modules
            .get(&source.display_path)
            .context("builtin call has no module")?;
        if caller != module {
            imports.insert((caller, entry_module));
        }
        snapshot.source_builtin_calls.insert(
            node,
            SourceBuiltinCall {
                function,
                instance: binding.instance,
            },
        );
    }
    let mut namespaces = Vec::new();
    for (global, namespace) in chosen.namespaces {
        let path = source_path(root, &namespace.package, &namespace.path);
        let module = *modules
            .get(&path)
            .with_context(|| format!("source provider omitted {path}"))?;
        let entry_module = ModuleId(u32::try_from(module)?);
        for member in &namespace.members {
            let class = exported_class(snapshot, module, member)
                .with_context(|| format!("source provider {path} exports no class for {member}"))?;
            roots.insert((entry_module, class));
        }
        // The namespace is a global: any module of the program can name it
        // while it is evaluated, so its classes are evaluated before them all.
        for (caller, record) in snapshot.modules.iter().enumerate() {
            let source = &snapshot.sources[record.file.0 as usize];
            if source.bundled.is_none() && !nts_core::reachability::is_declaration_file(&source.uri)
            {
                imports.insert((caller, entry_module));
            }
        }
        namespaces.push((
            global,
            SourceBuiltinModule {
                module: entry_module,
                members: namespace.members,
            },
        ));
    }
    snapshot.source_builtin_modules.extend(namespaces);
    for (caller, module) in imports.into_iter().rev() {
        let imports = &mut snapshot.modules[caller].imports;
        if !imports.contains(&module) {
            imports.insert(0, module);
        }
    }
    Ok(roots)
}

/// Source imports of selected entries are evaluated with those entries.
/// A file reachable only through a dynamic import enters through the
/// feature walk's evaluation edge at the reached import call.
fn provider_initializers(
    snapshot: &SemanticSnapshot,
    exports: &BTreeSet<(ModuleId, SymbolId)>,
) -> Vec<NodeId> {
    let mut pending = exports
        .iter()
        .map(|(module, _)| *module)
        .collect::<Vec<_>>();
    let mut seen = BTreeSet::new();
    let mut roots = Vec::new();
    while let Some(module) = pending.pop() {
        if seen.insert(module) {
            let module = &snapshot.modules[module.0 as usize];
            pending.extend(module.imports.iter().copied());
            roots.push(module.root);
        }
    }
    roots
}

/// The class a provider's entry module exports as `name`.
fn exported_class(snapshot: &SemanticSnapshot, module: usize, name: &str) -> Option<SymbolId> {
    let (_, symbol) = snapshot.modules[module]
        .exports
        .iter()
        .find(|(export, _)| export == name)?;
    let class = walk::denoted(snapshot, *symbol);
    snapshot.symbols[class.0 as usize]
        .declarations
        .iter()
        .any(|&node| walk::kind_of(snapshot, node) == Some(syntax::CLASS_DECLARATION))
        .then_some(class)
}

fn resolve_export(
    snapshot: &SemanticSnapshot,
    root: &Utf8Path,
    modules: &BTreeMap<&Utf8PathBuf, usize>,
    entry: &Entry,
) -> Result<(usize, NodeId, SymbolId)> {
    let path = source_path(root, &entry.package, &entry.path);
    let module = *modules
        .get(&path)
        .with_context(|| format!("source provider omitted {path}"))?;
    let missing = || {
        anyhow!(
            "source provider {path} has no function body for {}",
            entry.export
        )
    };
    let (_, mut symbol) = *snapshot.modules[module]
        .exports
        .iter()
        .find(|(name, _)| name == &entry.export)
        .ok_or_else(missing)?;
    for _ in 0..snapshot.symbols.len() {
        let record = &snapshot.symbols[symbol.0 as usize];
        if let Some(target) = record.aliased {
            symbol = target;
            continue;
        }
        let function = record
            .declarations
            .iter()
            .copied()
            .find(|&node| {
                walk::kind_of(snapshot, node) == Some(syntax::FUNCTION_DECLARATION)
                    && walk::child(snapshot, node, "body").is_some()
            })
            .ok_or_else(missing)?;
        return Ok((module, function, symbol));
    }
    Err(missing())
}
