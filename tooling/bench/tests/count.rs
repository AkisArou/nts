//! `--count` over one small case, counted twice: the columns it prints and
//! the agreement two runs of an unchanged build stay inside.

use anyhow::{Context, Result, ensure};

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

fn root() -> Result<camino::Utf8PathBuf> {
    camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .context("workspace root")
}

fn count(args: &[&str]) -> Result<std::process::Output> {
    count_lanes(None, args)
}

fn count_lanes(lanes: Option<&str>, args: &[&str]) -> Result<std::process::Output> {
    let root = root()?;
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_nts-bench"));
    command
        .arg("--root")
        .arg(root.as_str())
        .args(args)
        .current_dir(&root)
        .env_remove("NTS_BENCH_LANES");
    if let Some(lanes) = lanes {
        command.env("NTS_BENCH_LANES", lanes);
    }
    command.output().context("running nts-bench --count")
}

/// The tree's `target/bench` that every counted run here writes: a row's
/// config, programs and phase record are files named by the row, so two
/// counts of `fib` at once (this harness runs its cases in parallel) read
/// each other's half-written files. A test holds this for its runs and for
/// reading what they wrote.
fn bench_tree() -> std::sync::MutexGuard<'static, ()> {
    static TREE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TREE.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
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

fn counted_row(args: &[&str]) -> Result<Row> {
    let output = count(args)?;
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
    let output = count(&["--count", "--group", "no-such-group"])?;
    ensure!(!output.status.success(), "an unknown group was accepted");
    ensure!(
        String::from_utf8_lossy(&output.stderr).contains("unknown benchmark group"),
        "unknown group refusal names the group: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn real_count_wiring_checks_every_column_and_only_native_repeatability() -> Result<()> {
    if !perf_counts() {
        return Ok(());
    }
    let _tree = bench_tree();
    let first = counted_row(&["--count", "fib"])?;
    // The same build directory, named relative to the cwd (the root): the host
    // columns run from a workspace of their own, where a relative path handed
    // to a child (perf's FIFOs, Bun's executable) would name another place.
    let relative = first
        .out
        .strip_prefix(root()?)
        .context("the default build directory lies below the root")?
        .to_owned();
    let second = counted_row(&["--count", "--out", relative.as_str(), "fib"])?;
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
    let _tree = bench_tree();
    let output = count_lanes(Some("c"), &["--count", "fib"])?;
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
    let scratch = crate::scratch::ScratchDir::in_target("structured-count");
    let (out, counts) = (scratch.join("build"), scratch.join("fib.jsonl"));
    let output = count_lanes(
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
