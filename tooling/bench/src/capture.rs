//! The identities of the files actually checked, owned before the snapshot is dropped.
use anyhow::{Context, Result, bail, ensure};
use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use nts_semantic_schema::{SemanticSnapshot, reachability::is_declaration_file};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct File {
    path: String,
    digest: String,
    rewritten_by: Option<String>,
    /// The compiler provider that supplied the text, as the snapshot records
    /// it: part of what nts compiled, never a file of the row to copy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bundled_by: Option<String>,
    #[serde(skip)]
    repository_declaration: bool,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Capture {
    algorithm: String,
    workload: Vec<File>,
    declarations: Vec<File>,
    drivers: Vec<(String, String)>,
}

impl Capture {
    pub(super) fn of(
        snapshot: &SemanticSnapshot,
        root: &Utf8Path,
        case: &Utf8Path,
    ) -> Result<Self> {
        let mut workload = Vec::new();
        let mut declarations = Vec::new();
        for source in &snapshot.sources {
            let display = Utf8Path::new(source.display_path.as_str());
            let declaration = is_declaration_file(&source.uri);
            let file = File {
                path: source.uri.clone(),
                digest: hex(&source.digest.0),
                rewritten_by: source.rewritten_by.clone(),
                bundled_by: source
                    .bundled
                    .as_ref()
                    .map(|bundled| bundled.provider.clone()),
                repository_declaration: declaration
                    && display.is_absolute()
                    && !display
                        .components()
                        .any(|part| part.as_str() == "node_modules"),
            };
            if declaration {
                declarations.push(file.clone());
            }
            // Unknown or workload-owned declarations may affect emission (for example const enums).
            // Keep every checked source in the equivalence inventory; no suffix is proof of a toolchain-only file.
            workload.push(file);
        }
        workload.sort_by(|a, b| a.path.cmp(&b.path));
        declarations.sort_by(|a, b| a.path.cmp(&b.path));
        let mut drivers = Vec::new();
        for name in ["driver.cpp", "driver.java", "driver.mjs", "driver.ts"] {
            let path = case.join(name);
            if path.exists() {
                let bytes = std::fs::read(&path).with_context(|| format!("reading {path}"))?;
                let hash = hmac_sha256::Hash::hash(&bytes);
                drivers.push((path.strip_prefix(root)?.to_string(), hex(&hash)));
            }
        }
        Ok(Self {
            algorithm: "xxh3-128-le-checked-utf8-v1".to_owned(),
            workload,
            declarations,
            drivers,
        })
    }

    /// The captured executable files shared by the host comparators: the
    /// row's own files. A bundled source is nts's implementation of a host
    /// facility, such as Node's timers, which each host brings itself.
    pub(super) fn executed_sources(
        &self,
        project: &Utf8Path,
        root: &Utf8Path,
    ) -> Result<Vec<Utf8PathBuf>> {
        Self::comparator_paths(
            project,
            root,
            self.workload
                .iter()
                .filter(|file| file.bundled_by.is_none() && !is_declaration_file(&file.path)),
        )
    }

    /// The additional captured files `ScriptC` needs to check the staged project.
    /// Bundled libraries and installed types belong to its own toolchain.
    pub(super) fn scriptc_declarations(
        &self,
        project: &Utf8Path,
        root: &Utf8Path,
    ) -> Result<Vec<Utf8PathBuf>> {
        Self::comparator_paths(
            project,
            root,
            self.declarations
                .iter()
                .filter(|file| file.bundled_by.is_none() && file.repository_declaration),
        )
    }

    /// Workspace URIs are relative to the captured config's directory.
    fn comparator_paths<'a>(
        project: &Utf8Path,
        root: &Utf8Path,
        files: impl Iterator<Item = &'a File>,
    ) -> Result<Vec<Utf8PathBuf>> {
        let project = project
            .canonicalize_utf8()
            .with_context(|| format!("resolving {project}"))?;
        let root = root
            .canonicalize_utf8()
            .with_context(|| format!("resolving {root}"))?;
        let mut sources = Vec::new();
        for file in files {
            let relative = file
                .path
                .strip_prefix("nts-workspace:///")
                .with_context(|| format!("{} is not a workspace URI", file.path))?;
            let mut path = project.clone();
            for component in Utf8Path::new(relative).components() {
                match component {
                    Utf8Component::ParentDir => {
                        ensure!(path.pop(), "{} leaves the filesystem root", file.path);
                    }
                    Utf8Component::Normal(part) => path.push(part),
                    Utf8Component::CurDir => {}
                    _ => bail!("{} is not a relative workspace URI", file.path),
                }
            }
            let Ok(below) = path.strip_prefix(&root) else {
                bail!("{path} is a comparator source outside {root}");
            };
            sources.push(below.to_owned());
        }
        sources.sort();
        sources.dedup();
        Ok(sources)
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|byte| {
            [
                char::from(DIGITS[usize::from(byte >> 4)]),
                char::from(DIGITS[usize::from(byte & 15)]),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_local_declaration_content_change_changes_the_captured_workload() -> Result<()> {
        let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let case = crate::scratch::ScratchDir::path_in_target("benchmark-declaration-identity");
        std::fs::create_dir_all(&case)?;
        let config = case.join("tsconfig.json");
        std::fs::write(&config,serde_json::json!({"extends":root.join("tsconfig.fixtures.json"),"files":["main.ts","config.d.ts"]}).to_string())?;
        std::fs::write(
            case.join("main.ts"),
            "import { Config } from './config.js'; import type { Input } from './input.d.ts'; export function work(n:Input):number { return n+Config.value; }",
        )?;
        let declaration = case.join("config.d.ts");
        std::fs::write(case.join("input.d.ts"), "export type Input = number;")?;
        std::fs::write(case.join("unused.d.ts"), "export type Unused = string;")?;
        std::fs::write(&declaration, "export declare const enum Config { value=1 }")?;
        let before = Capture::of(&crate::capture_snapshot(&config)?, &root, &case)?;
        std::fs::write(&declaration, "export declare const enum Config { value=2 }")?;
        let after = Capture::of(&crate::capture_snapshot(&config)?, &root, &case)?;
        let select = |capture: &Capture| {
            capture
                .workload
                .iter()
                .find(|f| f.path.ends_with("/config.d.ts"))
                .map(|f| f.digest.clone())
        };
        assert!(
            select(&before).is_some(),
            "local declaration must participate in own-best identity"
        );
        assert_ne!(
            select(&before),
            select(&after),
            "the one changed declaration must change the workload inventory"
        );
        let case_path = case.canonicalize_utf8()?;
        let stage_root = case_path.parent().context("the case has a parent")?;
        let relative = case_path.strip_prefix(stage_root)?;
        assert_eq!(
            before.scriptc_declarations(&case, stage_root)?,
            [relative.join("config.d.ts"), relative.join("input.d.ts")],
        );
        assert_eq!(
            before.executed_sources(&case, stage_root)?,
            [relative.join("main.ts")],
        );
        std::fs::remove_dir_all(case)?;
        Ok(())
    }

    #[test]
    fn executed_sources_are_below_the_repository_and_deduplicated() -> Result<()> {
        let scratch = crate::scratch::ScratchDir::in_target("benchmark-executed-sources");
        let root = scratch.join("repository");
        let project = root.join("target/bench");
        std::fs::create_dir_all(&project)?;
        let file = |path: &str| File {
            path: path.to_owned(),
            digest: String::new(),
            rewritten_by: None,
            bundled_by: None,
            repository_declaration: false,
        };
        let capture = |workload: Vec<File>| Capture {
            algorithm: String::new(),
            workload,
            declarations: Vec::new(),
            drivers: Vec::new(),
        };
        let inside = capture(vec![
            file("nts-workspace:///../../benchmarks/cases/a/case.ts"),
            file("nts-workspace:///../../benchmarks/common/shared.ts"),
            file("nts-workspace:///../../benchmarks/cases/a/case.ts"),
            file("nts-workspace:///lib.es5.d.ts"),
        ]);
        assert_eq!(
            inside.executed_sources(&project, &root)?,
            ["benchmarks/cases/a/case.ts", "benchmarks/common/shared.ts"]
        );
        let outside = capture(vec![file("nts-workspace:///../../../stray.ts")]);
        let refused = outside
            .executed_sources(&project, &root)
            .err()
            .context("a source outside the repository must refuse the row")?;
        assert!(refused.to_string().contains("stray.ts"), "{refused}");
        Ok(())
    }

    /// The host comparators copy what `executed_sources` lists, from a clean
    /// tree. A program calling Node's timers also compiles the timer sources
    /// nts bundles, which no tree holds: the list must name the row's own
    /// files only, each one on disk. The control is the same group's
    /// timer-free row, whose list was right before bundled sources existed.
    #[test]
    fn comparator_sources_are_the_rows_own_files_on_disk() -> Result<()> {
        let scratch = crate::scratch::ScratchDir::in_target("benchmark-comparator-sources");
        for (case, bundled) in [
            (
                crate::repo_input::project("benchmarks/cases/event-loop-timers"),
                true,
            ),
            (
                crate::repo_input::directory("benchmarks/cases/event-loop-promises")
                    .as_path()
                    .to_owned(),
                false,
            ),
        ] {
            let case = Utf8PathBuf::try_from(case)?.canonicalize_utf8()?;
            let name = case.file_name().context("a case is named")?;
            let root = case
                .ancestors()
                .nth(3)
                .context("a case sits three levels below the repository root")?;
            ensure!(
                !case.join(".nts").exists(),
                "{case} is not clean: it holds a .nts folder"
            );
            let config = crate::case_tsconfig(&case, &scratch, name)?;
            let capture = Capture::of(&crate::capture_snapshot(&config)?, root, &case)?;
            let project = config.parent().context("a config sits in a directory")?;
            let executed = capture.executed_sources(project, root)?;
            assert_eq!(
                executed,
                [case.join("case.ts").strip_prefix(root)?.to_owned()],
                "{name}"
            );
            for path in executed
                .iter()
                .chain(&capture.scriptc_declarations(project, root)?)
            {
                assert!(
                    root.join(path).is_file(),
                    "{name} lists {path}, which no tree holds"
                );
            }
            let providers: Vec<_> = capture
                .workload
                .iter()
                .filter_map(|file| Some((file.path.as_str(), file.bundled_by.as_deref()?)))
                .collect();
            if bundled {
                // The bundled sources stay in the workload's identity.
                assert!(
                    providers.iter().any(|(path, provider)| {
                        path.ends_with("/activity.mts") && *provider == "node-timers"
                    }),
                    "{providers:?}"
                );
            } else {
                assert!(providers.is_empty(), "{name}: {providers:?}");
            }
        }
        Ok(())
    }

    #[test]
    fn scriptc_declarations_exclude_loaded_installed_types() -> Result<()> {
        let scratch = crate::scratch::ScratchDir::in_target("benchmark-installed-declarations");
        let root = scratch.join("repository");
        let types = root.join("node_modules/@types/nts-bench-installed");
        std::fs::create_dir_all(&types)?;
        // The frontend retains declarations from installed nts surfaces in the snapshot.
        std::fs::write(
            types.join("package.json"),
            r#"{"name":"@types/nts-bench-installed","version":"1.0.0","types":"index.d.ts","nts":{"surface":"c"}}"#,
        )?;
        let installed = types.join("index.d.ts");
        std::fs::write(&installed, "declare type InstalledInput = number;")?;
        std::fs::write(root.join("local.d.ts"), "export type LocalInput = number;")?;
        std::fs::write(
            root.join("main.ts"),
            "import type { LocalInput } from './local.d.ts'; export function work(n: InstalledInput): LocalInput { return n; }",
        )?;
        let config = root.join("tsconfig.json");
        std::fs::write(
            &config,
            serde_json::json!({
                "compilerOptions": { "strict": true, "typeRoots": ["./node_modules/@types"], "types": ["nts-bench-installed"] },
                "files": ["main.ts"],
            })
            .to_string(),
        )?;
        let snapshot = crate::capture_snapshot(&config)?;
        let installed = installed.canonicalize_utf8()?;
        assert!(
            snapshot
                .sources
                .iter()
                .any(|source| source.display_path == installed.as_str()),
            "{installed} must be present in the captured sources"
        );
        let capture = Capture::of(&snapshot, &root, &root)?;
        assert_eq!(capture.scriptc_declarations(&root, &root)?, ["local.d.ts"]);
        Ok(())
    }
}
