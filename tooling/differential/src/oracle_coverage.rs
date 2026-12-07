//! The checked-in promise is full coverage of an explicitly recorded population.
//! Tables belong to the fixture checkout, so a pinned compiler can check a new
//! fixture using its checked-in record without embedding that fixture forever.
//! Numeric rows promise complete delivery of an ordered case list. A body-only
//! change needs no new row: every gate run measures delivery again and detects
//! shortfalls or disagreements. Only a no-oracle row needs a source digest,
//! because no execution checks its empty-population exception.
//!
//! A source no row names yet is pending: not measured at landing and not a
//! failure, because the full check records it after landing
//! (`tooling/records/record-pending.ts`). A pending whole program is still a
//! [`Resolution::Program`]: what lowering decides about it -- a module-scope
//! statement it cut, a host it cannot run on -- is a compile-time fact no row
//! can change, so it declines at the landing that adds it, as it will once
//! recorded. A source whose rows exist but do not match is a recorded case
//! that changed, and stays an error.
use anyhow::{Context, Result, bail, ensure};
use camino::{Utf8Path, Utf8PathBuf};
use nts_codegen_common::Backend;
use serde_json::Value;

use super::check_report::Pending;

pub(super) const IDLE_MILLIS: u64 = 300_000;

pub(super) struct Coverage {
    pub(super) count: usize,
    pub(super) key: String,
    pub(super) budget: Option<Value>,
}

/// What the checked-in records promise for one source on one backend.
pub(super) enum Resolution {
    /// A recorded population, which the check measures and holds to its row.
    /// An empty one is a `no-oracle` row's explicit exception.
    Recorded(Coverage),
    /// A population of no cases: the source is a whole program, compared
    /// whole (`whole_program`) and held to its `program` row's answer, or
    /// pending when no row names it yet.
    Program(ProgramCoverage),
    /// No row names the source, which has cases to call, yet.
    Pending(Pending),
}

/// What a whole program's records promise: node's answer, or the budget a
/// run stopped at, which the check retries; neither outside the corpora.
pub(super) struct ProgramCoverage {
    pub(super) record: ProgramRecord,
    pub(super) budget: Option<Value>,
}

/// What a whole program's row says node answers.
pub(super) enum ProgramRecord {
    /// Its `program` row's answer, which node's run is held to.
    Answer(super::whole_program::Recorded),
    /// No row names it yet: its compile-time declines still apply, and then
    /// it compares nothing until the full check records it.
    Pending(Pending),
    /// No answer to hold node to: a source outside the corpora, or one whose
    /// row is a budget.
    Unrecorded,
}

pub(super) fn source_digest(entry: &Utf8Path) -> Result<String> {
    let bytes = std::fs::read(entry).with_context(|| format!("reading oracle source {entry}"))?;
    Ok(format!("{:032x}", xxhash_rust::xxh3::xxh3_128(&bytes)))
}

pub(super) fn root_and_source(entry: &Utf8Path) -> Option<(Utf8PathBuf, String)> {
    for root in entry.ancestors().skip(1) {
        if root.join("tsconfig.fixtures.json").is_file()
            && root.join("tooling/differential/Cargo.toml").is_file()
        {
            let relative = entry.strip_prefix(root).ok()?;
            if relative.starts_with("tests/programs") || relative.starts_with("benchmarks/cases") {
                return Some((root.to_owned(), relative.as_str().replace('\\', "/")));
            }
            return None;
        }
    }
    None
}

pub(super) fn resolve(
    entry: &Utf8Path,
    backend: Backend,
    cases: &[super::Testable],
) -> Result<Resolution> {
    let (ids, signature) = super::oracle_population(cases);
    let key = super::oracle_case_key(backend, &ids, &signature)?;
    let count = ids.len();
    let mut program = None;
    if let Some((root, source)) = root_and_source(entry) {
        let command = record_command(&source);
        let table = super::oracle_records::read(&root, &source)
            .with_context(|| format!("oracle not measured: {source}; run: {command}"))?;
        if !recorded(
            table.as_ref(),
            &source,
            backend.name(),
            &key,
            count,
            &source_digest(entry)?,
        )? {
            let pending = Pending {
                record: super::oracle_records::record_path(&source)?,
                source,
                command,
            };
            return Ok(if count == 0 {
                Resolution::Program(ProgramCoverage {
                    record: ProgramRecord::Pending(pending),
                    budget: None,
                })
            } else {
                Resolution::Pending(pending)
            });
        }
        if count == 0 {
            let table = table.as_ref().context("oracle records vanished")?;
            let row = table["rows"].as_array().and_then(|rows| {
                rows.iter()
                    .find(|row| row["source"] == source && row["keys"][backend.name()] == key)
            });
            if row.is_some_and(|row| row["kind"] == "no-oracle") {
                return Ok(Resolution::Recorded(Coverage {
                    count,
                    key,
                    budget: None,
                }));
            }
            program = row
                .filter(|row| row["kind"] == "program")
                .map(program_answer)
                .transpose()?;
        }
    }
    let budget = recorded_budget(entry, backend.name(), &key)?;
    if count == 0 {
        if let Some(budget) = &budget {
            eprintln!("ORACLE BUDGET (recorded, retrying): {entry}: {budget}");
        }
        return Ok(Resolution::Program(ProgramCoverage {
            record: program.map_or(ProgramRecord::Unrecorded, ProgramRecord::Answer),
            budget,
        }));
    }
    if let Some(budget) = &budget {
        if budget["outcome"] == "margin" {
            eprintln!("ORACLE MARGIN (recorded, no count): {entry}: {budget}");
        } else {
            eprintln!("ORACLE BUDGET (recorded, retrying): {entry}: {budget}");
        }
    }
    Ok(Resolution::Recorded(Coverage { count, key, budget }))
}

#[derive(Debug)]
pub(crate) struct BudgetExceeded {
    pub(crate) budget: Value,
    pub(crate) recorded: bool,
}
impl std::fmt::Display for BudgetExceeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ORACLE BUDGET: {}", self.budget)
    }
}
impl std::error::Error for BudgetExceeded {}

pub(super) fn recorded_budget(entry: &Utf8Path, backend: &str, key: &str) -> Result<Option<Value>> {
    let Some((root, source)) = root_and_source(entry) else {
        return Ok(None);
    };
    let Some(table) = super::oracle_records::read(&root, &source)? else {
        return Ok(None);
    };
    budget_of(&table, &source, backend, key)
}

/// The budget a fixture record answers a population with: its own row's, when
/// a row names the population (a measured one answers with none); else the
/// entry's plan budget, when it names the backend: its planner planned nothing
/// there, so it answers every driver of the entry.
fn budget_of(table: &Value, source: &str, backend: &str, key: &str) -> Result<Option<Value>> {
    let rows = table["rows"].as_array().context("oracle rows missing")?;
    if let Some(row) = rows
        .iter()
        .find(|row| row["source"] == source && row["keys"][backend] == key)
    {
        return Ok((row["kind"] == "budget").then(|| row["budget"].clone()));
    }
    Ok(unplanned(table, source, backend).map(|unplanned| unplanned["budget"].clone()))
}

/// The plan budget of `source`, when it names `backend`.
fn unplanned<'a>(table: &'a Value, source: &str, backend: &str) -> Option<&'a Value> {
    let unplanned = &table["unplanned"];
    (unplanned["source"] == source
        && unplanned["backends"]
            .as_array()?
            .iter()
            .any(|named| named == backend))
    .then_some(unplanned)
}

/// Whether a run that completed improves on its recorded budget: one stopped
/// at a bound that now completes does. A margin's runs completed as recorded,
/// so completing again is no improvement on it.
fn improves(budget: Option<&Value>) -> bool {
    budget.is_some_and(|budget| budget["outcome"] != "margin")
}

/// A hint schedules fresh recording. It never supplies a count or a verdict.
pub(super) fn improvement(entry: &Utf8Path, coverage: &Coverage) -> Result<()> {
    if !improves(coverage.budget.as_ref()) {
        return Ok(());
    }
    let Some((root, source)) = root_and_source(entry) else {
        return Ok(());
    };
    let fixture = source.split('/').take(3).collect::<Vec<_>>().join("/");
    let record = root.join(super::oracle_records::record_path(&source)?);
    let home = std::env::var("HOME").context("oracle improvement has no HOME")?;
    let directory = Utf8Path::new(&home).join(".cache/nts-oracle-record/improvements");
    std::fs::create_dir_all(&directory)?;
    let file = directory.join(format!(
        "{}.json",
        super::oracle_emit::digest(fixture.as_bytes())
    ));
    nts_publication::write(
        file.as_std_path(),
        serde_json::to_vec(
            &serde_json::json!({"fixture":fixture,"recordSha256":super::oracle_emit::digest(&std::fs::read(record)?)}),
        )?,
    )?;
    eprintln!(
        "ORACLE IMPROVED: {source}: budget -> measured {}; fresh recording requested",
        coverage.count
    );
    Ok(())
}

/// Whether the source is recorded, holding a recorded one to its row. `false`
/// is pending: its fixture has no record yet. A record that has no row for the
/// source is stale, not pending -- every consumer can check pending against the
/// record store, so no other answer may stand for it.
fn recorded(
    table: Option<&Value>,
    source: &str,
    backend: &str,
    key: &str,
    generated: usize,
    digest: &str,
) -> Result<bool> {
    let Some(table) = table else {
        return Ok(false);
    };
    validate(table, source, backend, key, generated, digest)?;
    Ok(true)
}

/// A `program` row's recorded answer, which `validate` has already held to
/// its shape.
fn program_answer(row: &Value) -> Result<super::whole_program::Recorded> {
    Ok(super::whole_program::Recorded {
        stdout_sha256: row["stdout_sha256"]
            .as_str()
            .context("program row has no stdout digest")?
            .to_owned(),
        stdout_bytes: row["stdout_bytes"]
            .as_u64()
            .and_then(|bytes| usize::try_from(bytes).ok())
            .context("program row has no stdout length")?,
        exit_code: row["exit_code"]
            .as_i64()
            .and_then(|code| i32::try_from(code).ok())
            .context("program row has no exit status")?,
    })
}

fn record_command(source: &str) -> String {
    let path = source.split('/').take(3).collect::<Vec<_>>().join("/");
    let quoted = if path
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/-_.".contains(c))
    {
        path
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    };
    format!("node tooling/differential/record-oracles.ts {quoted}")
}

fn validate(
    table: &Value,
    source: &str,
    backend: &str,
    key: &str,
    generated: usize,
    digest: &str,
) -> Result<()> {
    let command = record_command(source);
    ensure!(
        table["version"] == 1,
        "oracle not measured: unknown count-table version"
    );
    let rows = table["rows"]
        .as_array()
        .context("oracle not measured: count table needs rows")?;
    let found: Vec<_> = rows
        .iter()
        .filter(|row| row["source"] == source && row["keys"][backend] == key)
        .collect();
    // No row names the population, and the entry's planner planned nothing on
    // this backend: its plan budget is the recorded answer.
    if found.is_empty()
        && let Some(plan) = unplanned(table, source, backend)
    {
        super::oracle_records::validate_budget(&plan["budget"], true)?;
        return Ok(());
    }
    ensure!(
        found.len() == 1,
        "oracle not measured: {source} ({backend}) has no unique recorded population {key}; run: {command}"
    );
    let row = found[0];
    if row["kind"] == "no-oracle" {
        ensure!(
            generated == 0
                && row["source_digest"] == digest
                && row.get("count").is_none()
                && row["reason"]
                    .as_str()
                    .is_some_and(|reason| !reason.is_empty()),
            "oracle not measured: no-oracle identity changed for {source} ({backend}); re-record it explicitly"
        );
        return Ok(());
    }
    if row["kind"] == "program" {
        ensure!(
            generated == 0
                && row["source_digest"] == digest
                && row.get("count").is_none()
                && row["stdout_sha256"]
                    .as_str()
                    .is_some_and(|text| text.len() == 64
                        && text.bytes().all(|byte| byte.is_ascii_hexdigit()))
                && row["stdout_bytes"].is_u64()
                && row["exit_code"]
                    .as_i64()
                    .is_some_and(|code| (0..=255).contains(&code)),
            "oracle not measured: program identity changed for {source} ({backend}); re-record it explicitly"
        );
        return Ok(());
    }
    if row["kind"] == "budget" {
        ensure!(
            row.get("count").is_none()
                && row.get("complete").is_none()
                && row["budget"]["version"] == 2,
            "invalid versioned oracle budget row: {source}"
        );
        super::oracle_records::validate_budget(&row["budget"], false)?;
        return Ok(());
    }
    ensure!(
        generated > 0 || row["kind"] != "measured",
        "oracle not measured: {source} ({backend}) plans no cases, so it is a whole program, \
         which a `program` row records; delete {} so the full check records it",
        super::oracle_records::record_path(source).unwrap_or_else(|_| source.to_owned())
    );
    ensure!(
        row["kind"] == "measured"
            && row["complete"] == true
            && row["count"].as_u64() == u64::try_from(generated).ok(),
        "oracle not measured: recorded count for {source} ({backend}) is not its full generated count"
    );
    Ok(())
}

pub(super) fn measured_rows(
    mut rows: Vec<String>,
    done: Option<usize>,
    status: &Value,
    coverage: &Coverage,
) -> Result<Vec<String>> {
    let exit = status["exit_code"].as_i64();
    let signal = &status["signal"];
    let stop = status
        .get("stop")
        .context("oracle not measured: missing supervisor disposition")?;
    let stopped = !stop.is_null();
    if stopped {
        serde_json::from_value::<super::check_report::Incomplete>(stop.clone())
            .context("oracle not measured: invalid supervisor disposition")?;
    }
    ensure!(
        status["version"] == 2
            && status["error"].is_null()
            && (exit.is_some() || !signal.is_null()),
        "oracle not measured: supervisor did not complete: {status}"
    );
    if stopped || !signal.is_null() || done != Some(rows.len()) || rows.len() < coverage.count {
        bail!(
            "oracle not measured: delivered {} of {} promised rows; done={done:?}, exit={exit:?}, signal={signal:?}, supervisor_stop={stop}",
            rows.len(),
            coverage.count
        );
    }
    // A genuine nonzero exit is retained separately. It cannot turn a short
    // result into a measured prefix, or impersonate the supervisor's guard.
    rows.truncate(coverage.count);
    Ok(rows)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn stale_or_lowered_records_are_not_a_promise() {
        let mut table = json!({"version":1,"rows":[{"kind":"measured","source":"a","keys":{"c":"key"},"complete":true,"count":2}]});
        validate(&table, "a", "c", "key", 2, "digest").unwrap();
        assert!(validate(&table, "a", "c", "changed", 2, "digest").is_err());
        table["rows"][0]["count"] = json!(1);
        assert!(validate(&table, "a", "c", "key", 2, "digest").is_err());
    }

    #[test]
    fn a_fixture_with_no_record_is_pending_and_a_changed_row_still_fails() {
        let table = json!({"version":1,"rows":[{"kind":"measured","source":"a",
            "keys":{"c":"key"},"complete":true,"count":2}]});
        assert!(
            !recorded(None, "a", "c", "key", 2, "digest").unwrap(),
            "no fixture record"
        );
        assert!(recorded(Some(&table), "a", "c", "key", 2, "digest").unwrap());
        for (source, backend, key, count) in [
            ("a", "c", "changed", 2),
            ("a", "c", "key", 3),
            ("a", "llvm", "key", 2),
            ("b", "c", "key", 2),
        ] {
            assert!(
                recorded(Some(&table), source, backend, key, count, "digest").is_err(),
                "a recorded fixture that changed still fails: {source} {backend} {key} {count}"
            );
        }
    }

    #[test]
    fn measured_driver_provenance_never_hides_a_changed_count() {
        let table = json!({"version":1,"rows":[{"kind":"measured","source":"a",
            "keys":{"c":"key"},"complete":true,"count":2,"driver_sha256":"f".repeat(64)}]});
        validate(&table, "a", "c", "key", 2, "digest").unwrap();
        assert!(validate(&table, "a", "c", "key", 3, "digest").is_err());
    }

    #[test]
    fn a_compact_row_never_borrows_another_backends_identity() {
        let table = json!({"version":1,"rows":[{"kind":"measured","source":"a",
            "keys":{"c":"key"},"complete":true,"count":2}]});
        validate(&table, "a", "c", "key", 2, "digest").unwrap();
        assert!(validate(&table, "a", "llvm", "key", 2, "digest").is_err());
    }

    #[test]
    fn a_completed_run_improves_on_a_recorded_stop_and_never_on_a_margin() {
        assert!(!improves(None));
        assert!(improves(Some(
            &json!({"version":2,"phase":"execute","outcome":"timeout",
            "bound":60,"signal":"SIGKILL"})
        )));
        let margin = json!({"version":2,"phase":"execute","outcome":"margin","bound":60,
            "signal":null});
        assert!(
            !improves(Some(&margin)),
            "a margin's runs complete as recorded"
        );
        let table = json!({"version":1,"rows":[{"kind":"budget","source":"a","keys":{"c":"key"},
            "budget":margin}]});
        validate(&table, "a", "c", "key", 120, "digest").unwrap();
    }

    #[test]
    fn a_plan_budget_answers_every_driver_of_its_entry_that_no_row_answers() {
        let plan = json!({"version":2,"phase":"plan","outcome":"timeout","bound":600,
            "signal":"SIGKILL"});
        let mut table = json!({"version":1,"rows":[],
            "unplanned":{"source":"a","backends":["c","llvm"],"budget":plan}});
        for (key, generated) in [("one", 3), ("another", 0)] {
            validate(&table, "a", "c", key, generated, "digest").unwrap();
            assert_eq!(
                budget_of(&table, "a", "c", key).unwrap(),
                Some(plan.clone())
            );
        }
        validate(&table, "a", "llvm", "one", 3, "digest").unwrap();
        assert!(
            validate(&table, "a", "jvm", "one", 3, "digest").is_err(),
            "a backend it does not name"
        );
        assert!(
            validate(&table, "b", "c", "one", 3, "digest").is_err(),
            "another entry"
        );
        assert_eq!(budget_of(&table, "a", "jvm", "one").unwrap(), None);
        // A row that names the population wins, and is held to its count.
        table["rows"] = json!([{"kind":"measured","source":"a","keys":{"c":"one"},
            "complete":true,"count":3}]);
        validate(&table, "a", "c", "one", 3, "digest").unwrap();
        assert!(validate(&table, "a", "c", "one", 2, "digest").is_err());
        assert_eq!(budget_of(&table, "a", "c", "one").unwrap(), None);
        assert_eq!(
            budget_of(&table, "a", "c", "another").unwrap(),
            Some(plan.clone())
        );
        assert!(
            improves(Some(&plan)),
            "a completed run improves on a stop at the plan's bound"
        );
    }

    #[test]
    fn no_oracle_is_an_explicit_empty_source_identity_never_a_numeric_zero() {
        let mut table = json!({"version":1,"rows":[{"kind":"no-oracle","source":"jsx",
            "keys":{"c":"empty"},"source_digest":"digest","reason":"node cannot load .tsx directly"}]});
        validate(&table, "jsx", "c", "empty", 0, "digest").unwrap();
        assert!(validate(&table, "jsx", "c", "empty", 0, "changed").is_err());
        assert!(validate(&table, "jsx", "c", "empty", 1, "digest").is_err());
        table["rows"][0]["count"] = json!(0);
        assert!(validate(&table, "jsx", "c", "empty", 0, "digest").is_err());
    }

    #[test]
    fn a_program_row_binds_its_source_and_answer_and_replaces_a_numeric_zero() {
        let mut table = json!({"version":1,"rows":[{"kind":"program","source":"tests/programs/whole/src/main.ts",
            "keys":{"c":"empty"},"source_digest":"digest","stdout_sha256":"a".repeat(64),
            "stdout_bytes":12,"exit_code":0}]});
        let source = "tests/programs/whole/src/main.ts";
        validate(&table, source, "c", "empty", 0, "digest").unwrap();
        assert!(validate(&table, source, "c", "empty", 0, "changed").is_err());
        assert!(validate(&table, source, "c", "empty", 1, "digest").is_err());
        assert_eq!(
            program_answer(&table["rows"][0]).unwrap(),
            super::super::whole_program::Recorded {
                stdout_sha256: "a".repeat(64),
                stdout_bytes: 12,
                exit_code: 0
            }
        );
        table["rows"][0]["exit_code"] = json!(-1);
        assert!(validate(&table, source, "c", "empty", 0, "digest").is_err());
        let zero = json!({"version":1,"rows":[{"kind":"measured","source":source,
            "keys":{"c":"empty"},"complete":true,"count":0}]});
        let refused = validate(&zero, source, "c", "empty", 0, "digest").unwrap_err();
        assert!(refused.to_string().contains("whole program"), "{refused}");
    }

    #[test]
    fn no_guarded_or_truncated_prefix_can_be_compared() {
        let coverage = Coverage {
            count: 2,
            key: "key".into(),
            budget: None,
        };
        let status = json!({"version":2,"exit_code":0,"signal":null,"stop":null});
        assert!(measured_rows(vec!["one".into(), "two".into()], None, &status, &coverage).is_err());
        assert!(measured_rows(vec!["one".into()], Some(1), &status, &coverage).is_err());
        let killed = json!({"version":2,"exit_code":null,"signal":"SIGKILL",
            "stop":{"kind":"hung","reason":"no activity for 300000 ms"}});
        for (rows, done) in [
            (vec!["one".into()], None),
            (vec!["one".into(), "two".into()], Some(2)),
        ] {
            let held = measured_rows(rows, done, &killed, &coverage)
                .unwrap_err()
                .to_string();
            assert!(
                held.contains(
                    r#"supervisor_stop={"kind":"hung","reason":"no activity for 300000 ms"}"#
                ),
                "{held}"
            );
        }
        let own124 = json!({"version":2,"exit_code":124,"signal":null,"stop":null});
        assert_eq!(
            measured_rows(
                vec!["one".into(), "two".into(), "surplus".into()],
                Some(3),
                &own124,
                &coverage
            )
            .unwrap(),
            vec!["one", "two"]
        );
    }
}
