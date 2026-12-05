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
    Builtins, Demand, EventLoop, FeatureId, LoopAdapter, Platform, Requirements, choice_reason,
    describe, kind, standing,
};
use nts_core::hir::features::{FeatureUse, ReachContext, ReachedFeatures, reached_features};
use nts_semantic_schema::{Library, NodeId, SemanticSnapshot};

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

/// A bare emission's loop: this machine, on a native backend, under
/// `--profile`. `None` where that profile provides no loop of nts's.
pub(crate) fn bare_loop() -> Result<Option<nts_codegen_c::LoopHost>> {
    let builtins = builtins()?;
    let id = requested_profile();
    let profile = builtins
        .profile(&id)
        .map_err(|error| anyhow!("--profile: {error}"))?;
    let os = crate::host_os();
    let platform = Platform {
        id: os,
        backend: "c",
        os,
        arch: Some(crate::host_arch()),
        minimum_version: None,
    };
    let target = builtins
        .target(&platform, profile)
        .map_err(|error| anyhow!("--profile: {error}"))?;
    match builtins.event_loop(&target, profile, None)? {
        EventLoop::Runs { adapter, .. } => Ok(Some(loop_host(adapter))),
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

/// A native product's loop, resolved under its target's profile. A
/// standalone program must have one; a library's callbacks return to it when
/// its profile provides one.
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

/// `nts providers [<project>] [--profile <id>] [--census] [--product <name>]`.
pub(crate) fn command(rest: &[String]) -> Result<()> {
    let builtins = builtins()?;
    if rest.iter().any(|arg| arg == "--census") {
        let census = builtins
            .resolution_census()
            .map_err(|error| anyhow!("resolution census: {error}"))?;
        print!("{census}");
        return Ok(());
    }
    let positional = rest
        .iter()
        .enumerate()
        .find(|(at, arg)| {
            !arg.starts_with('-') && (*at == 0 || !crate::arguments::takes_value(&rest[at - 1]))
        })
        .is_some();
    if positional {
        return project(&builtins, &crate::project(rest)?);
    }
    let only = crate::arguments::value_of(rest, "--profile");
    if let Some(id) = only {
        builtins
            .profile(id)
            .map_err(|error| anyhow!("--profile: {error}"))?;
    }
    print!("{}", catalogue(&builtins, only)?);
    Ok(())
}

/// Each provider, then what each profile chooses for every feature.
fn catalogue(builtins: &Builtins, only: Option<&str>) -> Result<String> {
    let mut out = String::from("providers:\n");
    for candidate in &builtins.candidates {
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
                claim
                    .requires
                    .iter()
                    .map(FeatureId::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        let standing = if candidate.records.is_empty() {
            "experimental"
        } else {
            "recorded"
        };
        writeln!(
            out,
            "  {:<24} {:<14} {:<22} {standing}{}",
            candidate.key.feature.as_str(),
            candidate.key.package,
            kind(&claim.kind),
            if admits.is_empty() {
                String::new()
            } else {
                format!(" ({})", admits.join("; "))
            }
        )?;
    }
    let census = builtins
        .resolution_census()
        .map_err(|error| anyhow!("resolution census: {error}"))?;
    let mut current = String::new();
    for line in census.lines().skip(1) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [
            profile,
            os,
            backend,
            feature,
            provider,
            _,
            reason,
            options,
            standing,
        ] = fields.as_slice()
        else {
            bail!("a resolution census row has the wrong shape: {line}");
        };
        if only.is_some_and(|id| id != *profile) {
            continue;
        }
        let heading = format!("profile {profile} ({os}, {backend})");
        if heading != current {
            writeln!(out, "{heading}:")?;
            current = heading;
        }
        if *provider == "-" {
            writeln!(out, "  {feature:<24} {reason}")?;
        } else {
            let options = if *options == "-" {
                String::new()
            } else {
                format!(" {options}")
            };
            writeln!(
                out,
                "  {feature:<24} {provider} by {reason}, {standing}{options}"
            )?;
        }
    }
    Ok(out)
}

fn joined<'a, T: AsRef<str> + 'a>(items: impl IntoIterator<Item = &'a T>) -> String {
    items
        .into_iter()
        .map(AsRef::as_ref)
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

/// For each product and target: its profile, its loop, and what the program
/// reaches and who provides it.
fn project(builtins: &Builtins, tsconfig: &Utf8Path) -> Result<()> {
    let config = nts_build::config::beside(tsconfig).with_context(|| {
        format!(
            "no `{}` beside {tsconfig}: `nts providers <project>` lists what a config's \
             products resolve; without a project it lists the catalogue",
            nts_build::config::FILE_NAME
        )
    })?;
    let resolved = nts_build::config::resolve(&config)?;
    let products = crate::chosen_products(&resolved)?;
    let ids: Vec<String> = products
        .iter()
        .flat_map(|(_, product)| product.targets.iter().map(|target| target.id.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    // As `nts build` does: generated bindings before the program is checked.
    let config_roots = crate::generate_bindings(tsconfig, &ids)?;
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
    for (name, product) in products {
        let roots = entry_roots(&snapshot, &directory.join(&product.entry))
            .with_context(|| format!("product `{name}`"))?;
        for target in &product.targets {
            let profile = builtins
                .profile(&target.profile)
                .map_err(|error| anyhow!("target {}: {error}", target.id))?;
            println!(
                "product `{name}`, target {} ({}, {}): profile {}",
                target.id, target.os, target.backend, profile.id
            );
            let resolved_target = builtins
                .target(&Platform::from(target), profile)
                .map_err(|error| anyhow!("target {}: {error}", target.id))?;
            if matches!(target.backend.as_str(), "c" | "llvm") {
                let needs =
                    crate::dependencies_for(&config_roots, target)?.with_packages(&packages)?;
                print_loop(builtins, &resolved_target, profile, &needs);
            }
            let reached = reached_features(
                &snapshot,
                std::iter::empty(),
                roots.iter().copied(),
                ReachContext {
                    revision,
                    profile: builtins
                        .reach_identity(profile)
                        .map_err(|error| anyhow!("profile {}: {error}", profile.id))?,
                },
                |_| None,
            )
            .map_err(|error| anyhow!("what product `{name}` reaches: {error:?}"))?;
            print_reached(builtins, &resolved_target, profile, &reached);
        }
    }
    Ok(())
}

/// The root nodes of the modules an entry file is.
fn entry_roots(snapshot: &SemanticSnapshot, entry: &Utf8Path) -> Result<Vec<NodeId>> {
    let uris = nts_frontend_ts::entry_uris_for(std::slice::from_ref(&entry.to_owned()), snapshot);
    let roots: Vec<NodeId> = snapshot
        .modules
        .iter()
        .filter(|module| {
            snapshot
                .sources
                .get(module.file.0 as usize)
                .is_some_and(|source| uris.contains(&source.uri))
        })
        .map(|module| module.root)
        .collect();
    if roots.is_empty() {
        bail!("its entry `{entry}` is no source in this program");
    }
    Ok(roots)
}

/// A native product's `host:loop` line.
fn print_loop(
    builtins: &Builtins,
    target: &nts_build::features::Target,
    profile: &nts_build::features::Profile,
    needs: &nts_build::dependencies::Resolution,
) {
    let host_loop = nts_build::features::HOST_LOOP;
    match builtins.event_loop(target, profile, glib_packages(needs).as_deref()) {
        Ok(EventLoop::Runs { adapter, selected }) => println!(
            "  {host_loop:<24} {} by {}, {} ({} adapter)",
            selected.provider.package,
            choice_reason(&selected.reason),
            standing(&selected.standing),
            adapter.name()
        ),
        Ok(EventLoop::Host { detail }) => println!("  {host_loop:<24} the host's own: {detail}"),
        Err(error) => println!("  {host_loop:<24} {error}"),
    }
}

/// What a product reaches at run time, and who provides each.
fn print_reached(
    builtins: &Builtins,
    target: &nts_build::features::Target,
    profile: &nts_build::features::Profile,
    reached: &ReachedFeatures,
) {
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
    for feature in declared {
        if let Library::Package(package) = &feature.feature.library {
            // An ambient module's symbol is its quoted specifier.
            let name = feature.feature.name.trim_matches('"');
            println!("  {name:<24} declared by {package}");
        }
    }
    let uses: BTreeSet<String> = builtin
        .into_iter()
        .map(|feature| feature_name(&feature.feature))
        .collect();
    for name in &uses {
        let Ok(feature) = FeatureId::parse(name.clone()) else {
            println!("  {name:<24} not a feature identity");
            continue;
        };
        let requirements: Requirements = BTreeMap::from([(feature.clone(), Demand::default())]);
        match builtins.resolve(target, profile, &requirements) {
            Ok(plan) => {
                let selected = &plan.selected[&feature];
                println!(
                    "  {name:<24} {} by {}, {}",
                    selected.provider.package,
                    choice_reason(&selected.reason),
                    standing(&selected.standing)
                );
            }
            Err(error) => println!("  {name:<24} unavailable: {}", describe(&error)),
        }
    }
}
