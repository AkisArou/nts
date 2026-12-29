use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use super::{
    Candidate, ChoiceReason, Demand, Digest, FeatureId, Manifest, PackageInstance, Plan, Profile,
    ProviderKey, ProviderKind, Request, Requirements, ResolutionError, Selected, Standing, Target,
    parse_manifest, resolve,
};

/// Today's native loop implementations, all within one host:loop capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LoopAdapter {
    Libuv,
    Glib,
    CoreFoundation,
    Win32,
}

/// Parsed by the binding, not guessed from source names or linker flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopOptions {
    pub adapter: LoopAdapter,
}

impl LoopOptions {
    /// This is implementation eligibility, not a conformance claim. A matching
    /// complete record remains required, including adapter and target inputs.
    #[must_use]
    pub fn admits(self, target: &Target) -> bool {
        if target.host != "native" || !matches!(target.backend.as_str(), "c" | "llvm") {
            return false;
        }
        match self.adapter {
            LoopAdapter::Libuv => matches!(
                target.os.as_str(),
                "linux" | "macos" | "windows" | "ios" | "android"
            ),
            LoopAdapter::Glib => target.os == "linux",
            LoopAdapter::CoreFoundation => matches!(target.os.as_str(), "macos" | "ios"),
            LoopAdapter::Win32 => target.os == "windows",
        }
    }
}

impl LoopAdapter {
    /// The name the profile data and a selector's options spell it with.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Libuv => "libuv",
            Self::Glib => "glib",
            Self::CoreFoundation => "core-foundation",
            Self::Win32 => "win32",
        }
    }
}

/// The packages that provide features today, each with its manifest: the
/// compiler's own table (`@nts/compiler`, generated from
/// `hir/features/compiler.rs`) and the runtime's loop binding
/// (`@nts/runtime`). Both are part of this binary.
const MANIFESTS: [(&str, &str); 3] = [
    (
        "@nts/compiler",
        include_str!("../../../compiler/core/providers/manifest.json"),
    ),
    (
        "@nts/runtime",
        include_str!("../../providers/runtime/manifest.json"),
    ),
    (
        "@nts/ecmascript",
        include_str!("../../../runtime/ecmascript/package.json"),
    ),
];

/// The metadata describes the existing binding; it does not certify any target.
pub fn runtime_manifest() -> Result<Manifest, String> {
    parse_manifest("@nts/runtime", MANIFESTS[1].1)
}

/// Rust and @nts/config consume the same profile data. Product fields are added
/// only when the compiler consumes a profile, not merely when it can decode it.
pub fn builtin_profiles() -> Result<BTreeMap<String, Profile>, String> {
    let data = super::manifest::strict_value(include_str!(
        "../../../tooling/config/src/profiles/data.json"
    ))?;
    let profiles: BTreeMap<String, Profile> =
        serde_json::from_value(data).map_err(|error| error.to_string())?;
    if profiles.iter().any(|(name, profile)| name != &profile.id) {
        return Err("a profile key must equal its identity".into());
    }
    Ok(profiles)
}

/// The one event-loop capability a standalone program's entry point runs.
pub const HOST_LOOP: &str = "host:loop";
/// The binding `@nts/runtime` implements `host:loop` with.
const LOOP_BINDING: &str = "c:nts_loop";

/// Today's providers and the profiles that order them: the catalogue every
/// build resolves its features against (`docs/foundations/builtins.md`,
/// "Resolution at build time"). Selection itself is [`resolve`]'s.
#[derive(Debug, Clone)]
pub struct Builtins {
    pub manifests: Vec<Manifest>,
    pub candidates: Vec<Candidate>,
    pub packages: BTreeSet<PackageInstance>,
    pub profiles: BTreeMap<String, Profile>,
}

impl Builtins {
    /// The catalogue this binary carries.
    ///
    /// # Errors
    /// A manifest or the profile data that does not parse: a build defect.
    pub fn load() -> Result<Self, String> {
        let mut builtins = Self {
            manifests: vec![],
            candidates: vec![],
            packages: BTreeSet::new(),
            profiles: builtin_profiles()?,
        };
        for (package, json) in MANIFESTS {
            let manifest = parse_manifest(package, json)?;
            // One built-in instance per package: the one compiled into nts.
            let instance = Digest::of_bytes(format!("nts-builtin:{package}").as_bytes());
            let digest = Digest::of_bytes(json.as_bytes());
            builtins.packages.insert(PackageInstance {
                name: package.to_owned(),
                instance: instance.clone(),
                manifest: digest.clone(),
            });
            for (feature, claim) in &manifest.provides {
                builtins.candidates.push(Candidate {
                    key: ProviderKey {
                        package: package.to_owned(),
                        instance: instance.clone(),
                        manifest: digest.clone(),
                        feature: feature.clone(),
                    },
                    claim: claim.clone(),
                    // No provider has a conformance record yet: each is
                    // experimental (`Standing::Experimental`).
                    records: vec![],
                });
            }
            builtins.manifests.push(manifest);
        }
        Ok(builtins)
    }

    /// A profile by its identity, as a target names it.
    ///
    /// # Errors
    /// No such profile.
    pub fn profile(&self, id: &str) -> Result<&Profile, String> {
        self.profiles.get(id).ok_or_else(|| {
            format!(
                "no provider profile is named `{id}`; the profiles are {}",
                self.profiles.keys().cloned().collect::<Vec<_>>().join(", ")
            )
        })
    }

    /// The resolver's target for a build's backend, platform and profile. The
    /// host is the profile's: every profile names exactly one.
    ///
    /// # Errors
    /// A profile that does not name exactly one host.
    pub fn target(&self, platform: &Platform<'_>, profile: &Profile) -> Result<Target, String> {
        let host = match profile
            .hosts
            .as_ref()
            .map(|hosts| hosts.iter().collect::<Vec<_>>())
        {
            Some(hosts) if hosts.len() == 1 => hosts[0].clone(),
            _ => {
                return Err(format!(
                    "profile `{}` must name exactly one host",
                    profile.id
                ));
            }
        };
        Ok(Target {
            id: platform.id.to_owned(),
            backend: platform.backend.to_owned(),
            host,
            os: platform.os.to_owned(),
            arch: platform.arch.unwrap_or_default().to_owned(),
            minimum_version: platform.minimum_version.map(str::to_owned),
        })
    }

    /// The identity a reach plan records for the profile it was computed
    /// under (`ReachContext::profile`): the profile's own content.
    ///
    /// # Errors
    /// A profile that does not serialize.
    pub fn reach_identity(&self, profile: &Profile) -> Result<nts_diagnostics::Digest, String> {
        let bytes = serde_json::to_vec(&("profile-v1", profile)).map_err(|e| e.to_string())?;
        let hash = hmac_sha256::Hash::hash(&bytes);
        let mut identity = [0; 16];
        identity.copy_from_slice(&hash[..16]);
        Ok(nts_diagnostics::Digest(identity))
    }

    /// Resolve `uses` for `target` under `profile`, with no product override.
    ///
    /// # Errors
    /// As [`resolve`].
    pub fn resolve(
        &self,
        target: &Target,
        profile: &Profile,
        uses: &Requirements,
    ) -> Result<Plan, ResolutionError> {
        resolve(&Request {
            target,
            profile,
            overrides: &BTreeMap::new(),
            uses,
            candidates: &self.candidates,
            current: &[],
            packages: &self.packages,
        })
    }

    /// The event loop a native product runs under: `host:loop`, resolved
    /// under the target's profile. A standalone program's entry point runs
    /// it; a library's callbacks return to it. `glib` names the pkg-config
    /// packages that put `GLib` in the product's link, when they do: `GLib`'s
    /// main loop must then be the loop, or nothing turns libuv while
    /// `g_application_run` holds the thread (NTS1104).
    ///
    /// [`EventLoop::Host`] when the profile provides no loop of nts's own:
    /// Chromium's renderer and a Node addon's host run theirs.
    ///
    /// # Errors
    /// A provider that is not the runtime's loop binding, options that do not
    /// name an adapter for this target, or `GLib` linked under a profile whose
    /// loop is not `GLib`'s.
    pub fn event_loop(
        &self,
        target: &Target,
        profile: &Profile,
        glib: Option<&[String]>,
    ) -> Result<EventLoop, LoopError> {
        let feature = host_loop();
        let uses = BTreeMap::from([(feature.clone(), Demand::default())]);
        let plan = match self.resolve(target, profile, &uses) {
            Ok(plan) => plan,
            Err(error @ ResolutionError::NoSolution { .. }) => {
                return Ok(EventLoop::Host {
                    detail: describe(&error),
                });
            }
            Err(error) => {
                return Err(LoopError::Unresolved {
                    profile: profile.id.clone(),
                    detail: describe(&error),
                });
            }
        };
        let selected =
            plan.selected
                .get(&feature)
                .cloned()
                .ok_or_else(|| LoopError::Unresolved {
                    profile: profile.id.clone(),
                    detail: "the plan selected no provider".into(),
                })?;
        if selected.provider.package != "@nts/runtime"
            || selected.implementation != ProviderKind::Binding(LOOP_BINDING.into())
        {
            return Err(LoopError::NotTheRuntimeLoop {
                profile: profile.id.clone(),
                provider: selected.provider.package.clone(),
            });
        }
        let options: LoopOptions = serde_json::to_value(&selected.options)
            .and_then(serde_json::from_value)
            .map_err(|error| LoopError::Options {
                profile: profile.id.clone(),
                detail: error.to_string(),
            })?;
        if !options.admits(target) {
            return Err(LoopError::NotAdmitted {
                profile: profile.id.clone(),
                adapter: options.adapter,
                os: target.os.clone(),
            });
        }
        if let Some(packages) = glib
            && options.adapter != LoopAdapter::Glib
        {
            return Err(LoopError::GlibUnderAnotherLoop {
                profile: profile.id.clone(),
                adapter: options.adapter,
                packages: packages.to_vec(),
            });
        }
        Ok(EventLoop::Runs {
            adapter: options.adapter,
            selected: Box::new(selected),
        })
    }
}

/// What runs a native product's event loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventLoop {
    /// `@nts/runtime`'s loop, with this adapter.
    Runs {
        adapter: LoopAdapter,
        selected: Box<Selected>,
    },
    /// The profile provides no `host:loop` of nts's; the product's host runs
    /// its own. `detail` says why nothing applies.
    Host { detail: String },
}

/// The build's platform, before a profile supplies its host.
#[derive(Debug, Clone, Copy)]
pub struct Platform<'a> {
    pub id: &'a str,
    pub backend: &'a str,
    pub os: &'a str,
    pub arch: Option<&'a str>,
    pub minimum_version: Option<&'a str>,
}

impl<'a> From<&'a crate::config::Target> for Platform<'a> {
    fn from(target: &'a crate::config::Target) -> Self {
        Self {
            id: &target.id,
            backend: &target.backend,
            os: &target.os,
            arch: target.arch.as_deref(),
            minimum_version: target.minimum_version.as_deref(),
        }
    }
}

fn host_loop() -> FeatureId {
    // A literal that parses: `FeatureId::parse` only refuses empty names.
    FeatureId::parse(HOST_LOOP).unwrap_or_else(|_| unreachable!())
}

/// Why a build has no event loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoopError {
    /// The resolver could not run, or a standalone program's profile provides
    /// no loop.
    Unresolved {
        profile: String,
        detail: String,
    },
    NotTheRuntimeLoop {
        profile: String,
        provider: String,
    },
    Options {
        profile: String,
        detail: String,
    },
    NotAdmitted {
        profile: String,
        adapter: LoopAdapter,
        os: String,
    },
    /// NTS1104: the program links `GLib`, and its profile's loop is not `GLib`'s.
    GlibUnderAnotherLoop {
        profile: String,
        adapter: LoopAdapter,
        packages: Vec<String>,
    },
}

impl fmt::Display for LoopError {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unresolved { profile, detail } => {
                write!(
                    out,
                    "{HOST_LOOP} has no provider on profile `{profile}`: {detail}"
                )
            }
            Self::NotTheRuntimeLoop { profile, provider } => write!(
                out,
                "profile `{profile}` selects {provider} for {HOST_LOOP}, which a standalone \
                 program's entry point cannot run: only @nts/runtime's {LOOP_BINDING} binding is \
                 built"
            ),
            Self::Options { profile, detail } => write!(
                out,
                "profile `{profile}`'s {HOST_LOOP} options name no loop adapter: {detail}"
            ),
            Self::NotAdmitted {
                profile,
                adapter,
                os,
            } => write!(
                out,
                "profile `{profile}` selects the {} loop adapter, which does not run on {os}",
                adapter.name()
            ),
            Self::GlibUnderAnotherLoop {
                profile,
                adapter,
                packages,
            } => write!(
                out,
                "NTS1104: this program links GLib (through {}), but its target's profile \
                 `{profile}` runs the {} loop: libuv would never be attached to GLib's main \
                 loop, so no timer or promise callback runs while `g_application_run` holds \
                 the thread. Build it for the gtk target: `target.gtk()`, or `app.gtk()` for an \
                 application",
                if packages.is_empty() {
                    "glib-2.0".to_owned()
                } else {
                    packages.join(", ")
                },
                adapter.name()
            ),
        }
    }
}

impl std::error::Error for LoopError {}

/// One line naming why each unavailable feature has no provider.
#[must_use]
pub fn describe(error: &ResolutionError) -> String {
    match error {
        ResolutionError::InvalidInput { detail } => format!("invalid resolver input: {detail}"),
        ResolutionError::UnsupportedTarget {
            profile,
            backend,
            host,
        } => format!("profile `{profile}` admits neither backend `{backend}` nor host `{host}`"),
        ResolutionError::NoSolution { features, cycles } => {
            let mut parts = vec![];
            for (feature, unavailable) in features {
                if let Some((pattern, reason)) = &unavailable.denied {
                    parts.push(format!("{feature} is denied ({pattern}): {reason}"));
                } else if unavailable.rejected.is_empty() {
                    parts.push(format!("{feature}: no package provides it"));
                } else {
                    let rejected: Vec<String> = unavailable
                        .rejected
                        .iter()
                        .map(|row| format!("{} ({})", row.provider.package, reason(&row.reason)))
                        .collect();
                    parts.push(format!("{feature}: {}", rejected.join(", ")));
                }
            }
            for cycle in cycles {
                let names: Vec<&str> = cycle.iter().map(FeatureId::as_str).collect();
                parts.push(format!("cycle {}", names.join(" -> ")));
            }
            parts.join("; ")
        }
        ResolutionError::Ambiguous { alternatives } => format!(
            "{} equally preferred plans; a pin or override must choose",
            alternatives.len()
        ),
    }
}

/// A demand a claim leaves out, as the listing names it: the uses of the
/// global, then each member (one read as a value says so), then an open
/// surface.
fn outside_terms(outside: &super::Demand) -> String {
    use super::Use;
    let mut terms: Vec<String> = outside
        .uses
        .iter()
        .map(|use_| {
            match use_ {
                Use::Call => "a call",
                Use::Construct => "construction",
                Use::Value => "a use as a value",
            }
            .to_owned()
        })
        .collect();
    for member in &outside.members {
        terms.push(if outside.extracted_members.contains(member) {
            format!("`{member}` read as a value")
        } else {
            format!("`{member}`")
        });
    }
    terms.extend(
        outside
            .extracted_members
            .difference(&outside.members)
            .map(|member| format!("`{member}` read as a value")),
    );
    if outside.open_surface {
        terms.push("an open surface".to_owned());
    }
    if terms.is_empty() {
        "the use".to_owned()
    } else {
        terms.join(", ")
    }
}

fn reason(reason: &super::RejectionReason) -> String {
    use super::RejectionReason as R;
    match reason {
        R::Target => "not for this backend or host".into(),
        R::NotPreferred => "the profile neither pins nor prefers it".into(),
        R::MissingCurrentInputs => "no current inputs for its record".into(),
        R::ConflictingCurrentInputs => "conflicting current inputs".into(),
        R::Record { reason } => format!("record rejected: {reason:?}"),
        R::MissingRecord => "an override needs a conformance record".into(),
        R::ConflictingRecords => "conflicting records".into(),
        R::Coverage => "its record does not cover the use".into(),
        R::ManifestRestriction { outside } => {
            format!("its claim does not cover {}", outside_terms(outside))
        }
        R::IncompleteClosure { missing } => format!(
            "its record omits required {}",
            missing
                .iter()
                .map(FeatureId::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        R::UnknownModule { module } => format!("unknown module {}", module.path),
        R::InvalidModule { module } => format!("invalid module {}", module.path),
        R::DifferentSelection { provider } => {
            format!(
                "its record assumed another provider of {}",
                provider.feature
            )
        }
    }
}

/// How a selection reads in a listing: `pin`, or `preference 2`.
#[must_use]
pub fn choice_reason(reason: &ChoiceReason) -> String {
    match reason {
        ChoiceReason::Override => "override".into(),
        ChoiceReason::Pin => "pin".into(),
        ChoiceReason::Preference { rank } => format!("preference {rank}"),
    }
}

/// How a standing reads in a listing.
#[must_use]
pub const fn standing(standing: &Standing) -> &'static str {
    match standing {
        Standing::Recorded { .. } => "recorded",
        Standing::Experimental => "experimental",
    }
}

/// The platform the resolution census resolves each profile on: the OS its
/// target constructor in `@nts/config` builds for (`target.linux()` for
/// `native`, `target.gtk()` and `target.chromium()`; `target.node()` for
/// `node-addon`). The census test checks every profile has one.
pub const CENSUS_PLATFORMS: [(&str, &str, &str); 10] = [
    ("android", "android", "android"),
    ("chromium", "linux-gnu", "linux"),
    ("gtk", "linux-gnu", "linux"),
    ("jvm", "java", "jvm"),
    ("macos", "macos", "macos"),
    ("native", "linux-gnu", "linux"),
    ("node-addon", "node-api", "linux"),
    ("wasm-js", "wasm", "wasm"),
    ("wasm-standalone", "wasm", "wasm"),
    ("windows", "windows", "windows"),
];

/// The resolution census's header line.
pub const CENSUS_HEADER: &str =
    "profile\tos\tbackend\tfeature\tprovider\tkind\treason\toptions\tstanding";

/// One row of the resolution census: a profile's choice for one feature on
/// one backend, or why nothing applies there. `None` prints as `-`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CensusRow {
    pub profile: String,
    pub os: String,
    pub backend: Option<String>,
    pub feature: Option<String>,
    pub provider: Option<String>,
    pub kind: Option<String>,
    /// The pin or preference that chose, or why the feature is unavailable
    /// or denied.
    pub reason: String,
    pub options: Option<BTreeMap<String, serde_json::Value>>,
    pub standing: Option<String>,
}

impl CensusRow {
    /// The row as a census line, without its newline.
    ///
    /// # Errors
    /// Options that do not serialize.
    pub fn line(&self) -> Result<String, String> {
        let dash = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".to_owned());
        let options = match &self.options {
            Some(options) => serde_json::to_string(options).map_err(|error| error.to_string())?,
            None => "-".to_owned(),
        };
        Ok([
            self.profile.clone(),
            self.os.clone(),
            dash(&self.backend),
            dash(&self.feature),
            dash(&self.provider),
            dash(&self.kind),
            self.reason.clone(),
            options,
            dash(&self.standing),
        ]
        .join("\t"))
    }
}

impl Builtins {
    /// The features the census answers for: every feature a provider claims,
    /// a profile pins, or a profile denies by name.
    fn census_features(&self) -> BTreeSet<FeatureId> {
        let mut features: BTreeSet<FeatureId> = self
            .candidates
            .iter()
            .map(|candidate| candidate.key.feature.clone())
            .collect();
        for profile in self.profiles.values() {
            features.extend(profile.pins.keys().cloned());
            features.extend(
                profile
                    .denied
                    .keys()
                    // A family (`node:*`) is a pattern, not a feature: its
                    // denial row records it.
                    .filter(|pattern| !pattern.ends_with('*'))
                    .filter_map(|pattern| FeatureId::parse(pattern.clone()).ok()),
            );
        }
        features
    }

    /// The resolution census: for each profile, on each backend it admits,
    /// what it chooses for every feature a provider claims or a profile pins
    /// or denies by name, and why; or why nothing applies. Then each denial
    /// the profile declares, as it declares it (`node:*` included). A stable
    /// order. (The probe census, one compiled probe per feature and profile,
    /// is still to come: `docs/foundations/builtins.md`, "Testing".)
    ///
    /// # Errors
    /// A profile with no census platform, or a profile whose host is not one.
    pub fn resolution_census_rows(&self) -> Result<Vec<CensusRow>, String> {
        let features = self.census_features();
        let mut rows = Vec::new();
        for (id, profile) in &self.profiles {
            let (_, target_id, os) = CENSUS_PLATFORMS
                .iter()
                .find(|(name, _, _)| name == id)
                .ok_or_else(|| format!("profile `{id}` has no resolution-census platform"))?;
            let row = |backend: Option<&str>, feature: Option<&str>, reason: String| CensusRow {
                profile: id.clone(),
                os: (*os).to_owned(),
                backend: backend.map(str::to_owned),
                feature: feature.map(str::to_owned),
                provider: None,
                kind: None,
                reason,
                options: None,
                standing: None,
            };
            let backends: Vec<&String> = profile.backends.iter().flatten().collect();
            if backends.is_empty() {
                rows.push(row(
                    None,
                    None,
                    "unavailable: no backend is built for this profile".to_owned(),
                ));
            }
            for backend in backends {
                let platform = Platform {
                    id: target_id,
                    backend,
                    os,
                    arch: None,
                    minimum_version: None,
                };
                let target = self.target(&platform, profile)?;
                for feature in &features {
                    let uses = BTreeMap::from([(feature.clone(), Demand::default())]);
                    rows.push(match self.resolve(&target, profile, &uses) {
                        Ok(plan) => {
                            let selected = &plan.selected[feature];
                            CensusRow {
                                provider: Some(selected.provider.package.clone()),
                                kind: Some(kind(&selected.implementation)),
                                options: (!selected.options.is_empty())
                                    .then(|| selected.options.clone()),
                                standing: Some(standing(&selected.standing).to_owned()),
                                ..row(
                                    Some(backend),
                                    Some(feature.as_str()),
                                    choice_reason(&selected.reason),
                                )
                            }
                        }
                        Err(error) => row(
                            Some(backend),
                            Some(feature.as_str()),
                            format!("unavailable: {}", describe(&error)),
                        ),
                    });
                }
            }
            for (pattern, why) in &profile.denied {
                rows.push(row(None, Some(pattern), format!("denied: {why}")));
            }
        }
        Ok(rows)
    }

    /// [`Self::resolution_census_rows`] as the census file: a header line,
    /// then one tab-separated line per row.
    ///
    /// # Errors
    /// As [`Self::resolution_census_rows`].
    pub fn resolution_census(&self) -> Result<String, String> {
        let mut out = String::from(CENSUS_HEADER);
        out.push('\n');
        for row in self.resolution_census_rows()? {
            out.push_str(&row.line()?);
            out.push('\n');
        }
        Ok(out)
    }
}

/// How an implementation kind reads in a listing.
#[must_use]
pub fn kind(kind: &ProviderKind) -> String {
    match kind {
        ProviderKind::Compiler => "compiler".into(),
        ProviderKind::Source(path) => format!("source {path}"),
        ProviderKind::Binding(binding) => format!("binding {binding}"),
    }
}
