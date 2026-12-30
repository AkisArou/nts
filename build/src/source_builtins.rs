//! Select and bind checked source implementations before HIR lowering.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use crate::features::{
    Builtins, Demand, FeatureId, Platform, Profile, ProviderKind, ResolutionError, Target, Use,
};
use anyhow::{Context, Result, anyhow, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir::features::{ModuleEvaluation, reached_requirements};
use nts_frontend_ts::{
    Frontend,
    planning::{BundledProject, BundledSource},
};
use nts_semantic_schema::{
    ModuleId, NodeId, SemanticSnapshot, SymbolFlags, SymbolId, schema::SourceBuiltinCall, syntax,
    walk,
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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Entry {
    package: String,
    path: String,
    export: String,
    instance: bool,
}

type Calls = BTreeMap<NodeId, Entry>;

struct Selection<'a> {
    builtins: &'a Builtins,
    features: BTreeMap<&'a str, Vec<&'a FeatureId>>,
    target: SourceTarget<'a>,
    sources: fn(&str, &str) -> Option<SourceClosure>,
}

struct ProviderPlan {
    root: Utf8PathBuf,
    pending: Calls,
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
        let calls = self.select(
            snapshot,
            roots.symbols(snapshot),
            &evaluation,
            evaluation.startup().iter().copied(),
            &mut implementations,
        )?;
        let Some(first) = calls.keys().next() else {
            return Ok(None);
        };
        let caller =
            &snapshot.sources[snapshot.nodes[first.0 as usize].origin.location.file.0 as usize];
        let root = snapshot
            .sources
            .iter()
            .find(|source| {
                source.root
                    && source.bundled.is_none()
                    && !nts_core::reachability::is_declaration_file(&source.uri)
            })
            .unwrap_or(caller)
            .display_path
            .parent()
            .context("builtin call has no source directory")?
            .join(".nts/builtin-providers");
        let sources = self.bundled(&root, &calls)?;
        Ok(Some((
            BundledProject {
                root: root.clone(),
                sources,
            },
            ProviderPlan {
                root,
                pending: calls,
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
            let sources = self.bundled(&plan.root, &plan.pending)?;
            if sources.keys().any(|path| {
                !snapshot
                    .sources
                    .iter()
                    .any(|s| s.bundled.is_some() && s.display_path == *path)
            }) {
                return Ok(Some((
                    BundledProject {
                        root: plan.root.clone(),
                        sources,
                    },
                    plan,
                )));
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
                    .is_some_and(|name| self.features.contains_key(name))
        })
    }

    fn select(
        &self,
        snapshot: &SemanticSnapshot,
        roots: impl IntoIterator<Item = SymbolId>,
        evaluation: &ModuleEvaluation,
        nodes: impl IntoIterator<Item = NodeId>,
        implementations: &mut BTreeMap<FeatureId, (String, String)>,
    ) -> Result<Calls> {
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
        let mut calls = BTreeMap::new();
        for reached in &reached {
            let name = &reached.feature.name;
            let key = feature_name(&reached.feature);
            let Some(feature) = self
                .features
                .get(name.as_str())
                .and_then(|ids| ids.iter().copied().find(|id| id.as_str() == key))
            else {
                continue;
            };
            collect_calls(
                snapshot,
                reached,
                (self.builtins, &target, profile),
                feature,
                implementations,
                &mut calls,
            )?;
        }
        Ok(calls)
    }

    fn bundled(
        &self,
        root: &Utf8Path,
        calls: &Calls,
    ) -> Result<BTreeMap<Utf8PathBuf, BundledSource>> {
        let entries: BTreeSet<_> = calls
            .values()
            .map(|entry| (entry.package.as_str(), entry.path.as_str()))
            .collect();
        let mut sources = BTreeMap::new();
        for (package, path) in entries {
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
        Ok(sources)
    }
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
    let plan = match builtins.resolve(target, profile, &requirements) {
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
    Ok(Some(Entry {
        package: selected.provider.package.clone(),
        path: path
            .strip_prefix("./")
            .context("source provider path must be package-relative")?
            .to_owned(),
        export,
        instance: member.starts_with("prototype."),
    }))
}

fn source_path(root: &Utf8Path, package: &str, path: &str) -> Utf8PathBuf {
    root.join(package).join(path)
}

type SourceClosure = &'static [(&'static str, &'static str)];

fn source_closure(package: &str, path: &str) -> Option<SourceClosure> {
    match (package, path) {
        ("@nts/ecmascript", "src/date/provider.ts") => Some(ECMASCRIPT_DATE),
        _ => None,
    }
}

fn install(
    snapshot: &mut SemanticSnapshot,
    root: &Utf8Path,
    calls: Calls,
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
    let mut imports = BTreeSet::new();
    let mut roots = BTreeSet::new();
    for (node, binding) in calls {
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
