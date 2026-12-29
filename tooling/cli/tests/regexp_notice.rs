//! Literal matchers that print UCD-derived sets or fold tables carry the
//! Unicode data notice on both native routes.

use crate::scratch;

use std::path::{Path, PathBuf};
use std::process::Command;

const NOTICE: &str = "notices/unicode-data/LICENSE";

fn project(root: &Path, name: &str, source: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).expect("creating the project");
    std::fs::write(dir.join("main.ts"), source).expect("writing the source");
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"types":[]},"include":["main.ts"]}"#,
    )
    .expect("writing the tsconfig");
    dir
}

/// The output directory of each native route, for one program, written as
/// `emit-c <tsconfig> --main --out <dir>` and
/// `emit --backends llvm --main --out <dir> <tsconfig>` write them.
fn outputs(project: &Path) -> [(&'static str, PathBuf); 2] {
    let tsconfig = project.join("tsconfig.json");
    let run = |args: &[&std::ffi::OsStr]| {
        let output = Command::new(env!("CARGO_BIN_EXE_nts"))
            .args(args)
            .output()
            .expect("running nts");
        assert!(
            output.status.success(),
            "{args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let c = project.join("out-c");
    run(&[
        "emit-c".as_ref(),
        tsconfig.as_ref(),
        "--main".as_ref(),
        "--out".as_ref(),
        c.as_ref(),
    ]);
    let combined = project.join("out-emit");
    run(&[
        "emit".as_ref(),
        "--backends".as_ref(),
        "llvm".as_ref(),
        "--main".as_ref(),
        "--out".as_ref(),
        combined.as_ref(),
        tsconfig.as_ref(),
    ]);
    [
        ("emit-c", c),
        ("emit --backends llvm", combined.join("llvm")),
    ]
}

#[test]
fn a_unicode_derived_set_carries_the_data_notice_on_both_routes() {
    let root = scratch::StdScratchDir::in_std_target("regexp-notice");
    for (name, source, notice) in [
        ("property", r#"console.log(/\p{L}/u.test("𐐀"));"#, true),
        ("class", r#"console.log(/[a-z]/u.test("𐐀"));"#, false),
        ("dropped", r#"console.log(/\p{L}{0}/u.test("𐐀"));"#, false),
        ("folded", r#"console.log(/k/iu.test("\u212A"));"#, true),
        ("unchanged", r#"console.log(/ß/i.test("ẞ"));"#, false),
        (
            "folded-dropped",
            r#"console.log(/k{0}/iu.test("\u212A"));"#,
            false,
        ),
        (
            "reference",
            r#"console.log(/^(.)\1$/iu.test("K\u212A"));"#,
            true,
        ),
        (
            "reference-legacy",
            r#"console.log(/^(.)\1$/i.test("Kk"));"#,
            true,
        ),
        (
            "reference-exact",
            r#"console.log(/^(.)\1$/u.test("KK"));"#,
            false,
        ),
        (
            "reference-forward",
            r#"console.log(/^\1(.)$/iu.test("K"));"#,
            false,
        ),
        (
            "reference-unreached",
            r#"console.log(/(?:|(.)\1)/iu.test("K"));"#,
            false,
        ),
    ] {
        let project = project(&root, name, source);
        for (route, out) in outputs(&project) {
            assert_eq!(
                out.join(NOTICE).is_file(),
                notice,
                "{name} through {route}: {NOTICE}"
            );
            let unit = if route == "emit-c" {
                "program.c"
            } else {
                "program.ll"
            };
            let program = std::fs::read_to_string(out.join(unit)).expect("emitted program");
            let unicode_fold = name == "reference";
            let legacy_fold = name == "reference-legacy";
            assert_eq!(
                program.contains("__nts_regexp_unicode_fold"),
                unicode_fold,
                "{name} through {route}"
            );
            assert_eq!(
                program.contains("__nts_regexp_legacy_fold"),
                legacy_fold,
                "{name} through {route}"
            );
            assert_eq!(
                program.contains("nts_regexp_backreference_folded"),
                unicode_fold || legacy_fold,
                "{name} through {route}"
            );
            // The sets and fold tables are the program's own.
            assert!(
                !out.join("nts_unicode.h").exists(),
                "{name} through {route} ships nts_unicode.h"
            );
        }
    }
}
