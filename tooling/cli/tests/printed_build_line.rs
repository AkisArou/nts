//! The build line `--main` prints compiles the runtime for the memory provider
//! the program was lowered for.
//!
//! Under `--rc` the line once left `-DNTS_PROVIDER_RC` out, so a program built
//! by it counted every reference on the runtime that frees nothing, and grew
//! without a word. The control is the same emission without `--rc`, whose line
//! must not name the define: that runtime frees nothing by design.

use crate::scratch;

use std::path::Path;
use std::process::Command;

const DEFINE: &str = "-DNTS_PROVIDER_RC";

/// The words of the `cc` command `nts <emitter> --main` prints.
fn printed(project: &Path, emitter: &str, provider: &[&str]) -> Vec<String> {
    let out = project.join(format!("out-{emitter}{}", provider.concat()));
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg(emitter)
        .arg(project.join("tsconfig.json"))
        .args(["--main", "--out"])
        .arg(&out)
        .args(provider)
        .output()
        .expect("running nts");
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(
        output.status.success(),
        "{emitter} {provider:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (_, command) = printed
        .split_once("  cc ")
        .unwrap_or_else(|| panic!("{emitter} {provider:?} printed no build line:\n{printed}"));
    command.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn the_printed_build_line_names_the_provider_the_program_counts_for() {
    let root = scratch::StdScratchDir::in_std_target("printed-build-line");
    std::fs::write(
        root.join("main.ts"),
        "console.log(String([1, 2].length));\n",
    )
    .expect("writing the source");
    std::fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"types":[]},"include":["main.ts"]}"#,
    )
    .expect("writing the tsconfig");
    for emitter in ["emit-c", "emit-llvm"] {
        let counted = printed(&root, emitter, &["--rc"]);
        let defines = counted.iter().filter(|word| *word == DEFINE).count();
        assert_eq!(defines, 1, "{emitter} --rc: {counted:?}");
        let plain = printed(&root, emitter, &[]);
        assert!(
            !plain.iter().any(|word| word == DEFINE),
            "{emitter}: {plain:?}"
        );
        // Nothing else differs, so the define is what `--rc` adds.
        let without: Vec<_> = counted.into_iter().filter(|word| word != DEFINE).collect();
        assert_eq!(without, plain, "{emitter}");
    }
}
