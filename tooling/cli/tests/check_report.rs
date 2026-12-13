//! The public JSON command accounts for source calls even without native bindings.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Project(crate::scratch::StdScratchDir);

impl Project {
    fn new(source: &str) -> Self {
        let path = crate::scratch::StdScratchDir::path_in_std_target(&format!(
            "nts-check-report-{}",
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        std::fs::write(
            path.join("tsconfig.json"),
            serde_json::json!({"extends": root.join("tsconfig.fixtures.json"), "files": ["main.ts"]})
                .to_string(),
        )
        .unwrap();
        std::fs::write(path.join("main.ts"), source).unwrap();
        Self(path)
    }

    fn check(&self) -> (bool, serde_json::Value) {
        self.check_with_path(&std::env::var_os("PATH").unwrap())
    }

    fn check_with_path(&self, path: &std::ffi::OsStr) -> (bool, serde_json::Value) {
        let output = Command::new(env!("CARGO_BIN_EXE_nts"))
            .args(["check", "--json", "--no-acquire"])
            .arg(self.0.join("tsconfig.json"))
            .env("PATH", path)
            .env("NTS_BACKEND", "c")
            .env("NTS_CHECKERS", "1")
            .env_remove("NTS_RC")
            .env_remove("NTS_KEEP_TEMP")
            .output()
            .unwrap();
        let report = serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!(
                "public command must emit exactly one JSON report: {error}\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )
        });
        (output.status.success(), report)
    }
}

// Eval is a permanent language boundary, not a feature awaiting implementation.
const REFUSED: &str =
    "export function refused(n: number): number { return eval('n + 1') as number; }";
const CONTROL: &str = "export function control(n: number): number { return n + 1; }";

#[test]
fn all_unavailable_has_a_complete_nonempty_node_population() {
    let (success, report) = Project::new(REFUSED).check();
    assert!(success, "{report}");
    assert_eq!(report["version"], nts_differential::check_report::VERSION);
    assert_eq!(report["status"], "all_unavailable");
    assert_eq!(report["counts"]["functions"], 1);
    assert_eq!(report["counts"]["expected"], 29);
    assert_eq!(report["counts"]["compared"], 0);
    assert_eq!(report["counts"]["unavailable"], 29);
    assert_eq!(report["counts"]["runtime_declined"], 0);
    assert_eq!(report["oracle"]["expected"], 29);
    assert_eq!(report["oracle"]["received"], 29);
    assert_eq!(report["oracle"]["complete"], true);
    assert_ne!(
        report["refusals"].as_array().unwrap().as_slice(),
        &[] as &[serde_json::Value]
    );
}

#[test]
fn the_one_difference_direct_expression_control_agrees() {
    let (success, report) = Project::new(CONTROL).check();
    assert!(success, "{report}");
    assert_eq!(report["status"], "agrees");
    assert_eq!(report["counts"]["expected"], 29);
    assert_eq!(report["counts"]["compared"], 29);
    assert_eq!(report["counts"]["unavailable"], 0);
    assert_eq!(report["oracle"]["received"], 29);
}

#[test]
fn mixed_availability_never_drops_the_refused_source_export() {
    let (success, report) = Project::new(&format!("{REFUSED}\n{CONTROL}")).check();
    assert!(success, "{report}");
    assert_eq!(report["status"], "partial");
    assert_eq!(report["counts"]["functions"], 2);
    assert_eq!(report["counts"]["expected"], 58);
    assert_eq!(report["counts"]["compared"], 29);
    assert_eq!(report["counts"]["unavailable"], 29);
    assert_eq!(report["counts"]["runtime_declined"], 0);
    assert_eq!(report["oracle"]["received"], 58);
    assert_eq!(report["oracle"]["complete"], true);
}

#[test]
fn a_checker_failure_has_a_structured_stage_and_nonzero_exit() {
    let (success, report) =
        Project::new("export function wrong(n: number): number { return 'wrong'; }").check();
    assert!(!success, "{report}");
    assert_eq!(report["status"], "error");
    assert_eq!(report["error"]["kind"], "typecheck");
    assert!(report["counts"].is_null());
    assert!(report["oracle"].is_null());
    assert!(
        report["refusals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["stage"] == "typecheck" && row["code"] == "TS2322" })
    );
}

/// A `node` first on `PATH` that logs each invocation and then runs the real
/// one, so a test can say whether the check started node at all: the oracle
/// is the check's only node process.
struct ObservedNode {
    bin: PathBuf,
    log: PathBuf,
}

impl ObservedNode {
    fn new(dir: &std::path::Path) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("node"))
            .find(|node| node.is_file())
            .expect("node on PATH");
        let bin = dir.join("observed-node");
        std::fs::create_dir_all(&bin).unwrap();
        let log = dir.join("node-calls.log");
        let shim = bin.join("node");
        std::fs::write(
            &shim,
            format!(
                "#!/bin/sh\necho invoked >> '{}'\nexec '{}' \"$@\"\n",
                log.display(),
                real.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { bin, log }
    }

    fn path(&self) -> std::ffi::OsString {
        let rest = std::env::var_os("PATH").unwrap();
        std::env::join_paths(std::iter::once(self.bin.clone()).chain(std::env::split_paths(&rest)))
            .unwrap()
    }

    fn calls(&self) -> usize {
        std::fs::read_to_string(&self.log).map_or(0, |log| log.lines().count())
    }
}

/// A stand-in repository with the two marker files that make a source an
/// oracle subject, a record store, and no record for `tests/programs/new`.
struct PendingRepository {
    _root: crate::scratch::StdScratchDir,
    config: PathBuf,
    node: ObservedNode,
}

impl PendingRepository {
    fn new(name: &str, source: &str) -> Self {
        let root = crate::scratch::StdScratchDir::path_in_std_target(name);
        let repository = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let fixture = root.join("tests/programs/new");
        std::fs::create_dir_all(fixture.join("src")).unwrap();
        std::fs::create_dir_all(root.join("tooling/differential")).unwrap();
        std::fs::create_dir_all(root.join("results/oracle-counts")).unwrap();
        std::fs::write(root.join("tooling/differential/Cargo.toml"), "").unwrap();
        let extends = serde_json::json!({"extends": repository.join("tsconfig.fixtures.json")});
        std::fs::write(root.join("tsconfig.fixtures.json"), extends.to_string()).unwrap();
        let generator = serde_json::json!({"version": 1, "generator_version": 1,
            "generator_digest": "a".repeat(32), "seed": null});
        std::fs::write(
            root.join("results/oracle-counts/_generator.json"),
            generator.to_string(),
        )
        .unwrap();
        let config = serde_json::json!({"extends": root.join("tsconfig.fixtures.json"), "files": ["src/main.ts"]});
        let path = fixture.join("tsconfig.json");
        std::fs::write(&path, config.to_string()).unwrap();
        std::fs::write(fixture.join("src/main.ts"), source).unwrap();
        let node = ObservedNode::new(&root);
        Self {
            _root: root,
            config: path,
            node,
        }
    }

    /// The same, with a workload domain beside the source narrowing its calls.
    fn with_domains(name: &str, source: &str, domains: &serde_json::Value) -> Self {
        let repository = Self::new(name, source);
        let entry = repository.config.with_file_name("src/main.domains.json");
        std::fs::write(entry, domains.to_string()).unwrap();
        repository
    }

    fn run(&self, json: bool) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .args(["check", "--no-acquire"])
            .args(json.then_some("--json"))
            .arg(&self.config)
            .env("NTS_BACKEND", "c")
            .env("NTS_CHECKERS", "1")
            .env("PATH", self.node.path())
            .env_remove("NTS_RC")
            .env_remove("NTS_KEEP_TEMP")
            .output()
            .unwrap()
    }

    fn report(&self) -> serde_json::Value {
        let output = self.run(true);
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(output.status.success(), "{report}");
        assert_eq!(report["status"], "pending");
        // Nothing is compared with node, so no count and no oracle are claimed.
        assert!(
            report["counts"].is_null() && report["oracle"].is_null() && report["error"].is_null()
        );
        assert_eq!(report["disagreements"], serde_json::json!([]));
        // Not even started and discarded: a pending check runs no node.
        assert_eq!(self.node.calls(), 0, "a pending check started node");
        report
    }
}

/// A fixture whose repository records no oracle population for it yet is
/// pending: nothing is compared with node and nothing fails, and the full
/// check records it after landing. Its compiled run still says what it
/// decided alone: here, no decline.
#[test]
fn a_fixture_with_no_oracle_record_is_pending_and_succeeds() {
    let repository = PendingRepository::new("nts-check-pending", CONTROL);
    let report = repository.report();
    assert_eq!(report["compiled"]["functions"], 1);
    assert_eq!(report["compiled"]["expected"], 29);
    assert_eq!(report["compiled"]["runtime_declined"], 0);
    assert_eq!(report["compiled"]["unavailable"], 0);
    assert_eq!(report["compiled"]["timeouts"], 0);
    let human = repository.run(false);
    let said = String::from_utf8_lossy(&human.stdout);
    assert!(human.status.success(), "{said}");
    assert!(
        said.contains("pending: tests/programs/new/src/main.ts is not recorded in results/oracle-counts/tests/programs/new.json yet"),
        "{said}"
    );
    assert!(
        said.contains("compiled run before its record: 0 runtime declines"),
        "{said}"
    );
}

/// One function, `xs.at(i)!` over a two-element array, in both arms; they
/// differ only in the workload domain of `i`. Within `0..=1` every index
/// holds (the control); `0..=2` adds exactly one case, `i = 2`, whose `!`
/// fails. The compiled program declines that case whatever node answers, so
/// the pending report counts it before any record exists, and the landing
/// that adds the fixture can hold it to the partial ceiling.
const PICK: &str =
    "export function pick(i: number): number { const xs: number[] = [10, 20]; return xs.at(i)!; }";

fn pick_domain(max: u32) -> serde_json::Value {
    serde_json::json!({"version": 1, "functions": {"pick": {"i": {"min": 0, "max": max,
        "integer": true, "reason": "an index into a two-element array"}}}})
}

#[test]
fn a_pending_fixture_reports_its_runtime_declines_before_its_record() {
    let control =
        PendingRepository::with_domains("nts-check-pending-in-bounds", PICK, &pick_domain(1))
            .report();
    let expected = control["compiled"]["expected"].as_u64().unwrap();
    assert!(expected > 0, "{control}");
    assert_eq!(control["compiled"]["runtime_declined"], 0, "{control}");
    let declines = PendingRepository::with_domains(
        "nts-check-pending-one-past-the-end",
        PICK,
        &pick_domain(2),
    )
    .report();
    assert_eq!(declines["compiled"]["expected"], expected + 1, "{declines}");
    assert_eq!(declines["compiled"]["runtime_declined"], 1, "{declines}");
    for report in [&control, &declines] {
        assert_eq!(report["compiled"]["unavailable"], 0, "{report}");
        assert_eq!(report["compiled"]["timeouts"], 0, "{report}");
    }
}

/// What makes the pending checks' zero node calls mean something: the same
/// observed `node` sees a check that does compare with node start it.
#[test]
fn the_observed_node_sees_a_compared_check_start_node() {
    let project = Project::new(CONTROL);
    let node = ObservedNode::new(&project.0);
    let (success, report) = project.check_with_path(&node.path());
    assert!(success, "{report}");
    assert_eq!(report["status"], "agrees");
    assert!(node.calls() > 0, "the oracle ran without the observed node");
}
