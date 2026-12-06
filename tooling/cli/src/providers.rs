//! Provider resolution in the build, and `nts providers`.
//!
//! Every build resolves the host capabilities it runs on against today's
//! providers (`nts_build::features::Builtins`) under its target's profile
//! (`docs/foundations/builtins.md`, "Resolution at build time"). Today that is
//! `host:loop`, which decides a native product's loop adapter. `nts providers`
//! prints what each profile chooses, and why.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use anyhow::{Context, Result, anyhow, bail};
use camino::Utf8Path;
use nts_build::features::{
    Builtins, CensusRow, Demand, EventLoop, FeatureId, LoopAdapter, Platform, Requirements,
    choice_reason, describe, kind, standing,
};
use nts_core::hir::features::{
    FeatureUse, ModuleEvaluation, ReachContext, ReachedFeatures, reached_features,
};
use nts_semantic_schema::{Library, NodeId, SemanticSnapshot, SymbolId};

/// The profile a bare `emit-*` or `hir` resolves under: `--profile`, or
/// `native`. A bare emission has no target to name one.
pub(crate) fn requested_profile() -> String {
    let args: Vec<String> = std::env::args().collect();
    crate::arguments::value_of(&args, "--profile")
        .unwrap_or("native")
        .to_owned()
}

/// The loop adapter's emitter: one row per adapter, checked exhaustively.
const fn loop_host(adapter: LoopAdapter) -> nts_codegen_c::LoopHost {
    match adapter {
        LoopAdapter::Libuv => nts_codegen_c::LoopHost::Libuv,
        LoopAdapter::Glib => nts_codegen_c::LoopHost::Glib,
        LoopAdapter::CoreFoundation => nts_codegen_c::LoopHost::CoreFoundation,
        LoopAdapter::Win32 => nts_codegen_c::LoopHost::Win32,
    }
}

fn builtins() -> Result<Builtins> {
    Builtins::load().map_err(|error| anyhow!("the compiler's provider catalogue: {error}"))
}

/// A bare emission's loop, under `--profile`, for the backend and OS it
/// emits for. The JVM runs no loop of nts's, so it demands none; elsewhere
/// `None` where that profile provides no loop of nts's.
///
/// A standalone program demands a loop as a configured one does
/// ([`event_loop`]): a profile whose loop is the host's is refused, with the
/// resolver's reason, before anything is emitted.
pub(crate) fn bare_loop(
    backend: &str,
    os: &str,
    standalone: bool,
) -> Result<Option<nts_codegen_c::LoopHost>> {
    let builtins = builtins()?;
    let id = requested_profile();
    let profile = builtins
        .profile(&id)
        .map_err(|error| anyhow!("--profile: {error}"))?;
    if backend == "jvm" {
        return Ok(None);
    }
    let platform = Platform {
        id: os,
        backend,
        os,
        arch: Some(crate::host_arch()),
        minimum_version: None,
    };
    let target = builtins
        .target(&platform, profile)
        .map_err(|error| anyhow!("--profile: {error}"))?;
    match builtins.event_loop(&target, profile, None)? {
        EventLoop::Runs { adapter, .. } => Ok(Some(loop_host(adapter))),
        EventLoop::Host { detail } if standalone => bail!(
            "--profile `{}` provides no event loop for a standalone program on {os}: {detail}",
            profile.id
        ),
        EventLoop::Host { .. } => Ok(None),
    }
}

/// The pkg-config packages that put `GLib` in a product's link, when it does.
fn glib_packages(needs: &nts_build::dependencies::Resolution) -> Option<Vec<String>> {
    needs
        .libs
        .iter()
        .any(|flag| flag == "-lglib-2.0")
        .then(|| needs.packages.clone())
}

/// A native product's loop, resolved under its target's profile.
///
/// A standalone program demands one: its entry point runs it. A library
/// demands none, and is built with `None` where its profile provides none;
/// where the profile pins one, that is the loop its host runs and its
/// callbacks return to, which preparation reads (`callbacks_checkpoint`).
/// Either way a product that links `GLib` under a profile whose loop is not
/// `GLib`'s is refused (NTS1104), and a catalogue that cannot answer is an
/// error, not an absent loop.
pub(crate) fn event_loop(
    target: &nts_build::config::Target,
    needs: &nts_build::dependencies::Resolution,
    standalone: bool,
) -> Result<Option<nts_codegen_c::LoopHost>> {
    let builtins = builtins()?;
    let profile = builtins
        .profile(&target.profile)
        .map_err(|error| anyhow!("target {}: {error}", target.id))?;
    let resolved = builtins
        .target(&Platform::from(target), profile)
        .map_err(|error| anyhow!("target {}: {error}", target.id))?;
    let glib = glib_packages(needs);
    match builtins.event_loop(&resolved, profile, glib.as_deref())? {
        EventLoop::Runs { adapter, .. } => Ok(Some(loop_host(adapter))),
        EventLoop::Host { detail } if standalone => bail!(
            "target {} (profile `{}`) provides no event loop for a standalone program: {detail}",
            target.id,
            profile.id
        ),
        EventLoop::Host { .. } => Ok(None),
    }
}

/// `nts providers [<project>] [--profile <id>] [--product <name>] [--json]`,
/// or `nts providers --census [--json | --write <path>]`.
pub(crate) fn command(rest: &[String]) -> Result<()> {
    let builtins = builtins()?;
    let json = rest.iter().any(|arg| arg == "--json");
    let write = crate::arguments::value_of(rest, "--write");
    let only = crate::arguments::value_of(rest, "--profile");
    if let Some(id) = only {
        builtins
            .profile(id)
            .map_err(|error| anyhow!("--profile: {error}"))?;
    }
    if rest.iter().any(|arg| arg == "--census") {
        if only.is_some() {
            bail!("--census records every profile; --profile filters a listing");
        }
        return census(&builtins, json, write);
    }
    if write.is_some() {
        bail!("--write writes the resolution census: `nts providers --census --write <path>`");
    }
    let positional = rest
        .iter()
        .enumerate()
        .find(|(at, arg)| {
            !arg.starts_with('-') && (*at == 0 || !crate::arguments::takes_value(&rest[at - 1]))
        })
        .is_some();
    let listing = if positional {
        Listing::Project(project(&builtins, &crate::project(rest)?, only)?)
    } else {
        Listing::Catalogue(catalogue(&builtins, only)?)
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&listing)?);
    } else {
        print!("{}", listing.text()?);
    }
    // Listed first, so every other target is still read; never quiet.
    if let Listing::Project(targets) = &listing {
        let failed: Vec<String> = targets
            .iter()
            .filter(|target| target.reach_error.is_some())
            .map(|target| format!("`{}` on {}", target.product, target.target))
            .collect();
        if !failed.is_empty() {
            bail!(
                "what these reach is unknown: {} (their `{REACH_ROW}` rows say why)",
                failed.join(", ")
            );
        }
    }
    Ok(())
}

/// The row a target's failed reach walk is reported on.
const REACH_ROW: &str = "(reach)";

/// The census file, its rows as JSON, or the file written to `path`.
fn census(builtins: &Builtins, json: bool, write: Option<&str>) -> Result<()> {
    let fault = |error: String| anyhow!("resolution census: {error}");
    if json {
        if write.is_some() {
            bail!("--write writes the census file; --json prints its rows");
        }
        let rows = builtins.resolution_census_rows().map_err(fault)?;
        println!("{}", serde_json::to_string_pretty(&rows)?);
        return Ok(());
    }
    let census = builtins.resolution_census().map_err(fault)?;
    match write {
        Some(path) => {
            std::fs::write(path, census).with_context(|| format!("writing {path}"))?;
            println!("wrote {path}");
        }
        None => print!("{census}"),
    }
    Ok(())
}

/// What `nts providers` lists, as text or JSON.
#[derive(serde::Serialize)]
#[serde(rename_all = "kebab-case")]
enum Listing {
    Catalogue(Catalogue),
    Project(Vec<ProductTarget>),
}

impl Listing {
    fn text(&self) -> Result<String> {
        let mut out = String::new();
        match self {
            Self::Catalogue(catalogue) => {
                writeln!(out, "providers:")?;
                for provider in &catalogue.providers {
                    let admits = if provider.admits.is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", provider.admits.join("; "))
                    };
                    writeln!(
                        out,
                        "  {:<24} {:<14} {:<22} {}{admits}",
                        provider.feature, provider.package, provider.kind, provider.standing
                    )?;
                }
                let mut heading = String::new();
                for row in &catalogue.profiles {
                    let next = format!(
                        "profile {} ({}, {})",
                        row.profile,
                        row.os,
                        row.backend.as_deref().unwrap_or("-")
                    );
                    if next != heading {
                        writeln!(out, "{next}:")?;
                        heading = next;
                    }
                    let feature = row.feature.as_deref().unwrap_or("-");
                    match (&row.provider, &row.standing) {
                        (Some(provider), Some(standing)) => {
                            let options = match &row.options {
                                Some(options) => format!(" {}", serde_json::to_string(options)?),
                                None => String::new(),
                            };
                            writeln!(
                                out,
                                "  {feature:<24} {provider} by {}, {standing}{options}",
                                row.reason
                            )?;
                        }
                        _ => writeln!(out, "  {feature:<24} {}", row.reason)?,
                    }
                }
            }
            Self::Project(targets) => {
                for target in targets {
                    let arch = target
                        .arch
                        .as_deref()
                        .map(|arch| format!("{arch}, "))
                        .unwrap_or_default();
                    writeln!(
                        out,
                        "product `{}`, target {} ({}, {arch}{}): profile {}",
                        target.product, target.target, target.os, target.backend, target.profile
                    )?;
                    for feature in &target.features {
                        writeln!(out, "  {:<24} {}", feature.feature, feature.answer)?;
                    }
                }
            }
        }
        Ok(out)
    }
}

/// Every provider, then what each profile chooses for every feature.
#[derive(serde::Serialize)]
struct Catalogue {
    providers: Vec<ProviderRow>,
    profiles: Vec<CensusRow>,
}

#[derive(serde::Serialize)]
struct ProviderRow {
    feature: String,
    package: String,
    kind: String,
    /// What the claim admits: backends, hosts, the features it requires.
    admits: Vec<String>,
    standing: &'static str,
}

fn catalogue(builtins: &Builtins, only: Option<&str>) -> Result<Catalogue> {
    let providers = builtins
        .candidates
        .iter()
        .map(|candidate| {
            let claim = &candidate.claim;
            let mut admits = vec![];
            if let Some(backends) = &claim.backends {
                admits.push(format!("backends {}", joined(backends)));
            }
            if let Some(hosts) = &claim.hosts {
                admits.push(format!("hosts {}", joined(hosts)));
            }
            if !claim.requires.is_empty() {
                admits.push(format!(
                    "requires {}",
                    joined(claim.requires.iter().map(FeatureId::as_str))
                ));
            }
            ProviderRow {
                feature: candidate.key.feature.as_str().to_owned(),
                package: candidate.key.package.clone(),
                kind: kind(&claim.kind),
                admits,
                standing: if candidate.records.is_empty() {
                    "experimental"
                } else {
                    "recorded"
                },
            }
        })
        .collect();
    let profiles = builtins
        .resolution_census_rows()
        .map_err(|error| anyhow!("resolution census: {error}"))?
        .into_iter()
        .filter(|row| only.is_none_or(|id| id == row.profile))
        .collect();
    Ok(Catalogue {
        providers,
        profiles,
    })
}

fn joined<T: AsRef<str>>(items: impl IntoIterator<Item = T>) -> String {
    items
        .into_iter()
        .map(|item| item.as_ref().to_owned())
        .collect::<Vec<_>>()
        .join(", ")
}

/// A reached feature's identity, as manifests name it.
fn feature_name(feature: &nts_core::hir::features::FeatureId) -> String {
    match &feature.library {
        Library::Es => format!("es:{}", feature.name),
        Library::Dom => format!("web:{}", feature.name),
        Library::Node => format!("node:{}", feature.name),
        Library::Package(package) => format!("{package}:{}", feature.name),
    }
}

/// One product's target: its profile, its loop, and who provides each
/// feature the product reaches at run time.
#[derive(serde::Serialize)]
struct ProductTarget {
    product: String,
    target: String,
    os: String,
    /// What tells a config's targets of one OS apart: the architecture the
    /// target declares, and none where it declares none -- a JVM jar is
    /// for every architecture, and the listing does not invent one.
    arch: Option<String>,
    backend: String,
    profile: String,
    features: Vec<FeatureAnswer>,
    /// Why what the product reaches is unknown, when it is: its entry could
    /// not be inspected, or the reach walk failed. The features above are
    /// then only the loop's.
    reach_error: Option<String>,
}

/// A feature and what answers it: a provider and why, a declaring package,
/// or why nothing does.
#[derive(serde::Serialize)]
struct FeatureAnswer {
    feature: String,
    answer: String,
}

/// For each product and target (under `only`'s profile, when given): its
/// profile, its loop, and what the program reaches from the roots the
/// product publishes. A product whose roots cannot be read is said on its own
/// rows; the others still list.
fn project(
    builtins: &Builtins,
    tsconfig: &Utf8Path,
    only: Option<&str>,
) -> Result<Vec<ProductTarget>> {
    let config = nts_build::config::beside(tsconfig).with_context(|| {
        format!(
            "no `{}` beside {tsconfig}: `nts providers <project>` lists what a config's \
             products resolve; without a project it lists the catalogue",
            nts_build::config::FILE_NAME
        )
    })?;
    let resolved = nts_build::config::resolve(&config)?;
    let products = Selected::under(&resolved, only)?;
    if products.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<String> = products
        .iter()
        .flat_map(|selected| selected.targets.iter().map(|target| target.id.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // As `nts build` does: generated bindings before the program is checked,
    // announced on stderr, since stdout is the listing.
    let config_roots = crate::generate_bindings(tsconfig, &ids, &mut std::io::stderr())?;
    let mut source = crate::frontend_for(tsconfig)?;
    let snapshot = crate::capture_project(&mut source, tsconfig)?;
    drop(source);
    let foreign = crate::foreign_tables(&snapshot)?;
    let entry_files = nts_frontend_ts::entry_uris(tsconfig, &snapshot);
    let raw = nts_core::hir::RawProgram::lower(&snapshot, &entry_files, &foreign);
    let packages: Vec<(String, String)> = raw
        .native_packages()
        .iter()
        .map(|package| (package.name.clone(), package.module.clone()))
        .collect();
    let revision = nts_diagnostics::Digest(
        snapshot
            .digest()
            .map_err(|error| anyhow!("the checked program's identity: {error:?}"))?,
    );
    let directory = tsconfig.parent().unwrap_or_else(|| Utf8Path::new("."));
    let evaluation = ModuleEvaluation::of(&snapshot);
    let mut listed = Vec::new();
    for selected in products {
        let roots = published_roots(&snapshot, &evaluation, directory, selected.product);
        for target in selected.targets {
            let profile = builtins
                .profile(&target.profile)
                .map_err(|error| anyhow!("target {}: {error}", target.id))?;
            let resolved_target = builtins
                .target(&Platform::from(target), profile)
                .map_err(|error| anyhow!("target {}: {error}", target.id))?;
            let context = ReachContext {
                revision,
                profile: builtins
                    .reach_identity(profile)
                    .map_err(|error| anyhow!("profile {}: {error}", profile.id))?,
            };
            let mut features = Vec::new();
            if matches!(target.backend.as_str(), "c" | "llvm") {
                let needs =
                    crate::dependencies_for(&config_roots, target)?.with_packages(&packages)?;
                features.push(loop_answer(builtins, &resolved_target, profile, &needs));
            }
            // What the product reaches, or why that is unknown, said on its
            // own row: the other products and targets still list, and the
            // command then fails.
            let reached = roots.clone().and_then(|(symbols, nodes)| {
                reached_features(&snapshot, symbols, nodes, context, |_| None)
                    .map_err(|error| format!("the reach walk failed: {error:?}"))
            });
            let reach_error = match reached {
                Ok(reached) => {
                    features.extend(reached_answers(
                        builtins,
                        &resolved_target,
                        profile,
                        &snapshot,
                        &reached,
                    ));
                    None
                }
                Err(why) => {
                    features.push(FeatureAnswer {
                        feature: REACH_ROW.to_owned(),
                        answer: why.clone(),
                    });
                    Some(why)
                }
            };
            listed.push(ProductTarget {
                product: selected.name.to_owned(),
                target: target.id.clone(),
                os: target.os.clone(),
                arch: target.arch.clone(),
                backend: target.backend.clone(),
                profile: profile.id.clone(),
                features,
                reach_error,
            });
        }
    }
    Ok(listed)
}

/// A product and its targets under the listing's profile.
struct Selected<'a> {
    name: &'a str,
    product: &'a nts_build::config::Product,
    targets: Vec<&'a nts_build::config::Target>,
}

impl<'a> Selected<'a> {
    /// The chosen products with a target under `only`, filtered before any
    /// product is read: one with no such target is not read at all.
    fn under(resolved: &'a nts_build::config::Resolved, only: Option<&str>) -> Result<Vec<Self>> {
        Ok(crate::chosen_products(resolved)?
            .into_iter()
            .filter_map(|(name, product)| {
                let targets: Vec<_> = product
                    .targets
                    .iter()
                    .filter(|target| only.is_none_or(|id| id == target.profile))
                    .collect();
                (!targets.is_empty()).then_some(Self {
                    name,
                    product,
                    targets,
                })
            })
            .collect())
    }
}

/// The roots a product publishes, as `nts build` roots it: the module
/// evaluation `module#init` runs at startup, and for a library or addon its
/// entry's exports. A module only an `import()` reaches is not among them:
/// the walk evaluates it where a reached `import()` asks
/// ([`ModuleEvaluation`]). An entry the program does not contain is that
/// product's failure, as it is the build's.
fn published_roots(
    snapshot: &SemanticSnapshot,
    evaluation: &ModuleEvaluation,
    directory: &Utf8Path,
    product: &nts_build::config::Product,
) -> std::result::Result<(Vec<SymbolId>, Vec<NodeId>), String> {
    let source_of =
        |module: &&nts_semantic_schema::ModuleRecord| snapshot.sources.get(module.file.0 as usize);
    let symbols = if crate::Shape::of(&product.kind) == crate::Shape::Executable {
        Vec::new()
    } else {
        let entry = directory.join(&product.entry);
        let uris = nts_frontend_ts::entry_uris_for(std::slice::from_ref(&entry), snapshot);
        if uris.is_empty() {
            return Err(format!(
                "its entry `{}` is no source in this program, so what it publishes is unknown",
                product.entry
            ));
        }
        snapshot
            .modules
            .iter()
            .filter(|module| source_of(module).is_some_and(|source| uris.contains(&source.uri)))
            .flat_map(|module| module.exports.iter().map(|(_, symbol)| *symbol))
            .collect()
    };
    Ok((symbols, evaluation.startup().to_vec()))
}

/// A native product's `host:loop` answer.
fn loop_answer(
    builtins: &Builtins,
    target: &nts_build::features::Target,
    profile: &nts_build::features::Profile,
    needs: &nts_build::dependencies::Resolution,
) -> FeatureAnswer {
    let answer = match builtins.event_loop(target, profile, glib_packages(needs).as_deref()) {
        Ok(EventLoop::Runs { adapter, selected }) => format!(
            "{} by {}, {} ({} adapter)",
            selected.provider.package,
            choice_reason(&selected.reason),
            standing(&selected.standing),
            adapter.name()
        ),
        Ok(EventLoop::Host { detail }) => format!("the host's own: {detail}"),
        Err(error) => error.to_string(),
    };
    FeatureAnswer {
        feature: nts_build::features::HOST_LOOP.to_owned(),
        answer,
    }
}

/// The resolver's form of what a program takes of a feature.
fn demand(reached: nts_core::hir::features::FeatureDemand) -> Demand {
    Demand {
        uses: reached
            .uses
            .into_iter()
            .map(|reached| match reached {
                nts_core::hir::features::Use::Call => nts_build::features::Use::Call,
                nts_core::hir::features::Use::Construct => nts_build::features::Use::Construct,
                nts_core::hir::features::Use::Value => nts_build::features::Use::Value,
            })
            .collect(),
        members: reached.members,
        extracted_members: reached.extracted_members,
        open_surface: reached.open_surface,
        sites: BTreeSet::new(),
    }
}

/// What a product reaches at run time, and who provides each.
fn reached_answers(
    builtins: &Builtins,
    target: &nts_build::features::Target,
    profile: &nts_build::features::Profile,
    snapshot: &SemanticSnapshot,
    reached: &ReachedFeatures,
) -> Vec<FeatureAnswer> {
    let runtime = reached.features().iter().filter(|feature| {
        feature
            .witnesses
            .iter()
            .any(|witness| witness.use_kind == FeatureUse::Runtime)
    });
    // A package's own modules are its to supply, not a builtin's provider's
    // (decision 9): listed, not resolved.
    let (declared, builtin): (Vec<_>, Vec<_>) =
        runtime.partition(|feature| matches!(feature.feature.library, Library::Package(_)));
    let mut answers: Vec<FeatureAnswer> = declared
        .into_iter()
        .filter_map(|feature| match &feature.feature.library {
            // An ambient module's symbol is its quoted specifier.
            Library::Package(package) => Some(FeatureAnswer {
                feature: feature.feature.name.trim_matches('"').to_owned(),
                answer: format!("declared by {package}"),
            }),
            _ => None,
        })
        .collect();
    // Each builtin with what the program takes of it: the uses and members
    // a provider's claim and coverage must admit (`ReachedFeature::demand`).
    let uses: BTreeMap<String, Demand> = builtin
        .into_iter()
        .map(|feature| {
            (
                feature_name(&feature.feature),
                demand(feature.demand(snapshot)),
            )
        })
        .collect();
    for (name, demand) in uses {
        let answer = match FeatureId::parse(name.clone()) {
            Err(_) => "not a feature identity".to_owned(),
            Ok(feature) => {
                let requirements: Requirements = BTreeMap::from([(feature.clone(), demand)]);
                match builtins.resolve(target, profile, &requirements) {
                    Ok(plan) => {
                        let selected = &plan.selected[&feature];
                        format!(
                            "{} by {}, {}",
                            selected.provider.package,
                            choice_reason(&selected.reason),
                            standing(&selected.standing)
                        )
                    }
                    Err(error) => format!("unavailable: {}", describe(&error)),
                }
            }
        };
        answers.push(FeatureAnswer {
            feature: name,
            answer,
        });
    }
    answers
}
