#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::process::Command;

use nts_build::features::{
    LoopAdapter, LoopOptions, Profile, Target, builtin_profiles, runtime_manifest,
};
use nts_codegen_c::LoopHost;

#[test]
fn rust_and_config_evaluate_the_same_profile_data() {
    let profiles = builtin_profiles().unwrap();
    assert_eq!(profiles.len(), 10);
    let output = Command::new("node")
        .args(["--input-type=module", "-e", "import { profiles, loopAdapters, loopProvider } from './tooling/config/src/index.ts'; import selector from './tooling/config/fixtures/provider-selector.ts'; process.stdout.write(JSON.stringify({ profiles, selector, loops: loopAdapters.map(loopProvider) }));"])
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let typescript: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let selector: nts_build::features::Selector =
        serde_json::from_value(typescript["selector"].clone()).unwrap();
    assert_eq!(selector.package, "@nts/source");
    assert!(selector.instance.is_some());
    assert_eq!(selector.options["mode"], "verified");
    assert_eq!(
        serde_json::to_value(&profiles).unwrap(),
        typescript["profiles"]
    );
    for (index, adapter) in [
        LoopAdapter::Libuv,
        LoopAdapter::Glib,
        LoopAdapter::CoreFoundation,
        LoopAdapter::Win32,
    ]
    .into_iter()
    .enumerate()
    {
        let encoded = serde_json::to_value(LoopOptions { adapter }).unwrap();
        assert_eq!(typescript["loops"][index]["options"], encoded);
    }
    // JSON parsing must not let a later policy key silently replace an earlier one.
    let native = serde_json::to_string(&profiles["native"]).unwrap();
    let duplicate = native.replacen(
        "\"denied\":{}",
        "\"denied\":{},\"denied\":{\"node:*\":\"hidden\"}",
        1,
    );
    assert_ne!(duplicate, native);
    assert!(
        Profile::parse(&duplicate)
            .unwrap_err()
            .contains("duplicate JSON key")
    );
}

#[test]
fn policy_pins_are_explicit_without_promoting_future_providers() {
    let profiles = builtin_profiles().unwrap();
    for (name, adapter) in [
        ("native", LoopAdapter::Libuv),
        ("gtk", LoopAdapter::Glib),
        ("macos", LoopAdapter::CoreFoundation),
        ("windows", LoopAdapter::Win32),
    ] {
        let pin =
            &profiles[name].pins[&nts_build::features::FeatureId::parse("host:loop").unwrap()];
        assert_eq!(pin.package, "@nts/runtime");
        let options: LoopOptions =
            serde_json::from_value(serde_json::to_value(&pin.options).unwrap()).unwrap();
        assert_eq!(options.adapter, adapter);
        assert_eq!(
            profiles[name].ambient_types.types,
            std::collections::BTreeSet::from(["node".into()])
        );
    }
    for name in ["chromium", "jvm", "android", "wasm-js"] {
        assert!(profiles[name].denied.contains_key("node:*"));
    }
    for name in ["wasm-js", "wasm-standalone"] {
        assert!(profiles[name].backends.as_ref().unwrap().is_empty());
    }
    assert_eq!(
        profiles["chromium"].ambient_types.overlay.as_deref(),
        Some("chromium")
    );
    assert!(profiles["wasm-standalone"].denied.contains_key("es:Intl"));
    let manifest = runtime_manifest().unwrap();
    assert_eq!(manifest.provides.len(), 1);
}

#[test]
fn the_native_adapter_inventory_is_exhaustive_over_the_actual_emitter() {
    fn adapter(host: LoopHost) -> LoopAdapter {
        match host {
            LoopHost::Libuv => LoopAdapter::Libuv,
            LoopHost::Glib => LoopAdapter::Glib,
            LoopHost::CoreFoundation => LoopAdapter::CoreFoundation,
            LoopHost::Win32 => LoopAdapter::Win32,
        }
    }
    for host in [
        LoopHost::Libuv,
        LoopHost::Glib,
        LoopHost::CoreFoundation,
        LoopHost::Win32,
    ] {
        let expected_source = match adapter(host) {
            LoopAdapter::Libuv => None,
            LoopAdapter::Glib => Some("nts_glib_host.c"),
            LoopAdapter::CoreFoundation => Some("nts_cf_host.c"),
            LoopAdapter::Win32 => Some("nts_win_host.c"),
        };
        assert_eq!(host.source(), expected_source);
        let options = LoopOptions {
            adapter: adapter(host),
        };
        let encoded = serde_json::to_value(options).unwrap();
        assert_eq!(
            serde_json::from_value::<LoopOptions>(encoded).unwrap(),
            options
        );
    }
}

#[test]
fn adapters_do_not_claim_other_platforms_or_hosts() {
    let mut target = Target {
        id: "linux-gnu".into(),
        backend: "c".into(),
        host: "native".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        minimum_version: None,
    };
    assert!(
        LoopOptions {
            adapter: LoopAdapter::Glib
        }
        .admits(&target)
    );
    assert!(
        !LoopOptions {
            adapter: LoopAdapter::CoreFoundation
        }
        .admits(&target)
    );
    target.os = "macos".into();
    assert!(
        LoopOptions {
            adapter: LoopAdapter::CoreFoundation
        }
        .admits(&target)
    );
    assert!(
        !LoopOptions {
            adapter: LoopAdapter::Win32
        }
        .admits(&target)
    );
    target.os = "windows".into();
    assert!(
        LoopOptions {
            adapter: LoopAdapter::Win32
        }
        .admits(&target)
    );
    for (backend, host) in [("jvm", "native"), ("c", "node"), ("llvm", "chromium")] {
        target.backend = backend.into();
        target.host = host.into();
        assert!(
            !LoopOptions {
                adapter: LoopAdapter::Libuv
            }
            .admits(&target)
        );
    }
    for options in [
        serde_json::json!({"adapter":"banana"}),
        serde_json::json!({"adapter":"libuv","guessFromFlags":true}),
    ] {
        assert!(serde_json::from_value::<LoopOptions>(options).is_err());
    }
}

#[test]
fn the_public_types_reject_conflicting_kinds_and_mutating_policy() {
    let output = Command::new("node")
        .args([
            "--input-type=module",
            "-e",
            "import {withPackageManager} from './tooling/inputs/package-manager.ts'; \
             process.stdout.write(await withPackageManager(process.cwd(), {}, \
             manager => manager.run(process.argv.slice(1))));",
            "--",
            "exec",
            "tsc",
            "--ignoreConfig",
            "--noEmit",
            "--strict",
            "--module",
            "nodenext",
            "--target",
            "esnext",
            "--allowImportingTsExtensions",
            "--resolveJsonModule",
            "build/tests/fixtures/provider-types.ts",
            "tooling/config/fixtures/provider-selector.ts",
        ])
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let _: BTreeMap<String, Profile> = builtin_profiles().unwrap();
}

fn platform<'a>(os: &'a str, backend: &'a str) -> nts_build::features::Platform<'a> {
    nts_build::features::Platform {
        id: os,
        backend,
        os,
        arch: Some("x86_64"),
        minimum_version: None,
    }
}

fn event_loop(
    builtins: &nts_build::features::Builtins,
    profile: &str,
    os: &str,
    glib: Option<&[String]>,
) -> Result<nts_build::features::EventLoop, nts_build::features::LoopError> {
    let profile = builtins.profile(profile).unwrap();
    let target = builtins.target(&platform(os, "c"), profile).unwrap();
    builtins.event_loop(&target, profile, glib)
}

fn adapter(loop_: &nts_build::features::EventLoop) -> Option<LoopAdapter> {
    match loop_ {
        nts_build::features::EventLoop::Runs { adapter, selected } => {
            assert_eq!(selected.provider.package, "@nts/runtime");
            assert_eq!(
                selected.standing,
                nts_build::features::Standing::Experimental
            );
            Some(*adapter)
        }
        nts_build::features::EventLoop::Host { .. } => None,
    }
}

/// `loop_host()`'s table, which `host:loop` replaced: `GLib` where the link has
/// it, the main `CFRunLoop` on Apple platforms, the Win32 message loop on
/// Windows, libuv's own otherwise. Each target constructor's profile resolves
/// to the same adapter it chose.
#[test]
fn each_profile_resolves_the_loop_the_link_guess_chose() {
    let builtins = nts_build::features::Builtins::load().unwrap();
    let glib = ["gtk4".to_owned()];
    for (profile, os, glib, expected) in [
        ("native", "linux", None, LoopAdapter::Libuv),
        ("gtk", "linux", Some(&glib[..]), LoopAdapter::Glib),
        ("gtk", "linux", None, LoopAdapter::Glib),
        ("macos", "macos", None, LoopAdapter::CoreFoundation),
        ("macos", "ios", None, LoopAdapter::CoreFoundation),
        ("windows", "windows", None, LoopAdapter::Win32),
    ] {
        let resolved = event_loop(&builtins, profile, os, glib).unwrap();
        assert_eq!(adapter(&resolved), Some(expected), "{profile} on {os}");
    }
    // Hosts that run their own loop provide none of nts's.
    for profile in ["chromium", "node-addon"] {
        let resolved = event_loop(&builtins, profile, "linux", None).unwrap();
        assert_eq!(adapter(&resolved), None, "{profile}");
    }
}

#[test]
fn glib_under_another_loop_is_refused_by_name() {
    let builtins = nts_build::features::Builtins::load().unwrap();
    let glib = ["gtk4".to_owned(), "libadwaita-1".to_owned()];
    for (profile, os) in [("native", "linux"), ("windows", "windows")] {
        let error = event_loop(&builtins, profile, os, Some(&glib)).unwrap_err();
        let message = error.to_string();
        assert!(message.starts_with("NTS1104: "), "{message}");
        assert!(message.contains("gtk4, libadwaita-1"), "{message}");
        assert!(message.contains(&format!("`{profile}`")), "{message}");
        assert!(message.contains("target.gtk()"), "{message}");
    }
}

#[test]
fn the_builtin_catalogue_names_its_providers_and_keeps_selections_experimental() {
    let builtins = nts_build::features::Builtins::load().unwrap();
    let packages: std::collections::BTreeSet<&str> = builtins
        .packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    assert_eq!(
        packages,
        std::collections::BTreeSet::from(["@nts/compiler", "@nts/ecmascript", "@nts/runtime"])
    );
    assert!(builtins.candidates.iter().all(|c| c.records.is_empty()));
    let native = builtins.profile("native").unwrap();
    let target = builtins.target(&platform("linux", "c"), native).unwrap();
    let date = nts_build::features::FeatureId::parse("es:Date").unwrap();
    for (member, provider) in [
        ("UTC", "@nts/ecmascript"),
        ("prototype.getTime", "@nts/compiler"),
    ] {
        let demand = nts_build::features::Demand {
            members: std::collections::BTreeSet::from([member.to_owned()]),
            ..Default::default()
        };
        let plan = builtins
            .resolve(&target, native, &BTreeMap::from([(date.clone(), demand)]))
            .unwrap();
        assert_eq!(plan.selected[&date].provider.package, provider);
    }
    // es:Intl has no provider anywhere today.
    let intl = nts_build::features::FeatureId::parse("es:Intl").unwrap();
    let uses = BTreeMap::from([(intl.clone(), nts_build::features::Demand::default())]);
    assert!(builtins.resolve(&target, native, &uses).is_err());
    // node:* is denied by name on Chromium and the JVM.
    let fs = nts_build::features::FeatureId::parse("node:fs").unwrap();
    let uses = BTreeMap::from([(fs.clone(), nts_build::features::Demand::default())]);
    for (profile, backend) in [("chromium", "c"), ("jvm", "jvm")] {
        let profile = builtins.profile(profile).unwrap();
        let target = builtins
            .target(&platform("linux", backend), profile)
            .unwrap();
        let Err(nts_build::features::ResolutionError::NoSolution { features, .. }) =
            builtins.resolve(&target, profile, &uses)
        else {
            panic!("node:fs must be unavailable on {}", profile.id)
        };
        assert_eq!(features[&fs].denied.as_ref().unwrap().0, "node:*");
    }
}

#[test]
fn every_profile_has_a_census_platform_and_the_census_is_stable() {
    let builtins = nts_build::features::Builtins::load().unwrap();
    for id in builtins.profiles.keys() {
        assert!(
            nts_build::features::CENSUS_PLATFORMS
                .iter()
                .any(|(name, _, _)| name == id),
            "{id}"
        );
    }
    assert_eq!(
        builtins.profiles.len(),
        nts_build::features::CENSUS_PLATFORMS.len()
    );
    let census = builtins.resolution_census().unwrap();
    assert_eq!(census, builtins.resolution_census().unwrap());
    assert!(census.starts_with(nts_build::features::CENSUS_HEADER));
    assert!(census.contains(
        "native\tlinux\tc\thost:loop\t@nts/runtime\tbinding c:nts_loop\tpin\t{\"adapter\":\"libuv\"}\texperimental\n"
    ));
    assert!(census.contains(
        "gtk\tlinux\tllvm\thost:loop\t@nts/runtime\tbinding c:nts_loop\tpin\t{\"adapter\":\"glib\"}\texperimental\n"
    ));
}

/// Intl is unavailable on every profile today (no provider claims it, and
/// `wasm-standalone` denies it by name), and the node module family is denied
/// where the host has none: the census records both, so a provider or a
/// profile edit that changes either is a census change.
#[test]
fn the_census_records_every_denial_and_intl_is_unavailable_everywhere() {
    let builtins = nts_build::features::Builtins::load().unwrap();
    let rows = builtins.resolution_census_rows().unwrap();
    for (id, profile) in &builtins.profiles {
        let mine: Vec<_> = rows.iter().filter(|row| &row.profile == id).collect();
        let intl: Vec<_> = mine
            .iter()
            .filter(|row| row.feature.as_deref() == Some("es:Intl"))
            .collect();
        for backend in profile.backends.iter().flatten() {
            let row = intl
                .iter()
                .find(|row| row.backend.as_deref() == Some(backend))
                .unwrap_or_else(|| panic!("{id} on {backend}: no es:Intl row"));
            assert!(row.provider.is_none(), "{id} on {backend}: {row:?}");
            assert!(row.reason.starts_with("unavailable: "), "{row:?}");
        }
        for (pattern, why) in &profile.denied {
            assert!(
                mine.iter().any(|row| row.backend.is_none()
                    && row.feature.as_deref() == Some(pattern.as_str())
                    && row.reason == format!("denied: {why}")),
                "{id}: no row for its denial of {pattern}"
            );
        }
    }
    let denies = |id: &str, pattern: &str| builtins.profiles[id].denied.contains_key(pattern);
    for id in ["chromium", "jvm", "android", "wasm-js"] {
        assert!(denies(id, "node:*"), "{id}");
    }
    assert!(denies("wasm-standalone", "es:Intl"));
    for id in ["native", "gtk", "macos", "windows", "node-addon"] {
        assert!(!denies(id, "node:*"), "{id}");
    }
}

#[test]
fn a_source_builtin_preserves_the_checked_application_and_its_libraries() {
    use nts_build::source_builtins::{SourceTarget, capture};
    use nts_frontend_ts::Frontend;

    let folder = super::scratch::ScratchDir::in_target("isolated-date-provider");
    let config = folder.join("tsconfig.json");
    let entry = folder.join("main.ts");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ES2015","lib":["ES5"],"strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        &entry,
        "export function iso(ms: number): string { return new Date(ms).toISOString(); }",
    )
    .unwrap();

    let mut frontend = Frontend::new(folder.as_path().to_owned());
    let checked = frontend.snapshot_for_compilation(&config).unwrap();
    let target = SourceTarget::host("c");
    let linked = capture(&mut frontend, &config, target, |_| Vec::new(), None).unwrap();
    assert!(linked.diagnostics.is_empty(), "{:?}", linked.diagnostics);
    assert_eq!(linked.source_builtin_calls.len(), 1);
    assert_eq!(linked.nodes[..checked.nodes.len()], checked.nodes);
    assert_eq!(linked.types[..checked.types.len()], checked.types);
    assert_eq!(linked.symbols[..checked.symbols.len()], checked.symbols);
    for (node, target) in &checked.call_targets {
        assert_eq!(&linked.call_targets[node], target);
    }
    assert_eq!(linked.modules[0].root, checked.modules[0].root);
    let again = capture(&mut frontend, &config, target, |_| Vec::new(), None).unwrap();
    let mut fresh = Frontend::new(folder.as_path().to_owned());
    let fresh = capture(&mut fresh, &config, target, |_| Vec::new(), None).unwrap();
    assert_eq!(linked.digest().unwrap(), again.digest().unwrap());
    assert_eq!(linked.digest().unwrap(), fresh.digest().unwrap());
    assert!(
        linked.sources[checked.sources.len()..]
            .iter()
            .all(|source| {
                !source.root
                    && source
                        .bundled
                        .as_ref()
                        .is_some_and(|text| text.provider == "@nts/ecmascript")
            })
    );

    std::fs::write(&entry, "export function iso(ms: number): string { return new Date(ms).toISOString() + \"other\".padStart(30); }").unwrap();
    let invalid = capture(&mut frontend, &config, target, |_| Vec::new(), None).unwrap();
    assert!(invalid.diagnostics.iter().any(|d| d.code == "TS2550"));
    assert!(invalid.source_builtin_calls.is_empty());
}
