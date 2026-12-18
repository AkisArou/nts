//! A `RegExp` property escape prints UCD-derived sets into the program, so its
//! output carries the Unicode data notice on every native route, as a
//! program that converts case does; a hand-written class, or a property
//! the graph drops with its repeat, carries none.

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
    ] {
        let project = project(&root, name, source);
        for (route, out) in outputs(&project) {
            assert_eq!(
                out.join(NOTICE).is_file(),
                notice,
                "{name} through {route}: {NOTICE}"
            );
            // The sets are the program's own: no Unicode runtime file.
            assert!(
                !out.join("nts_unicode.h").exists(),
                "{name} through {route} ships nts_unicode.h"
            );
        }
    }
}
