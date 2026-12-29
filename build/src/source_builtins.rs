//! Select and bind checked source implementations before HIR lowering.

use std::collections::{BTreeMap, BTreeSet};

use crate::features::{
    Builtins, Demand, FeatureId, Platform, Profile, ProviderKind, ResolutionError, Target, Use,
};
use anyhow::{Context, Result, anyhow, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir::features::{AskedNames, ModuleEvaluation, ReachContext, reached_features};
use nts_frontend_ts::{Frontend, planning::BundledSource};
use nts_semantic_schema::{
    DeclarationIdentity, ModuleId, NodeId, SemanticSnapshot, SymbolFlags,
    schema::SourceBuiltinCall, syntax, walk,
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

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Call {
    site: DeclarationIdentity,
    overload: Option<DeclarationIdentity>,
    entry: Entry,
}

type Calls = BTreeMap<Call, NodeId>;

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
pub struct SourceRoots<'a> {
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

/// Add and bind the selected source implementations to the checked program.
///
/// # Errors
/// A provider's source closure could not be checked, or rechecking changed a
/// selected call's declaration or overload.
pub fn bind(
    source: &mut Frontend,
    config: &Utf8Path,
    snapshot: SemanticSnapshot,
    target: SourceTarget<'_>,
    roots: SourceRoots<'_>,
) -> Result<SemanticSnapshot> {
    if snapshot.has_errors() {
        return Ok(snapshot);
    }
    let builtins = CATALOGUE
        .get_or_init(Builtins::load)
        .as_ref()
        .map_err(|error| anyhow!("the compiler's provider catalogue: {error}"))?;
    let features = source_features(builtins);
    if !snapshot.symbols.iter().any(|symbol| {
        (symbol.flags.contains(SymbolFlags::GLOBAL_VALUE)
            || symbol.flags.contains(SymbolFlags::GLOBAL_TYPE))
            && symbol
                .name
                .public_name()
                .is_some_and(|name| features.contains_key(name))
    }) {
        return Ok(snapshot);
    }
    let calls = select(builtins, &features, &snapshot, target, roots)?;
    let Some(first) = calls.keys().next() else {
        return Ok(snapshot);
    };
    let root = snapshot
        .sources
        .iter()
        .find(|source| {
            source.root
                && source.bundled.is_none()
                && !nts_core::reachability::is_declaration_file(&source.uri)
        })
        .map_or(first.site.source.path.as_path(), |source| {
            source.display_path.as_path()
        })
        .parent()
        .context("builtin call has no source directory")?;
    let root = root.join(".nts/builtin-providers");
    let sources = bundled(&root, &calls)?;
    drop(snapshot);
    let mut snapshot = source.snapshot_with_bundled_sources(config, &sources)?;
    if snapshot.has_errors() {
        return Ok(snapshot);
    }
    let verified = select(builtins, &features, &snapshot, target, roots)?;
    ensure!(
        calls.keys().eq(verified.keys()),
        "rechecking with source providers changed a checked builtin call or provider choice"
    );
    install(&mut snapshot, &root, verified)?;
    snapshot.validate()?;
    Ok(snapshot)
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

fn select(
    builtins: &Builtins,
    features: &BTreeMap<&str, Vec<&FeatureId>>,
    snapshot: &SemanticSnapshot,
    source_target: SourceTarget<'_>,
    roots: SourceRoots<'_>,
) -> Result<Calls> {
    let profile = builtins
        .profile(source_target.profile)
        .map_err(|error| anyhow!("{error}"))?;
    let target = builtins
        .target(&source_target.platform, profile)
        .map_err(|error| anyhow!("{error}"))?;
    let context = ReachContext {
        revision: nts_diagnostics::Digest(snapshot.digest()?),
        profile: builtins
            .reach_identity(profile)
            .map_err(|error| anyhow!("{error}"))?,
    };
    let roots = roots.symbols(snapshot);
    let evaluation = ModuleEvaluation::of(snapshot);
    // Only a feature with a source provider can bind a call here, so only its
    // name is looked up: another builtin the program re-declares with its own
    // type stays the program's, and lowering refuses a use of it by name.
    let asked: BTreeSet<&str> = features.keys().copied().collect();
    let reached = reached_features(
        snapshot,
        roots,
        evaluation.startup().iter().copied(),
        context,
        |_| None,
        AskedNames::Only(&asked),
    )?;
    let mut calls = BTreeMap::new();
    for reached in reached.features() {
        let name = &reached.feature.name;
        let key = feature_name(&reached.feature);
        let Some(feature) = features
            .get(name.as_str())
            .and_then(|ids| ids.iter().copied().find(|id| id.as_str() == key))
        else {
            continue;
        };
        collect_calls(
            snapshot,
            reached,
            (builtins, &target, profile),
            feature,
            &mut calls,
        )?;
    }
    Ok(calls)
}

fn collect_calls(
    snapshot: &SemanticSnapshot,
    reached: &nts_core::hir::features::ReachedFeature,
    (builtins, target, profile): (&Builtins, &Target, &Profile),
    feature: &FeatureId,
    calls: &mut Calls,
) -> Result<()> {
    let mut choices = BTreeMap::new();
    let mut implementation = None;
    for (site, member) in reached.direct_calls(snapshot) {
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
            implementation
                .as_ref()
                .is_none_or(|first| first == &selected),
            "{feature} resolved to multiple source implementations in one program"
        );
        implementation = Some(selected);
        let locator = snapshot
            .node_identity(site)
            .context("a selected builtin call has no source identity")?;
        let overload = snapshot
            .call_targets
            .get(&site)
            .with_context(|| format!("a call to {feature} has no checked signature"))?
            .declaration
            .and_then(|site| snapshot.declaration_identity(site));
        calls.insert(
            Call {
                site: locator,
                overload,
                entry: entry.clone(),
            },
            site,
        );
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
    root.join(package).join(path).with_extension("mts")
}

fn bundled(root: &Utf8Path, calls: &Calls) -> Result<BTreeMap<Utf8PathBuf, BundledSource>> {
    let entries: BTreeSet<_> = calls
        .keys()
        .map(|call| (call.entry.package.as_str(), call.entry.path.as_str()))
        .collect();
    let mut sources = BTreeMap::new();
    for (package, path) in entries {
        let closure = match (package, path) {
            ("@nts/ecmascript", "src/date/provider.ts") => ECMASCRIPT_DATE,
            _ => {
                return Err(anyhow!(
                    "source provider {package} has no bundled closure for {path}"
                ));
            }
        };
        for &(path, text) in closure {
            sources.insert(
                source_path(root, package, path),
                BundledSource {
                    provider: "@nts/ecmascript",
                    text: text.replace(".ts\"", ".mjs\""),
                },
            );
        }
    }
    Ok(sources)
}

fn install(snapshot: &mut SemanticSnapshot, root: &Utf8Path, calls: Calls) -> Result<()> {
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
    for (call, node) in calls {
        let (module, function) = if let Some(&entry) = exports.get(&call.entry) {
            entry
        } else {
            let entry = resolve_export(snapshot, root, &modules, &call.entry)?;
            exports.insert(call.entry.clone(), entry);
            entry
        };
        let caller = *modules
            .get(&call.site.source.path)
            .context("builtin call has no module")?;
        if caller != module {
            imports.insert((caller, ModuleId(u32::try_from(module)?)));
        }
        snapshot.source_builtin_calls.insert(
            node,
            SourceBuiltinCall {
                function,
                instance: call.entry.instance,
            },
        );
    }
    for (caller, module) in imports.into_iter().rev() {
        let imports = &mut snapshot.modules[caller].imports;
        if !imports.contains(&module) {
            imports.insert(0, module);
        }
    }
    Ok(())
}

fn resolve_export(
    snapshot: &SemanticSnapshot,
    root: &Utf8Path,
    modules: &BTreeMap<&Utf8PathBuf, usize>,
    entry: &Entry,
) -> Result<(usize, NodeId)> {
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
        return Ok((module, function));
    }
    Err(missing())
}
