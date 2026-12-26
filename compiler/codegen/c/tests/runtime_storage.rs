//! Node force-includes its bindings before it compiles the emitted runtime.

use std::path::Path;
use std::process::Command;

fn compile_storage_users(dir: &Path) {
    let mut failures = Vec::new();
    for source in ["nts_runtime.c", "nts_json.c", "nts_normalize.c"] {
        for (mode, defines) in [
            ("ordinary", &[][..]),
            ("census", &["-DNTS_PROVIDER_RC", "-DNTS_MEMORY_CENSUS"][..]),
        ] {
            for (route, preinclude) in [
                ("standalone", &[][..]),
                ("addon", &["-include", "nts_node.h"][..]),
            ] {
                let result = Command::new("clang")
                    .current_dir(dir)
                    .args(["-std=c11", "-D_GNU_SOURCE", "-fPIC"])
                    .args(defines)
                    .args(preinclude)
                    .args(["-I.", "-Werror=implicit-function-declaration"])
                    .args(["-c", source, "-o", "runtime-storage.o"])
                    .output()
                    .expect("clang is required to compile the runtime storage users");
                let case = format!("{source} ({mode}, {route})");
                if result.status.success() {
                    println!("{case} compiled");
                } else {
                    failures.push(format!(
                        "{case}\n{}",
                        String::from_utf8_lossy(&result.stderr)
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn storage_users_compile_after_node_bindings_preinclude_the_runtime() {
    let dir = crate::scratch::StdScratchDir::in_std_target("runtime-storage");
    for file in nts_codegen_c::support_files(nts_codegen_c::UnicodeNeeds::ALL) {
        file.write(&dir).expect("stage native runtime support");
    }
    std::fs::write(
        dir.join(nts_codegen_c::JSON_SOURCE_NAME),
        nts_codegen_c::JSON_SOURCE,
    )
    .expect("stage the JSON runtime");
    std::fs::write(
        dir.join("nts_node.h"),
        include_str!("../../../../runtime/node/internal/nts_node.h"),
    )
    .expect("stage the Node binding preinclude");
    compile_storage_users(&dir);
    compile_hosts(&dir);
}

/// The Linux event-loop hosts reach the census through the same storage
/// header, so each compiles in both modes. A host is only ever a standalone
/// program's, never an addon's.
fn compile_hosts(dir: &Path) {
    for (name, text) in [
        (
            nts_codegen_c::UV_HOST_HEADER_NAME,
            nts_codegen_c::UV_HOST_HEADER,
        ),
        (
            nts_codegen_c::UV_HOST_SOURCE_NAME,
            nts_codegen_c::UV_HOST_SOURCE,
        ),
        (
            nts_codegen_c::GLIB_HOST_HEADER_NAME,
            nts_codegen_c::GLIB_HOST_HEADER,
        ),
        (
            nts_codegen_c::GLIB_HOST_SOURCE_NAME,
            nts_codegen_c::GLIB_HOST_SOURCE,
        ),
    ] {
        std::fs::write(dir.join(name), text).expect("stage a loop host");
    }
    let uv = crate::node_deps::get().include_flags.clone();
    // GLib's headers are optional on a build machine, as the visibility check
    // treats them: without them only libuv's host compiles.
    let glib = Command::new("pkg-config")
        .args(["--cflags", "glib-2.0"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| {
            String::from_utf8_lossy(&output.stdout)
                .split_whitespace()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
    if glib.is_none() {
        eprintln!(
            "skipping {}: no glib-2.0 headers",
            nts_codegen_c::GLIB_HOST_SOURCE_NAME
        );
    }
    let hosts =
        std::iter::once((nts_codegen_c::UV_HOST_SOURCE_NAME, uv.clone())).chain(glib.map(|glib| {
            (
                nts_codegen_c::GLIB_HOST_SOURCE_NAME,
                uv.into_iter().chain(glib).collect(),
            )
        }));
    let mut failures = Vec::new();
    for (source, flags) in hosts {
        for (mode, defines) in [
            ("ordinary", &[][..]),
            ("census", &["-DNTS_PROVIDER_RC", "-DNTS_MEMORY_CENSUS"][..]),
        ] {
            let result = Command::new("clang")
                .current_dir(dir)
                .args(["-std=c11", "-D_GNU_SOURCE", "-fPIC"])
                .args(defines)
                .args(&flags)
                .args(["-I.", "-Werror=implicit-function-declaration"])
                .args(["-c", source, "-o", "host-storage.o"])
                .output()
                .expect("clang is required to compile the loop hosts");
            if !result.status.success() {
                failures.push(format!(
                    "{source} ({mode})\n{}",
                    String::from_utf8_lossy(&result.stderr)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
