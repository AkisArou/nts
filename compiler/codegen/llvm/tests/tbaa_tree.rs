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
//! Each platform is asked twice where it can be: through the runtime header
//! under the C library headers `nts build` uses, and through the header's own
//! `NtsValue` declaration compiled freestanding, which needs no C library and
//! so always runs. Only a missing clang skips; a probe that cannot be staged or
//! does not compile fails by name.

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

/// The two reads every probe compiles: one per `NtsValue` field.
const READS: &str = "uint32_t nts_probe_tag(const NtsValue *value) { return value->tag; }\n\
                     uint64_t nts_probe_payload(const NtsValue *value) { return value->payload; }\n";

/// clang's IR for `source`, compiled in `case`'s scratch with `files` beside it,
/// or `None` when there is no clang to ask. Anything else that goes wrong --
/// the scratch, a copy, a probe that does not compile -- fails by name.
fn probe(
    case: &str,
    files: &[(&str, &std::path::Path)],
    source: &str,
    flags: &[String],
) -> Option<String> {
    let dir = crate::scratch::StdScratchDir::path_in_std_target(&format!("nts-tbaa-{case}"));
    std::fs::create_dir_all(&dir)
        .unwrap_or_else(|error| panic!("{case}: cannot make {}: {error}", dir.display()));
    for (name, from) in files {
        std::fs::copy(from, dir.join(name))
            .unwrap_or_else(|error| panic!("{case}: cannot copy {}: {error}", from.display()));
    }
    let path = dir.join("probe.c");
    std::fs::write(&path, source)
        .unwrap_or_else(|error| panic!("{case}: cannot write {}: {error}", path.display()));
    // Optimized, or clang writes no alias tags at all.
    let output = match std::process::Command::new("clang")
        .args(flags)
        .args(["-S", "-emit-llvm", "-O1", "-w", "-I"])
        .arg(&dir)
        .arg(&path)
        .arg("-o")
        .arg("-")
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => panic!("{case}: cannot run clang: {error}"),
    };
    assert!(
        output.status.success(),
        "{case}: the probe did not compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The runtime header's own `NtsValue` declaration, as its text.
fn declaration(header: &str) -> &str {
    let start = header
        .find("typedef struct NtsValue {")
        .expect("nts_runtime.h declares NtsValue");
    let end = start
        + header[start..]
            .find("} NtsValue;")
            .expect("NtsValue's declaration ends")
        + "} NtsValue;".len();
    &header[start..end]
}

/// `tbaa_tree(platform)`'s field tags against clang's for `target`.
///
/// Twice where it can be: the runtime header itself, under the C library
/// headers `nts build` compiles it against (`headers`, `None` where they are
/// not installed), and always the header's `NtsValue` declaration on its own,
/// freestanding, which needs no C library. The freestanding probe is the
/// target's own `uint64_t` -- clang's builtin `<stdint.h>` -- so a platform
/// without an SDK here still checks the alias contract rather than skipping it.
fn agrees(name: &str, platform: Platform, target: &str, headers: Option<Vec<String>>) {
    let runtime = crate::repo_input::file("runtime/c/nts_runtime.h");
    let text = std::fs::read_to_string(&runtime)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", runtime.display()));
    let freestanding = format!("#include <stdint.h>\n{}\n{READS}", declaration(&text));
    let mut probes = vec![(
        format!("{name}-freestanding"),
        Vec::new(),
        freestanding,
        vec![
            format!("--target={target}"),
            "-ffreestanding".to_owned(),
            "-nostdlibinc".to_owned(),
        ],
    )];
    if let Some(flags) = headers {
        let view = crate::repo_input::file("runtime/c/nts_string_view.h");
        probes.push((
            format!("{name}-header"),
            vec![
                ("nts_runtime.h", runtime.clone()),
                ("nts_string_view.h", view),
            ],
            format!("#include \"nts_runtime.h\"\n{READS}"),
            flags,
        ));
    } else {
        eprintln!("{name}: no C library headers here; the freestanding probe alone checks it");
    }
    let ours = tbaa_tree(platform);
    let mine = nodes(&ours);
    for (case, files, source, flags) in probes {
        let files: Vec<(&str, &std::path::Path)> = files
            .iter()
            .map(|(name, path)| (*name, path.as_path()))
            .collect();
        let Some(clang) = probe(&case, &files, &source, &flags) else {
            eprintln!("SKIP: clang is unavailable");
            return;
        };
        let theirs = nodes(&clang);
        for (function, tag) in [("nts_probe_tag", "!21"), ("nts_probe_payload", "!22")] {
            assert_eq!(
                spelled(&mine, tag),
                spelled(&theirs, load_tag(&clang, function)),
                "{case}: `tbaa_tree`'s {tag} is not the tag clang gives {function}'s read; \
                 LTO would take them for two unrelated types"
            );
        }
    }
}

#[test]
fn ntsvalues_tags_are_clangs_on_x86_64_linux() {
    agrees(
        "x86_64-linux",
        Platform::SYSV_X86_64,
        "x86_64-linux-gnu",
        Some(Vec::new()),
    );
}

#[test]
fn ntsvalues_tags_are_clangs_on_arm64_linux() {
    agrees(
        "arm64-linux",
        Platform::LINUX_ARM64,
        "aarch64-linux-gnu",
        crate::signatures::arm64_linux_flags(),
    );
}

#[test]
fn ntsvalues_tags_are_clangs_on_x86_64_windows() {
    agrees(
        "x86_64-windows",
        Platform::WIN64_X86_64,
        "x86_64-w64-windows-gnu",
        crate::signatures::win64_flags(),
    );
}

#[test]
fn ntsvalues_tags_are_clangs_on_arm64_windows() {
    agrees(
        "arm64-windows",
        Platform::WINDOWS_ARM64,
        "aarch64-w64-windows-gnu",
        crate::signatures::windows_flags("aarch64"),
    );
}

#[test]
fn ntsvalues_tags_are_clangs_on_apple_arm64() {
    agrees(
        "apple-arm64",
        Platform::APPLE_ARM64,
        "arm64-apple-macos13",
        crate::signatures::arm64_flags(),
    );
}

/// Intel macOS: the `darwin` rule, not an arm64 one, decides `"long long"`.
#[test]
fn ntsvalues_tags_are_clangs_on_apple_x86_64() {
    // The same SDK, asked for the Intel target.
    let headers = crate::signatures::arm64_flags().map(|flags| {
        flags
            .into_iter()
            .map(|flag| {
                if flag.starts_with("--target=") {
                    "--target=x86_64-apple-macos13".to_owned()
                } else {
                    flag
                }
            })
            .collect()
    });
    agrees(
        "apple-x86_64",
        Platform {
            darwin: true,
            ..Platform::SYSV_X86_64
        },
        "x86_64-apple-macos13",
        headers,
    );
}
