//! `--count` over one small case, counted twice: the columns it prints and
//! the agreement two runs of an unchanged build stay inside.

use anyhow::{Context, Result, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::symlink as symlink_directory;
#[cfg(windows)]
use std::os::windows::fs::symlink_dir as symlink_directory;
use std::path::Path;
use std::process::{Command, Output};

use crate::scratch::ScratchDir;

const REPO_INPUT_MANIFEST_DEPTH: usize = 2;
#[path = "../../../compiler/test-support/repo_input.rs"]
mod repo_input;

struct Row {
    names: Vec<String>,
    counts: Vec<u64>,
    bands: std::collections::BTreeMap<String, u64>,
    native: Vec<String>,
    phases: serde_json::Value,
    /// The build directory the run reported its phase records under.
    out: camino::Utf8PathBuf,
}

/// A measured JIT spread describes the sample; it cannot refuse an unrelated
/// landing. Native repeatability remains an instrument wiring requirement.
fn refuses(a: u64, b: u64, band: u64, native: bool) -> bool {
    native && u128::from(a.abs_diff(b)) * 10_000 > u128::from(a.min(b)) * u128::from(band)
}

fn workspace() -> Result<Utf8PathBuf> {
    camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .context("workspace root")
}

fn clear_git_environment(command: &mut Command) {
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
}

fn command_text(output: Output, command: &str) -> Result<String> {
    ensure!(
        output.status.success(),
        "{command}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

const IDENTITY_SOURCE: &str = "fixture-source.ts";
const SOURCE_RECIPE: &str = "tooling/cli/source-roots.txt";
const RUN_SESSION: &str = "tooling/bench/run-session.ts";
const CLEAN_SOURCE: &str = "export const value = 1;\n";

struct CountCheckout {
    scratch: ScratchDir,
    root: Utf8PathBuf,
}

impl CountCheckout {
    fn new() -> Result<Self> {
        let scratch = ScratchDir::in_target("benchmark-count");
        let root = scratch.join("checkout");
        fs::create_dir(&root)?;
        let checkout = Self { scratch, root };
        let workspace = workspace()?;

        for source in [
            repo_input::file("tsconfig.fixtures.json"),
            repo_input::file("benchmarks/package.json"),
            repo_input::file("benchmarks/common/bench.mjs"),
            repo_input::file("benchmarks/common/Bench.java"),
            repo_input::file("benchmarks/common/main.cpp"),
            repo_input::file("benchmarks/common/harness.h"),
            repo_input::file("benchmarks/cases/fib/case.ts"),
            repo_input::file("benchmarks/cases/fib/ref.cpp"),
            repo_input::file("benchmarks/cases/fib/ref.java"),
            repo_input::file("benchmarks/cases/fib/ref.provenance.json"),
            repo_input::file("tooling/bench/comparators.json"),
            repo_input::file("results/benchmarks/count-bands.json"),
        ] {
            fs::copy(&source, checkout.stage_path(&workspace, &source)?)?;
        }
        for source in [
            repo_input::file("benchmarks/cases/fib/driver.cpp"),
            repo_input::file("benchmarks/cases/fib/driver.java"),
            repo_input::file("benchmarks/cases/fib/driver.mjs"),
            repo_input::file("benchmarks/cases/fib/driver.ts"),
            repo_input::file("results/benchmarks/count-settle-warmups.json"),
        ] {
            if source.try_exists()? {
                fs::copy(&source, checkout.stage_path(&workspace, &source)?)?;
            }
        }
        let node_types = repo_input::directory("node_modules/@types");
        symlink_directory(
            node_types.as_path(),
            checkout.stage_path(&workspace, node_types.as_path())?,
        )?;

        for (source, uses_git) in [
            (repo_input::file("tooling/bench/run-session.ts"), true),
            (repo_input::file("tooling/bootstrap/awfy.ts"), true),
            (repo_input::file("tooling/bench/count-driver.ts"), false),
            (repo_input::file("tooling/bench/host-columns.ts"), false),
            (repo_input::file("tooling/gate/case-bound.ts"), false),
        ] {
            checkout.stage_entrypoint(&workspace, &source, uses_git)?;
        }

        let recipe = checkout.root.join(SOURCE_RECIPE);
        fs::create_dir_all(recipe.parent().context("fixture source recipe parent")?)?;
        fs::write(recipe, format!("nts-bench: {IDENTITY_SOURCE}\n"))?;
        fs::write(checkout.root.join(IDENTITY_SOURCE), CLEAN_SOURCE)?;
        fs::write(
            checkout.root.join(".gitignore"),
            "/benchmarks/\n/node_modules/\n/results/\n/target/\n/tsconfig.fixtures.json\n/tooling/*\n!/tooling/cli/\n",
        )?;
        checkout.git(&["init", "--quiet", "--template="])?;
        checkout.git(&["add", "--", ".gitignore", IDENTITY_SOURCE, SOURCE_RECIPE])?;
        checkout.git(&[
            "-c",
            "user.name=Benchmark fixture",
            "-c",
            "user.email=benchmark-fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "Count fixture",
        ])?;
        Ok(checkout)
    }

    /// Copies more of the repository's files into the checkout, at their
    /// own paths, for a test that counts more than `fib`.
    fn stage(&self, sources: &[std::path::PathBuf]) -> Result<()> {
        let workspace = workspace()?;
        for source in sources {
            fs::copy(source, self.stage_path(&workspace, source)?)?;
        }
        Ok(())
    }

    fn stage_path(&self, workspace: &Utf8Path, source: &Path) -> Result<Utf8PathBuf> {
        let relative = source.strip_prefix(workspace.as_std_path())?;
        let destination = self
            .root
            .join(Utf8Path::from_path(relative).context("fixture input path must be UTF-8")?);
        fs::create_dir_all(destination.parent().context("fixture input parent")?)?;
        Ok(destination)
    }

    fn stage_entrypoint(&self, workspace: &Utf8Path, source: &Path, uses_git: bool) -> Result<()> {
        let source_name =
            serde_json::to_string(source.to_str().context("tool path must be UTF-8")?)?;
        let environment = if uses_git {
            let isolated =
                serde_json::to_string(&std::collections::BTreeMap::from(self.git_settings()))?;
            format!("Object.assign(process.env, {isolated});\n")
        } else {
            String::new()
        };
        // The script keeps the fixture cwd and arguments. Only the module
        // name is resolved back to the real command so its imports work.
        let entrypoint = format!(
            "import {{ pathToFileURL }} from 'node:url';\n{environment}\
             process.argv[1] = {source_name};\nawait import(pathToFileURL(process.argv[1]).href);\n"
        );
        let path = self.stage_path(workspace, source)?;
        fs::write(&path, &entrypoint)?;
        assert_eq!(fs::read_to_string(&path)?, entrypoint, "{path}");
        Ok(())
    }

    fn git_settings(&self) -> [(&'static str, &str); 5] {
        [
            ("HOME", self.scratch.as_str()),
            ("XDG_CONFIG_HOME", self.scratch.as_str()),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_CONFIG_GLOBAL", "/dev/null"),
            // Git reads system attributes separately from system config.
            ("GIT_ATTR_NOSYSTEM", "1"),
        ]
    }

    fn git_environment(&self, command: &mut Command) {
        clear_git_environment(command);
        command.envs(self.git_settings());
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let mut command = Command::new("git");
        self.git_environment(&mut command);
        command_text(
            command
                .arg("--no-optional-locks")
                .args(args)
                .current_dir(&self.root)
                .output()?,
            &format!("fixture git {}", args.join(" ")),
        )
    }

    fn counted_at(&self, digest: &str) -> Result<serde_json::Value> {
        let mut command = Command::new("node");
        self.git_environment(&mut command);
        let text = command_text(
            command
                .arg(self.root.join(RUN_SESSION))
                .arg("counted-at")
                .arg(&self.root)
                .arg(digest)
                .current_dir(&self.root)
                .output()?,
            "fixture counted-at",
        )?;
        Ok(serde_json::from_str(&text)?)
    }

    fn source_digest(&self, head: &str) -> Result<String> {
        let mut command = Command::new("node");
        self.git_environment(&mut command);
        command_text(
            command
                .args([
                    "--input-type=module",
                    "--eval",
                    "import { pathToFileURL } from 'node:url';\n\
                     const [module, root, head] = process.argv.slice(1);\n\
                     const { sourceDigest } = await import(pathToFileURL(module).href);\n\
                     process.stdout.write(sourceDigest(root, head, 'nts-bench'));",
                    "--",
                ])
                .arg(repo_input::file("tooling/bench/source-identity.ts"))
                .arg(&self.root)
                .arg(head)
                .current_dir(&self.root)
                .output()?,
            "fixture source digest",
        )
    }
}

fn count_lanes(root: &Utf8Path, lanes: Option<&str>, args: &[&str]) -> Result<Output> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nts-bench"));
    clear_git_environment(&mut command);
    command
        .arg("--root")
        .arg(root.as_str())
        .args(args)
        .current_dir(root)
        .env_remove("NTS_BENCH_LANES");
    if let Some(lanes) = lanes {
        command.env("NTS_BENCH_LANES", lanes);
    }
    command.output().context("running nts-bench --count")
}

/// perf is the instrument; where it cannot count, there is nothing to
/// agree about, and the compile-time gate step says so on its own.
fn perf_counts() -> bool {
    let probe = std::process::Command::new("perf")
        .args(["stat", "-e", "instructions:u", "--", "true"])
        .output();
    let counts = probe.is_ok_and(|out| out.status.success());
    if !counts {
        eprintln!("perf cannot count here; counted agreement unmeasured");
    }
    counts
}

fn counted_row(root: &Utf8Path, args: &[&str]) -> Result<Row> {
    let output = count_lanes(root, None, args)?;
    ensure!(
        output.status.success(),
        "nts-bench --count fib failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout)?;
    let row = text
        .lines()
        .find(|line| line.starts_with("fib\t"))
        .context("no counted fib row")?;
    let counts = row
        .split('\t')
        .skip(1)
        .map(|cell| {
            cell.parse::<u64>()
                .with_context(|| format!("counted cell {cell}"))
        })
        .collect::<Result<Vec<_>>>()?;
    let names = text
        .lines()
        .find_map(|line| line.strip_prefix("case\t"))
        .context("no column names")?
        .split('\t')
        .map(str::to_owned)
        .collect();
    let bands = serde_json::from_str(
        text.lines()
            .find_map(|line| line.strip_prefix("noise bands (basis points): "))
            .context("no measured column bands")?,
    )?;
    let native = text
        .lines()
        .find_map(|line| line.strip_prefix("native repeat checks: "))
        .context("no native column declaration")?
        .split(", ")
        .map(str::to_owned)
        .collect();
    let records = text
        .lines()
        .find_map(|line| line.strip_prefix("phase records: "))
        .context("no phase record location")?;
    let out = records
        .strip_suffix("/phases/<row>.phases.json")
        .context("phase records outside a build directory")?
        .into();
    let phases = records.replace("<row>", "fib");
    let phases = serde_json::from_slice(
        &std::fs::read(&phases).with_context(|| format!("reading {phases}"))?,
    )?;
    Ok(Row {
        names,
        counts,
        bands,
        native,
        phases,
        out,
    })
}

#[test]
fn supplied_counts_refuse_native_drift_but_never_a_jit_tiering_draw() {
    assert!(
        refuses(1_000_000, 1_010_000, 1, true),
        "a native 1% drift exceeds a tight measured band"
    );
    for (a, b) in [(8_989_882, 8_423_963), (8_009_434, 8_278_669)] {
        assert!(
            !refuses(a, b, 0, false),
            "even a JIT draw outside the observed band is informational"
        );
    }
    assert!(!refuses(1_000_000, 1_000_001, 1, true));
}

#[test]
fn an_unknown_group_refuses_before_setup() -> Result<()> {
    let output = count_lanes(
        &workspace()?,
        None,
        &["--count", "--group", "no-such-group"],
    )?;
    ensure!(!output.status.success(), "an unknown group was accepted");
    ensure!(
        String::from_utf8_lossy(&output.stderr).contains("unknown benchmark group"),
        "unknown group refusal names the group: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn count_provenance_distinguishes_clean_tracked_dirty_and_untracked_checkouts() -> Result<()> {
    let checkout = CountCheckout::new()?;
    let head = checkout.git(&["rev-parse", "HEAD"])?;
    let digest = checkout.source_digest(&head)?;
    assert_eq!(
        checkout.counted_at(&digest)?,
        serde_json::json!({"commit": head})
    );

    let short_head = &head[..12];
    let tracked = checkout.root.join(IDENTITY_SOURCE);
    fs::write(&tracked, "export const value = 2;\n")?;
    assert_eq!(
        checkout.counted_at(&digest)?,
        serde_json::json!({
            "commit": null,
            "why": format!("the checkout differs from {short_head} at {IDENTITY_SOURCE}"),
        })
    );

    fs::write(&tracked, CLEAN_SOURCE)?;
    fs::write(checkout.root.join("extra.ts"), "\n")?;
    assert_eq!(
        checkout.counted_at(&digest)?,
        serde_json::json!({
            "commit": null,
            "why": format!("the checkout differs from {short_head} at extra.ts"),
        })
    );
    Ok(())
}

#[test]
fn real_count_wiring_checks_every_column_and_only_native_repeatability() -> Result<()> {
    if !perf_counts() {
        return Ok(());
    }
    let checkout = CountCheckout::new()?;
    let first = counted_row(&checkout.root, &["--count", "fib"])?;
    // The same build directory, named relative to the cwd (the root): the host
    // columns run from a workspace of their own, where a relative path handed
    // to a child (perf's FIFOs, Bun's executable) would name another place.
    let relative = first
        .out
        .strip_prefix(&checkout.root)
        .context("the default build directory lies below the root")?
        .to_owned();
    let second = counted_row(
        &checkout.root,
        &["--count", "--out", relative.as_str(), "fib"],
    )?;
    assert_eq!(second.out, first.out, "one build directory, however named");
    assert_eq!(
        first.counts.len(),
        9,
        "every column counted and its checksum accepted"
    );
    assert_eq!(first.names, second.names);
    assert_eq!(first.bands, second.bands);
    assert_eq!(first.native, ["nts C", "nts LLVM", "C++", "ScriptC"]);
    assert_eq!(first.native, second.native);
    phases_cover_the_counted_row(&first.names, &first.phases)?;
    for ((name, a), b) in first.names.iter().zip(&first.counts).zip(&second.counts) {
        assert!(*a > 0 && *b > 0, "{name} produced no instruction count");
        let band = *first
            .bands
            .get(name)
            .context("a column has no recorded band")?;
        let native = first.native.contains(name);
        let basis = u128::from(a.abs_diff(*b)) * 10_000 / u128::from((*a).min(*b));
        assert!(
            !refuses(*a, *b, band, native),
            "native {name}: {a} vs {b} differ by {basis} basis points, past measured {band}"
        );
        if !native {
            eprintln!(
                "JIT {name}: observed repeat spread {basis} basis points; recorded {band}; informational"
            );
        }
    }
    Ok(())
}

/// The row's phase record names, by the table's own column names, a counted
/// run for every printed column this tool builds itself, one host run for
/// the engines, and the builds and emission behind them.
fn phases_cover_the_counted_row(names: &[String], phases: &serde_json::Value) -> Result<()> {
    ensure!(phases["version"] == 1 && phases["row"] == "fib" && phases["computed"] == true);
    for key in ["wall_s", "process_cpu_s", "children_cpu_s"] {
        ensure!(
            phases[key].as_f64().is_some_and(|value| value > 0.),
            "{key} is not a positive measurement: {}",
            phases[key]
        );
    }
    let stages = phases["builds"]["stages"]
        .as_array()
        .context("build stages")?;
    ensure!(
        captures(stages) == 1,
        "the row's program is captured once and shared by every emission: {stages:?}"
    );
    ensure!(
        stages.iter().any(|stage| stage["kind"] == "thread")
            && stages.iter().any(|stage| stage["kind"] == "external"),
        "the row's emission and its native builds are both recorded"
    );
    let built: Vec<_> = stages
        .iter()
        .filter(|stage| stage["kind"] == "external")
        .filter_map(|stage| stage["column"].as_str())
        .collect();
    let observed = phases["observed"].as_array().context("observed runs")?;
    let counted: Vec<_> = observed
        .iter()
        .filter(|run| run["phase"] == "count" && run["complete"] == true)
        .filter_map(|run| run["column"].as_str())
        .collect();
    let direct: Vec<_> = names
        .iter()
        .map(String::as_str)
        .filter(|name| built.contains(name))
        .collect();
    ensure!(
        direct.contains(&"nts C") && direct.contains(&"nts LLVM"),
        "the printed nts columns have build stages under their own names: {built:?}"
    );
    for column in direct.iter().chain(&["hosts"]) {
        ensure!(
            counted.contains(column),
            "no counted {column} run: {counted:?}"
        );
    }
    Ok(())
}

/// How many times a row's phase record says its program was captured.
fn captures(stages: &[serde_json::Value]) -> usize {
    stages
        .iter()
        .filter(|stage| stage["kind"] == "thread" && stage["phase"] == "capture")
        .count()
}

/// The columns of a phase record's stages or runs, as `(kind, column, phase)`.
fn columns(entries: &serde_json::Value) -> Result<Vec<(String, String, String)>> {
    entries
        .as_array()
        .context("phase entries")?
        .iter()
        .map(|entry| {
            let field = |key: &str| entry[key].as_str().unwrap_or_default().to_owned();
            Ok((field("kind"), field("column"), field("phase")))
        })
        .collect()
}

/// A count narrowed to the C lane does that lane's work alone: one capture,
/// the C emission, the C build and count, and node as the checksum oracle --
/// no f64 or LLVM emission, no C++ reference, no other engine.
#[test]
fn a_c_lane_count_captures_once_and_does_only_the_c_lanes_work() -> Result<()> {
    if !perf_counts() {
        return Ok(());
    }
    let checkout = CountCheckout::new()?;
    let output = count_lanes(&checkout.root, Some("c"), &["--count", "fib"])?;
    ensure!(
        output.status.success(),
        "NTS_BENCH_LANES=c nts-bench --count fib failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout)?;
    ensure!(
        text.lines().any(|line| line.starts_with("lane filter c: ")
            && line.contains("node: checksum oracle, uncounted under a lane filter")),
        "the header says why node's cell is empty: {text}"
    );
    let names: Vec<&str> = text
        .lines()
        .find_map(|line| line.strip_prefix("case\t"))
        .context("no column names")?
        .split('\t')
        .collect();
    let cells: Vec<&str> = text
        .lines()
        .find_map(|line| line.strip_prefix("fib\t"))
        .context("no counted fib row")?
        .split('\t')
        .collect();
    for (name, cell) in names.iter().zip(&cells) {
        if *name == "nts C" {
            ensure!(
                cell.parse::<u64>().is_ok_and(|count| count > 0),
                "nts C counted: {cell}"
            );
        } else {
            ensure!(
                *cell == "--",
                "{name} was not asked for, yet printed {cell}"
            );
        }
    }
    let path = text
        .lines()
        .find_map(|line| line.strip_prefix("phase records: "))
        .context("no phase record location")?
        .replace("<row>", "fib");
    let phases: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).with_context(|| format!("reading {path}"))?)?;
    let stages = phases["builds"]["stages"]
        .as_array()
        .context("build stages")?;
    ensure!(captures(stages) == 1, "one capture: {stages:?}");
    for (kind, column, phase) in columns(&phases["builds"]["stages"])? {
        ensure!(
            column == "nts C" || (column == "program" && phase == "capture"),
            "a stage outside the C lane ran: {kind} {column}: {phase}"
        );
    }
    let observed = columns(&phases["observed"])?;
    let runs: Vec<(&str, &str)> = observed
        .iter()
        .map(|(_, column, phase)| (column.as_str(), phase.as_str()))
        .collect();
    ensure!(
        runs == [("nts C", "count"), ("hosts", "count")],
        "the C lane's count and the node oracle, and nothing else: {runs:?}"
    );
    Ok(())
}

/// The full check's route (tooling/bench/native-counts.ts): a row counted on
/// C and LLVM in a build directory of its own, its structured counts one
/// JSON line a row after a header naming the binary's sources, and the
/// tree's `target/bench` left alone.
#[test]
fn a_structured_count_writes_its_rows_and_builds_in_its_own_directory() -> Result<()> {
    if !perf_counts() {
        return Ok(());
    }
    let checkout = CountCheckout::new()?;
    let (out, counts) = (
        checkout.scratch.join("build"),
        checkout.scratch.join("fib.jsonl"),
    );
    let output = count_lanes(
        &checkout.root,
        Some("c,llvm"),
        &[
            "--count",
            "--out",
            out.as_str(),
            "--counts",
            counts.as_str(),
            "fib",
        ],
    )?;
    ensure!(
        output.status.success(),
        "a structured count of fib failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout)?;
    let printed: Vec<&str> = text
        .lines()
        .find_map(|line| line.strip_prefix("fib\t"))
        .context("no counted fib row")?
        .split('\t')
        .collect();
    ensure!(
        text.contains(&format!("phase records: {out}/phases/<row>.phases.json")),
        "the phase records are in the row's own directory: {text}"
    );
    let lines: Vec<serde_json::Value> = std::fs::read_to_string(&counts)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    ensure!(lines.len() == 2, "a header and one row: {lines:?}");
    ensure!(
        lines[0]["status"] == "header"
            && lines[0]["source_digest"]
                .as_str()
                .is_some_and(|digest| digest.len() == 64),
        "the header names the binary's source digest: {}",
        lines[0]
    );
    let row = &lines[1];
    ensure!(
        row["row"] == "fib" && row["status"] == "counted",
        "fib counted: {row}"
    );
    for (column, at) in [("nts C", 0), ("nts LLVM", 1)] {
        let cell = &row["cells"][column];
        let (instructions, reps) = (
            cell["instructions"].as_u64().context("instructions")?,
            cell["reps"].as_u64().context("repetitions")?,
        );
        ensure!(
            ((instructions + reps / 2) / reps).to_string() == printed[at],
            "{column}'s structured count is the printed one: {cell} against {}",
            printed[at]
        );
    }
    ensure!(
        row["cells"]["C++"]["absent"].is_string(),
        "an unselected column says why it has no count: {row}"
    );
    Ok(())
}

/// A promised workload's native columns compile `benchmarks/common/settle.c`,
/// a checkout source that includes the generated `nts_runtime.h` and
/// `nts_uv_host.h`. A count with a build directory of its own reads both from
/// there: the staged checkout has no `target/bench` where an earlier run
/// could have left a copy to hide a wrong include path.
#[test]
fn a_promised_count_reads_its_support_headers_from_its_own_build_directory() -> Result<()> {
    if !perf_counts() {
        return Ok(());
    }
    let checkout = CountCheckout::new()?;
    checkout.stage(&[
        repo_input::file("benchmarks/common/settle.c"),
        repo_input::file("benchmarks/cases/event-loop-promises/case.ts"),
    ])?;
    let (out, counts) = (
        checkout.scratch.join("build"),
        checkout.scratch.join("event-loop-promises.jsonl"),
    );
    let output = count_lanes(
        &checkout.root,
        Some("c,llvm"),
        &[
            "--count",
            "--out",
            out.as_str(),
            "--counts",
            counts.as_str(),
            "event-loop-promises",
        ],
    )?;
    ensure!(
        output.status.success(),
        "settle.c finds nts_runtime.h and nts_uv_host.h in the row's own build directory \
         {out}, and the promised row counts: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    for header in ["nts_runtime.h", "nts_uv_host.h"] {
        ensure!(
            out.join(header).is_file(),
            "{header} is written to the row's build directory {out}"
        );
    }
    // Nothing under the checkout's own build root either: no default
    // directory there could have held a copy of either header.
    let tree = checkout.root.join("target");
    ensure!(
        !tree.exists(),
        "a count with its own build directory writes nothing under the checkout's {tree}"
    );
    let lines: Vec<serde_json::Value> = std::fs::read_to_string(&counts)?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<_, _>>()?;
    let row = lines
        .iter()
        .find(|line| line["row"] == "event-loop-promises")
        .context("no structured event-loop-promises row")?;
    // `counted` is printed only once every built column agreed with node's
    // checksum (`agreed`): the oracle ran and matched.
    ensure!(
        row["status"] == "counted",
        "event-loop-promises counted, its checksum agreeing with node: {row}"
    );
    for column in ["nts C", "nts LLVM"] {
        let cell = &row["cells"][column];
        ensure!(
            cell["instructions"].as_u64().is_some_and(|count| count > 0)
                && cell["reps"].as_u64().is_some_and(|reps| reps > 0),
            "{column} counted the promised row on the libuv host: {cell}"
        );
    }
    Ok(())
}
