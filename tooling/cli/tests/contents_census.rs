//! The census must execute the real provider, not count source annotations.
use std::path::Path;
use std::process::Command;

fn run_command(command: &str, project: &str, flags: &[&str]) -> std::process::Output {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg(command)
        .arg(root.join(project).join("tsconfig.json"))
        .args(flags)
        .env("NTS_CHECKERS", "1")
        .output()
        .expect("running the content census")
}

fn run(project: &str, flags: &[&str]) -> std::process::Output {
    run_command("contents-census", project, flags)
}

#[test]
fn ordinary_hello_listing_keeps_its_output() {
    let project = "tests/programs/hello";
    let flags = &["--rc", "--backend", "c"];
    let observed = run(project, flags);
    assert!(observed.status.success());
    let census: serde_json::Value = serde_json::from_slice(&observed.stdout).expect("hello census");
    assert_eq!(census["memory_solves"].as_array().map(Vec::len), Some(1));
    assert_eq!(census["memory_solves"][0]["revision"], "before counting");
    assert_eq!(census["rows"].as_array().map(Vec::len), Some(0));

    let listing = run_command("hir", project, &["--prepared", "--rc", "--backend", "c"]);
    assert!(listing.status.success());
    assert!(listing.stderr.is_empty());
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(project)
        .join("src/main.ts")
        .canonicalize()
        .expect("hello source");
    let source = source.display();
    let expected = format!(
        r#"preparation: backend=c provider=ReferenceCounting
// slot-versions: original=7 duplicated=0 versions=0
// contents: 0 read(s), 0 inert cleanup elision(s), 0 operation visit(s), 0 budget exhaustion(s)
// accumulators: 0 candidate(s), 0 wrapping rewrite(s), 12 operation visit(s), 0 budget exhaustion(s)
export func add(a: f64, b: f64) -> f64 {{  @ {source}:1:1 - {source}:3:2
b0:
  %0 = param 0 : f64
  %1 = param 1 : f64
  %2 = add %0, %1 : f64
  ret %2
}}
export func module#init() -> void {{  @ {source}:1:1 - {source}:6:1
b0:
  %0 = const "hello from nts" : managed<str>
  global.set 0 = %0
  ret
}}

2 function(s), nothing refused
"#
    );
    assert_eq!(String::from_utf8_lossy(&listing.stdout), expected);
}

#[test]
fn real_writers_prove_scalar_values_and_keep_wider_managed_writes_dynamic() {
    let output = run(
        "tests/programs/container-content-facts",
        &["--rc", "--backend", "c"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("one complete JSON report");
    let rows = value["rows"].as_array().expect("allocation rows");
    assert_ne!(rows.len(), 0);
    // This writer receives an unconstrained number parameter. Its annotation
    // proves no integer range; the coupled provider correctly keeps F64.
    assert!(rows.iter().any(|r| {
        r["function"]
            .as_str()
            .is_some_and(|n| n.contains("closedNumber"))
            && r["value_eligibility"] == "F64"
    }));
    let wider: Vec<_> = rows
        .iter()
        .filter(|r| {
            r["function"]
                .as_str()
                .is_some_and(|n| n.contains("managedThroughWide"))
        })
        .collect();
    assert!(
        !wider.is_empty(),
        "the wider-alias control must be measured"
    );
    assert!(wider.iter().all(|r| r["value_eligibility"] == "Dynamic"));
    assert!(wider.iter().any(|r| {
        r["value_writers"]
            .as_array()
            .is_some_and(|writers| !writers.is_empty())
    }));
    assert_eq!(value["schema"], 2);
    assert_eq!(value["memory_solves"].as_array().map(Vec::len), Some(1));
    assert_eq!(value["memory_solves"][0]["revision"], "before counting");
    assert!(
        value["memory_solves"][0]["work"]
            .as_u64()
            .is_some_and(|work| work > 0)
    );
    assert_eq!(value["state"], "PASS");
}

#[test]
fn an_invalid_input_or_wrong_provider_cannot_look_measured() {
    for (project, flags) in [
        ("tests/programs/invalid", &["--rc"][..]),
        ("tests/programs/container-content-facts", &[][..]),
    ] {
        let output = run(project, flags);
        assert!(!output.status.success());
        assert!(serde_json::from_slice::<serde_json::Value>(&output.stdout).is_err());
    }
}
