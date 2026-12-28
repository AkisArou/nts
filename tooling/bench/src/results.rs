//! Producers pass observations to TypeScript; it alone validates, publishes and renders records.
use anyhow::{Context, Result, ensure};
use camino::Utf8Path;
use std::io::Write;

/// Append-only recovery for a session whose current case cannot finish. Flush
/// each complete frame before announcing its row; publication still uses the
/// shared record authority, including all its checksum and workload checks.
pub(super) struct Journal(std::fs::File);

impl Journal {
    pub(super) fn create(path: &str, header: &serde_json::Value) -> Result<Self> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("creating benchmark journal {path}"))?;
        let mut journal = Self(file);
        journal.append(header)?;
        Ok(journal)
    }

    pub(super) fn append(&mut self, frame: &serde_json::Value) -> Result<()> {
        serde_json::to_writer(&mut self.0, frame)?;
        self.0.write_all(b"\n")?;
        self.0
            .sync_data()
            .context("committing benchmark journal frame")
    }
}

pub(super) fn command(root: &Utf8Path, mode: &str, args: &[&str]) -> Result<String> {
    let output = std::process::Command::new("node")
        .arg(root.join("tooling/bench/run-session.ts"))
        .arg(mode)
        .arg(root)
        .args(args)
        .current_dir(root)
        .output()
        .context("running the benchmark record authority")?;
    ensure!(
        output.status.success(),
        "benchmark record authority: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)
        .context("benchmark record output is not UTF-8")?
        .trim()
        .to_owned())
}

/// A foundation group's rows, read from the canonical declaration by the
/// shared authority before anything is set up or measured.
pub(super) fn group_cases(root: &Utf8Path, name: &str) -> Result<Vec<String>> {
    serde_json::from_str(&command(root, "group", &[name])?).context("invalid benchmark group rows")
}

/// The commit a count's settle points are of, or why it has none
/// (run-session.ts `countedAt`): HEAD, when the checkout is HEAD's and this
/// binary was built from HEAD's sources.
pub(super) fn counted_at(root: &Utf8Path) -> Result<serde_json::Value> {
    let text = command(root, "counted-at", &[env!("NTS_BENCH_SOURCE_DIGEST")])?;
    serde_json::from_str(&text).context("invalid count commit")
}

pub(super) fn begin(root: &Utf8Path) -> Result<serde_json::Value> {
    // The record authority holds this digest to the measured commit's sources.
    let binary = std::env::current_exe().context("benchmark executable path")?;
    let binary = binary.to_str().context("benchmark path is not UTF-8")?;
    let text = command(root, "begin", &[binary, env!("NTS_BENCH_SOURCE_DIGEST")])?;
    serde_json::from_str(&text).context("invalid benchmark run metadata")
}

pub(super) fn conditions(root: &Utf8Path) -> Result<serde_json::Value> {
    serde_json::from_str(&command(root, "conditions", &[])?)
        .context("invalid benchmark machine conditions")
}

/// A counted row's oracle: node's checksum from its one uncounted run
/// (`host-columns.ts` `oracleRun`), or why there is none.
pub(super) fn host_oracle(hosts: &serde_json::Value) -> Result<&str> {
    let oracle = &hosts["oracle"];
    if oracle["status"] != "OK" {
        anyhow::bail!(
            "node oracle did not complete: {}",
            oracle["reason"]
                .as_str()
                .or_else(|| oracle["status"].as_str())
                .unwrap_or("the host frame carries no oracle")
        );
    }
    oracle["checksum"]
        .as_str()
        .context("node oracle named no checksum")
}

pub(super) fn host_measured(
    hosts: &serde_json::Value,
    column: &str,
) -> Result<Option<super::Measured>> {
    let cell = &hosts["cells"][column];
    if cell["status"] != "OK" {
        return Ok(None);
    }
    let value = serde_json::json!({"ns_per_op":cell["nanoseconds"],"checksum":cell["checksum"],"spread":cell["spread"],"warm_capped":false,"instructions":cell["instructions"],"counted_reps":cell["counted_reps"]});
    Ok(Some(
        serde_json::from_value(value).context("invalid host observation")?,
    ))
}

/// The console is another view of the same validated row, not a second verdict policy.
pub(super) fn print_row(
    root: &Utf8Path,
    out: &Utf8Path,
    metadata: &serde_json::Value,
    measured: &super::Measurements,
    lanes: Option<&[String]>,
    failure: Option<&super::RowFailure>,
    builds: &super::build::Details,
) -> Result<()> {
    let failures = failure.map_or_else(
        || serde_json::json!({}),
        |f| serde_json::json!({measured.shown.clone():f}),
    );
    let raw = serde_json::json!({"metadata":metadata,"cases":[measured.shown],"measured":[measured],"lanes":lanes,"spoiled":[],"failed":[],"row_failures":failures,"builds":{measured.shown.clone():builds}});
    // Beside the row's build, in the run's own directory.
    let path = out.join(format!("{}.row.json", measured.shown));
    std::fs::write(&path, serde_json::to_string(&raw)?)?;
    println!("{}", command(root, "row", &[path.as_str()])?);
    Ok(())
}
