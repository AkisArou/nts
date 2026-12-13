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
}
