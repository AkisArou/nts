//! An output directory `emit-c` writes into again holds the second program's
//! support files and notices, and nothing the first program alone needed.
//!
//! The output is built by compiling its top-level C files, so a source left
//! from an earlier emission is linked into the next program: a stale
//! `nts_normalize.c` carried the normalization tables, without their Unicode
//! notice, into a program that never normalizes.

use crate::scratch;

use std::path::Path;
use std::process::Command;

/// A program normalizing to a form named at run time, so its output carries
/// both tables, and one that only measures a string.
const NORMALIZES: &str = r#"
for (const form of ["NFC", "NFKD"]) {
  console.log("ẛ̣".normalize(form).length);
}
"#;
const MEASURES: &str = r#"
console.log("plain".length);
"#;

/// The files only a normalizing program is given.
const NORMALIZATION: [&str; 3] = [
    "nts_normalize.c",
    "nts_normalize_tables.h",
    "notices/unicode-data/LICENSE",
];

fn project(root: &Path, name: &str, source: &str) -> std::path::PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(dir.join("src")).expect("creating the project");
    std::fs::write(dir.join("src/main.ts"), source).expect("writing the source");
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"noEmit":false},"include":["src/**/*"]}"#,
    )
    .expect("writing the tsconfig");
    dir
}

fn emit_c(project: &Path, out: &Path) {
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("emit-c")
        .arg(project.join("tsconfig.json"))
        .arg("--main")
        .arg("--out")
        .arg(out)
        .output()
        .expect("running nts emit-c");
    assert!(
        output.status.success(),
        "emit-c {} failed: {}",
        project.display(),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_reused_output_keeps_only_this_programs_support_files() {
    let root = scratch::StdScratchDir::in_std_target("reused-output");
    let normalizes = project(&root, "normalizes", NORMALIZES);
    let measures = project(&root, "measures", MEASURES);
    let out = root.join("out");

    emit_c(&normalizes, &out);
    for name in NORMALIZATION {
        assert!(
            out.join(name).is_file(),
            "a normalizing program's output holds {name}"
        );
    }

    emit_c(&measures, &out);
    let fresh = root.join("fresh");
    emit_c(&measures, &fresh);
    let listing = |dir: &Path| {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .expect("listing the output")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        names.sort();
        names
    };
    for name in NORMALIZATION {
        assert!(
            !out.join(name).exists(),
            "{name} outlived the program that needed it"
        );
    }
    assert_eq!(
        listing(&out),
        listing(&fresh),
        "a reused output and a fresh one for the same program differ"
    );
}
