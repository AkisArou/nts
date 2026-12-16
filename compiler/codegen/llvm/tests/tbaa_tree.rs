//! The alias tree a module carries is clang's, on every platform.
//!
//! `NtsValue`'s field tags are a no-alias promise to LTO only if their struct
//! node *is* the runtime's node: metadata is uniqued by content, so a node that
//! differs in one operand is a second `NtsValue` that LLVM believes aliases
//! nothing the runtime's code touches. The payload is a `uint64_t`, `"long"`
//! on one target and `"long long"` on another, so this asks clang for the
//! runtime header's own node on each platform `nts_codegen_llvm::Platform`
//! names and compares it with `tbaa_tree`'s, operand for operand.
//!
//! Skips a platform whose headers are absent, as `signatures.rs` does, and
//! fails when clang is present and the probe does not compile.

use std::collections::HashMap;

use nts_codegen_llvm::{Platform, tbaa_tree};

/// `!N = !{...}` lines, by number, with their operands.
fn nodes(module: &str) -> HashMap<String, Vec<String>> {
    module
        .lines()
        .filter_map(|line| {
            let (name, body) = line.split_once(" = ")?;
            let body = body.trim().strip_prefix("distinct ").unwrap_or(body.trim());
            let body = body.strip_prefix("!{")?.strip_suffix('}')?;
            name.strip_prefix('!')?.parse::<u32>().ok()?;
            Some((
                name.to_owned(),
                body.split(", ").map(str::to_owned).collect(),
            ))
        })
        .collect()
}

/// A node written out with every reference replaced by what it names, so two
/// modules' nodes compare by content as LLVM's uniquing does.
fn spelled(nodes: &HashMap<String, Vec<String>>, name: &str) -> String {
    let operands = nodes
        .get(name)
        .unwrap_or_else(|| panic!("no metadata node {name}"));
    let parts: Vec<String> = operands
        .iter()
        .map(|operand| {
            if operand.starts_with('!') && !operand.starts_with("!\"") {
                spelled(nodes, operand)
            } else {
                operand.clone()
            }
        })
        .collect();
    format!("{{{}}}", parts.join(", "))
}

/// The tag clang puts on the one load in `function`'s body.
fn load_tag<'a>(module: &'a str, function: &str) -> &'a str {
    let body = module
        .split("\ndefine ")
        .find(|definition| definition.contains(&format!("@{function}(")))
        .unwrap_or_else(|| panic!("clang emitted no {function}:\n{module}"));
    let load = body
        .lines()
        .find(|line| line.contains(" = load "))
        .unwrap_or_else(|| panic!("{function} loads nothing:\n{body}"));
    load.rsplit_once("!tbaa ")
        .unwrap_or_else(|| panic!("clang put no alias tag on `{load}`"))
        .1
        .split(|c: char| c == ',' || c.is_whitespace())
        .next()
        .expect("a tag")
}

/// clang's IR for a read of each `NtsValue` field, under `flags`.
fn probe(platform: &str, flags: &[String]) -> Option<String> {
    let dir = crate::scratch::StdScratchDir::path_in_std_target(&format!("nts-tbaa-{platform}"));
    std::fs::create_dir_all(&dir).ok()?;
    for (name, header) in [
        (
            "nts_runtime.h",
            crate::repo_input::file("runtime/c/nts_runtime.h"),
        ),
        (
            "nts_string_view.h",
            crate::repo_input::file("runtime/c/nts_string_view.h"),
        ),
    ] {
        std::fs::copy(header, dir.join(name)).ok()?;
    }
    std::fs::write(
        dir.join("probe.c"),
        "#include \"nts_runtime.h\"\n\
         uint32_t nts_probe_tag(const NtsValue *value) { return value->tag; }\n\
         uint64_t nts_probe_payload(const NtsValue *value) { return value->payload; }\n",
    )
    .ok()?;
    // Optimized, or clang writes no alias tags at all.
    let output = std::process::Command::new("clang")
        .args(flags)
        .args(["-S", "-emit-llvm", "-O1", "-w", "-I"])
        .arg(&dir)
        .arg(dir.join("probe.c"))
        .arg("-o")
        .arg("-")
        .output()
        .ok()?;
    assert!(
        output.status.success(),
        "the probe did not compile for {platform}:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn agrees(name: &str, platform: Platform, flags: Option<Vec<String>>) {
    let Some(flags) = flags else {
        eprintln!("SKIP: no headers to ask clang with for {name}");
        return;
    };
    let Some(clang) = probe(name, &flags) else {
        eprintln!("SKIP: clang is unavailable");
        return;
    };
    let ours = tbaa_tree(platform);
    let (theirs, mine) = (nodes(&clang), nodes(&ours));
    for (function, tag) in [("nts_probe_tag", "!21"), ("nts_probe_payload", "!22")] {
        assert_eq!(
            spelled(&mine, tag),
            spelled(&theirs, load_tag(&clang, function)),
            "{name}: `tbaa_tree`'s {tag} is not the tag clang gives {function}'s read; \
             LTO would take them for two unrelated types"
        );
    }
}

#[test]
fn ntsvalues_tags_are_clangs_on_x86_64_linux() {
    agrees("x86_64-linux", Platform::SYSV_X86_64, Some(Vec::new()));
}

#[test]
fn ntsvalues_tags_are_clangs_on_arm64_linux() {
    agrees(
        "arm64-linux",
        Platform::LINUX_ARM64,
        crate::signatures::arm64_linux_flags(),
    );
}

#[test]
fn ntsvalues_tags_are_clangs_on_x86_64_windows() {
    agrees(
        "x86_64-windows",
        Platform::WIN64_X86_64,
        crate::signatures::win64_flags(),
    );
}

#[test]
fn ntsvalues_tags_are_clangs_on_arm64_windows() {
    agrees(
        "arm64-windows",
        Platform::WINDOWS_ARM64,
        crate::signatures::windows_flags("aarch64"),
    );
}

#[test]
fn ntsvalues_tags_are_clangs_on_apple_arm64() {
    agrees(
        "apple-arm64",
        Platform::APPLE_ARM64,
        crate::signatures::arm64_flags(),
    );
}
