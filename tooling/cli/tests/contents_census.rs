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

/// Frame placement solves once before the contents census's own solve.
fn assert_solves(census: &serde_json::Value) {
    let solves = census["memory_solves"].as_array().expect("solves");
    let revisions: Vec<_> = solves
        .iter()
        .map(|solve| solve["revision"].as_str())
        .collect();
    assert_eq!(
        revisions,
        [Some("before frame placement"), Some("before counting")]
    );
    assert!(
        solves
            .iter()
            .all(|solve| solve["work"].as_u64().is_some_and(|work| work > 0))
    );
}

#[test]
fn ordinary_hello_listing_keeps_its_output() {
    let project = "tests/programs/hello";
    let flags = &["--rc", "--backend", "c"];
    let observed = run(project, flags);
    assert!(observed.status.success());
    let census: serde_json::Value = serde_json::from_slice(&observed.stdout).expect("hello census");
    assert_solves(&census);
    assert_eq!(census["rows"].as_array().map(Vec::len), Some(0));

    let listing = run_command("hir", project, &["--prepared", "--rc", "--backend", "c"]);
    assert!(listing.status.success());
    assert_eq!(listing.stderr, b"");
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
fn real_writers_prove_payloads_through_wider_aliases() {
    let project = "tests/programs/container-content-facts";
    let output = run(project, &["--rc", "--backend", "c"]);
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
    // ConcatParts proves a closed string for the wider alias's write. The
    // map's declared number type cannot license a numeric value column.
    for row in wider {
        assert_ne!(row["value_eligibility"], "F64", "{row}");
        assert_eq!(row["value_eligibility"], "String", "{row}");
        assert_eq!(row["fact"]["tags"], serde_json::json!(["string"]), "{row}");
        let writers = row["value_writers"]
            .as_array()
            .expect("wider-alias writers");
        assert!(!writers.is_empty(), "{row}");
        assert!(
            writers.iter().all(|writer| writer["fact"] == row["fact"]),
            "{row}"
        );
    }
    assert!(rows.iter().any(|row| {
        row["function"] == "mergedScalar"
            && row["value_eligibility"] == "Dynamic"
            && row["fact"]["tags"] == serde_json::json!(["number", "boolean"])
    }));

    let listing = run_command("hir", project, &["--prepared", "--rc", "--backend", "c"]);
    assert!(
        listing.status.success(),
        "{}",
        String::from_utf8_lossy(&listing.stderr)
    );
    let hir = std::str::from_utf8(&listing.stdout).expect("prepared HIR");
    let managed = hir
        .split_once("export func managedThroughWide(")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("prepared wider-alias control");
    assert!(managed.contains("call.extern nts_map_new("), "{managed}");
    assert!(
        !managed.contains("call.extern nts_map_new_f64("),
        "{managed}"
    );

    assert_eq!(value["schema"], 2);
    assert_solves(&value);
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
