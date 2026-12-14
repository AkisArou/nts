//! One byte-level guard covers the three backends, including emitted sources,
//! packaged classes and native objects.
#![cfg(target_os = "linux")]

use crate::scratch;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Fixture(scratch::StdScratchDir);

fn artifacts(root: &Path, directory: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in std::fs::read_dir(directory).expect("artifact directory") {
        let path = entry.expect("artifact entry").path();
        if path.is_dir() {
            artifacts(root, &path, files);
        } else {
            let name = path
                .strip_prefix(root)
                .expect("relative artifact")
                .to_owned();
            files.insert(name, std::fs::read(path).expect("artifact bytes"));
        }
    }
}

#[test]
fn all_backends_build_identical_bytes_in_different_environments() {
    compare_builds(false);
}

#[test]
fn partial_builds_and_their_refusal_manifests_are_reproducible() {
    compare_builds(true);
}

fn config_capture_fixture() -> scratch::StdScratchDir {
    let root = scratch::StdScratchDir::in_std_target("config-capture");
    let app = root.join("app");
    for path in [
        "app/node_modules",
        "dependency",
        "pause",
        "cwd",
        "home",
        "tmp",
    ] {
        std::fs::create_dir_all(root.join(path)).expect("fixture directory");
    }
    for (path, text) in [
        ("pnpm-workspace.yaml", "packages: [app, dependency]"),
        (
            "app/package.json",
            r#"{"type":"module","dependencies":{"dep":"workspace:*"}}"#,
        ),
        (
            "dependency/package.json",
            r#"{"name":"dep","version":"1.0.0","type":"module","exports":"./index.ts"}"#,
        ),
        (
            "dependency/index.ts",
            "export function value(): number { return 7; }",
        ),
        ("app/nts.config.ts", "export default {};"),
        (
            "app/tsconfig.good.json",
            r#"{"compilerOptions":{"strict":true,"target":"esnext","module":"esnext","moduleResolution":"bundler","types":[]},"files":["main.ts"]}"#,
        ),
        (
            "app/tsconfig.other.json",
            r#"{"extends":"./tsconfig.good.json","files":["other.ts"]}"#,
        ),
        (
            "app/main.ts",
            "import {value} from 'dep'; export function answer(): number { return value(); }",
        ),
        (
            "app/other.ts",
            "import {value} from 'dep'; import {missing} from './missing'; export function answer(): number { return value() + missing; }",
        ),
    ] {
        std::fs::write(root.join(path), text).expect("fixture input");
    }
    std::os::unix::fs::symlink(root.join("dependency"), app.join("node_modules/dep"))
        .expect("installed workspace dependency");
    scratch::write_executable(
        root.join("node"),
        r#"#!/bin/sh
if [ -n "${NTS_TEST_CAPTURE_PAUSE:-}" ]; then
    cd "$NTS_TEST_CAPTURE_PAUSE" || exit 1
    touch ready
    for step in $(seq 1 300); do
        [ -f release ] && break
        sleep .1
    done
    [ -f release ] || exit 1
fi
printf '{}'
"#,
    )
    .expect("fixture config evaluator");
    root
}

#[test]
fn prepared_hir_uses_the_config_owned_by_its_capture() {
    let root = config_capture_fixture();
    let app = root.join("app");
    let pause = root.join("pause");
    let compiler_command = || {
        let compiler =
            std::env::var_os("NTS_BIN").unwrap_or_else(|| env!("CARGO_BIN_EXE_nts").into());
        let mut command = Command::new(compiler);
        command
            .current_dir(&app)
            .env("NTS_NODE", root.join("node"))
            .env_remove("NTS_TEST_CAPTURE_PAUSE")
            .env_remove("NTS_NO_ACQUIRE");
        command
    };
    let command = |config: &str| {
        let mut command = compiler_command();
        command.arg("hir").arg(app.join(config)).args([
            "--prepared",
            "--backend",
            "c",
            "--checkers",
            "1",
        ]);
        command
    };
    let published_capture = || {
        command("tsconfig.nts.json")
            .arg("--no-acquire")
            .output()
            .expect("compile the published config")
    };
    let publish_named = || {
        let acquired = compiler_command()
            .arg("deps")
            .arg(app.join("tsconfig.good.json"))
            .output()
            .expect("acquire the named config");
        assert!(acquired.status.success(), "{acquired:?}");
    };

    publish_named();
    let fresh = published_capture();
    let good = command("tsconfig.good.json")
        .output()
        .expect("baseline HIR");
    assert!(good.status.success(), "{good:?}");
    assert!(String::from_utf8_lossy(&good.stdout).contains("func answer("));
    same_capture(&good, &fresh);
    let bad = command("tsconfig.other.json")
        .output()
        .expect("baseline diagnostics");
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stdout).contains("TS2307"));

    let mut paused = command("tsconfig.good.json");
    paused
        .current_dir(root.join("cwd"))
        .env("HOME", root.join("home"))
        .env("TMPDIR", root.join("tmp"))
        .env_remove("NTS_ORACLE_TYPESCRIPT")
        .env_remove("NTS_ORACLE_DEPENDENCIES")
        .env("NTS_TEST_CAPTURE_PAUSE", &pause);
    let actual = std::thread::scope(|scope| {
        let pending = scope.spawn(move || paused.output().expect("overlapping HIR"));
        let deadline = Instant::now() + Duration::from_secs(30);
        while !pause.join("ready").exists() {
            assert!(
                Instant::now() < deadline,
                "capture did not reach its config evaluator"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        // Acquisition has finished and the checker has not opened the project.
        // Publish the other config while the first command is still live.
        let other = command("tsconfig.other.json")
            .output()
            .expect("overlapping diagnostics");
        std::fs::write(pause.join("release"), "").expect("resume config evaluator");
        same_capture(&bad, &other);
        pending.join().expect("capture thread")
    });
    same_capture(&good, &actual);

    same_capture(&bad, &published_capture());
    publish_named();
    same_capture(&good, &published_capture());

    std::fs::write(
        app.join("main.ts"),
        "import {value} from 'dep'; import {changed} from './changed'; export function answer(): number { return value() + changed; }",
    )
    .expect("change the declared root");
    let changed = command("tsconfig.good.json")
        .output()
        .expect("changed project");
    assert_eq!(changed.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&changed.stdout).contains("TS2307 Cannot find module './changed'")
    );
}

fn same_capture(expected: &Output, actual: &Output) {
    assert_eq!(actual.status, expected.status, "{actual:?}");
    assert_eq!(actual.stdout, expected.stdout, "{actual:?}");
    assert_eq!(actual.stderr, expected.stderr, "{actual:?}");
}

fn compare_builds(partial: bool) {
    for (tool, flag) in [
        ("node", "--version"),
        ("clang", "--version"),
        ("jar", "--version"),
        ("javac", "-version"),
    ] {
        if !nts_codegen_jvm::toolchain::command(tool)
            .arg(flag)
            .output()
            .is_ok_and(|out| out.status.success())
        {
            assert!(
                std::env::var_os("NTS_TESTS_REQUIRE_TOOLING").is_none(),
                "{tool} is required"
            );
            eprintln!("SKIP deterministic builds: {tool} is not available");
            return;
        }
    }
    let fixture = Fixture(scratch::StdScratchDir::in_std_target("deterministic-all"));
    // Different depth also changes the relative spelling of SDK include paths.
    let trees = [fixture.0.join("left"), fixture.0.join("much/deeper/right")];
    let mut outputs = Vec::new();
    for (index, tree) in trees.iter().enumerate() {
        let app = build_project(tree, index, partial);
        let root = app.join(".nts/build");
        let mut files = BTreeMap::new();
        artifacts(&root, &root, &mut files);
        for required in [
            "c/linux-gnu-x86_64/program.c",
            "c/linux-gnu-x86_64/libc.so",
            "llvm/linux-gnu-x86_64/program.ll",
            "llvm/linux-gnu-x86_64/libllvm.so",
            "jvm/java-8/jvm.jar",
            "c/linux-gnu-x86_64/build-manifest.json",
            "llvm/linux-gnu-x86_64/build-manifest.json",
            "jvm/java-8/build-manifest.json",
        ] {
            assert!(
                !files.get(Path::new(required)).expect(required).is_empty(),
                "empty {required}"
            );
        }
        assert!(
            files
                .keys()
                .any(|path| path.extension().is_some_and(|ext| ext == "class")),
            "no emitted JVM classes"
        );
        outputs.push(files);
    }
    assert_eq!(
        outputs[0].keys().collect::<Vec<_>>(),
        outputs[1].keys().collect::<Vec<_>>(),
        "artifact inventories differ"
    );
    let changed: Vec<_> = outputs[0]
        .iter()
        .filter(|(path, bytes)| outputs[1][*path] != **bytes)
        .map(|(path, _)| path)
        .collect();
    assert!(
        changed.is_empty(),
        "artifacts depend on path/depth, cwd, TMPDIR, time or timezone: {changed:?}"
    );
}

fn project(tree: &Path) -> PathBuf {
    let app = tree.join("app");
    std::fs::create_dir_all(app.join("src")).expect("sources");
    std::fs::create_dir_all(tree.join("shared")).expect("external helper");
    std::fs::create_dir_all(app.join("node_modules/@nts")).expect("config package");
    std::os::unix::fs::symlink(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../config"),
        app.join("node_modules/@nts/config"),
    )
    .expect("linking config package");
    std::fs::write(app.join("src/main.ts"), "import { format } from '../../shared/helper.ts';\nexport function text(n: number): string { let value = n; const step = (): number => { value += 0.25; return value; }; return format(step()); }\nconsole.log(text(1));\n").expect("entry");
    std::fs::write(
        tree.join("shared/helper.ts"),
        "export function format(n: number): string { return String(n); }\n",
    )
    .expect("helper");
    std::fs::write(app.join("tsconfig.json"), r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"types":[],"allowImportingTsExtensions":true,"noEmit":true},"files":["src/main.ts"]}"#).expect("tsconfig");
    std::fs::write(
        app.join("nts.config.ts"),
        r"
import { defineConfig, library, target } from '@nts/config';
export default defineConfig({
  build: { cache: { local: false } },
  products: {
c: library.native({ entry: './src/main.ts', targets: [target.linux({backend: 'c'})] }),
llvm: library.native({ entry: './src/main.ts', targets: [target.linux({backend: 'llvm'})] }),
jvm: library.jvm({ entry: './src/main.ts', release: 8 })
  }
});
",
    )
    .expect("build config");
    app
}

fn build_project(tree: &Path, index: usize, partial: bool) -> PathBuf {
    let app = project(tree);
    if partial {
        let entry = app.join("src/main.ts");
        let mut source = std::fs::read_to_string(&entry).expect("entry");
        // A deliberately unsupported literal keeps this a refusal test even
        // as lowering gains support for other constructs.
        source.push_str("export function refused(): string { return /a/.source; }\n");
        std::fs::write(entry, source).expect("partial entry");
    }
    let tmp = tree.join("tmp");
    std::fs::create_dir_all(&tmp).expect("TMPDIR");
    if index > 0 {
        // ZIP's legacy timestamps have a two-second resolution.
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    for backend in ["c", "llvm", "jvm"] {
        // NTS_BIN also lets this exact guard run against a pinned old compiler.
        let compiler =
            std::env::var_os("NTS_BIN").unwrap_or_else(|| env!("CARGO_BIN_EXE_nts").into());
        let mut command = Command::new(compiler);
        if partial {
            command.arg("build").arg("--partial");
        } else {
            command.arg("build");
        }
        command
            .arg(app.join("tsconfig.json"))
            .arg("--product")
            .arg(backend)
            .current_dir(if index == 0 { &app } else { tree })
            .env("TMPDIR", &tmp)
            .env(
                "TZ",
                if index == 0 {
                    "UTC"
                } else {
                    "Pacific/Kiritimati"
                },
            )
            .env("NTS_NO_SNAPSHOT_CACHE", "1")
            .env("NTS_CHECKERS", "1");
        let out = command.output().expect("building deterministic artifacts");
        assert!(
            out.status.success(),
            "{backend}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stderr).contains("NTS1001"),
            partial,
            "{backend} refused code: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let target = if backend == "jvm" {
            "java-8"
        } else {
            "linux-gnu-x86_64"
        };
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(
                app.join(".nts/build")
                    .join(backend)
                    .join(target)
                    .join("build-manifest.json"),
            )
            .expect("manifest"),
        )
        .expect("manifest JSON");
        assert_eq!(manifest["partial"], partial);
    }
    app
}
