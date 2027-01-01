//! `nts build` produces the artifacts a config declares.
//!
//! **The command that was missing.** `nts` had seventeen subcommands and none of
//! them built anything, so twenty-two `build.sh` in this tree each reconstructed
//! the pipeline: emit, compile the runtime beside it, link, package. Each could
//! drift from what the compiler actually emits, and several carried flags a
//! person had to know.
//!
//! The assertions here are about the *artifact*, not about the command
//! succeeding. A build that writes a file nothing can link is the failure this
//! lane keeps finding one layer up, and `nts build` exited zero on one for as
//! long as it took to run `nm` on the result.

use crate::scratch;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const ENTRY: &str = r"
import { helper } from './internal.js';

// Module-level state, and the reason it is here: the string is built and
// stored by `module__init`, so a library that does not run that on load
// publishes a null pointer rather than failing to link.
//
// **Exported, and read as a pointer by the consumer.** The first version called
// a function returning `label.length`, which the compiler folds to a constant --
// so it answered 5 whether or not the module had been evaluated, and passed with
// the initialiser removed. A check whose answer does not depend on its input is
// not a check.
export const label = 'ready';

export function published(n: number): number { return helper(n) * 3; }
";

const INTERNAL: &str = r"
export function helper(n: number): number { return n + 1; }
export function notPublished(n: number): number { return n - 1; }
";

/// Say what is missing, because a test that returns quietly reports `ok`.
///
/// **Sixteen tests here skipped in silence**, every one written on 2026-09-16,
/// in a file whose older tests all print a reason. A suite goes green over
/// tooling that was never installed and the count says `ok` either way --
/// `tests/interop/java-from-ts/build.sh` states the rule: "a skip that
/// prints nothing is indistinguishable from a pass".
///
/// **And printing it is not enough, which is the part that took a measurement.**
/// `cargo test` captures a passing test's output, so an `eprintln!` from a test
/// that skipped is discarded -- the message exists only under `--nocapture`,
/// which is not how `tooling/gate/all.sh` runs the suite. The older tests in
/// this file have followed that convention for as long as they have existed and
/// **none of their messages has ever been seen by the gate.** Verified by
/// shadowing `zig` with a stub that exits 1: `test result: ok`, zero output,
/// and the line appears the moment `--nocapture` is added.
///
/// So the announcement is kept for a person debugging, and
/// `NTS_TESTS_REQUIRE_TOOLING=1` turns every skip into a failure -- which is
/// the form a CI image or a gate step can actually act on, because a panic is
/// the one thing `cargo test` does not swallow.
#[track_caller]
fn skip(needs: &str) {
    let at = std::panic::Location::caller();
    assert!(
        std::env::var_os("NTS_TESTS_REQUIRE_TOOLING").is_none(),
        "skipped {at} for want of {needs}, and NTS_TESTS_REQUIRE_TOOLING says this \
         machine should have it"
    );
    eprintln!("skipping {at}: needs {needs}");
}

fn available() -> bool {
    let tool = |name: &str, arg: &str| {
        nts_codegen_jvm::toolchain::command(name)
            .arg(arg)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let node = tool(
        &std::env::var("NTS_NODE").unwrap_or_else(|_| "node".to_owned()),
        "--version",
    );
    node && tool("clang", "--version") && tool("nm", "--version")
}

fn fixture(name: &str, config: &str) -> scratch::StdScratchDir {
    let root = scratch::StdScratchDir::in_std_target(name);
    let src = root.join("src");
    std::fs::create_dir_all(&src).expect("creating the fixture");
    std::fs::write(src.join("main.ts"), ENTRY).expect("entry");
    std::fs::write(src.join("internal.ts"), INTERNAL).expect("sibling");
    std::fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"noEmit":false},"include":["src/**/*"]}"#,
    )
    .expect("tsconfig");
    let scope = root.join("node_modules").join("@nts");
    std::fs::create_dir_all(&scope).expect("node_modules");
    let link = scope.join("config");
    if !link.exists() {
        let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../config");
        std::os::unix::fs::symlink(package, &link).expect("linking @nts/config");
    }
    std::fs::write(root.join("nts.config.ts"), config).expect("config");
    // A previous run's artifacts must not be able to pass for this one's.
    drop(std::fs::remove_dir_all(root.join(".nts")));
    root
}

struct Run {
    ok: bool,
    stdout: String,
    stderr: String,
}

/// Run a command, waiting out a binary that is being written.
///
/// **`ETXTBSY` is never a fact about the program under test.** `cargo test` can
/// relink `nts` while a test execs it, and the kernel answers
/// `Os { code: 26, kind: ExecutableFileBusy }` -- which `expect` then reports as
/// "running nts build", a message that reads like the build failing. On
/// 2026-09-26 that took a whole gate run red at `tests` in 11 seconds, where the
/// same step on the same commit passes in about 200; the Windows lane lost a run
/// to the sibling shape the same hour. Two gates at once is enough to produce it,
/// and `all.sh`'s header says a gate is deterministic -- which it is, apart from
/// this.
///
/// So it is retried rather than reported. Bounded, because a permanent `ETXTBSY`
/// would otherwise hang the suite instead of failing it, and every other error is
/// returned untouched.
fn output_of(command: &mut Command) -> std::io::Result<std::process::Output> {
    for _ in 0..50 {
        match command.output() {
            Err(busy) if busy.raw_os_error() == Some(26) => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            answer => return answer,
        }
    }
    command.output()
}

fn build(project: &Path, extra: &[&str]) -> Run {
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("build")
            .arg(project.join("tsconfig.json"))
            .args(extra),
    )
    .expect("running nts build");
    Run {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// Function symbols the dynamic table publishes, by the names hosts link
/// against. A library's are defined under its version node (#972), which
/// `versioned` reads.
fn exported(artifact: &Path) -> BTreeSet<String> {
    let output = Command::new("nm")
        .args(["-D", "--defined-only", "--without-symbol-versions"])
        .arg(artifact)
        .output()
        .expect("running nm");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let kind = fields.nth(1)?;
            let name = fields.next()?;
            (kind == "T").then(|| name.to_owned())
        })
        .collect()
}

const SHARED: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.native({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
  },
});
"#;

/// #917: GCC cannot inline the PIC runtime under semantic interposition.
/// The scalar-only reproducer still compiles that runtime. Load and call the
/// products, since successful linking alone does not prove their ABI works.
fn compiler_product_shapes(compiler: &str) {
    if !cfg!(target_os = "linux")
        || !available()
        || !Command::new(compiler)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        skip("Linux, node, clang, gcc and nm");
        return;
    }
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/node/src");
    assert!(headers.join("node_api.h").is_file(), "Node-API headers");
    for (shape, product, artifact) in [
        (
            "shared",
            "library.native({entry:'./src/main.ts',prefix:'ignored',targets:[target.linux({backend:'c'})]})",
            "linux-gnu-x86_64/libprobe.so",
        ),
        (
            "app",
            "app.cli({entry:'./src/main.ts',backend:'c'})",
            "linux-gnu-x86_64/probe",
        ),
        (
            "addon",
            "library.node({entry:'./src/main.ts',apiVersion:8})",
            "node-api-8-x86_64/probe.node",
        ),
    ] {
        let project = fixture(
            &format!("build-{compiler}-{shape}"),
            &format!(
                "import {{defineConfig,library,app,target}} from '@nts/config';\nexport default defineConfig({{products:{{probe:{product}}}}});\n"
            ),
        );
        let program = if shape == "app" {
            "export function answer(): number { return 42; }\nconsole.log(answer());\n"
        } else {
            "export function answer(): number { return 42; }\n"
        };
        std::fs::write(project.join("src/main.ts"), program).expect("entry");
        let built = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("build")
                .arg(project.join("tsconfig.json"))
                .env("CC", compiler)
                .env("NTS_NAPI_INCLUDE", &headers),
        )
        .expect("build");
        assert!(
            built.status.success(),
            "{compiler} {shape}:\n{}{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
        let artifact = project.join(".nts/build/probe").join(artifact);
        let header = std::fs::read_to_string(artifact.parent().expect("output").join("program.h"))
            .expect("product header");
        assert!(
            header.contains("C symbol: answer."),
            "{compiler} {shape}: {header}"
        );
        assert!(
            !header.contains("probe_answer"),
            "{compiler} {shape}: {header}"
        );
        let output = match shape {
            "shared" => {
                assert_eq!(exported(&artifact), BTreeSet::from(["answer".to_owned()]));
                std::fs::write(project.join("load.c"), "#include <dlfcn.h>\n#include <stdio.h>\nint main(int n,char **v){if(n!=2)return 2;void *p=dlopen(v[1],RTLD_NOW);if(!p)return 3;double (*f)(void)=(double (*)(void))dlsym(p,\"answer\");if(!f)return 4;printf(\"%g\\n\",f());return dlclose(p)!=0;}\n").expect("consumer");
                let consumer = project.join("load");
                let built = Command::new(compiler).arg(project.join("load.c"))
                    .args(["-ldl", "-o"]).arg(&consumer).output().expect("consumer build");
                assert!(built.status.success(), "{built:?}");
                Command::new(consumer).arg(&artifact).output()
            }
            "addon" => Command::new("node").args(["-e", &format!("console.log(require({:?}).answer())", artifact.to_string_lossy())]).output(),
            _ => Command::new(&artifact).output(),
        }.expect("running product");
        assert!(output.status.success(), "{compiler} {shape}: {output:?}");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "42\n",
            "{compiler} {shape}"
        );
    }
}

#[test]
fn gcc_builds_every_native_product_shape() {
    compiler_product_shapes("gcc");
}

#[test]
fn clang_builds_every_native_product_shape() {
    compiler_product_shapes("clang");
}

#[test]
fn pic_interposition_policy_follows_the_wrapped_compiler() {
    if !available()
        || !Command::new("gcc")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        skip("node, clang, gcc and nm");
        return;
    }
    let project = fixture(
        "build-pic-policy",
        &SHARED
            .replace("library, target", "library, sources, target")
            .replace(
                "  products:",
                "  native: [sources({dir:'native'})],\n  products:",
            ),
    );
    std::fs::create_dir(project.join("native")).expect("native directory");
    std::fs::write(
        project.join("native/foreign.c"),
        "int foreign(void) { return 1; }\n",
    )
    .expect("foreign source");
    let wrapper = project.join("cc-wrapper");
    scratch::write_executable(&wrapper, "#!/bin/sh\nprintf '%s\\t' \"$@\" >> \"$NTS_CC_TRACE\"\nprintf '\\n' >> \"$NTS_CC_TRACE\"\nexec \"$@\"\n").expect("executable wrapper");
    for compiler in ["gcc", "clang"] {
        let trace = project.join(format!("{compiler}.trace"));
        let built = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("build")
                .arg(project.join("tsconfig.json"))
                .env("CC", format!("{} {compiler}", wrapper.display()))
                .env("NTS_CC_TRACE", &trace),
        )
        .expect("build");
        assert!(built.status.success(), "{built:?}");
        let calls = std::fs::read_to_string(trace).expect("compiler trace");
        assert_eq!(
            calls
                .lines()
                .filter(|line| line.split('\t').any(|arg| arg == "-dM"))
                .count(),
            1,
            "{calls}"
        );
        let compiles: Vec<_> = calls
            .lines()
            .filter(|line| line.split('\t').any(|arg| arg == "-c"))
            .collect();
        assert!(
            compiles.iter().any(|line| line.contains("program.c\t")),
            "{calls}"
        );
        assert!(
            compiles.iter().any(|line| line.contains("nts_runtime.c\t")),
            "{calls}"
        );
        assert!(
            compiles.iter().any(|line| line.contains("foreign.c\t")),
            "{calls}"
        );
        for line in calls.lines() {
            let owns = line.split('\t').any(|arg| arg == "-c") && !line.contains("foreign.c\t");
            assert_eq!(
                line.contains("-fno-semantic-interposition\t"),
                owns && compiler == "gcc",
                "{line}"
            );
        }
    }
    // A failed probe is an explicit build failure, not a guessed compiler.
    // A fresh executable: rewriting the wrapper in place would hold a write
    // descriptor to the file this build then runs.
    let failing = project.join("failing-cc-wrapper");
    scratch::write_executable(&failing, "#!/bin/sh\nfor arg; do if [ \"$arg\" = -dM ]; then echo probe-refused >&2; exit 42; fi; done\nexec \"$@\"\n").expect("failing probe");
    let built = output_of(
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("build")
            .arg(project.join("tsconfig.json"))
            .env("CC", format!("{} gcc", failing.display())),
    )
    .expect("build");
    assert!(!built.status.success(), "{built:?}");
    let error = String::from_utf8_lossy(&built.stderr);
    assert!(
        error.contains("detecting C compiler interposition policy")
            && error.contains("probe-refused"),
        "{error}"
    );
}

/// The artifact exists, links, and publishes exactly the entry's surface.
///
/// **The symbol count is the assertion.** Linked without a version script, this
/// library exports 318 symbols -- every internal of the runtime and of the
/// vendored dtoa -- which is the collision `apps/linux-brownfield` describes in
/// a comment and had no field to prevent. `nts build` exits zero either way.
#[test]
fn a_shared_library_publishes_its_entry_and_nothing_else() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture("build-shared", SHARED);
    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);

    let artifact = project.join(".nts/build/acme/linux-gnu-x86_64/libacme.so");
    assert!(artifact.exists(), "no artifact at {}", artifact.display());
    let symbols = exported(&artifact);
    assert!(
        symbols.contains("published"),
        "the entry's export is missing: {symbols:?}"
    );
    assert!(
        !symbols.contains("notPublished") && !symbols.contains("helper"),
        "a name the entry does not export crossed the ABI: {symbols:?}",
    );
    // Exactly the entry's exports, functions and data alike, beside the
    // version node's own absolute symbol: the runtime defines everything
    // hidden (#977), and the version script narrows what is left.
    let defined = defined_dynamic(&artifact);
    let expected: BTreeSet<String> = ["label", "libacme.so", "published"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        defined, expected,
        "the library's dynamic table holds more than its exports"
    );
}

const STATIC: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.staticNative({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
  },
});
"#;

/// #978: the archive, its header and its callers share one prefixed ABI.
/// Both collision arms agree with node; libc and host-owned names still answer.
#[test]
fn static_library_exports_use_the_product_prefix() {
    use std::fmt::Write as _;
    if !cfg!(all(target_os = "linux", target_env = "gnu")) || !available() {
        skip("Linux with glibc, node, clang and nm");
        return;
    }
    let mut products = String::new();
    let cases = [
        ("c_default", "c", None, "c_default"),
        ("c_explicit", "c", Some("main"), "main"),
        ("llvm_default", "llvm", None, "llvm_default"),
        ("llvm_explicit", "llvm", Some("int"), "int"),
        ("nts", "c", None, "product_nts"),
        ("nts_str", "llvm", None, "product_nts_str"),
        ("_", "c", None, "product__"),
        ("__private", "llvm", None, "product___private"),
    ];
    for (name, backend, prefix, _) in cases {
        let prefix = prefix.map_or_else(String::new, |value| format!("prefix: '{value}',"));
        writeln!(products, "{name}: library.staticNative({{ {prefix} entry:'./src/main.ts', targets:[target.linux({{backend:'{backend}'}})] }}),").expect("product config");
    }
    let project = fixture(
        "build-static-prefix",
        &format!(
            "import {{defineConfig,library,target}} from '@nts/config';\nexport default defineConfig({{products:{{{products}}}}});\n"
        ),
    );
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root");
    std::fs::write(
        project.join("tsconfig.json"),
        format!(
            r#"{{"extends":{:?},"compilerOptions":{{"noEmit":false}},"include":["src",{:?}]}}"#,
            repo.join("tsconfig.fixtures.json").to_string_lossy(),
            repo.join("runtime/native/libc.d.ts").to_string_lossy(),
        ),
    )
    .expect("tsconfig");
    std::fs::write(
        project.join("src/main.ts"),
        "import { helper } from './internal.js';\n\
         import { abs as cAbs } from 'c:stdlib';\n\
         import type { c_int } from '@nts/scalars';\n\
         const values: number[] = [];\n\
         for (let i = 0; i < 3; i++) { values.push(i); }\n\
         export let value = values.length;\n\
         export function error(n: number): number { return helper(n) * 3; }\n\
         export function throwError(n: number): number { return helper(n) * 3; }\n\
         export function checkpoint(): void {}\n\
         export function release(n: number): number { return n + 1; }\n\
         export function slice(n: number): number { return n + 2; }\n\
         export function abs(n: c_int): c_int { return cAbs(n); }\n",
    )
    .expect("entry");
    let oracle_source = project.join("oracle.ts");
    std::fs::write(
        &oracle_source,
        std::fs::read_to_string(project.join("src/main.ts"))
            .expect("entry")
            .replace("./internal.js", "./src/internal.ts")
            .replace(
                "import { abs as cAbs } from 'c:stdlib';",
                "const cAbs = Math.abs;",
            ),
    )
    .expect("oracle entry");
    let oracle = Command::new("node").args(["--no-warnings", "-e",
        "import(require('node:url').pathToFileURL(process.argv[1]).href).then(a=>{a.checkpoint();console.log([a.error(4.5),a.throwError(4.5),a.value,a.release(4.5),a.slice(4.5),a.abs(-3),Math.abs(-4)].join(' '))})"
    ]).arg(&oracle_source).output().expect("node oracle");
    assert!(oracle.status.success(), "{oracle:?}");
    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    let hosts = project.join("hosts");
    std::fs::create_dir(&hosts).expect("hosts");
    compile_host(
        &hosts,
        "other",
        OTHER_LIBRARY,
        &[
            "-shared".as_ref(),
            "-fPIC".as_ref(),
            "-o".as_ref(),
            hosts.join("libother.so").as_os_str(),
        ],
    );
    for (product, _, _, prefix) in cases {
        static_prefix_consumer(&project, &hosts, product, prefix, &oracle.stdout);
    }
}

fn static_prefix_consumer(
    project: &Path,
    hosts: &Path,
    product: &str,
    prefix: &str,
    oracle: &[u8],
) {
    let directory = project.join(format!(".nts/build/{product}/linux-gnu-x86_64"));
    let archive = directory.join(format!("lib{product}.a"));
    let listed = Command::new("nm")
        .args(["--defined-only", "--format=posix"])
        .arg(&archive)
        .output()
        .expect("nm archive");
    assert!(listed.status.success(), "{listed:?}");
    let symbols: BTreeSet<_> = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next().map(str::to_owned))
        .collect();
    for raw in [
        "error",
        "throwError",
        "helper",
        "value",
        "module__init",
        "checkpoint",
        "release",
        "slice",
        "abs",
    ] {
        assert!(
            symbols.contains(&format!("{prefix}_{raw}")),
            "{product}: missing {raw}: {symbols:?}"
        );
        assert!(!symbols.contains(raw), "{product}: leaked {raw}");
    }
    let header = std::fs::read_to_string(directory.join("program.h")).expect("header");
    for raw in [
        "error",
        "throwError",
        "value",
        "module__init",
        "checkpoint",
        "release",
        "slice",
        "abs",
    ] {
        assert!(
            header.contains(&format!("{prefix}_{raw}")),
            "{product}: header omits {raw}: {header}"
        );
    }
    assert!(!header.contains("`module__init`"), "{product}: {header}");
    let executable = hosts.join(product);
    compile_host(
        hosts,
        product,
        &format!(
            r#"
#include "program.h"
#include <error.h>
#include <stdio.h>
#include <stdlib.h>
void other_reports(void);
double throwError(double n) {{ return n - 2; }}
double helper(double n) {{ return n - 100; }}
int main(void) {{
    int (*volatile host_abs)(int) = abs;
    {prefix}_checkpoint();
    printf("%g %g %g %g %g %d %d\n", {prefix}_error(4.5), {prefix}_throwError(4.5), {prefix}_value, {prefix}_release(4.5), {prefix}_slice(4.5), {prefix}_abs(-3), host_abs(-4));
    if (throwError(4.5) != 2.5 || helper(4.5) != -95.5) return 2;
    error(0, 0, "host reached libc error()");
    other_reports();
    return 0;
}}
"#
        ),
        &[
            "-I".as_ref(),
            directory.as_os_str(),
            archive.as_os_str(),
            format!("-L{}", hosts.display()).as_ref(),
            "-lother".as_ref(),
            format!("-Wl,-rpath,{}", hosts.display()).as_ref(),
            "-lm".as_ref(),
            "-o".as_ref(),
            executable.as_os_str(),
        ],
    );
    let ran = Command::new(executable).output().expect("host");
    assert!(ran.status.success(), "{product}: {ran:?}");
    assert_eq!(ran.stdout, oracle, "{product}: differs from node");
    let stderr = String::from_utf8_lossy(&ran.stderr);
    assert!(
        stderr.contains("host reached libc error()")
            && stderr.contains("glibc error() reached from another library"),
        "{product}: {stderr}"
    );
}

#[test]
fn static_library_refuses_invalid_prefixes_by_value() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    for prefix in [
        "",
        "9bad",
        "two-words",
        "__nts",
        "__nts_private",
        "nts",
        "nts_str",
        "nts_",
        "_",
        "__",
        "__private",
        "_Reserved",
    ] {
        let project = fixture(
            "build-invalid-prefix",
            &STATIC.replace("entry:", &format!("prefix: {prefix:?}, entry:")),
        );
        let ran = build(&project, &[]);
        assert!(!ran.ok, "accepted prefix `{prefix}`");
        assert!(
            ran.stderr
                .contains(&format!("invalid C symbol prefix `{prefix}`")),
            "{}",
            ran.stderr
        );
    }
}

/// A static product in the config does not rename a bare emission.
#[test]
fn raw_emission_keeps_its_names_beside_a_static_product() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture(
        "emit-beside-static-prefix",
        &STATIC.replace("entry:", "prefix: 'chosen', entry:"),
    );
    let out = project.join("emitted");
    let ran = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("emit-c")
        .arg(project.join("tsconfig.json"))
        .arg("--out")
        .arg(&out)
        .output()
        .expect("emit-c");
    assert!(ran.status.success(), "{ran:?}");
    let header = std::fs::read_to_string(out.join("program.h")).expect("header");
    assert!(header.contains("C symbol: published."), "{header}");
    assert!(!header.contains("chosen_published"), "{header}");
}

/// A plugin built from a static archive: its own entry calls an export and
/// the runtime's embedding API, and it is linked with no version script, as
/// a host's own build would.
const PLUGIN: &str = r#"
#include "program.h"
double plugin_entry(double n) {
    nts_checkpoint();
    return acme_published(n);
}
"#;

/// #977: a static archive's runtime stays inside whatever links it.
///
/// Before, a plugin linking `libacme.a` published the archive's whole runtime
/// in its own dynamic table (504 symbols for a small program), where another
/// nts product's references could bind to it. Hidden symbols still resolve in
/// a static link, so the plugin keeps calling the embedding API.
#[test]
fn a_static_archive_linked_into_a_plugin_keeps_its_runtime_inside() {
    if !cfg!(target_os = "linux") || !available() {
        skip("Linux, node, clang and nm");
        return;
    }
    let project = fixture("build-static-plugin", STATIC);
    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    let archive = project.join(".nts/build/acme/linux-gnu-x86_64/libacme.a");
    assert!(archive.exists(), "no archive at {}", archive.display());

    let hosts = project.join("hosts");
    std::fs::create_dir_all(&hosts).expect("hosts");
    let plugin = hosts.join("libplugin.so");
    compile_host(
        &hosts,
        "plugin",
        PLUGIN,
        &[
            "-I".as_ref(),
            archive.parent().expect("output directory").as_os_str(),
            "-shared".as_ref(),
            "-fPIC".as_ref(),
            archive.as_os_str(),
            "-lm".as_ref(),
            "-o".as_ref(),
            plugin.as_os_str(),
        ],
    );
    // The plugin's own entry and the program's public symbols (the entry's
    // exports, `helper`, which `internal.ts` exports to it, and the
    // initializer the header declares), which a static link carries at the
    // visibility the program gave them; nothing of the runtime.
    let defined = defined_dynamic(&plugin);
    let expected: BTreeSet<String> = [
        "acme_helper",
        "acme_label",
        "acme_module__init",
        "plugin_entry",
        "acme_published",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(
        defined, expected,
        "the plugin publishes the archive's runtime"
    );
}

/// Every defined dynamic symbol, of any kind, by name without its version.
fn defined_dynamic(artifact: &Path) -> BTreeSet<String> {
    let output = Command::new("nm")
        .args(["-D", "--defined-only", "--without-symbol-versions"])
        .arg(artifact)
        .output()
        .expect("running nm");
    assert!(
        output.status.success(),
        "nm failed on {}",
        artifact.display()
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().nth(2).map(str::to_owned))
        .collect()
}

/// The corpus program whose exports are named like libc functions (#972):
/// `error` and `exit` beside the controls `throwError` and `leave`.
const LIBC_NAMED: &str =
    include_str!("../../../tests/programs/an-addon-export-named-like-a-libc-function/src/main.ts");

const LIBC_NAMED_PRODUCTS: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    named: library.node({ entry: "./src/main.ts", apiVersion: 8 }),
    namedc: library.native({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
    namedllvm: library.native({ targets: [target.linux({ backend: "llvm" })], entry: "./src/main.ts" }),
  },
});
"#;

/// Loads a library the way a plugin host does, after libc, and calls each
/// export on a fraction, which takes the generic body rather than a
/// whole-number clone.
const DLOPEN_HOST: &str = r#"
#include <dlfcn.h>
#include <stdio.h>
int main(int argc, char **argv) {
    void *library = dlopen(argv[1], RTLD_NOW);
    if (library == NULL) { printf("dlopen: %s\n", dlerror()); return 1; }
    for (int at = 2; at < argc; at++) {
        double (*call)(double) = (double (*)(double))dlsym(library, argv[at]);
        if (call == NULL) { printf("dlsym %s: %s\n", argv[at], dlerror()); return 1; }
        printf("%s=%g\n", argv[at], call(4.5));
    }
    return 0;
}
"#;

/// Another object, built against libc, that calls glibc's `error()`.
const OTHER_LIBRARY: &str = r#"
#include <error.h>
void other_reports(void) { error(0, 0, "glibc error() reached from another library"); }
"#;

/// A host linking both, the library first, as a host that names it does.
const LINKED_HOST: &str = r#"
#include <stdio.h>
double throwError(double);
void other_reports(void);
int main(void) {
    printf("throwError=%g\n", throwError(4.5));
    other_reports();
    return 0;
}
"#;

/// #972: a product exporting `error` calls its own function, and a library
/// exporting it does not take glibc's place for another object.
///
/// Before, the addon's `error` reached glibc's `error()`, which printed
/// `node: ` and exited; a `dlopen`ed library's call did the same; and a host
/// linking the library and another object saw that object's
/// `error@GLIBC_2.2.5` bound to the library's unversioned `error`, so glibc's
/// message never printed. The controls answered throughout.
#[test]
fn products_exporting_libc_names_call_their_own_and_leave_libcs_alone() {
    if !cfg!(all(target_os = "linux", target_env = "gnu")) || !available() {
        skip("Linux with glibc, node, clang and nm");
        return;
    }
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/node/src");
    if !headers.join("node_api.h").exists() {
        skip("node_api.h to build an addon against");
        return;
    }
    let project = fixture("build-libc-named", LIBC_NAMED_PRODUCTS);
    std::fs::remove_file(project.join("src/internal.ts")).expect("sibling");
    std::fs::write(project.join("src/main.ts"), LIBC_NAMED).expect("entry");
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("build")
            .arg(project.join("tsconfig.json"))
            .env("NTS_NAPI_INCLUDE", &headers),
    )
    .expect("running nts build");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    an_addon_answers_as_node_does(&project);

    let hosts = project.join("hosts");
    std::fs::create_dir_all(&hosts).expect("hosts");
    let dlopen_host = hosts.join("dlopen-host");
    compile_host(
        &hosts,
        "dlopen-host",
        DLOPEN_HOST,
        &["-o".as_ref(), dlopen_host.as_os_str(), "-ldl".as_ref()],
    );
    compile_host(
        &hosts,
        "other",
        OTHER_LIBRARY,
        &[
            "-shared".as_ref(),
            "-fPIC".as_ref(),
            "-o".as_ref(),
            hosts.join("libother.so").as_os_str(),
        ],
    );
    for product in ["namedc", "namedllvm"] {
        a_library_keeps_its_own_and_libcs_error(&project, &hosts, &dlopen_host, product);
    }
}

fn an_addon_answers_as_node_does(project: &Path) {
    let addon = project.join(".nts/build/named/node-api-8-x86_64/named.node");
    let observe = "const names=['error','throwError','exit','leave'];\
        const answer=a=>JSON.stringify(names.map(name=>[0,4,4.5,6].map(n=>a[name](n))));";
    let loaded = Command::new("node")
        .arg("-e")
        .arg(format!(
            "{observe}console.log(answer(require(process.argv[1])));"
        ))
        .arg(&addon)
        .output()
        .expect("running node");
    let oracle = Command::new("node")
        .args(["--no-warnings", "-e"])
        .arg(format!(
            "{observe}import(require('node:url').pathToFileURL(process.argv[1]).href).then(a=>console.log(answer(a)));"
        ))
        .arg(project.join("src/main.ts"))
        .output()
        .expect("running node");
    assert!(
        oracle.status.success(),
        "{}",
        String::from_utf8_lossy(&oracle.stderr)
    );
    assert!(
        loaded.status.success(),
        "the addon: {}{}",
        String::from_utf8_lossy(&loaded.stdout),
        String::from_utf8_lossy(&loaded.stderr),
    );
    assert_eq!(
        loaded.stdout, oracle.stdout,
        "the addon answered other than node"
    );
    let published = exported(&addon);
    assert!(
        ["error", "throwError", "exit_", "leave"]
            .iter()
            .all(|name| !published.contains(*name)),
        "the addon publishes program symbols: {published:?}"
    );
}

/// Function symbols the dynamic table publishes, with their versions.
fn versioned(artifact: &Path) -> BTreeSet<String> {
    let output = Command::new("nm")
        .args(["-D", "--defined-only", "--with-symbol-versions"])
        .arg(artifact)
        .output()
        .expect("running nm");
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            (fields.nth(1)? == "T").then(|| fields.next().map(str::to_owned))?
        })
        .collect()
}

fn compile_host(hosts: &Path, name: &str, text: &str, args: &[&std::ffi::OsStr]) {
    let source = hosts.join(format!("{name}.c"));
    std::fs::write(&source, text).expect("host source");
    let built = Command::new("clang")
        .arg(&source)
        .args(args)
        .output()
        .expect("running clang");
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
}

/// Every check runs and every failure is reported together, so removing one
/// mechanism shows which observations depend on it: the version node alone
/// fails the two binding checks as well as the version check.
fn a_library_keeps_its_own_and_libcs_error(
    project: &Path,
    hosts: &Path,
    dlopen_host: &Path,
    product: &str,
) {
    let directory = project.join(format!(".nts/build/{product}/linux-gnu-x86_64"));
    let library = directory.join(format!("lib{product}.so"));
    let mut failures = Vec::new();

    // The library's own calls, from a host that loaded libc first. One host
    // run per export, since one that reaches glibc's `error()` ends there.
    let call = |name: &str| {
        let ran = Command::new(dlopen_host)
            .arg(&library)
            .arg(name)
            .output()
            .expect("running the dlopen host");
        let text = String::from_utf8_lossy(&ran.stdout).into_owned();
        let answer = text
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")))
            .map(str::to_owned);
        match answer {
            Some(answer) if ran.status.success() => Ok(answer),
            _ => Err(format!(
                "{name} did not answer ({}): {text}{}",
                ran.status,
                String::from_utf8_lossy(&ran.stderr)
            )),
        }
    };
    for (subject, control) in [("error", "throwError"), ("exit_", "leave")] {
        match (call(subject), call(control)) {
            (Ok(subject_answer), Ok(control_answer)) if subject_answer == control_answer => {}
            (subject_answer, control_answer) => failures.push(format!(
                "the dlopen host's {subject} is not its control {control}: {subject_answer:?} against {control_answer:?}"
            )),
        }
    }

    // Another object's call to glibc's `error()`, in a host linking both.
    let linked_host = hosts.join(format!("linked-{product}"));
    let search = |path: &Path| format!("-L{}", path.display());
    compile_host(
        hosts,
        &format!("linked-{product}"),
        LINKED_HOST,
        &[
            "-o".as_ref(),
            linked_host.as_os_str(),
            search(&directory).as_ref(),
            search(hosts).as_ref(),
            format!("-l{product}").as_ref(),
            "-lother".as_ref(),
            format!("-Wl,-rpath,{}:{}", directory.display(), hosts.display()).as_ref(),
        ],
    );
    let ran = Command::new(&linked_host)
        .output()
        .expect("running the linked host");
    if !ran.status.success()
        || !String::from_utf8_lossy(&ran.stderr)
            .contains("glibc error() reached from another library")
    {
        failures.push(format!(
            "another object's `error` bound to the library's: {ran:?}"
        ));
    }

    // The surface hosts link against is the names, unchanged, each defined
    // under the library's own version node.
    let names = ["error", "exit_", "leave", "throwError"];
    let published = exported(&library);
    if published != names.into_iter().map(str::to_owned).collect() {
        failures.push(format!("the published names changed: {published:?}"));
    }
    let versions = versioned(&library);
    if versions
        != names
            .into_iter()
            .map(|name| format!("{name}@@lib{product}.so"))
            .collect()
    {
        failures.push(format!(
            "the exports are not under the version node: {versions:?}"
        ));
    }
    assert!(failures.is_empty(), "{product}:\n{}", failures.join("\n"));
}

/// #918: GCC accepts `-c program.ll` without producing program.ll.o.
/// Identify the driver before bindings or generated output, including wrappers.
#[test]
fn llvm_build_refuses_gcc_before_any_compilation() {
    if !available()
        || !Command::new("gcc")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        skip("node, clang, gcc and nm");
        return;
    }
    for wrapped in [false, true] {
        let project = llvm_driver_fixture(&format!("llvm-gcc-{wrapped}"), false);
        if wrapped {
            // A real binding request makes preflight-before-bindings observable.
            let config = std::fs::read_to_string(project.join("nts.config.ts")).expect("config");
            std::fs::write(
                project.join("nts.config.ts"),
                config
                    .replace("defineConfig,app", "defineConfig,app,sources")
                    .replace(
                        "products:",
                        "native:[sources({dir:'native',header:'native/probe.h'})],products:",
                    ),
            )
            .expect("native config");
            std::fs::create_dir(project.join("native")).expect("native directory");
            std::fs::write(
                project.join("native/probe.h"),
                "#error binding-must-not-start\n",
            )
            .expect("header");
            std::fs::write(
                project.join("src/main.ts"),
                "import { probe } from 'c:probe'; console.log(probe());\n",
            )
            .expect("binding request");
        }
        let trace = project.join("compiler.trace");
        let compiler = if wrapped {
            let wrapper = project.join("clang-wrapper");
            // Its name deliberately says clang: identity comes from the command.
            scratch::write_executable(&wrapper, "#!/bin/sh\nprintf '%s\\t' \"$@\" >> \"$NTS_CC_TRACE\"\nprintf '\\n' >> \"$NTS_CC_TRACE\"\nexec \"$@\"\n").expect("executable wrapper");
            format!("{} gcc", wrapper.display())
        } else {
            "gcc".to_owned()
        };
        let built = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("build")
                .arg(project.join("tsconfig.json"))
                .env("CC", &compiler)
                .env("NTS_CC_TRACE", &trace),
        )
        .expect("build");
        let error = String::from_utf8_lossy(&built.stderr);
        assert!(!built.status.success(), "{built:?}");
        for named in [
            "product `program`",
            "backend `llvm`",
            &compiler,
            "clang",
            "zig cc",
        ] {
            assert!(error.contains(named), "missing {named}: {error}");
        }
        assert!(!project.join(".nts/build").exists(), "{built:?}");
        assert!(!project.join("types").exists(), "bindings were generated");
        if wrapped {
            let calls = std::fs::read_to_string(trace).expect("compiler trace");
            assert_eq!(calls.lines().count(), 1, "{calls}");
            let argv: Vec<_> = calls.trim_end().split('\t').collect();
            let (input, flags) = argv.split_last().expect("compiler input");
            assert_eq!(flags, ["gcc", "-dM", "-E", "-x", "c"], "{calls}");
            let input = Path::new(input);
            assert!(input.is_absolute(), "{calls}");
            assert_eq!(
                input.file_name().and_then(std::ffi::OsStr::to_str),
                Some("compiler-family.c"),
                "{calls}"
            );
            assert!(
                !input.parent().expect("compiler scratch").exists(),
                "{calls}"
            );
        }
    }
}

fn llvm_driver_fixture(name: &str, shared: bool) -> scratch::StdScratchDir {
    let config = if shared {
        r"import {defineConfig,library,target} from '@nts/config';
export default defineConfig({products:{program:library.native({entry:'./src/main.ts',targets:[target.linux({backend:'llvm'})]})}});"
    } else {
        r"import {defineConfig,app} from '@nts/config';
export default defineConfig({products:{program:app.cli({entry:'./src/main.ts',backend:'llvm'})}});"
    };
    let project = fixture(name, config);
    std::fs::write(project.join("src/main.ts"), "console.log(42);\n").expect("entry");
    project
}

/// Clang compiles the CLI fixture; a scalar library also compiles through a
/// wrapper. PIC consumes identification again without starting a second probe.
#[test]
fn llvm_build_keeps_clang_and_reuses_its_identification_for_pic() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    for (wrapped, shared) in [(false, false), (true, true)] {
        let project = llvm_driver_fixture(&format!("llvm-clang-{wrapped}-{shared}"), shared);
        if wrapped {
            // Bundled Node dependencies require a direct ELF compiler, so the
            // wrapper control uses a scalar program needing no Node archive.
            std::fs::write(
                project.join("src/main.ts"),
                "export function answer(): number { return 42; }\n",
            )
            .expect("scalar entry");
        }
        let trace = project.join("compiler.trace");
        let compiler = if wrapped {
            let wrapper = project.join("gcc-wrapper");
            scratch::write_executable(&wrapper, "#!/bin/sh\nprintf '%s\\t' \"$@\" >> \"$NTS_CC_TRACE\"\nprintf '\\n' >> \"$NTS_CC_TRACE\"\nexec \"$@\"\n").expect("executable wrapper");
            format!("{} clang", wrapper.display())
        } else {
            "clang".to_owned()
        };
        let built = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("build")
                .arg(project.join("tsconfig.json"))
                .env("CC", compiler)
                .env("NTS_CC_TRACE", &trace),
        )
        .expect("build");
        assert!(built.status.success(), "{built:?}");
        let out = project.join(".nts/build/program/linux-gnu-x86_64");
        assert!(out.join("program.ll.o").is_file(), "{built:?}");
        if shared {
            assert!(out.join("libprogram.so").is_file(), "{built:?}");
        } else {
            let run = Command::new(out.join("program")).output().expect("run");
            assert!(run.status.success(), "{run:?}");
            assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
        }
        if wrapped {
            let calls = std::fs::read_to_string(trace).expect("compiler trace");
            assert_eq!(
                calls
                    .lines()
                    .filter(|line| line.contains("\t-dM\t"))
                    .count(),
                1,
                "{calls}"
            );
            assert!(!calls.contains("-fno-semantic-interposition"), "{calls}");
        }
    }
}

/// `backend: "llvm"` builds a program: the LLVM module in `program.c`'s place,
/// linked with the runtime and the entry point the C build writes.
///
/// **Run, and against the C build of the same program**, because a module that
/// compiles and links has said nothing about its calls into the runtime: the
/// verifier accepts a call whose type differs from its callee's. Module
/// evaluation throws, so `nts: uncaught` and a non-zero status are the runtime
/// reporting through the program; the two builds must agree on both.
///
/// It replaces a test that asserted the opposite -- that llvm was refused by
/// name because it "cannot write a program yet".
#[test]
fn an_llvm_product_builds_and_runs_as_its_c_build_does() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture(
        "build-backend-llvm",
        r#"
import { app, defineConfig, target } from "@nts/config";
export default defineConfig({
  products: {
    viaC: app({ kind: "executable", entry: "./src/main.ts", targets: [target.linux({ backend: "c" })] }),
    viaLlvm: app({ kind: "executable", entry: "./src/main.ts", targets: [target.linux({ backend: "llvm" })] }),
  },
});
"#,
    );
    std::fs::write(
        project.join("src/main.ts"),
        "const seen = new Map<string, number>();\n\
         seen.set(\"a\", 1);\n\
         function boom(n: number): number { if (n > 0) { throw new Error('evaluated ' + String(seen.get(\"a\"))); } return n; }\n\
         const answer = boom(1);\n\
         export function unused(): number { return answer; }\n",
    )
    .expect("entry");
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let built = project.join(".nts/build/viaLlvm/linux-gnu-x86_64");
    assert!(
        built.join("program.ll.o").is_file(),
        "the llvm product did not compile program.ll:\n{}",
        run.stdout
    );
    assert!(
        !built.join("program.c.o").exists(),
        "the llvm product compiled program.c too"
    );
    let answer = |product: &str| {
        let exe = project.join(format!(".nts/build/{product}/linux-gnu-x86_64/{product}"));
        let output = Command::new(&exe)
            .output()
            .unwrap_or_else(|e| panic!("running {}: {e}", exe.display()));
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (via_c, via_llvm) = (answer("viaC"), answer("viaLlvm"));
    assert_ne!(
        via_c.0,
        Some(0),
        "the C build did not evaluate the module: {via_c:?}"
    );
    assert!(via_c.1.contains("evaluated 1"), "{via_c:?}");
    assert_eq!(via_llvm, via_c, "the llvm build disagrees with the C build");
}

/// A builtin this compiler does not provide stops `nts build` (NTS1100), on
/// both native backends, before anything is written: a product is the program
/// its source says. `emit-c` would compile the rest and drop the statement
/// that calls the refused function, which is what a build must never ship.
/// The control is the same program reading a constant where it read the
/// clock, which builds.
#[test]
fn a_builtin_this_compiler_does_not_provide_stops_the_build() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let config = r#"
import { app, defineConfig, target } from "@nts/config";
export default defineConfig({
  products: {
    viaC: app({ kind: "executable", entry: "./src/main.ts", targets: [target.linux({ backend: "c" })] }),
    viaLlvm: app({ kind: "executable", entry: "./src/main.ts", targets: [target.linux({ backend: "llvm" })] }),
  },
});
"#;
    let source = |stamp: &str| {
        format!(
            "function stamp(): number {{ return {stamp}; }}\n\
             function plain(n: number): number {{ return n + 1; }}\n\
             console.log(plain(41));\n\
             console.log(stamp() > 0);\n"
        )
    };
    let project = fixture("build-unprovided", config);
    std::fs::write(project.join("src/main.ts"), source("Date.now()")).expect("entry");
    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "a build reaching `Date.now` succeeded:\n{}",
        run.stdout
    );
    assert!(
        run.stderr
            .contains("NTS1100 `Date.now` (es:Date) is not provided by this compiler"),
        "the build did not name the builtin:\n{}",
        run.stderr
    );
    for product in ["viaC", "viaLlvm"] {
        let exe = project.join(format!(".nts/build/{product}/linux-gnu-x86_64/{product}"));
        assert!(
            !exe.exists(),
            "{product} wrote an artifact: {}",
            exe.display()
        );
    }

    let partial = build(&project, &["--partial"]);
    assert!(
        !partial.ok,
        "--partial bypassed the unprovided-builtin stop"
    );
    assert!(partial.stderr.contains("NTS1100"), "{}", partial.stderr);

    let control = fixture("build-unprovided-control", config);
    std::fs::write(control.join("src/main.ts"), source("1")).expect("entry");
    let run = build(&control, &[]);
    assert!(run.ok, "the control failed:\n{}{}", run.stdout, run.stderr);
}

/// A static library built on `backend: "llvm"` evaluates its module when it
/// loads, as the C build's does: the constructor is `llvm.global_ctors` in the
/// program's own object, so the member a consumer pulls in for `total` brings
/// it. A heap array built by module evaluation is the state, because a constant
/// would fold and answer whether or not the constructor ran
/// (`tests/interop/library-module-state` is the C arm of the same claim).
#[test]
fn an_llvm_static_library_evaluates_its_module_when_linked() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture(
        "build-llvm-library-init",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    viaC: library.staticNative({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
    viaLlvm: library.staticNative({ targets: [target.linux({ backend: "llvm" })], entry: "./src/main.ts" }),
  },
});
"#,
    );
    std::fs::write(
        project.join("src/main.ts"),
        "const table: number[] = [];\nfor (let i = 0; i < 4; i++) { table.push(i * 2); }\n\
         export function total(): number {\n  let sum = table.length === 0 ? -1 : 0;\n\
         for (let i = 0; i < table.length; i++) { sum += table[i] ?? 0; }\n  return sum;\n}\n",
    )
    .expect("entry");
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let consumer = project.join("caller.c");
    for product in ["viaC", "viaLlvm"] {
        std::fs::write(
            &consumer,
            format!(
                "#include \"program.h\"\nint main(void) {{ return (int){product}_total(); }}\n"
            ),
        )
        .expect("consumer");
        let archive = project.join(format!(
            ".nts/build/{product}/linux-gnu-x86_64/lib{product}.a"
        ));
        let exe = project.join(format!("caller-{product}"));
        let linked = Command::new("clang")
            .arg("-I")
            .arg(archive.parent().expect("output directory"))
            .arg(&consumer)
            .arg(&archive)
            .args(["-lm", "-o"])
            .arg(&exe)
            .output()
            .expect("clang");
        assert!(
            linked.status.success(),
            "{product}: {}",
            String::from_utf8_lossy(&linked.stderr)
        );
        let status = Command::new(&exe).status().expect("running the consumer");
        assert_eq!(
            status.code(),
            Some(12),
            "{product}: module evaluation did not run when the library loaded"
        );
    }
}

/// The consumer of `a_static_librarys_export_called_before_the_runtimes_constructors_draws_the_key`:
/// its constructor at `HOST_PRIORITY` calls `product`'s numeric export, or
/// its literal one (`LITERAL`), or the literal one on eight threads released
/// together (`THREADS`), and `main` looks the result up. Each of the eight
/// threads enters an environment of its own, made before any is released, so
/// all they share is the product's start: in the one default environment,
/// their maps' allocations raced on its counts whatever the start did.
fn early_consumer(product: &str) -> String {
    format!(
        "#include \"program.h\"\n#if THREADS\n#include <pthread.h>\n#include <stdlib.h>\n\
         static pthread_barrier_t entry;\nstatic int missed;\nstatic NtsEnvironment *environments[8];\n\
         static void *enter(void *slot) {{\n\
         \x20 NtsEnvironmentScope scope = nts_environment_enter(*(NtsEnvironment **)slot);\n\
         \x20 pthread_barrier_wait(&entry);\n\
         \x20 void *own = {product}_named();\n\
         \x20 if (!own || !{product}_hasNamed(own)) __atomic_store_n(&missed, 1, __ATOMIC_RELAXED);\n\
         \x20 nts_environment_leave(&scope);\n  return NULL;\n}}\n\
         __attribute__((constructor(HOST_PRIORITY))) static void before_main(void) {{\n\
         \x20 enum {{ count = 8 }};\n  pthread_t threads[count];\n\
         \x20 for (int i = 0; i < count; ++i) environments[i] = nts_environment_create();\n\
         \x20 if (pthread_barrier_init(&entry, NULL, count) != 0) _Exit(2);\n\
         \x20 for (int i = 0; i < count; ++i) if (pthread_create(&threads[i], NULL, enter, &environments[i]) != 0) _Exit(3);\n\
         \x20 for (int i = 0; i < count; ++i) if (pthread_join(threads[i], NULL) != 0) _Exit(4);\n}}\n\
         int main(void) {{ return missed; }}\n#else\nstatic void *table;\n\
         __attribute__((constructor(HOST_PRIORITY))) static void before_main(void) {{\n\
         #if LITERAL\n  table = {product}_named();\n#else\n  table = {product}_make(19);\n#endif\n}}\n\
         int main(void) {{\n\
         #if LITERAL\n  return {product}_hasNamed(table) ? 0 : 1;\n\
         #else\n  return {product}_lookup(table, 19) ? 0 : 1;\n#endif\n}}\n#endif\n"
    )
}

/// A static library's exports are host entries: its consumer can call one
/// from a constructor of its own before the library's constructors or the
/// runtime's have run, as on Mach-O the link order decides. Each export then
/// runs the product's start, which establishes the process key and the
/// literal table together. The library has no module evaluation, so nothing
/// of its own runs at load before that start: `make` hashes a number into a
/// fresh `Map` and `named` a compiled literal, and `main` looks each up. The
/// consumer calls them from a constructor at 101 and at 102, before the
/// runtime's process key or beside it, and at 104 as the control, linked
/// against the archive (release) and against the emitted runtime built with
/// `NTS_POISON`, which bounds every table index. With an entry that drew only
/// the key, the numeric early arms passed and the literal ones read past the
/// runtime's table: `NTS_POISON` refused "static string 258 is outside the
/// static-string hash table of 258" on both backends, and a release build
/// took the out-of-range access silently. Without any entry the numeric
/// early arm missed (exit 1). The consumer's constructor at 101 also releases
/// eight threads together, each calling the literal export, eight times over:
/// the runtime runs the product's start once and every other thread waits
/// for it. With a start that tested and set its own readiness, two threads
/// both found it clear, and the second install was refused as "a second
/// program" in 23 of 24 runs on C and 24 of 24 on LLVM.
#[test]
fn a_static_librarys_export_called_before_the_runtimes_constructors_draws_the_key() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture(
        "build-library-host-entry",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    viaC: library.staticNative({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
    viaLlvm: library.staticNative({ targets: [target.linux({ backend: "llvm" })], entry: "./src/main.ts" }),
  },
});
"#,
    );
    std::fs::write(
        project.join("src/main.ts"),
        "export function make(k: number): Map<number, number> {\n  const table = new Map<number, number>();\n\
         table.set(k, 1);\n  return table;\n}\n\
         export function lookup(table: Map<number, number>, k: number): boolean {\n  return table.has(k);\n}\n\
         export function named(): Map<string, number> {\n  const table = new Map<string, number>();\n\
         table.set(\"literal-before-constructor\", 1);\n  return table;\n}\n\
         export function hasNamed(table: Map<string, number>): boolean {\n\
         \x20 return table.has(\"literal-before-constructor\");\n}\n",
    )
    .expect("entry");
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    for (product, program) in [("viaC", "program.c.o"), ("viaLlvm", "program.ll.o")] {
        let consumer = project.join(format!("consumer-{product}.c"));
        std::fs::write(&consumer, early_consumer(product)).expect("consumer");
        let output = project.join(format!(".nts/build/{product}/linux-gnu-x86_64"));
        let archive = output.join(format!("lib{product}.a"));
        let poisoned = project.join(format!("poisoned-runtime-{product}.o"));
        let compiled = Command::new("clang")
            .args(["-O2", "-DNTS_PROVIDER_RC", "-DNTS_POISON=1", "-c", "-I"])
            .arg(&output)
            .arg(output.join("nts_runtime.c"))
            .arg("-o")
            .arg(&poisoned)
            .output()
            .expect("clang");
        assert!(
            compiled.status.success(),
            "{product}: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        // The archive as a consumer links it, and the product's own object
        // with the runtime that bounds every table index.
        let release = [archive.clone()];
        let checked = [output.join(program), poisoned];
        for (build, objects) in [("release", &release[..]), ("poison", &checked[..])] {
            // Each arm: its export, whether a literal, whether on eight
            // threads, the constructor's priority, and how many runs.
            let arms = [("numeric", 0, 0), ("literal", 1, 0)]
                .into_iter()
                .flat_map(|(export, literal, threads)| {
                    [101, 102, 104].map(|priority| (export, literal, threads, priority, 1))
                })
                .chain([("threads", 1, 1, 101, 8), ("threads", 1, 1, 104, 1)]);
            for (export, literal, threads, priority, runs) in arms {
                let exe = project.join(format!("consumer-{product}-{build}-{export}-{priority}"));
                let linked = Command::new("clang")
                    .arg(format!("-DHOST_PRIORITY={priority}"))
                    .arg(format!("-DLITERAL={literal}"))
                    .arg(format!("-DTHREADS={threads}"))
                    .arg("-I")
                    .arg(&output)
                    .arg(&consumer)
                    .args(objects)
                    .args(["-lm", "-lpthread", "-o"])
                    .arg(&exe)
                    .output()
                    .expect("clang");
                assert!(
                    linked.status.success(),
                    "{product} {build} {export} {priority}: {}",
                    String::from_utf8_lossy(&linked.stderr)
                );
                for run in 0..runs {
                    let ran = Command::new(&exe).output().expect("running the consumer");
                    assert_eq!(
                        ran.status.code(),
                        Some(0),
                        "{product}, {build}, the {export} export from a consumer constructor at \
                         {priority}, run {run}: the product's state was not established once \
                         before it hashed:\n{}",
                        String::from_utf8_lossy(&ran.stderr)
                    );
                }
            }
        }
    }
}

/// A static library that calls nothing of the runtime has no start and names
/// nothing of it, so its consumer links the program object alone, without the
/// runtime (`docs/targets/native.md`): `answer` returns 42 on both backends.
/// Its control: a library without literals whose only runtime use is an
/// array, which hashes nothing, still has a start, which its object names,
/// and runs against its archive. With a start in every library, both
/// object-only links failed on an undefined `nts_program_start`.
#[test]
fn a_static_library_that_calls_no_runtime_helper_links_without_the_runtime() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let config = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    viaC: library.staticNative({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
    viaLlvm: library.staticNative({ targets: [target.linux({ backend: "llvm" })], entry: "./src/main.ts" }),
  },
});
"#;
    for (case, source, call, expected, starts) in [
        (
            "build-library-runtime-free",
            "export function answer(): number {\n  return 42;\n}\n",
            "answer()",
            42,
            false,
        ),
        (
            "build-library-array-start",
            "export function total(n: number): number {\n  const xs: number[] = [];\n\
             \x20 for (let i = 0; i < n; i++) xs.push(i);\n  let sum = 0;\n\
             \x20 for (const x of xs) sum += x;\n  return sum;\n}\n",
            "total(5)",
            10,
            true,
        ),
    ] {
        let project = fixture(case, config);
        std::fs::write(project.join("src/main.ts"), source).expect("entry");
        let run = build(&project, &[]);
        assert!(
            run.ok,
            "{case}: the build failed:\n{}{}",
            run.stdout, run.stderr
        );
        for (product, program) in [("viaC", "program.c.o"), ("viaLlvm", "program.ll.o")] {
            let output = project.join(format!(".nts/build/{product}/linux-gnu-x86_64"));
            let consumer = project.join(format!("consumer-{product}.c"));
            std::fs::write(
                &consumer,
                format!(
                    "#include \"program.h\"\nint main(void) {{ return (int){product}_{call}; }}\n"
                ),
            )
            .expect("consumer");
            let undefined = Command::new("nm")
                .arg("-u")
                .arg(output.join(program))
                .output()
                .expect("nm");
            let undefined = String::from_utf8_lossy(&undefined.stdout);
            assert_eq!(
                undefined.contains("nts_program_start"),
                starts,
                "{case} {product}: whether the object names the runtime's start:\n{undefined}"
            );
            // The runtime-free library links its object alone; the control
            // needs the runtime its archive carries.
            let objects = if starts {
                output.join(format!("lib{product}.a"))
            } else {
                output.join(program)
            };
            let exe = project.join(format!("consumer-{product}"));
            let linked = Command::new("clang")
                .arg("-I")
                .arg(&output)
                .arg(&consumer)
                .arg(&objects)
                .args(["-lm", "-o"])
                .arg(&exe)
                .output()
                .expect("clang");
            assert!(
                linked.status.success(),
                "{case} {product}: {}",
                String::from_utf8_lossy(&linked.stderr)
            );
            let status = Command::new(&exe).status().expect("running the consumer");
            assert_eq!(status.code(), Some(expected), "{case} {product}");
        }
    }
}

/// The products of `a_string_from_another_librarys_runtime_is_adopted_on_entry`:
/// alpha a static library, whose runtime the host links and calls, and beta a
/// shared one, which carries a runtime of its own.
const TWO_RUNTIMES: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    alphac: library.staticNative({ targets: [target.linux({ backend: "c" })], entry: "./src/alpha.ts" }),
    betac: library.native({ targets: [target.linux({ backend: "c" })], entry: "./src/beta.ts" }),
    alphallvm: library.staticNative({ targets: [target.linux({ backend: "llvm" })], entry: "./src/alpha.ts" }),
    betallvm: library.native({ targets: [target.linux({ backend: "llvm" })], entry: "./src/beta.ts" }),
  },
});
"#;

/// Alpha's strings: a literal, a fresh one, and one it kept as a Map key.
const ALPHA_STRINGS: &str = "export function foreign(): string { return \"123456\"; }\n\
    export function foreignFresh(n: number): string { return String(n); }\n\
    export function foreignKeyed(n: number): string {\n  const key = String(n);\n\
    \x20 const table = new Map<string, number>();\n  table.set(key, 1);\n\
    \x20 return table.has(key) ? key : \"\";\n}\n\
    export function foreignMatches(key: string, probe: string): boolean {\n\
    \x20 const table = new Map<string, number>();\n  table.set(key, 1);\n  return table.has(probe);\n}\n";

/// Beta's: a literal in the same table slot as alpha's, its Map and Set, a
/// Map it keeps past the call, and a throw it catches.
const BETA_STRINGS: &str = "export function own(): string { return \"own-key\"; }\n\
    export function fresh(n: number): string { return String(n); }\n\
    export function matches(key: string, probe: string): boolean {\n\
    \x20 const table = new Map<string, number>();\n  table.set(key, 1);\n  return table.has(probe);\n}\n\
    export function inSet(key: string, probe: string): boolean {\n\
    \x20 const set = new Set<string>();\n  set.add(key);\n  return set.has(probe);\n}\n\
    const remembered = new Map<string, number>();\n\
    export function remember(key: string): number {\n  remembered.set(key, 1);\n  return remembered.size;\n}\n\
    export function recall(probe: string): boolean {\n  return remembered.has(probe);\n}\n\
    function fail(key: string): number {\n  throw new Error(key);\n}\n\
    export function guarded(key: string): number {\n\
    \x20 try {\n    return fail(key);\n  } catch (e) {\n    return key.length;\n  }\n}\n";

/// Hands alpha's strings to beta and one beta hashed back to alpha; exits
/// with the number of arms that failed, and prints each. `ALPHA(name)` is
/// alpha's export, prefixed as a static library's are.
const TWO_RUNTIMES_HOST: &str = r#"
#include "program.h"
#include <stdio.h>
NtsString *own(void), *fresh(double);
bool matches(NtsString *, NtsString *), inSet(NtsString *, NtsString *), recall(NtsString *);
double remember(NtsString *), guarded(NtsString *);
int main(void) {
    NtsString *local = own(), *hashed = ALPHA(foreignFresh)(123456);
    NtsString *lent = ALPHA(foreignFresh)(654321), *kept = ALPHA(foreignFresh)(777777);
    const uintptr_t count = kept->reserved;
    const bool own_copy = remember(kept) == 1 && kept->reserved == count;
    nts_release(kept); /* alpha's runtime frees it: beta holds its own copy */
    const bool arms[] = {
        matches(local, local),                          /* beta's literal takes its slot */
        matches(fresh(123456), fresh(123456)),          /* the control: beta's own */
        matches(ALPHA(foreign)(), fresh(123456)),       /* alpha's literal */
        ALPHA(foreignMatches)(hashed, hashed) && matches(hashed, fresh(123456)),
        matches(ALPHA(foreignKeyed)(123456), fresh(123456)), /* a key of alpha's Map */
        inSet(ALPHA(foreignKeyed)(123456), fresh(123456)),   /* in beta's Set */
        matches(lent, fresh(654321)) && ALPHA(foreignMatches)(lent, ALPHA(foreignFresh)(654321)),
        own_copy && recall(fresh(777777)),              /* kept past the call */
        guarded(ALPHA(foreignFresh)(42)) == 2,          /* a throw caught inside */
    };
    int missed = 0;
    for (unsigned at = 0; at < sizeof arms / sizeof *arms; ++at) {
        printf("%u=%d ", at, arms[at]);
        missed += !arms[at];
    }
    return missed;
}
"#;

/// A string crosses the C ABI as `NtsString *`, and each nts library carries
/// its own runtime: its own process key, its own static-string table, in
/// which a literal's index names another literal, and its own counts. An
/// export adopts a string another runtime made: a copy its own runtime owns,
/// released on every way out, so the hash it keeps, its count and its
/// allocation are the runtime's own. When beta took alpha's strings as they
/// were, it read its own "own-key" word for alpha's "123456" (both index
/// 258), and alpha's kept hashes, of a fresh string and of a Map key, were
/// under alpha's key: each of beta's lookups missed, as did alpha's of a
/// string beta had hashed, on both backends, and the Map beta keeps counted
/// alpha's string; beta's own control found its key.
#[test]
fn a_string_from_another_librarys_runtime_is_adopted_on_entry() {
    if !cfg!(all(target_os = "linux", target_env = "gnu")) || !available() {
        skip("Linux with glibc, node, clang and nm");
        return;
    }
    let project = fixture("build-two-runtimes", TWO_RUNTIMES);
    std::fs::write(project.join("src/alpha.ts"), ALPHA_STRINGS).expect("alpha");
    std::fs::write(project.join("src/beta.ts"), BETA_STRINGS).expect("beta");
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let host = project.join("host.c");
    std::fs::write(&host, TWO_RUNTIMES_HOST).expect("host");
    for backend in ["c", "llvm"] {
        let alpha = project.join(format!(".nts/build/alpha{backend}/linux-gnu-x86_64"));
        let beta = project.join(format!(".nts/build/beta{backend}/linux-gnu-x86_64"));
        let exe = project.join(format!("host-{backend}"));
        let linked = Command::new("clang")
            .arg(format!("-DALPHA(name)=alpha{backend}_##name"))
            .arg("-I")
            .arg(&alpha)
            .arg(&host)
            .arg(alpha.join(format!("libalpha{backend}.a")))
            .arg("-L")
            .arg(&beta)
            .arg(format!("-lbeta{backend}"))
            .arg(format!("-Wl,-rpath,{}", beta.display()))
            .args(["-lm", "-lpthread", "-o"])
            .arg(&exe)
            .output()
            .expect("clang");
        assert!(
            linked.status.success(),
            "{backend}: {}",
            String::from_utf8_lossy(&linked.stderr)
        );
        let ran = Command::new(&exe).output().expect("running the host");
        assert_eq!(
            ran.status.code(),
            Some(0),
            "{backend}: a string from alpha's runtime was not beta's own: {}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
    }
}

/// Several products build by default; `--product` builds one.
#[test]
fn every_product_is_built_unless_one_is_named() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture("build-two", TWO_PRODUCTS);
    let all = build(&project, &[]);
    assert!(all.ok, "{}{}", all.stdout, all.stderr);
    assert!(
        project
            .join(".nts/build/acme/linux-gnu-x86_64/libacme.so")
            .exists()
    );
    assert!(
        project
            .join(".nts/build/acmeStatic/linux-gnu-x86_64/libacmeStatic.a")
            .exists(),
        "the static archive was not built:\n{}",
        all.stdout,
    );

    // **The same two-product config, so `--product` has something to exclude.**
    // This used a fixture with *one* product and asserted that product was
    // built -- which a `--product` that filtered nothing passes just as well.
    // The naming half was tested and the narrowing half was not.
    let project = fixture("build-one", TWO_PRODUCTS);
    let one = build(&project, &["--product", "acme"]);
    assert!(one.ok, "{}{}", one.stdout, one.stderr);
    assert!(
        project
            .join(".nts/build/acme/linux-gnu-x86_64/libacme.so")
            .exists()
    );
    assert!(
        !project
            .join(".nts/build/acmeStatic/linux-gnu-x86_64/libacmeStatic.a")
            .exists(),
        "`--product acme` built the other product too:\n{}",
        one.stdout
    );
}

const TWO_PRODUCTS: &str = r#"
import { defineConfig, library, target } from "@nts/config";
const targets = [target.linux({ backend: "c" })];
export default defineConfig({
  products: {
    acme: library.native({ targets, entry: "./src/main.ts" }),
    acmeStatic: library.staticNative({ targets, entry: "./src/main.ts" }),
  },
});
"#;

/// Different build paths must not change assert strings or `ThinLTO` identities.
#[test]
fn native_artifacts_do_not_depend_on_the_build_directory() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let config = r#"
import { defineConfig, library, app, target } from "@nts/config";
export default defineConfig({
  build: { cache: { local: false } },
  products: {
    c: library.native({ entry: "./src/main.ts", targets: [target.linux({backend: "c"})] }),
    llvm: library.native({ entry: "./src/main.ts", targets: [target.linux({backend: "llvm"})] }),
    exeC: app({kind: "executable", entry: "./src/main.ts", targets: [target.linux({backend: "c"})]}),
    exeLlvm: app({kind: "executable", entry: "./src/main.ts", targets: [target.linux({backend: "llvm"})]})
  }
});
"#;
    let source = "export function text(n: number): string {\n\
        let value = n;\n\
        const step = (): number => { value += 0.25; return value; };\n\
        return String(step());\n\
        }\nconsole.log(text(1));\n";
    let projects = [
        fixture("deterministic-native-left", config),
        fixture("deterministic-native-longer/right", config),
    ];
    for project in &projects {
        std::fs::write(project.join("src/main.ts"), source).expect("entry");
        let tmp = project.join("tmp");
        std::fs::create_dir_all(&tmp).expect("TMPDIR");
        let built = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("build")
                .arg(project.join("tsconfig.json"))
                .env("TMPDIR", &tmp),
        )
        .expect("building native artifacts");
        assert!(
            built.status.success(),
            "{}{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
        assert!(
            !String::from_utf8_lossy(&built.stderr).contains("NTS"),
            "the build refused code: {}",
            String::from_utf8_lossy(&built.stderr)
        );
    }
    for (product, program, binary) in [
        ("c", "program.c", "libc.so"),
        ("llvm", "program.ll", "libllvm.so"),
        ("exeC", "program.c", "exeC"),
        ("exeLlvm", "program.ll", "exeLlvm"),
    ] {
        let outputs = projects
            .each_ref()
            .map(|project| project.join(format!(".nts/build/{product}/linux-gnu-x86_64")));
        for file in [program, "nts_runtime.c.o", binary] {
            let bytes = outputs.each_ref().map(|out| {
                std::fs::read(out.join(file))
                    .unwrap_or_else(|why| panic!("{product}/{file}: {why}"))
            });
            assert!(!bytes[0].is_empty(), "empty {product}/{file}");
            assert!(
                bytes[0] == bytes[1],
                "{product}/{file} depends on its build path"
            );
        }
    }
}

/// A library runs its own module evaluation when it loads.
///
/// **Nothing caught this until it was asked directly.** The three tests above
/// all pass with the `.init_array` entry removed: the artifact exists, links,
/// and publishes the right symbols. What it does not do is *work* --
/// module-level state stays null, so `label.length` reads through a null
/// pointer. That is a wrong answer rather than a link error, and it is the same
/// failure the root set had when module initialization was left out of it.
///
/// So the assertion is a consumer that links the library and runs.
#[test]
fn a_library_initialises_itself_on_load() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture("build-init", SHARED);
    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    let artifact = project.join(".nts/build/acme/linux-gnu-x86_64/libacme.so");

    // **Through the generated header**, with no `extern` written by hand. That
    // is the point of the check as much as the initialiser is: `program.h`'s
    // export loop used to walk `public_api`, look each name up among `funcs`,
    // and skip a published *value* in silence -- so a header that looked
    // complete dropped `label`, and a consumer had to declare it themselves.
    let consumer = project.join("use.c");
    std::fs::write(
        &consumer,
        r#"#include <stdio.h>
#include "program.h"
int main(void) { printf("%s\n", label ? "initialised" : "NULL"); return label ? 0 : 1; }
"#,
    )
    .expect("writing the consumer");
    let binary = project.join("use");
    let compiled = Command::new("clang")
        .arg("-I")
        .arg(project.join(".nts/build/acme/linux-gnu-x86_64"))
        .arg(&consumer)
        .arg(&artifact)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("compiling the consumer");
    assert!(
        compiled.status.success(),
        "the consumer did not link: {}",
        String::from_utf8_lossy(&compiled.stderr),
    );
    let ran = Command::new(&binary)
        .output()
        .expect("running the consumer");
    assert!(
        ran.status.success(),
        "the library loaded without evaluating its module: `label` is null.\nstdout: {}",
        String::from_utf8_lossy(&ran.stdout),
    );
}

/// An executable links its host and terminates.
///
/// **A compiled program has nothing to print with**, which `tests/programs/standalone`
/// states and is why the assertion is termination *and* exit zero. The two
/// pending timers are the point: a program that exits before they run has a loop
/// that gave up early, and one that never exits has a handle nothing will close.
///
/// It also covers a link that the library cases cannot. `main.c` calls
/// `nts_uv_host_run` and `nts_uv_host_shutdown`, which live in a translation
/// unit `write_standalone` writes and the first version of this build did not
/// compile -- an undefined reference, caught here rather than by a person.
#[test]
fn an_executable_links_its_host_and_terminates() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture(
        "build-exe",
        r#"
import { defineConfig, app } from "@nts/config";
export default defineConfig({ products: { runner: app.cli({ entry: "./src/main.ts" }) } });
"#,
    );
    // Top-level code, because that is what an executable runs. An exported
    // function nothing calls is not a root for one and would be pruned.
    std::fs::write(
        project.join("src/main.ts"),
        "let ticks = 0;\nfunction record(): void { ticks = ticks + 1; }\nsetTimeout(record, 1);\nsetTimeout(record, 2);\n",
    )
    .expect("writing the program");
    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    assert!(
        !run.stdout.contains("cc -std=c11"),
        "the build printed a compile command it had already run:\n{}",
        run.stdout,
    );

    let binary = project.join(".nts/build/runner/linux-gnu-x86_64/runner");
    assert!(binary.exists(), "no executable at {}", binary.display());
    let ran = Command::new(&binary).output().expect("running the program");
    assert!(
        ran.status.success(),
        "the program did not terminate cleanly: {:?}\n{}",
        ran.status,
        String::from_utf8_lossy(&ran.stderr),
    );
}

#[test]
fn elf_products_load_libm_only_when_live_math_needs_it() {
    if !cfg!(target_os = "linux") || !available() {
        skip("Linux, node, clang, nm and readelf");
        return;
    }
    let project = fixture(
        "build-libm-needed",
        r#"
import { defineConfig, app, target } from "@nts/config";
export default defineConfig({ products: {
    c: app({ kind: "executable", entry: "./src/main.ts", targets: [target.linux({backend: "c"})] }),
    llvm: app({ kind: "executable", entry: "./src/main.ts", targets: [target.linux({backend: "llvm"})] })
} });
"#,
    );
    let entry = project.join("src/main.ts");
    for (source, needs_math) in [
        ("console.log('hello');", false),
        (
            "let total = 0; for (let n = 0; n < 1000; n++) total += Math.sin(n); console.log(total > 0);",
            true,
        ),
    ] {
        std::fs::write(&entry, source).expect("writing the live-math control");
        let built = build(&project, &[]);
        assert!(built.ok, "{}{}", built.stdout, built.stderr);
        let oracle = Command::new("node")
            .arg(&entry)
            .output()
            .expect("node oracle");
        assert!(oracle.status.success(), "{oracle:?}");
        for backend in ["c", "llvm"] {
            let binary = project.join(format!(".nts/build/{backend}/linux-gnu-x86_64/{backend}"));
            let dynamic = Command::new("readelf")
                .arg("-d")
                .arg(&binary)
                .output()
                .expect("reading the ELF product's dependencies");
            assert!(dynamic.status.success(), "{dynamic:?}");
            let dynamic = String::from_utf8(dynamic.stdout).expect("readelf text");
            let has_math = dynamic
                .lines()
                .any(|line| line.contains("(NEEDED)") && line.contains("[libm.so.6]"));
            assert_eq!(has_math, needs_math, "{backend}: {dynamic}");
            let ran = Command::new(&binary).output().expect("running the product");
            assert!(ran.status.success(), "{ran:?}");
            assert_eq!(ran.stdout, oracle.stdout, "{backend} must agree with node");
        }
    }
}

/// Capture the non-LTO GCC link and replay its library flags without dead
/// runtime math references, which would otherwise mask an early -lm.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "captured CLI link and reduced GNU ld control"
)]
fn elf_dependency_archives_resolve_math_at_the_end_of_the_link() {
    if !cfg!(target_os = "linux")
        || !available()
        || !["gcc", "ar", "pkg-config", "readelf"].iter().all(|tool| {
            Command::new(tool)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
        })
    {
        skip("Linux, node, clang, nm, gcc, ar, pkg-config and readelf");
        return;
    }
    let project = fixture(
        "build-archive-math",
        r#"
import {defineConfig, library, sources, target} from "@nts/config";
export default defineConfig({products: {
  c: library.native({entry:"./src/main.ts", targets:[target.linux({backend:"c"})]})
}, native:[sources({dir:"native"})],
dependencies:{"linux-gnu":{from:"pkg-config", packages:["archive-math"]}}});
"#,
    );
    std::fs::write(
        project.join("src/main.ts"),
        "export function answer(): number { return 42; }",
    )
    .expect("archive link fixture operation");
    std::fs::create_dir_all(project.join("native")).expect("archive link fixture operation");
    std::fs::create_dir_all(project.join("pc")).expect("archive link fixture operation");
    let caller = project.join("native/activate.c");
    std::fs::write(
        &caller,
        r"
#include <stdlib.h>
extern double from_archive(double);
__attribute__((constructor)) static void check_archive(void) {
  double value = from_archive(0.5);
  if (!(value > 1.27 && value < 1.28)) abort();
}
",
    )
    .expect("archive link fixture operation");
    let archive = project.join("libarchive-math.a");
    std::fs::write(project.join("pc/archive-math.pc"), format!(
        "Name: archive-math\nDescription: archive with the first math reference\nVersion: 1\nLibs: {}\n", archive.display())).expect("archive link fixture operation");
    std::fs::write(
        project.join("archive.c"),
        "#include <math.h>\ndouble from_archive(double x) { return sin(x) + cbrt(x); }\n",
    )
    .expect("archive link fixture operation");
    let object = project.join("archive.o");
    let compiled = Command::new("gcc")
        .args(["-O2", "-fPIC", "-c"])
        .arg(project.join("archive.c"))
        .arg("-o")
        .arg(&object)
        .output()
        .expect("archive link fixture operation");
    assert!(compiled.status.success(), "{compiled:?}");
    let archived = Command::new("ar")
        .arg("rcs")
        .arg(&archive)
        .arg(&object)
        .output()
        .expect("archive link fixture operation");
    assert!(archived.status.success(), "{archived:?}");
    let driver = project.join("gcc");
    scratch::write_executable(
        &driver,
        r#"#!/bin/sh
for arg; do
  if [ "$arg" = "-shared" ]; then printf '%s\n' "$@" > "$NTS_LINK_ARGS"; break; fi
done
exec gcc "$@"
"#,
    )
    .expect("archive link fixture operation");
    let captured = project.join("link-args");
    let built = output_of(
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("build")
            .arg(project.join("tsconfig.json"))
            .env("CC", &driver)
            .env("NTS_LINK_ARGS", &captured)
            .env("PKG_CONFIG_PATH", project.join("pc")),
    )
    .expect("archive link fixture operation");
    assert!(
        built.status.success(),
        "{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    let args: Vec<_> = std::fs::read_to_string(captured)
        .expect("archive link fixture operation")
        .lines()
        .map(str::to_owned)
        .collect();
    assert!(!args.iter().any(|arg| arg.starts_with("-flto")), "{args:?}");
    assert_eq!(
        args.iter().filter(|arg| *arg == "-lm").count(),
        1,
        "{args:?}"
    );
    let math = args
        .iter()
        .position(|arg| arg == "-lm")
        .expect("archive link fixture operation");
    assert_eq!(
        &args[math - 1..=math + 1],
        ["-Wl,--push-state,--as-needed", "-lm", "-Wl,--pop-state"]
    );
    for (index, arg) in args.iter().enumerate() {
        if Path::new(arg)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("a"))
            || (arg.starts_with("-l") && arg != "-lm")
        {
            assert!(index < math, "library follows scoped libm: {args:?}");
        }
    }
    let out = project.join(".nts/build/c/linux-gnu-x86_64");
    let library = out.join("libc.so");
    let dynamic = Command::new("readelf")
        .arg("-d")
        .arg(&library)
        .output()
        .expect("archive link fixture operation");
    assert!(
        dynamic.status.success()
            && String::from_utf8_lossy(&dynamic.stdout).contains("[libm.so.6]"),
        "{dynamic:?}"
    );
    std::fs::write(project.join("load.c"), "#include <dlfcn.h>\nint main(int n,char **v){if(n!=2)return 2;void *p=dlopen(v[1],RTLD_NOW);return !p || dlclose(p)!=0;}\n").expect("archive link fixture operation");
    let loader = project.join("load");
    let compiled = Command::new("gcc")
        .arg(project.join("load.c"))
        .args(["-ldl", "-o"])
        .arg(&loader)
        .output()
        .expect("archive link fixture operation");
    assert!(compiled.status.success(), "{compiled:?}");
    assert!(
        Command::new(&loader)
            .arg(&library)
            .status()
            .expect("archive link fixture operation")
            .success()
    );
    // Same library flags, with only the native caller object: no dead runtime
    // references can accidentally retain libm before the archive is visited.
    let reduced_source = project.join("reduced.c");
    std::fs::write(
        &reduced_source,
        format!(
            "{}\ndouble answer(void) {{ return 42; }}\n",
            std::fs::read_to_string(&caller).expect("native caller")
        ),
    )
    .expect("reduced caller with the same exported constant function");
    let caller_object = project.join("caller.o");
    let compiled = Command::new("gcc")
        .args(["-fPIC", "-c"])
        .arg(&reduced_source)
        .arg("-o")
        .arg(&caller_object)
        .output()
        .expect("archive link fixture operation");
    assert!(compiled.status.success(), "{compiled:?}");
    let mut flags = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "-o" {
            iter.next();
        } else if !Path::new(arg)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("o"))
        {
            flags.push(arg.clone());
        }
    }
    let reduced = project.join("reduced.so");
    let link = |flags: &[String]| {
        Command::new("gcc")
            .current_dir(&out)
            .arg(&caller_object)
            .args(flags)
            .arg("-o")
            .arg(&reduced)
            .output()
            .expect("archive link fixture operation")
    };
    let good = link(&flags);
    assert!(good.status.success(), "{good:?}");
    assert!(
        Command::new(&loader)
            .arg(&reduced)
            .status()
            .expect("archive link fixture operation")
            .success()
    );
    let math = flags
        .iter()
        .position(|arg| arg == "-lm")
        .expect("archive link fixture operation");
    let scope: Vec<_> = flags.drain(math - 1..=math + 1).collect();
    let archive_at = flags
        .iter()
        .position(|arg| arg.ends_with("libarchive-math.a"))
        .expect("archive link fixture operation");
    flags.splice(archive_at..archive_at, scope);
    let bad = link(&flags);
    assert!(
        !bad.status.success(),
        "early scoped libm must fail: {bad:?}"
    );
    let error = String::from_utf8_lossy(&bad.stderr);
    assert!(
        error.contains("undefined reference") && (error.contains("sin") || error.contains("cbrt")),
        "{error}"
    );
}

/// A dependency's late -static flag must not change the earlier libm policy.
#[test]
fn late_static_dependency_flags_keep_live_math() {
    if !cfg!(target_os = "linux")
        || !available()
        || !["pkg-config", "readelf"].iter().all(|tool| {
            Command::new(tool)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
        })
    {
        skip("Linux, node, clang, nm, pkg-config and readelf");
        return;
    }
    let project = fixture(
        "build-late-static-math",
        r#"
import {defineConfig, library, target} from "@nts/config";
export default defineConfig({products: {
  c: library.native({entry:"./src/main.ts", targets:[target.linux({backend:"c"})]})
}, dependencies:{"linux-gnu":{from:"pkg-config", packages:["late-static"]}}});
"#,
    );
    let entry = project.join("src/main.ts");
    std::fs::write(
        &entry,
        "let sum = 0; for (let n = 0; n < 1000; n++) sum += Math.sin(n); console.log(sum > 0); export function answer(): number { return 42; }",
    )
    .expect("live runtime math");
    let oracle = Command::new("node")
        .arg(&entry)
        .output()
        .expect("node oracle");
    assert!(oracle.status.success(), "{oracle:?}");
    let pc = project.join("pc");
    std::fs::create_dir_all(&pc).expect("pkg-config directory");
    // Keep DSO lookup dynamic in both arms; only the late -static differs.
    // An executable's bundled libuv closure also carries -lm and could mask
    // the omission, so use a library whose module evaluation prints the answer.
    std::fs::write(project.join("load.c"),
        "#include <dlfcn.h>\nint main(int n, char **v) { return n != 2 || !dlopen(v[1], RTLD_NOW); }\n")
        .expect("library evaluation host");
    let loader = project.join("load");
    let compiled = Command::new("clang")
        .arg(project.join("load.c"))
        .args(["-ldl", "-o"])
        .arg(&loader)
        .output()
        .expect("building evaluation host");
    assert!(compiled.status.success(), "{compiled:?}");
    for flags in ["-Wl,-Bdynamic", "-static -Wl,-Bdynamic"] {
        std::fs::write(
            pc.join("late-static.pc"),
            format!(
                "Name: late-static\nDescription: late linker policy\nVersion: 1\nLibs: {flags}\n"
            ),
        )
        .expect("dependency linker flags");
        let built = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("build")
                .arg(project.join("tsconfig.json"))
                .env("CC", "clang")
                .env("PKG_CONFIG_PATH", &pc),
        )
        .expect("building with dependency flags");
        assert!(
            built.status.success(),
            "flags {flags:?}: {}{}",
            String::from_utf8_lossy(&built.stdout),
            String::from_utf8_lossy(&built.stderr)
        );
        let binary = project.join(".nts/build/c/linux-gnu-x86_64/libc.so");
        let dynamic = Command::new("readelf")
            .arg("-d")
            .arg(&binary)
            .output()
            .expect("reading dynamic dependencies");
        assert!(dynamic.status.success(), "{dynamic:?}");
        let has_math = String::from_utf8_lossy(&dynamic.stdout).contains("[libm.so.6]");
        assert!(has_math, "{dynamic:?}");
        let ran = Command::new(&loader)
            .arg(&binary)
            .output()
            .expect("running the math product");
        assert!(ran.status.success(), "{ran:?}");
        assert_eq!(ran.stdout, oracle.stdout, "flags {flags:?}");
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
fn artifact_has_relr(artifact: &Path) -> bool {
    let output = Command::new("readelf")
        .arg("-dW")
        .arg(artifact)
        .output()
        .expect("reading the dynamic table");
    assert!(
        output.status.success(),
        "{}: {output:?}",
        artifact.display()
    );
    String::from_utf8_lossy(&output.stdout).contains("(RELR)")
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
fn host_supports_relr_and_map(project: &Path) -> bool {
    let probe_dir = project.join("probe");
    std::fs::create_dir(&probe_dir).expect("driver capability scratch");
    std::fs::write(
        probe_dir.join("probe.c"),
        "#include <stdlib.h>\nint main(void) { return arc4random() == 0; }\n",
    )
    .expect("glibc 2.36 capability source");
    let probe = Command::new("clang")
        .current_dir(&probe_dir)
        .args([
            "probe.c",
            "-Wl,-z,pack-relative-relocs,-Map=%",
            "-o",
            "probe",
        ])
        .output()
        .expect("probing the host linker");
    probe.status.success()
        && probe_dir.join("probe.map").is_file()
        && artifact_has_relr(&probe_dir.join("probe"))
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
fn write_relr_floor_fixture(project: &Path) {
    let tsconfig = project.join("tsconfig.json");
    let mut options: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&tsconfig).expect("typescript config"))
            .expect("parse the fixture project");
    options["include"] = serde_json::json!(["src", "types"]);
    std::fs::write(&tsconfig, options.to_string()).expect("include generated bindings");
    let native = project.join("native");
    std::fs::create_dir(&native).expect("native sources");
    std::fs::write(native.join("floor.h"), "void require_glibc_floor(void);\n")
        .expect("native header");
    std::fs::write(
        native.join("floor.c"),
        "#define _DEFAULT_SOURCE\n#include <stdlib.h>\nvoid require_glibc_floor(void) { (void)arc4random(); }\n",
    )
    .expect("giving both link paths an independent hard glibc 2.36 need");
    std::fs::write(
        project.join("src/main.ts"),
        "import { require_glibc_floor } from 'c:floor';\nrequire_glibc_floor();\nconsole.log('ready');\n",
    )
    .expect("calling the native floor witness");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
#[test]
fn packed_relocations_cover_the_executable_link() {
    if !available()
        || !["pkg-config", "readelf"].iter().all(|tool| {
            Command::new(tool)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
        })
    {
        skip("node, clang, nm, pkg-config and readelf");
        return;
    }

    let config = r#"
import { defineConfig, app, sources } from "@nts/config";
export default defineConfig({
    products: { program: app.cli({ entry: "./src/main.ts" }) },
    native: [sources({ dir: "native", header: "native/floor.h" })],
    DEPENDENCY
});
"#;
    let project = fixture("packed-executable-link", &config.replace("DEPENDENCY", ""));
    if !host_supports_relr_and_map(&project) {
        skip("glibc 2.36 and a linker supporting RELR and -Map=%");
        return;
    }

    write_relr_floor_fixture(&project);

    let pc = project.join("pc");
    std::fs::create_dir(&pc).expect("pkg-config directory");
    let policy = project.join("policy.cfg");
    std::fs::write(&policy, "-Wl,-z,nopack-relative-relocs\n").expect("explicit Clang opt-out");
    let config_flag = format!("--config={}", policy.display());
    for (name, compiler, flags, packed, map) in [
        ("default", "clang", None, true, false),
        ("map", "clang", Some("-Wl,-Map=%"), false, true),
        ("config", "clang", Some(config_flag.as_str()), false, false),
        ("driver-option", "clang -pthread", None, false, false),
    ] {
        let dependency = if let Some(flags) = flags {
            std::fs::write(
                pc.join("link-policy.pc"),
                format!("Name: link-policy\nDescription: fixture link arguments\nVersion: 1\nLibs: {flags}\n"),
            )
            .expect("dependency flags");
            r#"dependencies: { "linux-gnu": { from: "pkg-config", packages: ["link-policy"] } },"#
        } else {
            ""
        };
        std::fs::write(
            project.join("nts.config.ts"),
            config.replace("DEPENDENCY", dependency),
        )
        .expect("product config");
        let out = project.join(name);
        let built = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("build")
                .arg(project.join("tsconfig.json"))
                .arg("--out")
                .arg(&out)
                .env("CC", compiler)
                .env("PKG_CONFIG_PATH", &pc),
        )
        .expect("building the executable control");
        assert!(built.status.success(), "{name}: {built:?}");
        let product = out.join("program/linux-gnu-x86_64");
        let artifact = product.join("program");
        assert_eq!(artifact_has_relr(&artifact), packed, "{name}");
        let ran = Command::new(&artifact)
            .output()
            .expect("starting the linked product");
        assert!(ran.status.success(), "{name}: {ran:?}");
        assert_eq!(ran.stdout, b"ready\n", "{name}");
        let has_map = std::fs::read_dir(&product)
            .expect("listing link outputs")
            .any(|entry| {
                let entry = entry.expect("link output");
                entry.file_name().to_string_lossy().ends_with("program.map")
                    && entry.metadata().expect("map metadata").len() > 0
            });
        assert_eq!(has_map, map, "{name}: output-relative link map");
    }
}

/// A bigint through an erased slot at the top level builds.
///
/// This was the witness that a standalone build whose module initialiser the
/// *backend* declined fails: `Map<string, bigint>` lowered, and the C backend
/// then declined the erase (`NTS2008`, a bigint payload in a tagged value), so
/// `module#init` went away after the HIR had been pronounced well. Bigints are
/// erased now (`NTS_TAG_BIGINT`, a boxed payload), so the same program builds,
/// and this asserts that it does.
///
/// **The decline path itself has no source witness left.** The build still
/// fails when `Emitted::refused` names `module#init`, and nothing in plain
/// TypeScript reaches an emitter decline today: the next candidate, an
/// uncounted C pointer in an erased slot, is refused by the lowering first.
/// Recorded in the compiler lane's plan to be pinned by a test that builds the
/// decline directly.
#[test]
fn a_bigint_in_an_erased_slot_at_the_top_level_builds() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture(
        "build-bigint-erased-init",
        r#"
import { defineConfig, app } from "@nts/config";
export default defineConfig({ products: { runner: app.cli({ entry: "./src/main.ts" }) } });
"#,
    );
    std::fs::write(
        project.join("src/main.ts"),
        "const m = new Map<string, bigint>();\nm.set(\"k\", 3n);\nlet seen = 0;\nconst v = m.get(\"k\");\nseen = v === undefined ? 0 : 1;\n",
    )
    .expect("writing the program");
    let run = build(&project, &[]);
    assert!(
        run.ok,
        "a bigint through an erased slot at the top level did not build:\n{}{}",
        run.stdout, run.stderr,
    );
    assert!(
        !run.stderr.contains("declined") && !run.stdout.contains("declined"),
        "the build declined top-level code:\n{}{}",
        run.stdout,
        run.stderr,
    );
}

/// `toLocaleLowerCase` and `toLocaleUpperCase` read the host's locale for an
/// empty list and for nothing else, as V8 does; ECMA-402 would read it for an
/// absent argument too. Each run names its own locale, so no answer is the
/// machine's, and the control is a host whose language has no casing rules.
#[test]
fn the_host_locale_answers_only_an_empty_list() {
    if !cfg!(target_os = "linux") || !available() || !jdk() {
        skip("Linux, node, clang and a JDK");
        return;
    }
    let project = fixture(
        "build-host-locale",
        r"
import { defineConfig, app, target } from '@nts/config';
const program = (on) => app({ kind: 'executable', entry: './src/main.ts', targets: [on] });
export default defineConfig({ products: {
  c: program(target.linux({ backend: 'c' })),
  llvm: program(target.linux({ backend: 'llvm' })),
  jvm: program(target.jvm({ release: 8 })),
} });
",
    );
    std::fs::write(
        project.join("src/main.ts"),
        r#"const none: string[] = [];
console.log("absent " + "Ii".toLocaleLowerCase() + "Ii".toLocaleUpperCase());
console.log("undefined " + "Ii".toLocaleLowerCase(undefined) + "Ii".toLocaleUpperCase(undefined));
console.log("empty " + "Ii\u0307".toLocaleLowerCase(none) + "Ii\u0307\u03ac".toLocaleUpperCase(none));
"#,
    )
    .expect("entry");
    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    let answers = |command: &mut Command, locale: &str| {
        let ran = command.env("LC_ALL", locale).output().expect("a run");
        assert!(ran.status.success(), "{locale}: {ran:?}");
        String::from_utf8(ran.stdout).expect("UTF-8")
    };
    let mut answered = BTreeSet::new();
    for language in ["tr", "lt", "el", "en"] {
        let locale = format!("{language}.UTF-8");
        let want = answers(
            Command::new("node").arg(project.join("src/main.ts")),
            &locale,
        );
        assert!(want.starts_with("absent iiII\nundefined iiII\n"), "{want}");
        for product in ["c", "llvm"] {
            let program = project.join(format!(".nts/build/{product}/linux-gnu-x86_64/{product}"));
            assert_eq!(
                answers(&mut Command::new(program), &locale),
                want,
                "{product} {locale}"
            );
        }
        // The JVM finds its locale through the C library, which knows only
        // the locales installed, so this one is named to it.
        let mut java = nts_codegen_jvm::toolchain::command("java");
        java.arg(format!("-Duser.language={language}"))
            .arg("-Dfile.encoding=UTF-8")
            .arg("-jar")
            .arg(project.join(".nts/build/jvm/java-8/jvm.jar"));
        assert_eq!(answers(&mut java, &locale), want, "jvm {locale}");
        answered.insert(want);
    }
    assert_eq!(
        answered.len(),
        4,
        "each language's rules show: {answered:?}"
    );
}

/// Refusals need an explicit experimental build, on every shipping backend.
#[test]
fn a_refused_build_needs_an_explicit_partial_request() {
    if !available() || !jdk() {
        skip("node, clang and a JDK");
        return;
    }
    for backend in ["c", "llvm", "jvm"] {
        let target = if backend == "jvm" {
            "target.jvm({ release: 8 })".to_owned()
        } else {
            format!(r#"target.linux({{ backend: "{backend}" }})"#)
        };
        let config = format!(
            r"
import {{ defineConfig, app, target }} from '@nts/config';
export default defineConfig({{ products: {{ demo: app({{ kind: 'executable', entry: './src/main.ts', targets: [{target}] }}) }} }});
"
        );
        let project = fixture(&format!("partial-{backend}"), &config);
        std::fs::write(project.join("src/main.ts"), "function bad(): string { return /a/.source; }\nconsole.log(42);\nconsole.log(bad());\n").expect("subject");
        let out = project.join(".nts/build/demo").join(if backend == "jvm" {
            "java-8"
        } else {
            "linux-gnu-x86_64"
        });
        let denied = build(&project, &[]);
        assert!(
            !denied.ok,
            "{backend} silently built a cut program: {}{}",
            denied.stdout, denied.stderr
        );
        assert!(
            denied.stderr.contains("bad") && denied.stderr.contains("--partial"),
            "{}",
            denied.stderr
        );
        assert!(
            !out.exists(),
            "{backend} wrote program artifacts before refusing"
        );
        let partial = build(&project, &["--partial"]);
        assert!(
            partial.ok,
            "{backend}: {}{}",
            partial.stdout, partial.stderr
        );
        assert!(
            partial.stdout.contains("partial build requested")
                && partial.stdout.contains("PARTIAL:"),
            "{}",
            partial.stdout
        );
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(out.join("build-manifest.json")).expect("partial manifest"),
        )
        .expect("manifest JSON");
        assert_eq!(manifest["partial"], true);
        assert!(manifest["refusals"].as_array().is_some_and(|rows| {
            rows.iter()
                .any(|r| r["message"].as_str().is_some_and(|m| m.contains("bad")))
        }));
        let run = if backend == "jvm" {
            nts_codegen_jvm::toolchain::command("java")
                .arg("-jar")
                .arg(out.join("demo.jar"))
                .output()
                .expect("partial jar")
        } else {
            Command::new(out.join("demo"))
                .output()
                .expect("partial executable")
        };
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            "42\n",
            "the cut program must still run the retained statement"
        );

        // One change makes the source complete. A prior partial manifest must
        // not survive a successful complete rebuild of the same directory.
        std::fs::write(
            project.join("src/main.ts"),
            "function bad(): string { return 'a'; }\nconsole.log(42);\nconsole.log(bad());\n",
        )
        .expect("clean control");
        let clean = build(&project, &[]);
        assert!(clean.ok, "{}{}", clean.stdout, clean.stderr);
        assert!(
            !clean.stdout.contains("partial build requested") && !clean.stdout.contains("PARTIAL:")
        );
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(out.join("build-manifest.json")).expect("clean manifest"),
        )
        .expect("manifest JSON");
        assert_eq!(manifest["partial"], false);
        assert_eq!(manifest["refusals"], serde_json::json!([]));
    }
}

#[test]
fn a_compiled_function_without_a_node_wrapper_is_a_partial_build() {
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/node/src");
    if !available() || !headers.join("node_api.h").exists() {
        skip("node, clang and Node API headers");
        return;
    }
    let project = fixture(
        "partial-node-bridge",
        r"import { defineConfig, library } from '@nts/config';
export default defineConfig({ products: { thing: library.node({ entry: './src/main.ts', apiVersion: 8 }) } });",
    );
    std::fs::write(project.join("src/main.ts"), "export function good(n: number): number { return n + 1; }\nexport function factory(): () => number { return () => 42; }\n").expect("entry");
    let invoke = |partial| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nts"));
        command
            .arg("build")
            .arg(project.join("tsconfig.json"))
            .env("NTS_NAPI_INCLUDE", &headers);
        if partial {
            command.arg("--partial");
        }
        output_of(&mut command).expect("building addon")
    };
    let denied = invoke(false);
    let error = String::from_utf8_lossy(&denied.stderr);
    assert!(!denied.status.success(), "{error}");
    assert!(
        error.contains("node-api bridge") && error.contains("factory"),
        "{error}"
    );
    assert!(
        !error.contains("NTS1001"),
        "the function itself must compile: {error}"
    );
    let out = project.join(".nts/build/thing/node-api-8-x86_64");
    assert!(!out.exists(), "wrote an addon before checking its bridge");
    let partial = invoke(true);
    assert!(
        partial.status.success(),
        "{}",
        String::from_utf8_lossy(&partial.stderr)
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("build-manifest.json")).expect("manifest"))
            .expect("manifest JSON");
    assert_eq!(manifest["partial"], true);
    assert!(
        manifest["refusals"]
            .as_array()
            .expect("refusals")
            .iter()
            .any(|r| r["stage"] == "node-api bridge")
    );
    let loaded = Command::new("node")
        .arg("-e")
        .arg(format!(
            "const a = require({:?}); console.log(a.good(2), typeof a.factory);",
            out.join("thing.node"),
        ))
        .output()
        .expect("loading partial addon");
    assert!(
        loaded.status.success(),
        "{}",
        String::from_utf8_lossy(&loaded.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&loaded.stdout), "3 undefined\n");
}

#[test]
fn a_jvm_backend_refusal_requires_partial_even_when_lowering_succeeds() {
    if !available() || !jdk() {
        skip("node, clang and a JDK");
        return;
    }
    let project = fixture(
        "partial-jvm-backend",
        r"import { defineConfig, library } from '@nts/config';
export default defineConfig({ products: { thing: library.jvm({ entry: './src/main.ts', release: 8 }) } });",
    );
    // Only the opaque brand is needed, not every ambient native interface.
    std::fs::write(project.join("src/native.d.ts"), "declare module 'c:types' { export type Opaque<Name extends string> = { readonly __c_opaque: Name }; }\n").expect("native type declaration");
    std::fs::write(project.join("src/main.ts"), "import type { Opaque } from 'c:types';\nexport function bad(p: Opaque<'opaque'>): number { return 1; }\nexport function good(n: number): number { return n + 1; }\n").expect("entry");
    let denied = build(&project, &[]);
    assert!(!denied.ok, "{}{}", denied.stdout, denied.stderr);
    assert!(
        denied.stderr.contains("jvm backend") && denied.stderr.contains("NTS4"),
        "{}",
        denied.stderr
    );
    assert!(
        !denied.stderr.contains("NTS1001"),
        "lowering must succeed: {}",
        denied.stderr
    );
    let out = project.join(".nts/build/thing/java-8");
    assert!(!out.exists());
    let partial = build(&project, &["--partial"]);
    assert!(partial.ok, "{}{}", partial.stdout, partial.stderr);
    assert!(out.join("thing.jar").exists());
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(out.join("build-manifest.json")).expect("manifest"))
            .expect("manifest JSON");
    assert_eq!(manifest["partial"], true);
    assert!(
        manifest["refusals"]
            .as_array()
            .expect("refusals")
            .iter()
            .any(|r| r["stage"] == "jvm backend")
    );
    // Only the parameter's native-pointer type changes in the clean control.
    std::fs::write(project.join("src/main.ts"), "export function bad(p: number): number { return 1; }\nexport function good(n: number): number { return n + 1; }\n").expect("control");
    let clean = build(&project, &[]);
    assert!(clean.ok, "{}{}", clean.stdout, clean.stderr);
}

/// An exported class is named as publishing nothing, and the link still narrows.
///
/// # Two absences that look alike from the symbol table
///
/// `program.h` emits `struct NtsObj_Counter` with its fields, its offsets and
/// its `_Static_assert`s -- and not one function, because `bump` takes
/// `NtsObj_Counter *` and the boundary hands out no way to obtain one. So the
/// class is in `public_api`, the artifact has nothing it can answer to, and for
/// a shared library `local: *` then hides the methods that do exist.
///
/// The version script used to be spelled `c_identifier` over `public_api`, which
/// wrote `global: Counter;` -- a name nothing answers to. `ld` accepts an
/// unmatched pattern silently by default, so the `.so` came out publishing only
/// the loose function and no message said so.
#[test]
fn a_published_class_is_named_as_crossing_no_symbol() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture("build-classless-abi", SHARED);
    std::fs::write(
        project.join("src/main.ts"),
        "export class Counter {\n  private n: number = 0;\n  bump(): number { this.n = this.n + 1; return this.n; }\n}\nexport function published(x: number): number { return x + 1; }\n",
    )
    .expect("writing the program");
    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .contains("`Counter` is exported but crosses no C symbol"),
        "the build published a class silently:\n{}",
        run.stdout,
    );
    // The control, and the half that is not about wording: `published` still
    // crosses. A version script that named nothing would also never print the
    // sentence above, and would pass a test that only looked for it.
    let artifact = project
        .join(".nts/build/acme/linux-gnu-x86_64")
        .join("libacme.so");
    let listed = std::process::Command::new("nm")
        .args(["-D", "--defined-only", "--without-symbol-versions"])
        .arg(&artifact)
        .output()
        .expect("nm");
    let symbols = String::from_utf8_lossy(&listed.stdout);
    assert!(
        symbols.lines().any(|line| line.ends_with(" published")),
        "the loose function stopped crossing too:\n{symbols}",
    );
    assert!(
        !symbols.lines().any(|line| line.ends_with(" Counter")),
        "something now answers to `Counter`; the message above needs revisiting:\n{symbols}",
    );
}

/// A Node addon loads in node and answers.
///
/// **Loading is the assertion, because linking is not.** `emit-c --napi` emitted
/// a call to `nts_napi_set_env`, defined in `runtime/node/internal/process.c` --
/// present for every node module in this tree and absent from a standalone
/// addon. The `.node` linked, the build exited zero, and `require` died with
/// `symbol lookup error`. The napi emitter carries a weak default now, so this
/// checks the outcome rather than the refusal.
///
/// `nts build` still refuses an addon with any unresolved symbol that is not
/// `napi_`, which is the general form: `--no-undefined` cannot be used here,
/// because the `napi_` family is resolved out of the host process at load.
///
/// Skipped when `node_api.h` is nowhere to be found, because then the build
/// stops for a different reason.
#[test]
fn an_addon_loads_in_node() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/node/src");
    if !headers.join("node_api.h").exists() {
        eprintln!("skipping: no node_api.h to build an addon against");
        return;
    }
    let project = fixture(
        "build-addon",
        r#"
import { defineConfig, library } from "@nts/config";
export default defineConfig({
  products: { thing: library.node({ entry: "./src/main.ts", apiVersion: 8 }) },
});
"#,
    );
    let source = project.join("src/main.ts");
    let mut entry = std::fs::read_to_string(&source).expect("addon entry");
    entry.push_str(
        r"
export function signedView(): BigInt64Array {
  return new BigInt64Array([-2n, 5n]);
}
export function unsignedView(): BigUint64Array {
  return new BigUint64Array([-2n, 5n]);
}
export function numberView(): Float64Array {
  return new Float64Array([-2, 5]);
}
",
    );
    std::fs::write(&source, entry).expect("write view exports");
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("NTS_NAPI_INCLUDE", &headers)
        .output()
        .expect("running nts build");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let artifact = project.join(".nts/build/thing/node-api-8-x86_64/thing.node");
    assert!(artifact.exists(), "no addon at {}", artifact.display());

    let loaded = Command::new("node")
        .arg("-e")
        .arg(format!(
            "const a = require({:?});\
             const views = [a.signedView(), a.unsignedView(), a.numberView()];\
             process.stdout.write([a.published(2), ...views.map(v =>\
               `${{v.constructor.name}}:${{v.join(',')}}`)].join(' '));",
            artifact.to_string_lossy(),
        ))
        .output()
        .expect("running node");
    assert!(
        loaded.status.success(),
        "the addon linked and node could not load it:\n{}",
        String::from_utf8_lossy(&loaded.stderr),
    );
    // `helper(2)` is 3 and the entry triples it. A wrong answer here would mean
    // the addon loaded and published something other than what it compiled.
    assert_eq!(
        String::from_utf8_lossy(&loaded.stdout),
        "9 BigInt64Array:-2,5 BigUint64Array:18446744073709551614,5 Float64Array:-2,5"
    );
}

/// An addon's unbounded recursion throws node a catchable `RangeError`, on the
/// main thread and on a worker's, instead of killing node with SIGSEGV. The
/// worker proves the stack limit is per thread and set from that thread's own
/// stack: a limit read from the main thread's stack would throw on the
/// worker's first check or never. `depth(8)` is the bounded control.
#[test]
fn an_addon_overflowing_the_stack_throws_a_range_error_on_every_thread() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/node/src");
    if !headers.join("node_api.h").exists() {
        eprintln!("skipping: no node_api.h to build an addon against");
        return;
    }
    let project = fixture(
        "build-addon-stack",
        r#"
import { defineConfig, library } from "@nts/config";
export default defineConfig({
  products: { thing: library.node({ entry: "./src/main.ts", apiVersion: 8 }) },
});
"#,
    );
    std::fs::write(
        project.join("src/main.ts"),
        "export function depth(n: number): number {\n  return n < 1 ? n : depth(n - 1) + 1;\n}\n",
    )
    .expect("entry");
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("NTS_NAPI_INCLUDE", &headers)
        .output()
        .expect("running nts build");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let artifact = project.join(".nts/build/thing/node-api-8-x86_64/thing.node");
    let script = project.join("run.cjs");
    std::fs::write(
        &script,
        r#"const { Worker, isMainThread, parentPort, workerData } = require("node:worker_threads");
const addon = require(isMainThread ? process.argv[2] : workerData);
const attempt = (n) => {
  try {
    return String(addon.depth(n));
  } catch (error) {
    return `${error instanceof RangeError} ${error.name}: ${error.message}`;
  }
};
const report = () => `${attempt(8)} | ${attempt(NaN)} | ${attempt(NaN)}`;
if (isMainThread) {
  console.log(`main ${report()}`);
  const worker = new Worker(__filename, { workerData: process.argv[2] });
  worker.on("message", (line) => console.log(line));
  worker.on("error", (error) => console.log(`worker error ${error}`));
} else {
  parentPort.postMessage(`worker ${report()}`);
}
"#,
    )
    .expect("driver");
    let ran = Command::new("node")
        .arg(&script)
        .arg(&artifact)
        .output()
        .expect("running node");
    assert!(
        ran.status.success(),
        "node did not survive the addon's overflow:\n{}",
        String::from_utf8_lossy(&ran.stderr),
    );
    let thrown = "true RangeError: Maximum call stack size exceeded";
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        format!("main 8 | {thrown} | {thrown}\nworker 8 | {thrown} | {thrown}\n"),
    );
}

/// An exported function's written parameter is checked where JavaScript
/// calls it: the body reads `n: c_int` as a whole number in `int`'s range, so
/// a number outside it is refused at the addon's edge with node's
/// `ERR_OUT_OF_RANGE` rather than reaching a body that trusts it -- where it
/// was converted to C's `int`, undefined for `2 ** 31`.
#[test]
fn a_written_parameter_is_checked_where_javascript_calls_it() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/node/src");
    if !headers.join("node_api.h").exists() {
        eprintln!("skipping: no node_api.h to build an addon against");
        return;
    }
    let project = fixture(
        "build-addon-written",
        r#"
import { defineConfig, library } from "@nts/config";
export default defineConfig({
  products: { thing: library.node({ entry: "./src/main.ts", apiVersion: 8 }) },
});
"#,
    );
    std::fs::write(
        project.join("src/main.ts"),
        "import type { c_int } from \"@nts/scalars\";\nexport function half(n: c_int): number { return n / 2; }\n",
    )
    .expect("entry");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root");
    std::fs::write(
        project.join("tsconfig.json"),
        format!(
            r#"{{"extends":{:?},"compilerOptions":{{"noEmit":false}},"include":["src",{:?}]}}"#,
            repo.join("tsconfig.fixtures.json").to_string_lossy(),
            repo.join("runtime/native/libc.d.ts").to_string_lossy(),
        ),
    )
    .expect("tsconfig");
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("NTS_NAPI_INCLUDE", &headers)
        .output()
        .expect("running nts build");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let artifact = project.join(".nts/build/thing/node-api-8-x86_64/thing.node");
    let script = format!(
        "const a = require({:?}); const out = [a.half(7)];\n\
         for (const v of [3.5, 2 ** 31, -0, NaN]) {{ try {{ out.push('accepted ' + a.half(v)); }} catch (e) {{ out.push(e.name + ' ' + e.code); }} }}\n\
         process.stdout.write(out.join('|'));",
        artifact.to_string_lossy(),
    );
    let ran = Command::new("node")
        .arg("-e")
        .arg(script)
        .output()
        .expect("running node");
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let refused = "RangeError ERR_OUT_OF_RANGE";
    assert_eq!(
        String::from_utf8_lossy(&ran.stdout),
        format!("3.5|{refused}|{refused}|{refused}|{refused}")
    );
}

/// A jar is packaged, runs, and lands in the package its config names.
///
/// **Two artifacts and not one.** `apps/java-desktop-brownfield` states the
/// open question: the runtime jar is either shaded in or declared as a
/// dependency, and "neither is free and the choice is not made". Both are
/// written, so the decision stays available.
///
/// **This test asserted a refusal until the refusal stopped being right.**
/// `javaPackage` had no reader and `codegen/jvm` hardcoded `nts/gen`, so a
/// config asking for anything else was stopped rather than half-honoured. The
/// emitter takes a package now, so the same config is built and the classes are
/// checked where it said they would be -- and `a_java_package_moves_the_classes_and_they_still_link`
/// carries the part this one cannot, which is a consumer compiling and running
/// against it.
#[test]
fn a_jar_is_packaged_in_the_package_its_config_names() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let jdk = nts_codegen_jvm::toolchain::command("jar")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !jdk {
        eprintln!("skipping: no `jar` on PATH");
        return;
    }
    let config = |package: &str| {
        format!(
            r#"
import {{ defineConfig, library }} from "@nts/config";
export default defineConfig({{
  products: {{ calc: library.jvm({{ entry: "./src/main.ts", release: 8, javaPackage: "{package}" }}) }},
}});
"#
        )
    };

    let project = fixture("build-jar", &config("com.acme.sdk"));
    std::fs::write(
        project.join("src/main.ts"),
        "export function add(a: number, b: number): number { return a + b; }\n",
    )
    .expect("writing the program");
    let run = build(&project, &[]);
    assert!(
        run.ok,
        "the declared package was not built:\n{}{}",
        run.stdout, run.stderr
    );
    // **The archive exists, as its own statement.** `unzip` on a missing file
    // prints nothing and every `contains` below is then false -- so "the classes
    // are not where the config said" would be the message for "there is no jar",
    // which is the pair a check must never merge.
    let named = project.join(".nts/build/calc/java-8/calc.jar");
    assert!(
        named.is_file(),
        "no jar at {}:\n{}",
        named.display(),
        run.stdout
    );
    let placed = Command::new("unzip")
        .arg("-l")
        .arg(&named)
        .output()
        .expect("unzip");
    let placed = String::from_utf8_lossy(&placed.stdout);
    assert!(
        placed.contains("com/acme/sdk/") && !placed.contains("nts/gen/"),
        "the classes are not where the config said:\n{placed}"
    );

    // The rest of this asserts the jar itself, which is easier to read against
    // the default package -- and keeps a case where nothing names one.
    std::fs::write(project.join("nts.config.ts"), config("nts.gen")).expect("rewriting the config");
    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    let jar = project.join(".nts/build/calc/java-8/calc.jar");
    let runtime = project.join(".nts/build/calc/java-8/nts-runtime.jar");
    assert!(jar.exists(), "no jar at {}", jar.display());
    assert!(
        runtime.exists(),
        "the runtime a consumer needs was not reported beside it"
    );

    // **`-Xverify:all`**, because a class file that loads is the assertion and a
    // verifier rejection is the characteristic failure of a bytecode emitter.
    let listed = nts_codegen_jvm::toolchain::command("javap")
        .arg("-cp")
        .arg(&jar)
        .arg("nts.gen.Program")
        .output()
        .expect("running javap");
    assert!(
        String::from_utf8_lossy(&listed.stdout).contains("static double add(double, double)"),
        "the jar does not declare the entry's export:\n{}",
        String::from_utf8_lossy(&listed.stdout),
    );
}

/// A kind with no packaging is refused before anything is written.
///
/// **An `aar` product built a `.jar`** when this was written. The classes were
/// right; the container was not, and Gradle cannot resolve a jar where it
/// expects an AAR. A file of the wrong format under the right name is the worst
/// of the three outcomes -- worse than no file, and worse than a refusal --
/// because a reader has no reason to doubt it. AARs are packaged now, so the
/// case here is the one whose toolchain is genuinely absent.
///
/// The refusal is before the output directory exists, so a build that stops
/// leaves nothing to mistake for a partial result.
#[test]
fn a_kind_with_no_packaging_is_refused_before_it_writes() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    // An XCFramework rather than an AAR: AARs are packaged now, and the kind
    // with no container left is the one needing a toolchain this machine does
    // not have. The test moved rather than being deleted, because "a kind with
    // no packaging stops before it writes" is the rule and not the example.
    let project = fixture(
        "build-apple",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    sdk: library.xcframework({
      targets: [target.macos({ minimumVersion: "14.0" })],
      entry: "./src/main.ts",
      moduleName: "Probe",
    }),
  },
});
"#,
    );
    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "a kind with no packaging should stop the build:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("xcodebuild"),
        "the refusal did not say what the container needs:\n{}",
        run.stderr,
    );
    assert!(
        !project.join(".nts").exists(),
        "the build wrote an output directory for a product it refused",
    );
}

/// A binding that disagrees with the headers stops the build.
///
/// **Sixteen `build.sh` in this tree compile the witness by hand**, each with
/// its own copy of `-Wall -Wextra -Werror -fsyntax-only`, and it is the step
/// that makes a generated binding a claim rather than an assertion: the witness
/// declares no symbol, includes the real headers itself, and fails to compile
/// when what `nts` believes about a struct disagrees with them. A wrong offset
/// is a silently wrong answer, not a link error.
///
/// The fixture is `tests/interop/native-uname`'s own binding, because a
/// hand-written one would be testing something `nts bind-c` does not produce.
#[test]
fn a_binding_that_disagrees_with_the_headers_stops_the_build() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    // Canonical, because the path lands inside a generated `tsconfig.json` and
    // `include` entries spelled with `..` resolved to nothing: `c:memory` and
    // `c:types` came back unfound while the same shape worked by hand.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root");
    let source = repo.join("tests/interop/native-uname");
    if !source.join("types/utsname.d.ts").exists() {
        eprintln!("skipping: the native-uname fixture is not here");
        return;
    }
    let project = scratch::StdScratchDir::in_std_target("build-witness");
    std::fs::create_dir_all(project.join("src")).expect("creating the fixture");
    std::fs::create_dir_all(project.join("types")).expect("creating types");
    for (from, to) in [
        ("src/main.ts", "src/main.ts"),
        ("types/utsname.d.ts", "types/utsname.d.ts"),
    ] {
        std::fs::copy(source.join(from), project.join(to)).expect("copying the fixture");
    }
    // Top-level use, so the binding is reachable: with `--main` a module's
    // exports are not roots, and a library-shaped program built as an executable
    // prunes every binding and needs no witness at all.
    let mut program = std::fs::read_to_string(project.join("src/main.ts")).expect("the program");
    program.push_str("\nlet observed = machineFirstByte();\nif (observed < 0) observed = 0;\n");
    std::fs::write(project.join("src/main.ts"), program).expect("writing the program");
    std::fs::write(
        project.join("tsconfig.json"),
        format!(
            r#"{{"extends":{:?},"compilerOptions":{{"noEmit":false}},"include":["src","types",{:?}]}}"#,
            repo.join("tsconfig.fixtures.json").to_string_lossy(),
            repo.join("runtime/native/libc.d.ts").to_string_lossy(),
        ),
    )
    .expect("tsconfig");
    let scope = project.join("node_modules").join("@nts");
    std::fs::create_dir_all(&scope).expect("node_modules");
    if !scope.join("config").exists() {
        std::os::unix::fs::symlink(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../config"),
            scope.join("config"),
        )
        .expect("linking @nts/config");
    }
    std::fs::write(
        project.join("nts.config.ts"),
        "import { defineConfig, app } from \"@nts/config\";\nexport default defineConfig({ products: { probe: app.cli({ entry: \"./src/main.ts\", backend: \"c\" }) } });\n",
    )
    .expect("config");

    let good = build(&project, &[]);
    assert!(
        good.ok,
        "the unmodified binding should build:\n{}{}",
        good.stdout, good.stderr
    );

    // 65 is what `<sys/utsname.h>` says. One less moves every later offset.
    let binding = project.join("types/utsname.d.ts");
    let text = std::fs::read_to_string(&binding).expect("the binding");
    std::fs::write(
        &binding,
        text.replacen("CArray<c_char, 65>", "CArray<c_char, 64>", 1),
    )
    .expect("corrupting the binding");
    let bad = build(&project, &[]);
    assert!(
        !bad.ok,
        "a binding that disagrees with the headers should stop the build"
    );
    assert!(
        bad.stderr.contains("does not match the headers"),
        "the refusal did not say what disagreed:\n{}",
        bad.stderr,
    );
}

/// A project whose own C the build must bind and compile.
///
/// `DIGEST_PRIME` is in the header rather than the `.c` on purpose: it makes the
/// header a dependency whose *value* reaches the artifact, which is what a cache
/// invalidation test needs. A header nothing depends on for its answer cannot
/// tell a reused object from a recompiled one.
fn native_fixture(name: &str) -> scratch::StdScratchDir {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root");
    let project = scratch::StdScratchDir::in_std_target(name);
    for sub in ["src", "native"] {
        std::fs::create_dir_all(project.join(sub)).expect("creating the fixture");
    }
    std::fs::write(
        project.join("native/digest.h"),
        "#ifndef PROBE_DIGEST_H\n#define PROBE_DIGEST_H\n#include <stdint.h>\n#define DIGEST_PRIME 16777619u\nuint32_t digest_step(uint32_t seed, uint32_t value);\n#endif\n",
    )
    .expect("the header");
    std::fs::write(
        project.join("native/digest.c"),
        "#include \"digest.h\"\nuint32_t digest_step(uint32_t seed, uint32_t value) { return (seed ^ value) * DIGEST_PRIME; }\n",
    )
    .expect("the body");
    std::fs::write(
        project.join("src/main.ts"),
        "import { digest_step } from \"c:digest\";\nimport type { Uint32 } from \"@nts/scalars\";\n\nexport function digestOf(value: Uint32): number {\n  return digest_step(2166136261 as Uint32, value);\n}\n",
    )
    .expect("the program");
    std::fs::write(
        project.join("tsconfig.json"),
        format!(
            r#"{{"extends":{:?},"compilerOptions":{{"noEmit":false}},"include":["src","types",{:?}]}}"#,
            repo.join("tsconfig.fixtures.json").to_string_lossy(),
            repo.join("runtime/native/libc.d.ts").to_string_lossy(),
        ),
    )
    .expect("tsconfig");
    let scope = project.join("node_modules").join("@nts");
    std::fs::create_dir_all(&scope).expect("node_modules");
    if !scope.join("config").exists() {
        std::os::unix::fs::symlink(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../config"),
            scope.join("config"),
        )
        .expect("linking @nts/config");
    }
    std::fs::write(
        project.join("nts.config.ts"),
        "import { defineConfig, library, sources, target } from \"@nts/config\";\nexport default defineConfig({\n  products: { probe: library.native({ targets: [target.linux({ backend: \"c\" })], entry: \"./src/main.ts\" }) },\n  native: [sources({ dir: \"native\", header: \"native/digest.h\" })],\n});\n",
    )
    .expect("config");
    project
}

/// A `c:` import becomes a binding, and the package's C is compiled with it.
///
/// **`native:` had no reader**, and this is the whole of what it is for. The
/// program says `import { digest_step } from "c:digest"`; the config says which
/// header declares it; `nts bind-c` needs both and neither repeats the other.
///
/// The import list is the binding's surface, because `nts bind-c` binds nothing
/// unless told what -- `--module` alone produces `declare module "c:digest" {}`
/// -- and the program has already named the function in the statement a reader
/// looks at anyway.
///
/// The assertion is the answer, not the artifact: the consumer computes the same
/// digest in C and compares, so a binding that generated and bound the wrong
/// thing fails here rather than linking quietly.
#[test]
fn a_c_import_is_bound_and_the_package_c_is_linked_in() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root");
    let project = native_fixture("build-binding");
    std::fs::write(
        project.join("src/main.ts"),
        "import { digest_step } from \"c:digest\";\nimport type { Uint32 } from \"@nts/scalars\";\n\nexport function digestOf(value: Uint32): number {\n  return digest_step(2166136261 as Uint32, value);\n}\n",
    )
    .expect("the program");
    std::fs::write(
        project.join("tsconfig.json"),
        format!(
            r#"{{"extends":{:?},"compilerOptions":{{"noEmit":false}},"include":["src","types",{:?}]}}"#,
            repo.join("tsconfig.fixtures.json").to_string_lossy(),
            repo.join("runtime/native/libc.d.ts").to_string_lossy(),
        ),
    )
    .expect("tsconfig");
    let scope = project.join("node_modules").join("@nts");
    std::fs::create_dir_all(&scope).expect("node_modules");
    if !scope.join("config").exists() {
        std::os::unix::fs::symlink(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../config"),
            scope.join("config"),
        )
        .expect("linking @nts/config");
    }
    std::fs::write(
        project.join("nts.config.ts"),
        "import { defineConfig, library, sources, target } from \"@nts/config\";\nexport default defineConfig({\n  products: { probe: library.native({ targets: [target.linux({ backend: \"c\" })], entry: \"./src/main.ts\" }) },\n  native: [sources({ dir: \"native\", header: \"native/digest.h\" })],\n});\n",
    )
    .expect("config");

    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("bound c:digest"),
        "the build did not say it generated a binding:\n{}",
        run.stdout,
    );
    assert!(
        project.join("types/c-digest.d.ts").exists(),
        "no generated binding on disk",
    );

    let consumer = project.join("use.c");
    std::fs::write(
        &consumer,
        r#"#include <stdio.h>
#include <stdint.h>
#include "program.h"
static uint32_t expected(uint32_t v) { return (2166136261u ^ v) * 16777619u; }
int main(void) { return (uint32_t)digestOf(7) == expected(7) ? 0 : 1; }
"#,
    )
    .expect("the consumer");
    let artifact = project.join(".nts/build/probe/linux-gnu-x86_64/libprobe.so");
    let binary = project.join("use");
    let compiled = Command::new("clang")
        .arg("-I")
        .arg(project.join(".nts/build/probe/linux-gnu-x86_64"))
        .arg(&consumer)
        .arg(&artifact)
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("compiling the consumer");
    assert!(
        compiled.status.success(),
        "the consumer did not link -- the package's C is probably not in the artifact: {}",
        String::from_utf8_lossy(&compiled.stderr),
    );
    let ran = Command::new(&binary)
        .output()
        .expect("running the consumer");
    assert!(
        ran.status.success(),
        "the artifact answered something other than the C does"
    );
}

/// An AAR carries its classes, its manifest fragment and its R8 rules.
///
/// **No Android SDK.** An AAR is a container the *consumer* dexes, so `d8` and
/// `aapt2` are their build's business. `jar` writes a zip, which is what an AAR
/// is -- and the thing that made this a refusal before was the container, not
/// the classes.
///
/// `manifests` and `consumerProguard` get their first readers here. The fragment
/// is *carried*, not merged: AGP has a manifest merger with a specification and
/// `runtime/jvm/web-platform/android/` already relies on it.
#[test]
fn an_aar_carries_its_manifest_and_rules() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    if !nts_codegen_jvm::toolchain::command("jar")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        eprintln!("skipping: no `jar` on PATH");
        return;
    }
    let project = fixture(
        "build-android",
        r#"
import { defineConfig, library, manifest } from "@nts/config";
export default defineConfig({
  products: {
    sdk: library.android({
      entry: "./src/main.ts", minSdk: 29, javaPackage: "nts.gen",
      consumerProguard: "./proguard-rules.pro",
    }),
  },
  manifests: [manifest({ targets: ["android-29"], path: "manifests/android.xml" })],
});
"#,
    );
    std::fs::create_dir_all(project.join("manifests")).expect("manifests dir");
    std::fs::write(
        project.join("manifests/android.xml"),
        "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n  <uses-permission android:name=\"android.permission.POST_NOTIFICATIONS\" />\n</manifest>\n",
    )
    .expect("the fragment");
    std::fs::write(
        project.join("proguard-rules.pro"),
        "-keep class nts.gen.** { *; }\n",
    )
    .expect("the rules");

    let run = build(&project, &[]);
    assert!(run.ok, "{}{}", run.stdout, run.stderr);
    let aar = project.join(".nts/build/sdk/android-29-aarch64/sdk.aar");
    assert!(aar.exists(), "no AAR at {}", aar.display());

    let listed = nts_codegen_jvm::toolchain::command("jar")
        .arg("--list")
        .arg("--file")
        .arg(&aar)
        .output()
        .expect("jar -t");
    let entries = String::from_utf8_lossy(&listed.stdout);
    for required in ["classes.jar", "AndroidManifest.xml", "proguard.txt"] {
        assert!(
            entries.contains(required),
            "the AAR has no {required}:\n{entries}"
        );
    }

    // The manifest is the package's fragment, not a generated stand-in: a
    // consumer forgetting POST_NOTIFICATIONS gets a silent no-op at run time,
    // which is the failure the fragment exists to prevent.
    let staged = project.join(".nts/build/sdk/android-29-aarch64/aar/AndroidManifest.xml");
    let carried = std::fs::read_to_string(&staged).expect("the staged manifest");
    assert!(
        carried.contains("POST_NOTIFICATIONS"),
        "the AAR carries a generated manifest instead of the declared fragment:\n{carried}",
    );
}

/// Objects are reused between builds, and not when a header they read changed.
///
/// **Measured before built.** A build of `tests/programs/library` was 1.10s, of which
/// compiling `nts_runtime.c` was 0.96s -- the emit 0.06, the config evaluation
/// 0.02, the program's own compile 0.02, the link 0.02. Caching the runtime was
/// the whole problem, and a general action cache would have been the wrong
/// shape. Cold 1.09s, unchanged 0.15s, and **0.14s after a one-line edit**.
///
/// **The header has to change the answer**, and the first version of this test
/// is why that is spelled out. It broke the *recorded* hashes while leaving the
/// files alone, so serving the stale object produced exactly the right artifact
/// and the test passed with the dependency check disabled. A cached object only
/// proves stale if a fresh compile would differ.
///
/// So `DIGEST_PRIME` lives in the header and the `.c` uses it: change the
/// constant and the artifact must answer differently. The build does not rewrite
/// a package's own header, which is what makes it usable as a dependency at all
/// -- everything in the output directory is regenerated identically every time.
#[test]
fn objects_are_reused_but_never_when_a_header_changed() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = native_fixture("build-cache");
    let artifact = project.join(".nts/build/probe/linux-gnu-x86_64/libprobe.so");

    let first = build(&project, &[]);
    assert!(first.ok, "{}{}", first.stdout, first.stderr);
    let cache = project.join(".nts/cache");
    let objects = || {
        std::fs::read_dir(&cache)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|item| item.path().extension().is_some_and(|it| it == "o"))
            .count()
    };
    assert!(
        objects() > 0,
        "nothing was cached; the default is supposed to be on"
    );

    // Reusing must not change the artifact.
    let before = std::fs::read(&artifact).expect("the artifact");
    // **And must actually reuse**, which nothing here asserted.
    //
    // The three assertions around this one are that something was *written*,
    // that the artifact is unchanged, and that a changed header invalidates --
    // correctness and invalidation, and no claim that a second build does less
    // work. A cache that recompiles everything and hands back an identical
    // object satisfies all three, and that is exactly how the snapshot cache
    // died unnoticed for six hours on the same day this was added: a build that
    // recomputes everything is a correct build.
    //
    // Asserted by mtime rather than by timing, for the same reason: a timing
    // assertion on a build this small is a flake.
    let stamps = || -> BTreeMap<PathBuf, std::time::SystemTime> {
        std::fs::read_dir(&cache)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|item| Some((item.path(), item.metadata().ok()?.modified().ok()?)))
            .collect()
    };
    let compiled = stamps();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert!(build(&project, &[]).ok, "the cached build failed");
    let rebuilt: Vec<PathBuf> = stamps()
        .into_iter()
        .filter(|(path, at)| compiled.get(path).is_none_or(|was| was != at))
        .map(|(path, _)| path)
        .collect();
    assert!(
        rebuilt.is_empty(),
        "the second build recompiled {} object(s), so nothing was reused: {rebuilt:?}",
        rebuilt.len()
    );
    assert_eq!(
        std::fs::read(&artifact).expect("the artifact"),
        before,
        "a reused build differs"
    );

    // **The direction that matters.** A header the object was compiled against
    // has changed, so the object is wrong and must not be handed back.
    let header = project.join("native/digest.h");
    let text = std::fs::read_to_string(&header).expect("the header");
    std::fs::write(&header, text.replace("16777619u", "2166136261u")).expect("editing the header");
    let after = build(&project, &[]);
    assert!(after.ok, "{}{}", after.stdout, after.stderr);
    assert_ne!(
        std::fs::read(&artifact).expect("the artifact"),
        before,
        "a changed header was served from the cache: the artifact still computes the old digest",
    );
}

/// A project with no config is told what is missing, not given a stack trace.
#[test]
fn a_project_with_no_config_says_so() {
    if !available() {
        eprintln!("skipping: needs node, clang and nm");
        return;
    }
    let project = fixture("build-no-config", SHARED);
    std::fs::remove_file(project.join("nts.config.ts")).expect("removing the config");
    let run = build(&project, &[]);
    assert!(!run.ok, "a build with nothing to build should stop");
    assert!(run.stderr.contains("nts.config.ts"), "{}", run.stderr);
}

/// The Android SDK components an APK needs, or `None` to skip.
///
/// Separate from `available()` because the two answer different questions: that
/// one gates the C lane on `clang` and `nm`, and an APK needs neither. A test
/// that skipped on a missing `clang` would be silent on a machine with a full
/// Android SDK and no C compiler, which is a plausible CI image.
fn android_sdk() -> Option<(PathBuf, PathBuf)> {
    let root = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
        .into_iter()
        .find_map(|var| std::env::var(var).ok().filter(|v| !v.is_empty()))
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var("HOME").ok()?).join("Android/Sdk")))
        .filter(|path| path.is_dir())?;
    let mut versions: Vec<PathBuf> = std::fs::read_dir(root.join("build-tools"))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    versions.sort();
    let tools = versions.into_iter().rev().find(|dir| {
        ["aapt2", "d8", "apksigner", "zipalign"]
            .iter()
            .all(|t| dir.join(t).is_file())
    })?;
    let platform = root.join("platforms/android-36/android.jar");
    platform.is_file().then_some((tools, platform))
}

const ANDROID_APP: &str = r#"
import { defineConfig, app } from "@nts/config";
export default defineConfig({
  products: {
    demo: app.android({
      entry: "./src/main.ts",
      id: "dev.nts.buildtest",
      minSdk: 29,
      compileSdk: 36,
    }),
  },
});
"#;

/// An APK that a device would install, asserted through the platform's own tools.
///
/// **Six tools run and the file existing proves none of them worked.** `aapt2`
/// writes a container whether or not a dex was ever added; `jar --update` will
/// happily produce a zip ART cannot load; and an unsigned APK is a file of the
/// right shape that no device accepts. So every assertion here is a question
/// put to the toolchain rather than to the filesystem: does `apksigner` verify
/// it, does the dex exist inside, and does the manifest say what the config
/// said. Checking `artifact.exists()` would have passed on the first draft,
/// which wrote an APK with no `classes.dex` in it at all.
#[test]
fn an_android_application_is_a_signed_installable_apk() {
    let Some((tools, _)) = android_sdk() else {
        skip("an Android SDK with build-tools and platform 36");
        return;
    };
    let project = fixture("build-apk", ANDROID_APP);
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);

    let artifact = project.join(".nts/build/demo/android-36-aarch64/demo.apk");
    assert!(
        artifact.is_file(),
        "no APK at {}:\n{}",
        artifact.display(),
        run.stdout
    );

    // The signature, which is what makes it installable rather than merely
    // well formed. `apksigner verify` exits non-zero on an unsigned APK.
    let verified = nts_codegen_jvm::toolchain::command(tools.join("apksigner"))
        .arg("verify")
        .arg(&artifact)
        .output()
        .expect("running apksigner");
    assert!(
        verified.status.success(),
        "apksigner rejected it:\n{}",
        String::from_utf8_lossy(&verified.stderr)
    );

    // The dex, because an APK without one installs and then dies at launch --
    // and every step before `d8` would have succeeded regardless.
    let listing = Command::new("unzip")
        .arg("-l")
        .arg(&artifact)
        .output()
        .expect("running unzip");
    let listing = String::from_utf8_lossy(&listing.stdout);
    assert!(
        listing.contains("classes.dex"),
        "no dex in the APK:\n{listing}"
    );

    // The manifest, read back through `aapt2` rather than as the XML we wrote:
    // the generated file is compiled to binary and a package name that failed
    // to survive that would be invisible in the source.
    let badging = Command::new(tools.join("aapt2"))
        .args(["dump", "badging"])
        .arg(&artifact)
        .output()
        .expect("running aapt2");
    let badging = String::from_utf8_lossy(&badging.stdout);
    assert!(
        badging.contains("name='dev.nts.buildtest'"),
        "wrong package name:\n{badging}"
    );
    assert!(
        badging.contains("minSdkVersion:'29'"),
        "the declared minSdk was lost:\n{badging}"
    );

    // `compileSdk` and `minSdk` are two numbers and the fixture makes them
    // differ, because a build that used one for both would agree with a test
    // that set them equal.
    assert!(
        badging.contains("compileSdkVersion='36'"),
        "wrong compileSdk:\n{badging}"
    );

    // Named in the output, so nobody ships an APK believing it is release-signed.
    assert!(
        run.stdout.contains("debug key") && run.stdout.contains("not a release key"),
        "the debug key was not disclosed:\n{}",
        run.stdout
    );
}

/// No `id`, and the refusal names the field rather than failing inside `aapt2`.
///
/// Runs without an SDK: the check is before any tool, which is the point --
/// a message from `aapt2` about a malformed manifest names neither the config
/// field that was missing nor the file to add it to.
#[test]
fn an_apk_without_an_application_id_is_refused_by_name() {
    if android_sdk().is_none() {
        skip("an Android SDK");
        return;
    }
    let project = fixture(
        "build-apk-no-id",
        r#"
import { defineConfig, app } from "@nts/config";
export default defineConfig({
  products: {
    demo: app.android({ entry: "./src/main.ts", minSdk: 29, compileSdk: 36 }),
  },
});
"#,
    );
    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "a product with no id built anyway:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("`id`") && run.stderr.contains("side by side"),
        "the refusal does not name the field:\n{}",
        run.stderr
    );
}

/// No SDK, and the message names the variable that would find one.
///
/// **Needs no SDK to run, which is why it is worth having.** The refusals a
/// person actually meets are the ones on a machine that is missing something,
/// and those are exactly the paths a test on a fully-provisioned machine never
/// reaches. `ANDROID_HOME` and `HOME` are both pointed at a directory that does
/// not exist, because the search falls back to `~/Android/Sdk` and a test that
/// only cleared the first would pass here and fail on a developer's laptop.
///
/// **And `node` is pinned before `HOME` goes.** The config is evaluated by
/// `node`, found on `PATH` unless `NTS_NODE` says otherwise -- and on a
/// machine where `node` is a version-manager shim, the shim needs `$HOME` to
/// find the real binary and exits 126 with nothing on stderr once it cannot.
/// The build then reports `evaluating nts.config.ts failed:` with an empty
/// reason, before the SDK check this test exists for is reached. Measured
/// 2026-09-22 under an asdf shim: the same command with the real binary
/// first on `PATH` gives the refusal. So the real path is asked for while
/// `HOME` is still intact, and handed to the build as `NTS_NODE`.
#[test]
fn an_apk_with_no_android_sdk_names_the_variable() {
    let node = std::env::var("NTS_NODE").unwrap_or_else(|_| "node".to_owned());
    let Some(node) = Command::new(&node)
        .args(["-p", "process.execPath"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|path| !path.is_empty())
    else {
        skip("node");
        return;
    };
    let project = fixture("build-apk-no-sdk", ANDROID_APP);
    let nowhere = project.join("no-sdk-here");
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("ANDROID_HOME", &nowhere)
        .env("ANDROID_SDK_ROOT", &nowhere)
        .env("HOME", &nowhere)
        .env("NTS_NODE", node)
        .output()
        .expect("running nts build");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success(), "it built with no SDK");
    assert!(
        stderr.contains("ANDROID_HOME"),
        "the refusal does not name the variable:\n{stderr}"
    );
}

const JVM_EXECUTABLE: &str = r#"
import { defineConfig, app, target } from "@nts/config";
export default defineConfig({
  products: {
    tool: app({
      kind: "executable",
      entry: "./src/main.ts",
      targets: [target.jvm({ release: 17 })],
    }),
  },
});
"#;

/// A desktop JVM executable is a runnable jar, and it is not an APK.
///
/// **The regression this pins.** `t.android` and `t.jvm` are the same backend
/// and different platforms, and the first version of the APK path keyed on the
/// backend -- so `target.jvm({ release: 17 })` was sent to the Android packager
/// and refused with `sdkmanager "platforms;java-17"`, naming a platform that
/// does not exist for a product that has nothing to do with Android.
///
/// **Both arms, because the interesting failure is silent.** An empty `main`
/// exits zero, so "it ran" cannot be read off the status of a program that
/// prints nothing. The positive arm's module evaluation therefore *throws*:
/// `nts: uncaught` on stderr and a non-zero status is proof the launcher
/// called it. The negative arm has nothing to evaluate and must exit
/// zero, which is what separates "it ran" from "the assertion is about the JVM
/// starting up".
#[test]
fn a_jvm_executable_is_a_runnable_jar_that_evaluates_the_module() {
    let tool = |name: &str| {
        nts_codegen_jvm::toolchain::command(name)
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !tool("javac") || !tool("java") {
        skip("a JDK");
        return;
    }

    // --- it ran --------------------------------------------------------------
    let project = fixture("build-jvm-exe", JVM_EXECUTABLE);
    std::fs::write(
        project.join("src/main.ts"),
        "function boom(n: number): number { if (n > 0) { throw new Error('evaluated'); } return n; }\n\
         const answer = boom(1);\n\
         export function unused(): number { return answer; }\n",
    )
    .expect("entry");
    std::fs::write(
        project.join("src/internal.ts"),
        "export function helper(n: number): number { return n; }\n",
    )
    .expect("sibling");
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);

    let artifact = project.join(".nts/build/tool/java-17/tool.jar");
    assert!(
        artifact.is_file(),
        "no jar at {}:\n{}",
        artifact.display(),
        run.stdout
    );

    let ran = nts_codegen_jvm::toolchain::command("java")
        .arg("-jar")
        .arg(&artifact)
        .output()
        .expect("running java");
    let stderr = String::from_utf8_lossy(&ran.stderr);
    assert!(
        stderr.contains("nts: uncaught") && stderr.contains("evaluated"),
        "module evaluation did not run:\nstatus {:?}\n{stderr}",
        ran.status.code()
    );

    // --- nothing to evaluate -------------------------------------------------
    // The no-evaluation arm must still build and exit successfully without
    // requiring a module initializer in the emitted classes.
    let quiet = fixture("build-jvm-exe-quiet", JVM_EXECUTABLE);
    std::fs::write(
        quiet.join("src/main.ts"),
        "export function twice(n: number): number { return n * 2; }\n",
    )
    .expect("entry");
    std::fs::write(
        quiet.join("src/internal.ts"),
        "export function helper(n: number): number { return n; }\n",
    )
    .expect("sibling");
    let run = build(&quiet, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let empty = quiet.join(".nts/build/tool/java-17/tool.jar");
    let ran = nts_codegen_jvm::toolchain::command("java")
        .arg("-jar")
        .arg(&empty)
        .output()
        .expect("running java");
    assert!(
        ran.status.success(),
        "a program with nothing to evaluate did not exit cleanly:\n{}",
        String::from_utf8_lossy(&ran.stderr)
    );
}

/// Running the packaged jar must drain promise jobs and timers after evaluation.
/// The control changes only whether the callbacks are scheduled or called inline.
#[test]
fn a_runnable_jar_drains_promise_jobs_and_timers() {
    if !jdk() {
        skip("a JDK");
        return;
    }
    let source = r#"
function promiseJob(): void { console.log("promise"); }
function timerJob(): void { console.log("timer"); }
console.log("module");
if (ASYNC) {
    Promise.resolve(0).then(promiseJob);
    setTimeout(timerJob, 0);
} else {
    promiseJob();
    timerJob();
}
"#;
    for (arm, asynchronous) in [("sync", "false"), ("async", "true")] {
        let project = fixture(&format!("build-jvm-loop-{arm}"), JVM_EXECUTABLE);
        let entry = project.join("src/main.ts");
        std::fs::write(&entry, source.replace("ASYNC", asynchronous)).expect("entry");

        let node = Command::new(std::env::var("NTS_NODE").unwrap_or_else(|_| "node".to_owned()))
            .arg(&entry)
            .output()
            .expect("running node");
        assert!(
            node.status.success(),
            "{}",
            String::from_utf8_lossy(&node.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&node.stdout),
            "module\npromise\ntimer\n"
        );

        let run = build(&project, &[]);
        assert!(
            run.ok,
            "the {arm} build failed:\n{}{}",
            run.stdout, run.stderr
        );
        assert!(
            run.stderr.is_empty(),
            "the {arm} build refused code:\n{}",
            run.stderr
        );
        let ran = nts_codegen_jvm::toolchain::command("java")
            .arg("-Xverify:all")
            .arg("-jar")
            .arg(project.join(".nts/build/tool/java-17/tool.jar"))
            .output()
            .expect("running the jar");
        assert!(
            ran.status.success(),
            "the {arm} jar failed:\n{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&node.stdout),
            "the {arm} jar did not run every callback"
        );
    }
}

/// Archive bytes are independent of paths and ZIP's two-second clock ticks.
#[test]
fn jvm_archives_have_reproducible_entry_dates() {
    if !jdk() {
        skip("a JDK");
        return;
    }
    let config = r#"
import { defineConfig, library, app, target } from "@nts/config";
export default defineConfig({
  products: {
    sdk: library.jvm({ entry: "./src/main.ts", release: 8 }),
    tool: app({ kind: "executable", entry: "./src/main.ts", targets: [target.jvm({ release: 17 })] })
  }
});
"#;
    let projects = [
        fixture("deterministic-jvm-left", config),
        fixture("deterministic-jvm-longer/right", config),
    ];
    for (index, project) in projects.iter().enumerate() {
        if index > 0 {
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
        let zone = if index == 0 {
            "UTC"
        } else {
            "Pacific/Kiritimati"
        };
        let run = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("build")
                .arg(project.join("tsconfig.json"))
                .env("TZ", zone),
        )
        .expect("building jars in different time zones");
        assert!(
            run.status.success(),
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
    }
    for artifact in ["sdk/java-8/sdk.jar", "tool/java-17/tool.jar"] {
        let bytes = projects.each_ref().map(|project| {
            std::fs::read(project.join(".nts/build").join(artifact)).expect("built jar")
        });
        assert!(!bytes[0].is_empty(), "empty {artifact}");
        assert!(
            bytes[0] == bytes[1],
            "{artifact} depends on its path, build time or time zone"
        );
    }
}

/// Java a package contributes is compiled into the artifact, not left beside it.
///
/// **The assertion is the archive, because the build directory lies.** `javac`
/// writes `com/example/Helper.class` into the output directory whether or not
/// anything packages it, and `package_jvm` archives `nts` by name -- so the
/// first version compiled the Java, printed that it had, and shipped a jar
/// without it. Everything on disk looked right.
#[test]
fn java_a_package_contributes_is_compiled_into_the_jar() {
    let javac = nts_codegen_jvm::toolchain::command("javac")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !javac {
        skip("javac");
        return;
    }
    let project = fixture(
        "build-java-root",
        r#"
import { defineConfig, library, sources } from "@nts/config";
export default defineConfig({
  products: {
    api: library.jvm({ entry: "./src/main.ts", javaPackage: "nts.gen", release: 8 }),
  },
  native: [sources({ dir: "java" })],
});
"#,
    );
    let pkg = project.join("java/com/example");
    std::fs::create_dir_all(&pkg).expect("java dir");
    std::fs::write(
        pkg.join("Helper.java"),
        "package com.example;\npublic final class Helper { public static int two() { return 2; } }\n",
    )
    .expect("java source");

    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("compiled 1 Java package"),
        "not reported:\n{}",
        run.stdout
    );

    let artifact = project.join(".nts/build/api/java-8/api.jar");
    assert!(
        artifact.is_file(),
        "no jar at {}:\n{}",
        artifact.display(),
        run.stdout
    );
    let listing = Command::new("unzip")
        .arg("-l")
        .arg(&artifact)
        .output()
        .expect("unzip");
    let listing = String::from_utf8_lossy(&listing.stdout);
    assert!(
        listing.contains("com/example/Helper.class"),
        "the contributed Java is not in the jar:\n{listing}"
    );
    // And the emitted classes are still there, because naming two roots is
    // where one of them gets dropped.
    assert!(
        listing.contains("nts/gen/"),
        "the emitted classes went missing:\n{listing}"
    );
}

/// A root declared for a JVM target that holds no Java is refused by name.
///
/// `native_sources` collects `.c` and would report nothing here, so without
/// this the root is declared, contributes nothing, and the build says so
/// nowhere -- the same silence twice.
#[test]
fn a_jvm_native_root_with_no_java_is_refused() {
    let project = fixture(
        "build-java-empty-root",
        r#"
import { defineConfig, library, sources } from "@nts/config";
export default defineConfig({
  products: {
    api: library.jvm({ entry: "./src/main.ts", javaPackage: "nts.gen", release: 8 }),
  },
  native: [sources({ dir: "java" })],
});
"#,
    );
    let pkg = project.join("java");
    std::fs::create_dir_all(&pkg).expect("java dir");
    std::fs::write(pkg.join("Helper.kt"), "class Helper\n").expect("kotlin source");

    let run = build(&project, &[]);
    assert!(!run.ok, "a root with no Java built anyway:\n{}", run.stdout);
    assert!(
        run.stderr.contains("holds") && run.stderr.contains("`.java`"),
        "the refusal does not name what is wrong:\n{}",
        run.stderr
    );
}

/// An APK refuses to generate a manifest that would drop a package's fragment.
///
/// **The case is the silent one, so the test has to build the silence.** A
/// package contributing `<uses-permission>` and an app declaring no manifest of
/// its own produces, without this, a signed installable APK missing the
/// permission -- which installs, launches, and crashes at the call. That is why
/// the refusal is scoped to an app with *no* fragment: one that declares its own
/// owns its manifest, and the second arm here proves the refusal does not fire
/// then.
#[test]
fn an_apk_refuses_to_silently_drop_a_package_fragment() {
    if android_sdk().is_none() {
        skip("an Android SDK");
        return;
    }
    let project = fixture("build-apk-fragment", ANDROID_APP);
    // A package beside the app, with a config of its own. `config_roots` is
    // every config above a file in the program, so importing one file from it
    // is what puts it in scope -- the same mechanism `tests/workspace` uses.
    let pkg = project.join("pkg");
    std::fs::create_dir_all(pkg.join("manifests")).expect("package dir");
    std::fs::write(
        pkg.join("lib.ts"),
        "export function two(): number { return 2; }\n",
    )
    .expect("package source");
    std::fs::write(
        pkg.join("manifests/android.xml"),
        "<manifest xmlns:android=\"http://schemas.android.com/apk/res/android\">\n\
         \x20 <uses-permission android:name=\"android.permission.CAMERA\" />\n\
         </manifest>\n",
    )
    .expect("fragment");
    std::fs::write(
        pkg.join("nts.config.ts"),
        "import { defineConfig, manifest } from \"@nts/config\";\n\
         export default defineConfig({\n\
         \x20 targets: [\"android-29\"],\n\
         \x20 manifests: [manifest({ targets: [\"android-29\"], path: \"manifests/android.xml\" })],\n\
         });\n",
    )
    .expect("package config");
    std::fs::write(
        project.join("src/main.ts"),
        "import { two } from '../pkg/lib.js';\nexport function main(): number { return two(); }\n",
    )
    .expect("entry");

    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "the fragment was silently dropped:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("manifest") && run.stderr.contains("android.xml"),
        "the refusal does not name the fragment:\n{}",
        run.stderr
    );

    // --- and it does not fire once the app owns its manifest -----------------
    std::fs::create_dir_all(project.join("manifests")).expect("app manifests");
    std::fs::write(
        project.join("manifests/android.xml"),
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <manifest xmlns:android=\"http://schemas.android.com/apk/res/android\"\n\
         \x20         package=\"dev.nts.buildtest\">\n\
         \x20 <uses-sdk android:minSdkVersion=\"29\" />\n\
         \x20 <uses-permission android:name=\"android.permission.CAMERA\" />\n\
         \x20 <application android:label=\"demo\" />\n\
         </manifest>\n",
    )
    .expect("app manifest");
    let config = std::fs::read_to_string(project.join("nts.config.ts")).expect("config");
    std::fs::write(
        project.join("nts.config.ts"),
        config
            .replace(
                "import { defineConfig, app } from \"@nts/config\";",
                "import { defineConfig, app, manifest } from \"@nts/config\";",
            )
            .replace(
                "});",
                "  manifests: [manifest({ targets: [\"android-29\"], path: \"manifests/android.xml\" })],\n});",
            ),
    )
    .expect("config with manifest");

    let run = build(&project, &[]);
    assert!(
        run.ok,
        "an app that owns its manifest was refused:\n{}{}",
        run.stdout, run.stderr
    );
    // The permission is the app's, read back through the platform rather than
    // off the file we wrote.
    let (tools, _) = android_sdk().expect("checked above");
    let artifact = project.join(".nts/build/demo/android-36-aarch64/demo.apk");
    let badging = Command::new(tools.join("aapt2"))
        .args(["dump", "badging"])
        .arg(&artifact)
        .output()
        .expect("running aapt2");
    let badging = String::from_utf8_lossy(&badging.stdout);
    assert!(
        badging.contains("android.permission.CAMERA"),
        "the app's own manifest did not reach the APK:\n{badging}"
    );
}

/// `c:types` and `@nts/scalars` are the compiler's, and the refusal says where
/// to get them.
///
/// **The message it replaced was true and unusable.** Trying to bind the brand
/// module from a package's header failed with ``no complete definition of
/// `Uint32` in these headers`` -- a correct sentence about a symbol the reader
/// never asked for, in a module their package was never supposed to declare.
/// `tests/workspace/apps/node-brownfield` sat behind it, and the thing to do
/// was add one path to a tsconfig. The scalar library is the same mistake, and
/// was TypeScript's bare `Cannot find module` until it said so too.
#[test]
fn the_scalar_brand_module_is_not_bound_from_a_header() {
    for (name, module, entry) in [
        (
            "build-c-scalars",
            "@nts/scalars",
            "import type { c_int } from '@nts/scalars';\n\
             export function one(n: c_int): number { return n as unknown as number; }\n",
        ),
        (
            "build-c-types",
            "c:types",
            "import type { Ptr } from 'c:types';\n\
             export function one(p: Ptr<number>): number { return p === null ? 0 : 1; }\n",
        ),
    ] {
        let project = fixture(
            name,
            r#"
import { defineConfig, library, sources, target } from "@nts/config";
export default defineConfig({
  products: {
    lib: library.native({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
  },
  native: [sources({ dir: "native", header: "native/thing.h" })],
});
"#,
        );
        std::fs::create_dir_all(project.join("native")).expect("native dir");
        std::fs::write(project.join("native/thing.h"), "int thing(int n);\n").expect("header");
        // Imports the module and does not put `libc.d.ts` in the program,
        // which is the whole of the mistake being reported.
        std::fs::write(project.join("src/main.ts"), entry).expect("entry");

        let run = build(&project, &[]);
        assert!(
            !run.ok,
            "{module}: it bound the module anyway:\n{}",
            run.stdout
        );
        assert!(
            run.stderr.contains("libc.d.ts") && run.stderr.contains(&format!("imports `{module}`")),
            "{module}: the refusal does not name the module and the file to add:\n{}",
            run.stderr
        );
        // And not the old message, which named a symbol nobody wrote.
        assert!(
            !run.stderr.contains("no complete definition"),
            "{module}: it still reports the header question:\n{}",
            run.stderr
        );
    }
}

/// A product's targets reach the strict check. C's `long` is 64 bits on Linux
/// and 32 on Windows, so a program built for both may store into one only what
/// fits in 32 bits -- and the Linux build says so, because each target's build
/// checks the same program. The control differs in the target list alone: for
/// Linux by itself the same store (2^40, a literal, so nothing but the width
/// decides) fits, and the build goes on.
#[test]
fn a_store_must_fit_every_target_of_the_product() {
    let libc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/native/libc.d.ts");
    let libc = libc.canonicalize().expect("runtime/native/libc.d.ts");
    for (name, targets, fits) in [
        (
            "build-long-both",
            r#"[target.linux({ backend: "c" }), target.windows()]"#,
            false,
        ),
        (
            "build-long-linux",
            r#"[target.linux({ backend: "c" })]"#,
            true,
        ),
    ] {
        let project = fixture(
            name,
            &format!(
                r#"
import {{ defineConfig, library, target }} from "@nts/config";
export default defineConfig({{
  products: {{
    lib: library.native({{ targets: {targets}, entry: "./src/main.ts" }}),
  }},
}});
"#
            ),
        );
        std::fs::write(
            project.join("tsconfig.json"),
            format!(
                r#"{{"compilerOptions":{{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"noEmit":false}},"include":["src/**/*"],"files":[{:?}]}}"#,
                libc.display().to_string()
            ),
        )
        .expect("tsconfig");
        std::fs::write(
            project.join("src/main.ts"),
            "import type { c_long } from '@nts/scalars';\n\
             function keep(n: c_long): bigint { return n; }\n\
             export function wide(): bigint { return keep(1099511627776n); }\n",
        )
        .expect("entry");

        let run = build(&project, &["--os", "linux"]);
        let refused = run.stderr.contains("NTS5001");
        assert_eq!(
            refused,
            !fits,
            "{name}: NTS5001 {} expected:\n{}",
            if fits { "not" } else { "" },
            run.stderr
        );
        if fits {
            assert!(run.ok, "{name}: the build failed:\n{}", run.stderr);
        } else {
            assert!(!run.ok, "{name}: it built anyway:\n{}", run.stdout);
        }
    }
}

const WINDOWS_LIB: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    sdk: library.native({ targets: [target.windows()], entry: "./src/main.ts" }),
  },
});
"#;

/// A Windows target cross-compiles to a Windows artifact, not a host one.
///
/// **The bug this pins produced `libsdk.so` -- an ELF shared object under a
/// Linux name -- for a Windows product.** `link_c` never read `target.os` and
/// `artifact_name` hardcoded `.so`, and neither was visible while
/// `target.windows()` defaulted to the llvm backend and refused before reaching
/// the linker. Fixing the default exposed it, which is the ordinary way a bug
/// kept alive by an unrelated refusal comes out.
///
/// `file` is the assertion, because every intermediate step succeeds on the
/// wrong platform: the C compiles, the objects link, and the artifact exists.
#[test]
fn a_windows_target_produces_a_windows_dll() {
    let zig = Command::new("zig")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success());
    // On a Windows host this is not a cross build and the toolchain question is
    // a different one; the assertions below are about the cross path.
    if !zig || cfg!(target_os = "windows") {
        skip("zig, on a non-Windows host");
        return;
    }
    let project = fixture("build-win-cross", WINDOWS_LIB);
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);

    let dll = project.join(".nts/build/sdk/windows-x86_64/sdk.dll");
    assert!(
        dll.is_file(),
        "no DLL at {}:\n{}",
        dll.display(),
        run.stdout
    );
    assert!(
        !project
            .join(".nts/build/sdk/windows-x86_64/libsdk.so")
            .exists(),
        "a host-shaped artifact was written beside it"
    );

    let kind = Command::new("file")
        .arg("-b")
        .arg(&dll)
        .output()
        .expect("running file");
    let kind = String::from_utf8_lossy(&kind.stdout);
    assert!(
        kind.contains("PE32+") && kind.contains("DLL"),
        "not a Windows DLL -- `file` says: {kind}"
    );

    // The import library, which is the half a Windows consumer links against.
    // Unnamed, the linker calls it after the first object -- `program.c.lib`,
    // beside `sdk.dll`, under a name nobody could guess.
    let implib = project.join(".nts/build/sdk/windows-x86_64/sdk.lib");
    assert!(
        implib.is_file(),
        "no import library at {}",
        implib.display()
    );
    assert!(
        !project
            .join(".nts/build/sdk/windows-x86_64/program.c.lib")
            .exists(),
        "the import library is still named after an object"
    );
}

/// A Windows DLL publishes exactly the entry's surface, as a `.so` does
/// (`a_shared_library_publishes_its_entry_and_nothing_else`).
///
/// **The export table is the assertion, not the link.** A COFF link accepts
/// `--version-script`, ignores it, and exits 0. Built that way, `sdk.dll`
/// exported `helper`, `notPublished`, every runtime internal, and the mingw
/// CRT's `_CRT_INIT`, `atexit` and `__mingw_module_is_dll`. Only reading the
/// artifact shows that, because a check on the link cannot tell an honoured
/// export list from an ignored one.
#[test]
fn a_windows_dll_publishes_its_entry_and_nothing_else() {
    let tools = ["zig", "llvm-objdump"]
        .iter()
        .all(|tool| Command::new(tool).arg("--version").output().is_ok());
    if !tools || cfg!(target_os = "windows") {
        skip("zig and llvm-objdump, on a non-Windows host");
        return;
    }
    let project = fixture("build-win-exports", WINDOWS_LIB);
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);

    let dll = project.join(".nts/build/sdk/windows-x86_64/sdk.dll");
    let listed = Command::new("llvm-objdump")
        .arg("-p")
        .arg(&dll)
        .output()
        .expect("llvm-objdump");
    let text = String::from_utf8_lossy(&listed.stdout);
    // The rows under the `Ordinal  RVA  Name` header are `<ordinal> <rva>
    // <name>`. Matched as the whole header: `Ordinal base: 1` comes first.
    let exports: Vec<&str> = text
        .lines()
        .skip_while(|line| {
            line.split_whitespace().collect::<Vec<_>>() != ["Ordinal", "RVA", "Name"]
        })
        .skip(1)
        .map_while(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            (fields.len() == 3).then(|| fields[2])
        })
        .collect();
    assert!(
        exports.contains(&"published"),
        "the entry's export is missing: {exports:?}"
    );
    assert!(
        !exports
            .iter()
            .any(|name| ["helper", "notPublished", "_CRT_INIT", "atexit"].contains(name)),
        "a name the entry does not export crossed the ABI: {exports:?}",
    );
    assert!(
        exports.len() < 5,
        "the runtime's internals are public: {exports:?}"
    );
}

/// An iOS device is refused by name, and not with the macOS reason: its
/// binary has to be signed. The simulator (`arch: "x86_64"`) builds.
///
/// **This test used to be about macOS**, refused because "Apple needs its SDK".
/// That reason was wrong -- the runtime's own `_POSIX_C_SOURCE` hid a Darwin
/// typedef -- and macOS builds now (`a_macos_target_produces_a_mach_o_dylib`).
/// The refusal it guarded still exists for iOS, so the guarantee is kept on the
/// target that still needs it rather than deleted with the one that stopped.
#[test]
fn cross_compiling_to_ios_is_refused_by_name() {
    if cfg!(target_os = "macos") {
        skip("on a non-Apple host");
        return;
    }
    let project = fixture(
        "build-ios-cross",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    phone: library.native({
      targets: [target.ios({ minimumVersion: "17.0" })],
      entry: "./src/main.ts",
    }),
  },
});
"#,
    );
    let run = build(&project, &[]);
    assert!(!run.ok, "it produced something for iOS:\n{}", run.stdout);
    // An iOS device -- the default arch -- needs a signed binary, which is what
    // is missing; the simulator (`arch: "x86_64"`) builds, in `ios-hello`.
    assert!(
        run.stderr.contains("iOS device")
            && run.stderr.contains("signed")
            && run.stderr.contains("ios-17"),
        "the refusal names neither the target nor what is missing:\n{}",
        run.stderr
    );
}

const MACOS_DYLIB: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    mac: library.native({
      targets: [target.macos({ minimumVersion: "13.0", arch: "aarch64" })],
      entry: "./src/main.ts",
    }),
  },
});
"#;

/// `nts build` for macOS, run with `NTS_APPLE_ROOT` pointing at `root`.
fn build_for_apple(project: &Path, root: &Path) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("NTS_APPLE_ROOT", root)
        .env_remove("NTS_APPLE_SDK")
        .env_remove("CC")
        .output()
        .expect("running nts build");
    Run {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// macOS from Linux: a Mach-O dylib whose symbol table is the export surface.
///
/// **Every assertion is on the artifact**, because each step before it can
/// succeed on the wrong platform: `file` for the format, the exported symbols
/// for the `-exported_symbols_list` branch (GNU ld's version script is not read
/// by ld64, so `notPublished` leaking out is the failure it would show), and
/// the install name for `@rpath` rather than the build directory.
///
/// The sysroot is `tooling/apple/zig-sdk.sh`'s, found through
/// `NTS_APPLE_ROOT`; the arm below it runs the same build with an empty root.
#[test]
fn a_macos_target_produces_a_mach_o_dylib() {
    let tool = |name: &str, arg: &str| {
        nts_codegen_jvm::toolchain::command(name)
            .arg(arg)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    let root = std::env::var_os("NTS_APPLE_ROOT")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache/nts/apple")))
        .unwrap_or_default();
    if !available()
        || cfg!(target_os = "macos")
        || !root.join("zig-sdk/usr/include").is_dir()
        || !tool("ld64.lld", "--version")
        || !tool("llvm-nm", "--version")
    {
        skip("a non-Apple host with ld64.lld, llvm-nm and tooling/apple/zig-sdk.sh run");
        return;
    }
    let project = fixture("build-macos-dylib", MACOS_DYLIB);
    let run = build_for_apple(&project, &root);
    assert!(
        run.ok,
        "the macOS build failed:\n{}{}",
        run.stdout, run.stderr
    );

    let dylib = project.join(".nts/build/mac/macos-13-aarch64/libmac.dylib");
    assert!(
        dylib.is_file(),
        "no dylib at {}:\n{}",
        dylib.display(),
        run.stdout
    );
    let kind = Command::new("file")
        .arg("-b")
        .arg(&dylib)
        .output()
        .expect("running file");
    let kind = String::from_utf8_lossy(&kind.stdout);
    assert!(
        kind.contains("Mach-O")
            && kind.contains("arm64")
            && kind.contains("dynamically linked shared library"),
        "not an arm64 Mach-O dylib -- `file` says: {kind}"
    );

    let symbols = Command::new("llvm-nm")
        .args(["-gU"])
        .arg(&dylib)
        .output()
        .expect("llvm-nm");
    let symbols = String::from_utf8_lossy(&symbols.stdout);
    assert!(
        symbols.contains(" _published"),
        "the export is missing:\n{symbols}"
    );
    assert!(
        !symbols.contains("notPublished") && !symbols.contains("nts_string_from_utf8"),
        "symbols outside the export surface leaked:\n{symbols}"
    );

    let install = Command::new("llvm-otool")
        .arg("-D")
        .arg(&dylib)
        .output()
        .expect("llvm-otool");
    let install = String::from_utf8_lossy(&install.stdout);
    assert!(
        install.contains("@rpath/libmac.dylib"),
        "the install name is not relocatable:\n{install}"
    );
}

/// Without a sysroot, the macOS build says which script makes one.
#[test]
fn a_macos_target_without_a_sysroot_names_the_script() {
    if !available() || cfg!(target_os = "macos") {
        skip("a non-Apple host with clang");
        return;
    }
    let project = fixture("build-macos-no-sysroot", MACOS_DYLIB);
    let empty = scratch::StdScratchDir::in_std_target("no-apple-root");
    std::fs::create_dir_all(&empty).expect("creating an empty root");
    let run = build_for_apple(&project, &empty);
    assert!(
        !run.ok,
        "it built for macOS with no sysroot:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("tooling/apple/zig-sdk.sh") && run.stderr.contains("macos-13"),
        "the refusal names neither the target nor the fix:\n{}",
        run.stderr
    );
}

/// A macOS application with no `id` is refused before anything is written:
/// its bundle identifier is not something to invent. The bundle itself runs
/// on the Mac, in `tests/interop/macos-window`'s application arm.
#[test]
fn a_macos_application_without_an_id_is_refused_before_writing() {
    if !available() || cfg!(target_os = "macos") {
        skip("a non-Apple host with clang");
        return;
    }
    let project = fixture(
        "build-macos-app-no-id",
        r#"
import { app, defineConfig } from "@nts/config";
export default defineConfig({
  products: { viewer: app.macos({ entry: "./src/main.ts", minimumVersion: "13.0" }) },
});
"#,
    );
    let empty = scratch::StdScratchDir::in_std_target("no-apple-root-app");
    std::fs::create_dir_all(&empty).expect("creating an empty root");
    let run = build_for_apple(&project, &empty);
    assert!(
        !run.ok,
        "a macOS application built with no identifier:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("CFBundleIdentifier") && run.stderr.contains("com.example.viewer"),
        "the refusal names neither the key nor the fix:\n{}",
        run.stderr
    );
    assert!(
        !project.join(".nts").exists(),
        "it wrote an output directory for a product it refused"
    );
}

/// Naming the config means naming the project it describes.
///
/// **Three spellings of one request, and one of them did something else.** A
/// directory already resolved to the `tsconfig.json` in it; naming the config
/// file -- the one a person has open -- made the *config* the program, and
/// `tests/programs/library` failed with four `TS5097`s about `@nts/config`'s
/// `package.json`. The sources were fine and the other two spellings built it.
///
/// All three are asserted together, because the bug is a disagreement between
/// them rather than a property of any one.
#[test]
fn a_project_can_be_named_by_directory_config_or_tsconfig() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture("build-naming", SHARED);
    let artifact = project.join(".nts/build/acme/linux-gnu-x86_64/libacme.so");
    for spelling in [
        project.to_path_buf(),
        project.join("tsconfig.json"),
        project.join("nts.config.ts"),
    ] {
        drop(std::fs::remove_file(&artifact));
        let output = Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("build")
            .arg(&spelling)
            .output()
            .expect("running nts build");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "`{}` failed:\n{stdout}{stderr}",
            spelling.display()
        );
        assert!(
            artifact.is_file(),
            "`{}` built no artifact:\n{stdout}",
            spelling.display()
        );
    }
}

/// A `CMake` project that includes the hook and links what it defines.
fn a_cmake_consumer(project: &Path, hook: &Path) -> PathBuf {
    let consumer = project.join("consumer");
    std::fs::create_dir_all(&consumer).expect("consumer dir");
    std::fs::write(
        consumer.join("CMakeLists.txt"),
        format!(
            "cmake_minimum_required(VERSION 3.20)\n\
             project(consumer C)\n\
             include({})\n\
             add_executable(consumer main.c)\n\
             target_link_libraries(consumer PRIVATE nts::acme)\n",
            hook.display()
        ),
    )
    .expect("CMakeLists");
    std::fs::write(consumer.join("main.c"), "int main(void){return 0;}\n").expect("main.c");

    let nts = env!("CARGO_BIN_EXE_nts");
    let configured = Command::new("cmake")
        .args(["-S", ".", "-B", "build"])
        .arg(format!("-DNTS_EXECUTABLE={nts}"))
        .current_dir(&consumer)
        .output()
        .expect("running cmake");
    assert!(
        configured.status.success(),
        "cmake could not configure:\n{}",
        String::from_utf8_lossy(&configured.stderr)
    );
    consumer
}

/// The `CMake` hook configures, builds through us, and re-runs only on a change.
///
/// **Running it is the assertion, and the first version proves why.** That one
/// wrote the paths as this build saw them -- relative -- and `CMake` resolves a
/// relative path against its own build directory. It *configured* cleanly and
/// failed at build with `No rule to make target`, which is exactly what an
/// adapter that was generated and never executed looks like.
///
/// The incremental half is the reason the adapter exists at all: a host that is
/// not told what the step consumes and produces re-runs it on every build.
#[test]
fn the_cmake_hook_builds_a_consumer_and_declares_its_inputs() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let cmake = Command::new("cmake")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !cmake {
        skip("cmake");
        return;
    }
    let project = fixture(
        "build-cmake-hook",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.native({ targets: [target.linux()], entry: "./src/main.ts" }),
  },
  integrate: ["cmake"],
});
"#,
    );
    // **Invoked with a relative path, on purpose.** `CARGO_TARGET_TMPDIR` is
    // absolute, so building the usual way makes `absolute()` a no-op and the
    // relative-path bug cannot reproduce -- the first version of this test
    // passed with that call removed, which is the definition of not checking.
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .args(["build", "tsconfig.json", "--out", ".nts/build"])
        .current_dir(&project)
        .output()
        .expect("running nts build");
    let run = Run {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    };
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let hook = project.join(".nts/build/nts.cmake");
    assert!(
        hook.is_file(),
        "no hook at {}:\n{}",
        hook.display(),
        run.stdout
    );
    assert!(
        run.stdout.contains("hook:"),
        "the hook was not reported:\n{}",
        run.stdout
    );

    // Every path in it must be absolute, because `CMake` reads it from its own
    // build directory. This is the assertion the relative version passed.
    let text = std::fs::read_to_string(&hook).expect("reading the hook");
    for line in text
        .lines()
        .filter(|l| l.contains("DEPENDS ") || l.contains("OUTPUT "))
    {
        let path = line.split_whitespace().last().unwrap_or("");
        assert!(path.starts_with('/'), "a relative path in the hook: {line}");
    }

    let consumer = a_cmake_consumer(&project, &hook);

    // Delete the artifact so the custom command has to run.
    drop(std::fs::remove_file(
        project.join(".nts/build/acme/linux-gnu-x86_64/libacme.so"),
    ));
    let built = Command::new("cmake")
        .args(["--build", "build"])
        .current_dir(&consumer)
        .output()
        .expect("running cmake --build");
    assert!(
        built.status.success(),
        "cmake could not build through the hook:\n{}{}",
        String::from_utf8_lossy(&built.stdout),
        String::from_utf8_lossy(&built.stderr)
    );
    assert!(
        consumer.join("build/consumer").is_file(),
        "no consumer executable"
    );

    // **The inputs and outputs, both directions.** "Nothing changed, nothing
    // re-runs" is also what a rule with *no* inputs does -- dropping `DEPENDS`
    // entirely passes that assertion -- so the arm that discriminates is the
    // other one: touch the entry and the hook must run.
    let rebuild = |what: &str| -> String {
        let out = Command::new("cmake")
            .args(["--build", "build"])
            .current_dir(&consumer)
            .output()
            .unwrap_or_else(|e| panic!("running cmake --build {what}: {e}"));
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let quiet = rebuild("with nothing changed");
    assert!(
        !quiet.contains("nts: building"),
        "the hook re-ran with nothing changed:\n{quiet}"
    );

    // `cmake` compares mtimes at second granularity, so a touch in the same
    // second as the build reads as unchanged.
    let entry = project.join("src/main.ts");
    let source = std::fs::read_to_string(&entry).expect("reading the entry");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(&entry, source).expect("touching the entry");
    let after = rebuild("after touching the entry");
    assert!(
        after.contains("nts: building"),
        "the entry changed and the hook did not re-run, so its `DEPENDS` names \
         nothing that matters:\n{after}"
    );
}

/// A hook nobody here can run is refused rather than written.
#[test]
fn an_integration_with_no_adapter_is_refused_by_name() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture(
        "build-hook-refusal",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.native({ targets: [target.linux()], entry: "./src/main.ts" }),
  },
  integrate: ["gradle"],
});
"#,
    );
    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "it emitted an adapter it cannot run:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("gradle") && run.stderr.contains("not written"),
        "the refusal does not name the hook:\n{}",
        run.stderr
    );
}

/// The npm hook is a script that runs, and builds for the machine running it.
///
/// **`prepare` runs on the installing machine**, which is why the generated
/// script resolves the platform at run time rather than baking in whichever one
/// generated it. That is also the one place node's vocabulary is translated:
/// `darwin` and `win32` are npm's spellings and `macos` and `windows` are the
/// config's, and the boundary where the first arrives is where it converts.
#[test]
fn the_npm_hook_runs_and_builds_for_the_host() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture(
        "build-npm-hook",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.native({ targets: [target.linux()], entry: "./src/main.ts" }),
  },
  integrate: ["npm"],
});
"#,
    );
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let hook = project.join(".nts/build/nts-prepare.mjs");
    assert!(
        hook.is_file(),
        "no hook at {}:\n{}",
        hook.display(),
        run.stdout
    );

    let text = std::fs::read_to_string(&hook).expect("reading the hook");
    assert!(
        text.contains("process.platform") && text.contains("\"--os\""),
        "the hook does not resolve the installing machine:\n{text}"
    );
    // npm's names translated here and nowhere else.
    assert!(
        text.contains("darwin") && text.contains("macos"),
        "no vocabulary bridge:\n{text}"
    );

    // Delete the artifact and let the script rebuild it, which is the whole
    // claim: this file is an adapter that runs, not a file that looks like one.
    let artifact = project.join(".nts/build/acme/linux-gnu-x86_64/libacme.so");
    drop(std::fs::remove_file(&artifact));
    let node = std::env::var("NTS_NODE").unwrap_or_else(|_| "node".to_owned());
    let ran = Command::new(node)
        .arg(&hook)
        .env("NTS_BIN", env!("CARGO_BIN_EXE_nts"))
        .output()
        .expect("running the hook");
    assert!(
        ran.status.success(),
        "the hook failed:\n{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
    assert!(
        artifact.is_file(),
        "the hook ran and built nothing at {}",
        artifact.display()
    );
}

#[test]
fn the_harness_exposes_repository_files_and_directories() {
    let apps = crate::repo_input::directory("tests/workspace/apps");
    assert!(
        std::fs::read_dir(apps.as_path())
            .expect("open the declared workspace apps")
            .next()
            .is_some()
    );

    let config = crate::repo_input::file("tsconfig.fixtures.json");
    assert!(std::fs::read_to_string(config).is_ok());
}

/// The workspace fixture builds, which nothing in the tree checked.
///
/// **`tests/workspace` is the config language's only multi-package fixture
/// and it had no observer.** The gate's `config` step typechecks its nineteen
/// configs and builds none of them, which is how `tests/programs/library` carried a
/// broken `nts build` invocation for an unknown length of time -- and how the
/// APK path, cross-compilation and the `integrate` hooks would rot next, since
/// every one of them is exercised only here.
///
/// One app per lane, and each is skipped only for a *toolchain* it needs, never
/// for a refusal: a refusal is the thing under test everywhere else in this
/// file, and skipping one here would hide exactly what the others assert.
#[test]
fn the_workspace_fixture_still_builds() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !repo.join("tests/workspace/apps").is_dir() {
        skip("tests/workspace to be present");
        return;
    }
    let workspace = private_workspace(&repo);
    let apps = workspace.join("tests/workspace/apps");
    let out = scratch::StdScratchDir::in_std_target("workspace-build");

    let build_app = |app: &str, extra: &[&str], env: &[(&str, String)]| -> Run {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nts"));
        command
            .arg("build")
            .arg(apps.join(app))
            .arg("--out")
            .arg(out.join(app))
            .args(extra);
        for (key, value) in env {
            command.env(key, value);
        }
        let output = command.output().expect("running nts build");
        Run {
            ok: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    };

    // This config/packaging example deliberately leaves the platform-specific
    // scheduler unresolved (notifications/src/index.ts). Build its cut program
    // explicitly, and pin the omitted surface instead of hiding future cuts.
    let run = build_app("linux-brownfield", &["--partial"], &[]);
    assert!(run.ok, "linux-brownfield:\n{}{}", run.stdout, run.stderr);
    assert!(
        out.join("linux-brownfield/nts.cmake").is_file(),
        "no CMake hook for the app that declares one:\n{}",
        run.stdout
    );

    assert!(run.stdout.contains("PARTIAL:"), "{}", run.stdout);
    assert_only_notify_is_missing(&out.join("linux-brownfield"));

    // **`windows-brownfield` refuses, and refuses before writing.** It declares
    // `integrate: ["msbuild"]`, whose adapter is not written -- and the check
    // for that runs before the emitter, so a project that cannot be finished
    // does not leave half of itself on disk. The cross-compilation this app
    // would otherwise cover is asserted by `a_windows_target_produces_a_windows_dll`
    // against a fixture, which does not carry an unrelated hook.
    let run = build_app("windows-brownfield", &[], &[]);
    assert!(!run.ok, "the msbuild hook was not refused:\n{}", run.stdout);
    assert!(
        run.stderr.contains("msbuild") && run.stderr.contains("not written"),
        "the refusal does not name the hook:\n{}",
        run.stderr
    );
    assert!(
        !out.join("windows-brownfield").exists(),
        "it emitted before refusing, which is the half-build this check exists to stop"
    );

    // The addon lane and the npm hook. `--os` because the product declares four
    // machines and a Linux box can build one of them.
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/node/src");
    if headers.join("node_api.h").exists() {
        let env = [("NTS_NAPI_INCLUDE".to_owned(), headers.display().to_string())];
        let env: Vec<(&str, String)> = env.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let run = build_app("node-brownfield", &["--os", "linux"], &env);
        assert!(run.ok, "node-brownfield:\n{}{}", run.stdout, run.stderr);
        assert!(
            out.join("node-brownfield/nts-prepare.mjs").is_file(),
            "no npm hook for the app that declares one:\n{}",
            run.stdout
        );
        // **That `--os` filtered, rather than that the build survived.** The
        // product declares four machines and this box can build one, so a
        // `--os` that did nothing would fail on the Apple cross-compile -- and
        // the assertion above would catch it *incidentally*, for as long as
        // Apple stays unbuildable here. Counting the targets asks the question
        // directly.
        let built: Vec<String> = std::fs::read_dir(out.join("node-brownfield/addon"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            built.len(),
            1,
            "`--os linux` built {} target(s) of a four-machine product: {built:?}",
            built.len()
        );
    }
}

/// A private copy of `tests/workspace`, laid out at the repository-relative
/// paths its configs name, so the builds write nothing into the checked tree.
///
/// **`nts build` writes into the project it builds**: the dependency lock at
/// its workspace root, `tsconfig.nts.json` beside the config, and the object
/// cache in `.nts/cache`. Built in place, the workspace root was the
/// repository's own (its `pnpm-workspace.yaml`), and a fresh tree grew
/// `.nts/deps.lock` at its root while a concurrent gate step read the root's
/// membership (#1108). The copy carries its own `pnpm-workspace.yaml`, which
/// stops that walk inside the scratch, which itself lives under the tree's
/// `target/`. The generated outputs and `node_modules` are not copied: they
/// are the tree's leftovers, not the fixture. `@nts/config` stays a link to the
/// tree's package, which the builds only read.
fn private_workspace(repo: &Path) -> scratch::StdScratchDir {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).expect("creating the private workspace");
        for entry in std::fs::read_dir(from).expect("reading tests/workspace") {
            let entry = entry.expect("a workspace entry");
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if matches!(name.as_ref(), "node_modules" | ".nts" | "tsconfig.nts.json")
                || name.ends_with(".tsbuildinfo")
            {
                continue;
            }
            let kind = entry.file_type().expect("a workspace entry's type");
            assert!(
                !kind.is_symlink(),
                "tests/workspace holds a link: {}",
                entry.path().display()
            );
            if kind.is_dir() {
                copy(&entry.path(), &to.join(&*name));
            } else {
                std::fs::copy(entry.path(), to.join(&*name)).expect("copying the workspace");
            }
        }
    }
    let root = scratch::StdScratchDir::in_std_target("workspace-tree");
    copy(&repo.join("tests/workspace"), &root.join("tests/workspace"));
    std::fs::create_dir_all(root.join("runtime/native")).expect("creating runtime/native");
    for declarations in ["libc.d.ts", "scalars.d.ts"] {
        std::fs::copy(
            repo.join("runtime/native").join(declarations),
            root.join("runtime/native").join(declarations),
        )
        .expect("copying the C declarations");
    }
    std::fs::write(
        root.join("pnpm-workspace.yaml"),
        "packages:\n  - tests/workspace\n",
    )
    .expect("the private workspace's marker");
    let scope = root.join("tests/workspace/node_modules/@nts");
    std::fs::create_dir_all(&scope).expect("creating node_modules/@nts");
    std::os::unix::fs::symlink(
        repo.join("tooling/config")
            .canonicalize()
            .expect("tooling/config"),
        scope.join("config"),
    )
    .expect("linking @nts/config");
    root
}

/// The workspace scheduler is deliberately a declaration-only placeholder.
fn assert_only_notify_is_missing(out: &Path) {
    let header = std::fs::read_to_string(out.join("sdkStatic/linux-gnu-x86_64/program.h"))
        .expect("static SDK header");
    assert!(header.contains("C symbol: acme_remember."), "{header}");
    for product in ["sdk", "sdkStatic"] {
        let path = out
            .join(product)
            .join("linux-gnu-x86_64/build-manifest.json");
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).expect("manifest")).expect("manifest JSON");
        assert_eq!(manifest["partial"], true);
        let rows = manifest["refusals"].as_array().expect("refusals");
        assert_eq!(rows.len(), 2, "{product}: unexpected omission: {rows:?}");
        assert!(rows.iter().all(|r| r["stage"] == "lowering"));
        let named = rows
            .iter()
            .find(|r| r["code"] == "")
            .expect("named refused body");
        let reason = named["message"]
            .as_str()
            .expect("body reason")
            .strip_prefix("`notify`: ")
            .expect("only notify may be absent");
        let diagnostic = rows
            .iter()
            .find(|r| r["code"] == "NTS1001")
            .expect("refusal diagnostic");
        assert_eq!(diagnostic["message"], reason);
    }
}

/// `javaPackage` moves the classes, and a Java consumer can call them.
///
/// **`nts.gen` was hardcoded in the emitter and `package_jvm` refused any
/// config that asked otherwise** -- which is the honest thing to do while the
/// emitter cannot, and `docs/records/notebooks/jvm-interop.md` listed it under packaging gaps
/// because "`nts.gen` is wrong for a shipped library".
///
/// The assertion is a consumer that compiles and runs, because every weaker one
/// passed while this was broken. Half-done, the jar held
/// `com/acme/sdk/Counter.class` beside `nts/gen/Program.class` -- the layouts
/// had moved and the class every free function lives on had not -- and then a
/// jar with the right paths still threw `NoClassDefFoundError: nts/gen/Program`
/// from a stale `invokestatic`. Listing the archive says nothing about the
/// names inside the bytecode.
#[test]
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn a_java_package_moves_the_classes_and_they_still_link() {
    let tool = |n: &str| {
        nts_codegen_jvm::toolchain::command(n)
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !tool("javac") || !tool("java") {
        skip("a JDK");
        return;
    }
    let project = fixture(
        "build-java-package",
        r#"
import { defineConfig, library } from "@nts/config";
export default defineConfig({
  products: {
    sdk: library.jvm({ entry: "./src/main.ts", javaPackage: "com.acme.sdk", release: 8 }),
  },
});
"#,
    );
    // A class with a method and a free function that calls it, so both the
    // layout classes and the program class are exercised.
    std::fs::write(
        project.join("src/main.ts"),
        "export function twice(n: number): number { return n * 2; }\n\
         export class Counter {\n\
         \x20 private n: number = 0;\n\
         \x20 bump(): number { this.n = this.n + 1; return this.n; }\n\
         }\n\
         export function drive(c: Counter): number { return c.bump(); }\n",
    )
    .expect("entry");
    std::fs::write(
        project.join("src/internal.ts"),
        "export function helper(n: number): number { return n; }\n",
    )
    .expect("sibling");

    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);

    let jar = project.join(".nts/build/sdk/java-8/sdk.jar");
    let runtime = project.join(".nts/build/sdk/java-8/nts-runtime.jar");
    assert!(
        jar.is_file(),
        "no jar at {}:\n{}",
        jar.display(),
        run.stdout
    );
    assert!(
        runtime.is_file(),
        "no runtime jar beside it:\n{}",
        run.stdout
    );
    let listing = Command::new("unzip")
        .arg("-l")
        .arg(&jar)
        .output()
        .expect("unzip");
    let listing = String::from_utf8_lossy(&listing.stdout);
    assert!(
        listing.contains("com/acme/sdk/Program.class"),
        "no program class:\n{listing}"
    );
    assert!(
        listing.contains("com/acme/sdk/Counter.class"),
        "no layout class:\n{listing}"
    );
    assert!(
        !listing.contains("nts/gen/"),
        "classes left in the default package:\n{listing}"
    );

    // The consumer, which is what says the *bytecode* agrees with the paths.
    let consumer = project.join("Use.java");
    std::fs::write(
        &consumer,
        "public final class Use {\n\
         \x20 public static void main(String[] a) {\n\
         \x20   com.acme.sdk.Counter c = new com.acme.sdk.Counter();\n\
         \x20   System.out.println(com.acme.sdk.Program.twice(21) + \" \" + com.acme.sdk.Program.drive(c));\n\
         \x20 }\n\
         }\n",
    )
    .expect("consumer");
    let classes = project.join("use");
    let compiled = nts_codegen_jvm::toolchain::command("javac")
        .arg("-cp")
        .arg(format!("{}:{}", jar.display(), runtime.display()))
        .arg("-d")
        .arg(&classes)
        .arg(&consumer)
        .output()
        .expect("running javac");
    assert!(
        compiled.status.success(),
        "a consumer could not compile against it:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let ran = nts_codegen_jvm::toolchain::command("java")
        .arg("-Xverify:all")
        .arg("-cp")
        .arg(format!(
            "{}:{}:{}",
            classes.display(),
            jar.display(),
            runtime.display()
        ))
        .arg("Use")
        .output()
        .expect("running java");
    let printed = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success() && printed.trim() == "42.0 1.0",
        "the consumer did not run: {:?}\n{}{}",
        printed.trim(),
        printed,
        String::from_utf8_lossy(&ran.stderr)
    );
}

/// A package whose claim does not cover the target refuses at configuration time.
///
/// **`tooling/config`'s doc promised this and nothing did it.**
/// `Config.targets` is "a claim rather than a preference … A consumer whose
/// target is outside this set should fail at *configuration* time, naming the
/// package and the target, rather than at link time with a missing symbol." It
/// was read in one place, to decide which bindings a package generates for
/// itself.
///
/// **No fixture violates a claim, which is why this is a test and not an
/// example.** `tests/workspace` is careful: `apps/linux` says "deliberately
/// not biometrics" and `apps/macos` says "no biometrics -- `biometrics`
/// declares", so every app respects every claim and the check would never have
/// fired there. A constraint nothing violates is a constraint nothing tests.
///
/// Both arms, because a refusal that fires on everything is not a check: the
/// second package claims the target and must not be named.
#[test]
fn a_package_claim_that_excludes_the_target_is_refused() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture(
        "build-claim",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.native({ targets: [target.linux()], entry: "./src/main.ts" }),
  },
});
"#,
    );
    // Two packages: one that claims Android only, one that claims Linux too.
    for (dir, claims) in [
        ("mobile", r#""android-29""#),
        ("portable", r#""android-29", "linux-gnu""#),
    ] {
        let pkg = project.join(dir);
        std::fs::create_dir_all(&pkg).expect("package dir");
        std::fs::write(
            pkg.join("lib.ts"),
            format!("export function {dir}(): number {{ return 1; }}\n"),
        )
        .expect("package source");
        std::fs::write(
            pkg.join("nts.config.ts"),
            format!("import {{ defineConfig }} from \"@nts/config\";\nexport default defineConfig({{ targets: [{claims}] }});\n"),
        )
        .expect("package config");
    }
    std::fs::write(
        project.join("src/main.ts"),
        "import { mobile } from '../mobile/lib.js';\n\
         import { portable } from '../portable/lib.js';\n\
         export function published(): number { return mobile() + portable(); }\n",
    )
    .expect("entry");

    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "a claim that excludes the target did not stop it:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("mobile") && run.stderr.contains("android-29"),
        "the refusal names neither the package nor its claim:\n{}",
        run.stderr
    );
    // The one that does claim Linux must not be named, or the refusal is
    // firing on "has a claim" rather than on "the claim excludes this".
    assert!(
        !run.stderr.contains("portable"),
        "a package that claims this target was named too:\n{}",
        run.stderr
    );

    // --- and with the claim widened, it builds -------------------------------
    std::fs::write(
        project.join("mobile/nts.config.ts"),
        "import { defineConfig } from \"@nts/config\";\nexport default defineConfig({ targets: [\"android-29\", \"linux-gnu\"] });\n",
    )
    .expect("widened claim");
    let run = build(&project, &[]);
    assert!(
        run.ok,
        "widening the claim did not let it build:\n{}{}",
        run.stdout, run.stderr
    );
}

/// `Config.tsconfig` names the program, and a named file still wins over it.
///
/// **The field parsed and did nothing.** Its own documentation calls it "the
/// program's source of truth … optional, defaulting to `./tsconfig.json` beside
/// this file … named only when it differs" -- and a config naming
/// `./program.json` was ignored, the build failing on a `tsconfig.json` its
/// author had deliberately not written.
///
/// Three arms, because the rule is a precedence and one arm cannot show one.
/// The third is the interesting one: naming a file explicitly is the caller
/// being specific and has to beat the config, or a project can never be built
/// against anything but what its config says.
#[test]
fn the_config_names_the_program_unless_a_file_is_named() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture(
        "build-tsconfig-field",
        r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  tsconfig: "./program.json",
  products: {
    acme: library.native({ targets: [target.linux()], entry: "./src/main.ts" }),
  },
});
"#,
    );
    // The program the config names, and a *different* one beside it. Neither is
    // `tsconfig.json`: the default must not be what makes this pass.
    let options = r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"noEmit":false}"#;
    std::fs::write(
        project.join("program.json"),
        format!("{options},\"include\":[\"src/**/*\"]}}"),
    )
    .expect("program.json");
    std::fs::write(
        project.join("other.json"),
        format!("{options},\"files\":[\"src/only.ts\"]}}"),
    )
    .expect("other.json");
    std::fs::write(
        project.join("src/only.ts"),
        "export function onlyOne(): number { return 1; }\n",
    )
    .expect("only.ts");
    drop(std::fs::remove_file(project.join("tsconfig.json")));

    let artifact = project.join(".nts/build/acme/linux-gnu-x86_64/libacme.so");

    // `build()` appends `tsconfig.json` to what it is given, so the arms that
    // name a file go straight to the binary.
    let named = |path: &Path| -> Run {
        let out = Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("build")
            .arg(path)
            .output()
            .expect("running nts build");
        Run {
            ok: out.status.success(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    };

    // 1. the config file names the project it describes
    drop(std::fs::remove_file(&artifact));
    let run = named(&project.join("nts.config.ts"));
    assert!(
        run.ok,
        "naming the config ignored its `tsconfig`:\n{}{}",
        run.stdout, run.stderr
    );
    assert!(artifact.is_file(), "no artifact:\n{}", run.stdout);

    // 2. so does the directory
    drop(std::fs::remove_file(&artifact));
    let run = named(&project);
    assert!(
        run.ok,
        "the directory ignored the config's `tsconfig`:\n{}{}",
        run.stdout, run.stderr
    );
    assert!(artifact.is_file(), "no artifact:\n{}", run.stdout);

    // 3. **a named file wins.** `other.json` holds only `src/only.ts`, so the
    // product's entry is not in that program and the build says exactly that --
    // which is the proof the field did *not* override what was asked for.
    let run = named(&project.join("other.json"));
    assert!(
        !run.ok,
        "the config's `tsconfig` overrode a file the caller named:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("./src/main.ts") && run.stderr.contains("no source in this program"),
        "the mismatch is not what was reported:\n{}",
        run.stderr
    );
}

const ZLIB_DEPENDENCY: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.native({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
  },
  dependencies: {
    "linux-gnu": { from: "pkg-config", packages: ["zlib"] },
  },
});
"#;

/// An owned package claim selects bundled source and notices, never system libz.
/// The same project without that claim must select neither.
#[test]
fn a_pkg_config_dependency_reaches_the_link_and_its_absence_does_not() {
    if !available() {
        skip("node, clang");
        return;
    }
    let selected = |artifact: &Path| {
        let shown = Command::new("readelf")
            .arg("-d")
            .arg(artifact)
            .output()
            .expect("readelf");
        assert!(!String::from_utf8_lossy(&shown.stdout).contains("libz.so"));
        artifact
            .parent()
            .expect("artifact directory")
            .join("notices/node-deps/zlib/LICENSE")
            .is_file()
    };

    let project = fixture("build-pkgconfig", ZLIB_DEPENDENCY);
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let artifact = project.join(".nts/build/acme/linux-gnu-x86_64/libacme.so");
    assert!(artifact.is_file(), "no library at {}", artifact.display());
    assert!(
        selected(&artifact),
        "the claim did not reach the link:\n{}",
        run.stdout
    );

    // --- the same program, without the claim ---------------------------------
    let bare = fixture("build-pkgconfig-bare", SHARED);
    let run = build(&bare, &[]);
    assert!(
        run.ok,
        "the control build failed:\n{}{}",
        run.stdout, run.stderr
    );
    let artifact = bare.join(".nts/build/acme/linux-gnu-x86_64/libacme.so");
    assert!(
        !selected(&artifact),
        "the control selects zlib too, so the assertion above is not about the claim"
    );
}

/// A project whose program calls zlib's `zlibCompileFlags` through a binding
/// module of its own, `c:zlib`, tagged `@ntsPackage {package}` -- or with no
/// such tag where `package` is `None`.
fn binding_fixture(name: &str, config: &str, package: Option<&str>) -> scratch::StdScratchDir {
    let project = fixture(name, config);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository");
    std::fs::write(
        project.join("tsconfig.json"),
        format!(
            r#"{{"extends":"{}","include":["src/**/*","{}"]}}"#,
            repo.join("tsconfig.fixtures.json").display(),
            repo.join("runtime/native/libc.d.ts").display()
        ),
    )
    .expect("tsconfig");
    let tag = package.map_or_else(String::new, |package| format!(" * @ntsPackage {package}\n"));
    std::fs::write(
        project.join("src/zlib.d.ts"),
        format!(
            "/**\n * @ntsHeader zlib.h\n{tag} */\ndeclare module \"c:zlib\" {{\n  \
             import type {{ c_ulong }} from \"@nts/scalars\";\n  \
             export function zlibCompileFlags(): c_ulong;\n}}\n"
        ),
    )
    .expect("binding");
    std::fs::write(
        project.join("src/main.ts"),
        "import { zlibCompileFlags } from \"c:zlib\";\n\
         export function zlibFlags(): number {\n  return Number(zlibCompileFlags());\n}\n",
    )
    .expect("entry");
    std::fs::remove_file(project.join("src/internal.ts")).expect("sibling");
    project
}

/// A binding module's `@ntsPackage` reaches the link as a `dependencies`
/// claim of the package does, and the project need not repeat it.
///
/// **Four arms, each one difference from the first.** The tag with no claim
/// links bundled zlib; the same module without the tag leaves `zlibCompileFlags`
/// undefined, which the link refuses, so the tag is what brought it; a tag
/// naming a package nobody has fails before linking, naming the tag and its
/// module; and the package both tagged and claimed is asked once and linked
/// once.
#[test]
fn a_binding_modules_package_reaches_the_link() {
    if !available() {
        skip("node, clang");
        return;
    }
    let needed = |project: &Path| {
        let output = project.join(".nts/build/acme/linux-gnu-x86_64");
        let shown = Command::new("readelf")
            .arg("-d")
            .arg(output.join("libacme.so"))
            .output()
            .expect("readelf");
        assert!(!String::from_utf8_lossy(&shown.stdout).contains("libz.so"));
        let metadata: serde_json::Value = serde_json::from_slice(
            &std::fs::read(output.join("node-deps.json")).expect("bundled dependency metadata"),
        )
        .expect("dependency JSON");
        metadata["libraries"]
            .as_array()
            .expect("archive closure")
            .iter()
            .filter(|name| name.as_str() == Some("libzlib.a"))
            .count()
    };

    let tagged = binding_fixture("build-binding-package", SHARED, Some("zlib"));
    let run = build(&tagged, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    assert_eq!(
        needed(&tagged),
        1,
        "the tag did not reach the link:\n{}",
        run.stdout
    );

    // Without the tag nothing brings zlib, and the library's link refuses the
    // symbol it leaves undefined.
    let untagged = binding_fixture("build-binding-package-untagged", SHARED, None);
    let run = build(&untagged, &[]);
    let said = format!("{}{}", run.stdout, run.stderr);
    assert!(
        !run.ok && said.contains("undefined reference to `zlibCompileFlags'"),
        "the untagged control linked, so the assertion above is not about the tag:\n{said}"
    );

    let missing = binding_fixture(
        "build-binding-package-missing",
        SHARED,
        Some("a-library-nobody-has"),
    );
    let run = build(&missing, &[]);
    assert!(
        !run.ok,
        "a tag naming a missing package built anyway:\n{}",
        run.stdout
    );
    assert!(
        run.stderr
            .contains("`c:zlib`'s `@ntsPackage a-library-nobody-has`"),
        "the refusal does not name the tag and its module:\n{}",
        run.stderr
    );

    let both = binding_fixture(
        "build-binding-package-claimed",
        ZLIB_DEPENDENCY,
        Some("zlib"),
    );
    let run = build(&both, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    assert_eq!(
        needed(&both),
        1,
        "zlib, tagged and claimed, is not linked once"
    );
}

const MISSING_PACKAGE: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.native({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
  },
  dependencies: {
    "linux-gnu": { from: "pkg-config", packages: ["a-library-nobody-has"] },
  },
});
"#;

/// An unsatisfiable package claim is one message naming the package and the fix.
///
/// The alternative is a link failure about a symbol, in a file the reader did
/// not write -- which is the same argument `refuse_unclaimed_target` makes about
/// a target, one level down.
#[test]
fn an_unresolvable_package_refuses_by_name_before_the_build_starts() {
    if !available() {
        skip("node, clang");
        return;
    }
    let project = fixture("build-pkgconfig-missing", MISSING_PACKAGE);
    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "an unsatisfiable claim built anyway:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("a-library-nobody-has"),
        "the refusal does not name the package:\n{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("PKG_CONFIG_PATH"),
        "the refusal does not say how to fix it:\n{}",
        run.stderr
    );
    // **Before anything is built**, because a configuration error reported
    // after `building ...` says a build started that never could.
    assert!(
        !run.stdout.contains("building `acme`"),
        "it announced a build it then refused:\n{}",
        run.stdout
    );
}

const UNREADABLE_DEPENDENCY: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    acme: library.native({ targets: [target.linux({ backend: "c" })], entry: "./src/main.ts" }),
  },
  dependencies: {
    "linux-gnu": { from: "vcpkg", lockfile: "./deps/vcpkg.json" },
  },
});
"#;

/// A resolver this build cannot read refuses, rather than resolving to nothing.
///
/// **The failure mode this closes is silent.** An unread resolver that
/// contributed an empty list would produce an artifact missing everything the
/// claim promised, and say `1 artifact(s)` about it.
#[test]
fn a_resolver_this_build_cannot_read_refuses_and_names_it() {
    if !available() {
        skip("node, clang");
        return;
    }
    let project = fixture("build-unreadable-resolver", UNREADABLE_DEPENDENCY);
    let run = build(&project, &[]);
    assert!(!run.ok, "an unread resolver built anyway:\n{}", run.stdout);
    assert!(
        run.stderr.contains("vcpkg"),
        "does not name the resolver:\n{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("./deps/vcpkg.json"),
        "does not name the file it would read:\n{}",
        run.stderr
    );
}

const JVM_WITH_DEPENDENCY: &str = r#"
import { defineConfig, app, target } from "@nts/config";
export default defineConfig({
  products: {
    tool: app({
      kind: "executable",
      entry: "./src/main.ts",
      targets: [target.jvm({ release: 17 })],
    }),
  },
  dependencies: {
    "java-8": { from: "maven", lockfile: "./deps/maven.tsv" },
  },
});
"#;

/// Build a real jar to depend on, and pin it at `digest`.
///
/// **A real jar rather than a written-out fixture**, because everything
/// interesting here is about bytes: the digest is computed over them, and the
/// packaging step unpacks them. A stand-in file would exercise the lookup and
/// nothing after it.
fn vendored_jar(project: &Path, digest: &str) -> bool {
    let lib = project.join("lib/com/example");
    std::fs::create_dir_all(&lib).expect("the library source directory");
    std::fs::create_dir_all(project.join("deps")).expect("the deps directory");
    std::fs::create_dir_all(project.join("lib/META-INF")).expect("dependency metadata");
    std::fs::write(lib.join("locale.dat"), b"pinned locale resource\n").expect("dependency data");
    std::fs::write(
        project.join("lib/META-INF/LICENSE.txt"),
        b"dependency redistribution notice\n",
    )
    .expect("dependency license");
    std::fs::write(
        lib.join("Greeter.java"),
        "package com.example;\npublic final class Greeter {\n  \
         public static String greet(String who) { return \"hello, \" + who; }\n}\n",
    )
    .expect("the library source");
    let compiled = nts_codegen_jvm::toolchain::command("javac")
        .args(["--release", "8", "-nowarn"])
        .arg(lib.join("Greeter.java"))
        .status()
        .is_ok_and(|status| status.success());
    if !compiled {
        return false;
    }
    let packaged = nts_codegen_jvm::toolchain::command("jar")
        .arg("--create")
        .arg("--file")
        .arg(project.join("deps/greeter-1.0.0.jar"))
        .arg("-C")
        .arg(project.join("lib"))
        .arg(".")
        .status()
        .is_ok_and(|status| status.success());
    if !packaged {
        return false;
    }
    let bytes = std::fs::read(project.join("deps/greeter-1.0.0.jar")).expect("the built jar");
    let pinned = if digest == "real" {
        nts_build::dependencies::digest(&bytes)
    } else {
        digest.to_owned()
    };
    std::fs::write(
        project.join("deps/maven.tsv"),
        format!(
            "# Maven's resolved output, pinned.\n\
             com.example\tgreeter\t1.0.0\t{pinned}\tApache-2.0\truntime\thttps://repo1.maven.org/maven2\n"
        ),
    )
    .expect("the lockfile");
    true
}

fn jdk() -> bool {
    let tool = |name: &str, arg: &str| {
        nts_codegen_jvm::toolchain::command(name)
            .arg(arg)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    tool("javac", "-version") && tool("jar", "--version")
}

/// A pinned jar ends up inside the executable, and its absence leaves it out.
///
/// **The artifact's contents are the assertion, not the build's exit status.**
/// A build that resolved the jar, verified it, and then forgot to package it
/// exits zero and produces something that dies at the first call into it -- so
/// the test reads the archive.
#[test]
fn a_pinned_jar_ships_inside_the_executable() {
    if !jdk() {
        skip("a JDK");
        return;
    }
    let project = fixture("build-jar-dependency", JVM_WITH_DEPENDENCY);
    if !vendored_jar(&project, "real") {
        skip("a JDK that can build the jar to depend on");
        return;
    }
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);

    let artifact = project.join(".nts/build/tool/java-17/tool.jar");
    assert!(
        artifact.is_file(),
        "no jar at {}:\n{}",
        artifact.display(),
        run.stdout
    );
    let listed = nts_codegen_jvm::toolchain::command("jar")
        .arg("--list")
        .arg("--file")
        .arg(&artifact)
        .output()
        .expect("jar --list");
    let inside = String::from_utf8_lossy(&listed.stdout);
    assert!(
        inside.contains("com/example/Greeter.class"),
        "the pinned jar was resolved and not packaged:\n{inside}"
    );
    assert!(
        inside.contains("com/example/locale.dat"),
        "dependency data was lost:\n{inside}"
    );
    assert!(
        inside.contains("META-INF/LICENSE.txt"),
        "dependency notice was lost:\n{inside}"
    );

    // --- the same program with no claim --------------------------------------
    let bare = fixture("build-jar-none", JVM_EXECUTABLE);
    let run = build(&bare, &[]);
    assert!(
        run.ok,
        "the control build failed:\n{}{}",
        run.stdout, run.stderr
    );
    let listed = nts_codegen_jvm::toolchain::command("jar")
        .arg("--list")
        .arg("--file")
        .arg(bare.join(".nts/build/tool/java-17/tool.jar"))
        .output()
        .expect("jar --list");
    assert!(
        !String::from_utf8_lossy(&listed.stdout).contains("com/example/Greeter.class"),
        "the control carries it too, so the assertion above is not about the claim"
    );
}

/// The bytes on this machine are not the bytes that were reviewed.
///
/// A pin whose digest is not checked is a version list, and the whole argument
/// for reading a resolver's output rather than re-running it is that the
/// artifact which ships is the artifact that was reviewed.
#[test]
fn a_jar_that_does_not_hash_to_its_pin_is_refused() {
    if !jdk() {
        skip("a JDK");
        return;
    }
    let project = fixture("build-jar-wrong-digest", JVM_WITH_DEPENDENCY);
    let wrong = "0".repeat(64);
    if !vendored_jar(&project, &wrong) {
        skip("a JDK that can build the jar to depend on");
        return;
    }
    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "a substituted artifact built anyway:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("does not hash to the digest"),
        "the refusal is not about the digest:\n{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("not a stale lockfile to refresh"),
        "the refusal does not say not to update the pin:\n{}",
        run.stderr
    );
}

/// `nts build`, in the project directory, with no argument at all.
///
/// **The invocation every other test in this file avoids.** They pass an
/// absolute path, because `CARGO_TARGET_TMPDIR` is absolute -- and that blind
/// spot hid a real defect: `package_runnable_jar` runs `jar --extract` with its
/// working directory changed, so a relative output path resolved against the
/// wrong directory and the build died with `tool.jar (No such file or
/// directory)`. It is the same blind spot `absolute()` was written for, found
/// the same way, one path later.
#[test]
fn a_runnable_jar_builds_from_the_project_directory_with_no_argument() {
    if !jdk() {
        skip("a JDK");
        return;
    }
    let project = fixture("build-jar-relative", JVM_EXECUTABLE);
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .current_dir(&project)
        .output()
        .expect("running nts build");
    assert!(
        output.status.success(),
        "a build with no argument failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        project.join(".nts/build/tool/java-17/tool.jar").is_file(),
        "no jar:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
}

const WINDOWS_EXECUTABLE: &str = r#"
import { defineConfig, app, target } from "@nts/config";
export default defineConfig({
  products: {
    tool: app({ kind: "executable", entry: "./src/main.ts", targets: [target.windows()] }),
  },
});
"#;

/// Linux ABI and architecture select the same bundled plan for both emitters.
/// The musl builds also execute under qemu, without any lane header/archive.
#[test]
fn linux_cross_libc_selects_bundled_plans_and_static_musl_runs() {
    if !available()
        || !Command::new("zig")
            .arg("version")
            .output()
            .is_ok_and(|o| o.status.success())
        || !Command::new("qemu-aarch64-static")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    {
        skip("clang, zig and qemu-aarch64-static");
        return;
    }
    for libc in ["gnu", "musl"] {
        let project = linux_cross_fixture(libc);
        let output = Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("build")
            .arg(project.join("tsconfig.json"))
            .env_remove("CC")
            .env("NTS_LINUX_ROOT", project.join("poisoned-linux-root"))
            .env("NTS_LINUX_ARCH", "x86_64")
            .output()
            .expect("build");
        assert!(
            output.status.success(),
            "{libc}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_linux_cross_executables(&project, libc);
        assert_linux_cross_shared_exports(&project, libc);
    }
}

fn linux_cross_fixture(libc: &str) -> scratch::StdScratchDir {
    let config = format!(
        r"
import {{ app, library, defineConfig, target }} from '@nts/config';
export default defineConfig({{ products: {{
  c: app({{ kind: 'executable', entry: './src/main.ts', targets: [target.linux({{ arch: 'aarch64', libc: '{libc}', backend: 'c' }})] }}),
  llvm: app({{ kind: 'executable', entry: './src/main.ts', targets: [target.linux({{ arch: 'aarch64', libc: '{libc}', backend: 'llvm' }})] }}),
  cShared: library.native({{ entry: './src/library.ts', targets: [target.linux({{ arch: 'aarch64', libc: '{libc}', backend: 'c' }})] }}),
  llvmShared: library.native({{ entry: './src/library.ts', targets: [target.linux({{ arch: 'aarch64', libc: '{libc}', backend: 'llvm' }})] }})
}} }});
"
    );
    let project = fixture(&format!("build-linux-{libc}-arm64"), &config);
    let config_path = project.join("tsconfig.json");
    let mut types: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&config_path).expect("type configuration"))
            .expect("JSON");
    types["files"] = serde_json::json!([Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/native/libc.d.ts")
        .canonicalize()
        .expect("native scalar root")]);
    std::fs::write(&config_path, serde_json::to_vec(&types).expect("JSON"))
        .expect("type configuration");
    std::fs::write(project.join("src/main.ts"), "console.log(7);\n").expect("source");
    std::fs::write(
        project.join("src/uv.d.ts"),
        r"
/** @ntsHeader uv.h
 * @ntsPackage libuv
 */
declare module 'c:bundled-uv' {
  import type { c_uint } from '@nts/scalars';
  export function uv_version(): c_uint;
}
",
    )
    .expect("native declaration");
    std::fs::write(project.join("src/library.ts"),
        "import { uv_version } from 'c:bundled-uv';\nexport function bundledUvVersion(): number { return Number(uv_version()); }\n").expect("library source");
    let poison = project.join("poisoned-linux-root/aarch64-musl");
    std::fs::create_dir_all(poison.join("include")).expect("poison headers");
    std::fs::create_dir_all(poison.join("lib")).expect("poison archives");
    std::fs::write(poison.join("include/uv.h"), "#error lane header used\n").expect("header");
    std::fs::write(poison.join("lib/libuv.a"), "invalid archive\n").expect("archive");
    project
}

fn assert_linux_cross_executables(project: &Path, libc: &str) {
    for backend in ["c", "llvm"] {
        let directory = project.join(format!(".nts/build/{backend}/linux-{libc}-aarch64"));
        let binary = directory.join(backend);
        let format = Command::new("file")
            .arg("-b")
            .arg(&binary)
            .output()
            .expect("format");
        let format = String::from_utf8_lossy(&format.stdout);
        assert!(
            format.contains("ELF") && format.contains("ARM aarch64"),
            "{format}"
        );
        let metadata: serde_json::Value = serde_json::from_slice(
            &std::fs::read(directory.join("node-deps.json")).expect("metadata"),
        )
        .expect("JSON");
        assert_eq!(metadata["target"], format!("aarch64-unknown-linux-{libc}"));
        let dynamic = Command::new("nm")
            .args(["-D", "--defined-only"])
            .arg(&binary)
            .output()
            .expect("dynamic symbols");
        assert!(
            dynamic.status.success(),
            "nm failed: {}",
            String::from_utf8_lossy(&dynamic.stderr)
        );
        assert!(
            !String::from_utf8_lossy(&dynamic.stdout)
                .lines()
                .any(|line| line
                    .split_whitespace()
                    .last()
                    .is_some_and(|symbol| symbol.starts_with("uv_"))),
            "bundled libuv symbols escaped the executable export contract"
        );
        if libc == "musl" {
            assert!(format.contains("statically linked"), "{format}");
            let ran = Command::new("qemu-aarch64-static")
                .arg(binary)
                .output()
                .expect("qemu");
            assert!(
                ran.status.success(),
                "{}",
                String::from_utf8_lossy(&ran.stderr)
            );
            assert_eq!(ran.stdout, b"7\n");
        }
    }
}

fn assert_linux_cross_shared_exports(project: &Path, libc: &str) {
    for backend in ["c", "llvm"] {
        let product = format!("{backend}Shared");
        let binary = project.join(format!(
            ".nts/build/{product}/linux-{libc}-aarch64/lib{product}.so"
        ));
        let symbols = Command::new("nm")
            .args(["-D", "--defined-only", "--without-symbol-versions"])
            .arg(&binary)
            .output()
            .expect("shared symbols");
        assert!(
            symbols.status.success(),
            "nm failed for {}: {}",
            binary.display(),
            String::from_utf8_lossy(&symbols.stderr)
        );
        // `A` is the version node's own definition, not an export.
        let names: BTreeSet<_> = String::from_utf8_lossy(&symbols.stdout)
            .lines()
            .filter(|line| line.split_whitespace().nth(1) != Some("A"))
            .filter_map(|line| line.split_whitespace().last().map(str::to_owned))
            .collect();
        assert_eq!(
            names,
            BTreeSet::from(["bundledUvVersion".to_owned()]),
            "the declared public function must survive while bundled libuv stays private"
        );
    }
}

/// A Windows executable uses embedded libuv even if the old lane installation
/// contains invalid headers and an invalid archive. The unchanged executable
/// acceptance below checks the final format and imported system DLLs.
#[test]
fn a_windows_executable_uses_embedded_libuv_despite_a_poisoned_lane_installation() {
    let zig = Command::new("zig")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !available() || !zig {
        skip("clang and zig");
        return;
    }
    let project = fixture("build-windows-libuv", WINDOWS_EXECUTABLE);
    let poison = project.join("poisoned-windows-root");
    let lane = poison.join("x86_64");
    std::fs::create_dir_all(lane.join("include")).expect("poison header directory");
    std::fs::create_dir_all(lane.join("lib")).expect("poison archive directory");
    std::fs::write(
        lane.join("include/uv.h"),
        "#error lane libuv must not be used\n",
    )
    .expect("poison header");
    std::fs::write(lane.join("lib/libuv.a"), "not an archive\n").expect("poison archive");
    let run = build_for_windows(&project, &poison);
    assert!(
        run.ok,
        "the bundled build failed:\n{}{}",
        run.stdout, run.stderr
    );
    let directory = project.join(".nts/build/tool/windows-x86_64");
    assert!(directory.join("tool.exe").is_file());
    let metadata: serde_json::Value = serde_json::from_slice(
        &std::fs::read(directory.join("node-deps.json")).expect("bundled dependency metadata"),
    )
    .expect("dependency metadata JSON");
    assert_eq!(metadata["target"], "x86_64-pc-windows-gnu");
    assert_eq!(metadata["node"], nts_build::node_deps::bundle().node);
    assert_eq!(metadata["libraries"], serde_json::json!(["liblibuv.a"]));
}

/// `nts build` for Windows, run with `NTS_WINDOWS_ROOT` pointing at `root`.
fn build_for_windows(project: &Path, root: &Path) -> Run {
    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("NTS_WINDOWS_ROOT", root)
        .env_remove("CC")
        .output()
        .expect("running nts build");
    Run {
        ok: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// The other arm of the refusal above: the same program, with the libuv
/// `tooling/windows/build-libuv.sh` puts under `NTS_WINDOWS_ROOT`, links into
/// a console `.exe` that loads nothing but Windows' own DLLs.
///
/// **The imports are the assertion.** A cross link that picked up a host
/// library, or a mingw runtime DLL (`libwinpthread-1.dll`) that is not on a
/// stock Windows, still produces a PE32+ executable; it fails only on the
/// machine it was built for.
#[test]
fn a_windows_executable_links_the_lane_libuv_and_only_system_dlls() {
    let root = std::env::var_os("NTS_WINDOWS_ROOT").map_or_else(
        || PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".cache/nts/windows"),
        PathBuf::from,
    );
    let tools = ["zig", "llvm-objdump"]
        .iter()
        .all(|tool| Command::new(tool).arg("--version").output().is_ok());
    if !available() || !tools || !root.join("x86_64/lib/libuv.a").is_file() {
        skip("zig, llvm-objdump, and tooling/windows/build-libuv.sh's libuv");
        return;
    }
    let project = fixture("build-windows-exe", WINDOWS_EXECUTABLE);
    let run = build_for_windows(&project, &root);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let exe = project.join(".nts/build/tool/windows-x86_64/tool.exe");
    let kind = Command::new("file")
        .arg("-b")
        .arg(&exe)
        .output()
        .expect("running file");
    let kind = String::from_utf8_lossy(&kind.stdout);
    assert!(
        kind.contains("PE32+") && kind.contains("console"),
        "not a console .exe: {kind}"
    );
    let listed = Command::new("llvm-objdump")
        .arg("-p")
        .arg(&exe)
        .output()
        .expect("llvm-objdump");
    let text = String::from_utf8_lossy(&listed.stdout);
    let foreign: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().strip_prefix("DLL Name: "))
        .filter(|dll| {
            let dll = dll.to_ascii_lowercase();
            !dll.starts_with("api-ms-win-")
                && ![
                    "kernel32.dll",
                    "advapi32.dll",
                    "user32.dll",
                    "ws2_32.dll",
                    "iphlpapi.dll",
                    "userenv.dll",
                    "dbghelp.dll",
                    "ole32.dll",
                    "shell32.dll",
                    "psapi.dll",
                ]
                .contains(&dll.as_str())
        })
        .collect();
    assert!(
        foreign.is_empty(),
        "the .exe loads DLLs a stock Windows does not have: {foreign:?}"
    );
}

const RELATIVE_LIB: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    lib: library.native({ targets: [target.linux()], entry: "./src/main.ts" }),
  },
});
"#;

/// Two projects built the same way are two projects.
///
/// **The snapshot cache keyed on the tsconfig path as given**, so every project
/// on the machine built as `nts build tsconfig.json` from its own directory
/// hashed to one entry -- and the `listing` guard that should have caught it was
/// vacuous for exactly those calls, because `Utf8Path::new("tsconfig.json")`
/// has an empty parent and `read_dir("")` fails. An empty listing matches an
/// empty listing.
///
/// Reproduced from a cleared cache: the first project built and the second was
/// handed the first's program. It surfaced as the product-entry check failing,
/// which is luck rather than protection -- two projects whose entry paths agree
/// would have compiled the wrong sources and said nothing.
///
/// **Both halves are asserted**, because "the second one builds" also passes for
/// a cache that answered from the first: the test reads the emitted C and
/// requires the second project's function and not the first's.
#[test]
fn two_projects_built_from_their_own_directories_do_not_share_a_snapshot() {
    if !available() {
        skip("node, clang");
        return;
    }
    let build_there = |project: &Path| {
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .args(["build", "tsconfig.json"])
            .current_dir(project)
            .output()
            .expect("running nts build")
    };
    let alpha = fixture("build-relative-alpha", RELATIVE_LIB);
    std::fs::write(
        alpha.join("src/main.ts"),
        "export function alphaOnly(n: number): number { return n + 1; }\n",
    )
    .expect("alpha entry");
    let beta = fixture("build-relative-beta", RELATIVE_LIB);
    std::fs::write(
        beta.join("src/main.ts"),
        "export function betaOnly(n: number): number { return n + 2; }\n",
    )
    .expect("beta entry");

    let first = build_there(&alpha);
    assert!(
        first.status.success(),
        "the first build failed:\n{}{}",
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&first.stderr)
    );
    let second = build_there(&beta);
    assert!(
        second.status.success(),
        "the second build failed, which is what the collision looked like:\n{}{}",
        String::from_utf8_lossy(&second.stdout),
        String::from_utf8_lossy(&second.stderr)
    );

    let emitted = beta.join(".nts/build/lib/linux-gnu-x86_64/program.c");
    let text = std::fs::read_to_string(&emitted).expect("the second project's C");
    assert!(
        text.contains("betaOnly"),
        "the second project's own function is absent"
    );
    assert!(
        !text.contains("alphaOnly"),
        "the second project was compiled from the first's sources"
    );
}

// iOS, since macOS builds here now: the rule below needs a target whose
// toolchain is still missing.
const APPLE_WITH_UNREADABLE_DEPENDENCY: &str = r#"
import { defineConfig, library, target } from "@nts/config";
export default defineConfig({
  products: {
    sdk: library.native({ targets: [target.ios({ minimumVersion: "17.0" })], entry: "./src/main.ts" }),
  },
  dependencies: {
    "ios-17": { from: "vcpkg", lockfile: "./deps/vcpkg.json" },
  },
});
"#;

/// When two things are wrong, the one you can act on is reported.
///
/// **A refusal that stops hides the cause behind it.** `apps/ios` reported that
/// a package declares a claim this build cannot read (`vcpkg`) -- true, and not
/// the reason the build was never going to work on Linux, which is that there
/// is no Apple SDK here. Reading the dependency first put the smaller fact in
/// front of the larger one, and the larger one is the only one with a fix the
/// reader can carry out.
#[test]
fn a_missing_toolchain_is_reported_before_a_dependency_it_would_never_reach() {
    if !available() || host_is_apple() {
        skip("a non-Apple host with clang");
        return;
    }
    let project = fixture("build-apple-before-deps", APPLE_WITH_UNREADABLE_DEPENDENCY);
    let run = build(&project, &[]);
    assert!(
        !run.ok,
        "an Apple target built on this machine:\n{}",
        run.stdout
    );
    assert!(
        run.stderr.contains("iOS device"),
        "the toolchain is not what it reported:\n{}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("vcpkg"),
        "the dependency refusal is still standing in front of it:\n{}",
        run.stderr
    );
}

fn host_is_apple() -> bool {
    std::env::consts::OS == "macos"
}

/// A foreign dependency may name its own include directory, but its empty
/// uv.h cannot replace the header of the bundled runtime dependency. No lane
/// libuv is available to make the build pass accidentally.
#[test]
fn a_dependency_claim_cannot_shadow_the_bundled_libuv_headers() {
    let zig = Command::new("zig")
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !available() || !zig {
        skip("clang and zig");
        return;
    }
    let project = fixture("build-libuv-reachable", WINDOWS_EXECUTABLE_WITH_UV);
    let include = project.join("fakeuv/include");
    std::fs::create_dir_all(&include).expect("the include directory");
    std::fs::write(
        include.join("uv.h"),
        "#ifndef FAKE_UV_H\n#define FAKE_UV_H\n#endif\n",
    )
    .expect("the stub header");
    let pc = project.join("pc");
    std::fs::create_dir_all(&pc).expect("the pkg-config directory");
    std::fs::write(
        pc.join("fakeuv.pc"),
        format!(
            "prefix={}\nName: fakeuv\nDescription: a libuv reachable only through a claim\n\
             Version: 1.0.0\nCflags: -I${{prefix}}/include\nLibs:\n",
            project.join("fakeuv").display()
        ),
    )
    .expect("the pkg-config file");

    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("PKG_CONFIG_PATH", &pc)
        .env("NTS_WINDOWS_ROOT", project.join("no-lane-root"))
        .output()
        .expect("running nts build");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "a foreign header shadowed the bundled dependency:\n{}\n{stderr}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        project
            .join(".nts/build/tool/windows-x86_64/tool.exe")
            .is_file()
    );
}

const WINDOWS_EXECUTABLE_WITH_UV: &str = r#"
import { defineConfig, app, target } from "@nts/config";
export default defineConfig({
  products: {
    tool: app({ kind: "executable", entry: "./src/main.ts", targets: [target.windows()] }),
  },
  dependencies: {
    windows: { from: "pkg-config", packages: ["fakeuv"] },
  },
});
"#;

const JVM_GRADLE_DEPENDENCY: &str = r#"
import { defineConfig, app, target } from "@nts/config";
export default defineConfig({
  products: {
    tool: app({
      kind: "executable",
      entry: "./src/main.ts",
      targets: [target.jvm({ release: 17 })],
    }),
  },
  dependencies: {
    "java-8": { from: "gradle", lockfile: "./deps/gradle.tsv" },
  },
});
"#;

/// A pin is found in a Gradle cache, whose layout is not Maven's.
///
/// **Two layouts, and getting them the same way round is the whole of this.**
/// Maven splits the group on dots into directories; Gradle keeps it as one
/// directory name and puts the file under a *digest* directory it computes, so
/// the leaf has to be read rather than constructed:
///
/// ```text
/// ~/.m2/repository/com/google/code/gson/gson/2.9.1/gson-2.9.1.jar
/// ~/.gradle/caches/modules-2/files-2.1/com.google.code.gson/gson/2.9.1/<sha1>/gson-2.9.1.jar
/// ```
///
/// Checked against a real cache before it was written, and the path this builds
/// was then exercised end to end against a real `gson-2.9.1.jar`: located,
/// digest verified, 216 of its classes inside the executable, and it ran. That
/// run is not reproducible here -- it depends on what the developer's Gradle
/// cache happens to hold -- so the layout is staged under a `HOME` this test
/// owns, which exercises the same branch and can fail.
#[test]
fn a_pin_is_found_in_a_gradle_cache_and_not_only_beside_the_lockfile() {
    if !jdk() {
        skip("a JDK");
        return;
    }
    let project = fixture("build-gradle-cache", JVM_GRADLE_DEPENDENCY);
    if !vendored_jar(&project, "real") {
        skip("a JDK that can build the jar to depend on");
        return;
    }
    // Move the jar out of the one place that would find it without a cache, so
    // a pass cannot come from the vendored branch.
    let staged =
        project.join("gradle-home/caches/modules-2/files-2.1/com.example/greeter/1.0.0/abc123");
    std::fs::create_dir_all(&staged).expect("the gradle cache layout");
    std::fs::rename(
        project.join("deps/greeter-1.0.0.jar"),
        staged.join("greeter-1.0.0.jar"),
    )
    .expect("staging the jar into the cache");
    std::fs::rename(
        project.join("deps/maven.tsv"),
        project.join("deps/gradle.tsv"),
    )
    .expect("the lockfile this config names");

    let run = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        // **`GRADLE_USER_HOME` rather than `HOME`.** Overriding `HOME` is what
        // this reached for first, and on a machine whose JDK arrives through
        // asdf it breaks every tool: `jar` is a shim under `$HOME/.asdf`, so it
        // exited 126 with empty stderr and the build reported "packaging
        // failed" with nothing after the colon. `GRADLE_USER_HOME` is what
        // Gradle itself reads, so honouring it is the more correct lookup as
        // well as the testable one.
        .env("GRADLE_USER_HOME", project.join("gradle-home"))
        .output()
        .expect("running nts build");
    assert!(
        run.status.success(),
        "the pin was not found in the Gradle cache:\n{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let listed = nts_codegen_jvm::toolchain::command("jar")
        .arg("--list")
        .arg("--file")
        .arg(project.join(".nts/build/tool/java-17/tool.jar"))
        .output()
        .expect("jar --list");
    assert!(
        String::from_utf8_lossy(&listed.stdout).contains("com/example/Greeter.class"),
        "found and not packaged"
    );
}

/// `nts help` lists every command, and only commands that exist.
///
/// **Two derivations of one fact, so one of them asserts.** The usage text and
/// the `match` in `main` are both answers to "what can this be asked to do",
/// and a usage naming a command that is not dispatched makes the same promise a
/// config field nothing reads makes. Keeping them in step by hand is what fails
/// quietly -- a command added to the dispatch is invisible to anyone who has
/// not read `main.rs`, which is the state `help` was added to fix.
///
/// Reads the dispatch out of the source rather than restating it, because a
/// hardcoded list here would be a *third* copy.
#[test]
fn the_usage_names_every_command_and_no_others() {
    let source = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"))
        .expect("reading main.rs");
    let dispatch = source
        .split_once("fn run_command() -> Result<()> {")
        .expect("the compiler-stack thread's command dispatch")
        .1;
    let body = dispatch
        .split_once("\n}\n")
        .map_or(dispatch, |(body, _)| body);

    let mut dispatched: BTreeSet<String> = BTreeSet::new();
    for at in body.match_indices("Some(\"") {
        let rest = &body[at.0 + "Some(\"".len()..];
        let Some(name) = rest.split('"').next() else {
            continue;
        };
        // `--help` and `-h` are spellings of `help`, not commands of their own.
        if !name.is_empty() && !name.starts_with('-') {
            dispatched.insert(name.to_owned());
        }
    }
    assert!(
        dispatched.len() > 5,
        "the dispatch was not found: {dispatched:?}"
    );

    let shown = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("help")
        .output()
        .expect("running nts help");
    let text = String::from_utf8_lossy(&shown.stdout);
    let (commands, settings) = text
        .split_once("\nCHECKER\n")
        .expect("help separates commands from checker settings");
    assert!(settings.contains("--checkers <n>") && settings.contains("NTS_CHECKERS"));
    let listed: BTreeSet<String> = commands
        .lines()
        .filter_map(|line| {
            // A command row is two spaces, the name, then the *column gap* and
            // prose. Requiring two spaces after the name is what separates it
            // from the `nts <command> [project]` line in the usage block, which
            // has one -- and which this counted as a command called `nts`.
            let rest = line.strip_prefix("  ")?;
            let (name, described) = rest.split_once("  ")?;
            let name = name.trim();
            (!name.is_empty()
                && !name.contains(' ')
                && !name.starts_with('-')
                && !described.trim().is_empty())
            .then(|| name.to_owned())
        })
        .collect();

    let missing: Vec<&String> = dispatched.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "dispatched and not in `nts help`: {missing:?}"
    );
    let invented: Vec<&String> = listed.difference(&dispatched).collect();
    assert!(
        invented.is_empty(),
        "named by `nts help` and not dispatched: {invented:?}"
    );
}

/// `nts` with no argument says what it is, and `--help` is not an error.
///
/// It printed a version banner and exited zero, which tells someone who has
/// just installed it nothing; `--help` answered ``unknown command `--help` ``,
/// which is the one spelling every other tool on the machine accepts.
#[test]
fn the_bare_command_and_the_usual_help_spellings_all_print_usage() {
    // `nts build --help` too, which is the spelling reached for *after* the
    // command is known and is the one that used to try to build a project
    // called `--help`.
    for arguments in [
        vec![],
        vec!["help"],
        vec!["--help"],
        vec!["-h"],
        vec!["build", "--help"],
        vec!["check", "-h"],
    ] {
        let shown = Command::new(env!("CARGO_BIN_EXE_nts"))
            .args(&arguments)
            .output()
            .expect("running nts");
        let text = String::from_utf8_lossy(&shown.stdout);
        assert!(shown.status.success(), "`nts {arguments:?}` failed");
        assert!(
            text.contains("USAGE"),
            "`nts {arguments:?}` printed no usage:\n{text}"
        );
        assert!(
            text.contains("build"),
            "`nts {arguments:?}` does not mention the main command:\n{text}"
        );
    }
    // And an unknown command still fails, pointing at the listing.
    let wrong = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("bulid")
        .output()
        .expect("running nts");
    assert!(!wrong.status.success(), "a typo exited zero");
    assert!(
        String::from_utf8_lossy(&wrong.stderr).contains("nts help"),
        "the error does not point at the listing"
    );
}

const ADDON: &str = r#"
import { defineConfig, library } from "@nts/config";
export default defineConfig({
  products: {
    addon: library.node({ entry: "./src/main.ts", apiVersion: 8 }),
  },
});
"#;

/// The build finds `node_api.h` itself, from a project directory, with no help.
///
/// **`an_addon_loads_in_node` sets `NTS_NAPI_INCLUDE`**, which returns on the
/// first line of `napi_include` -- so the discovery underneath it had never been
/// run by any test. The test handed the answer to the thing under test, and two
/// defects lived behind that:
///
///   - `napi_include` knew only about `node_modules/node-api-headers` and
///     `/usr/include/node`, while `tooling/conformance/build.sh` had long
///     preferred the *pinned* `third_party/node/src` for a stated reason. Two
///     derivations of one question, and the narrower one was in the build.
///   - the project it searched from is four parents above the output directory,
///     and `nts build` with no argument makes that `.nts/build/<p>/<t>`, whose
///     fourth parent is `""`. So the search began and ended in the current
///     directory.
///
/// Together: every `node-addon` in this tree refused with "add
/// `node-api-headers` to the project" on a checkout that vendors the headers.
///
/// So this sets nothing and passes no path. It runs from the project directory
/// because that is the invocation that failed.
#[test]
fn an_addon_finds_its_headers_without_being_told_where_they_are() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/node/src");
    if !headers.join("node_api.h").exists() {
        skip("the vendored node headers this discovers");
        return;
    }
    // **The headers are staged in an ancestor the test owns, not found by
    // being inside the checkout.** The first version relied on the fixture
    // living under a `CARGO_TARGET_DIR` inside the repository, which is true
    // locally and false in the gate -- there it is `~/.cache/nts-gate/target`,
    // so the upward walk never reached `third_party` and the test failed for a
    // reason that was about the layout rather than the code. It passed here and
    // failed there, which is the only way that difference ever shows up.
    //
    // In the *parent* rather than in the project, because the project directory
    // is also the working directory: a candidate inside it would be found even
    // by the un-fixed walk, which starts at `.`.
    let project = fixture("addon-discovery/project", ADDON);
    let vendored = project
        .parent()
        .expect("the fixture's parent")
        .join("third_party/node");
    drop(std::fs::remove_dir_all(&vendored));
    std::fs::create_dir_all(&vendored).expect("staging a vendored node");
    std::os::unix::fs::symlink(&headers, vendored.join("src")).expect("linking the headers");

    let run = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .current_dir(&project)
        .env_remove("NTS_NAPI_INCLUDE")
        .output()
        .expect("running nts build");
    assert!(
        run.status.success(),
        "the build could not find headers this checkout vendors:\n{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        project
            .join(".nts/build/addon/node-api-8-x86_64/addon.node")
            .is_file(),
        "no addon:\n{}",
        String::from_utf8_lossy(&run.stdout)
    );
}

const AAR_WITH_DEPENDENCY: &str = r#"
import { defineConfig, library } from "@nts/config";
export default defineConfig({
  products: {
    sdk: library.android({ entry: "./src/main.ts", minSdk: 29 }),
  },
  dependencies: {
    "android-29": { from: "gradle", lockfile: "./deps/gradle.tsv" },
  },
});
"#;

/// An AAR carries its pinned jars in `libs/`, where a consumer's build finds them.
///
/// **Not shaded into `classes.jar`**, for the reason the manifest is carried
/// rather than merged: the consumer dexes an AAR, so their build resolves
/// `libs/*.jar` the way AGP already does, and shading would duplicate the
/// dependency wherever two libraries carrying it meet.
///
/// This was a refusal until the packaging existed, on the argument that no
/// fixture had a runtime-scoped pin so the path would be untested. That was true
/// of the fixtures and not of the tools -- a jar is buildable here, so the path
/// is exercised for real.
#[test]
fn an_aar_carries_its_pinned_jars_in_libs() {
    if !jdk() {
        skip("a JDK");
        return;
    }
    let project = fixture("build-aar-dependency", AAR_WITH_DEPENDENCY);
    if !vendored_jar(&project, "real") {
        skip("a JDK that can build the jar to depend on");
        return;
    }
    std::fs::rename(
        project.join("deps/maven.tsv"),
        project.join("deps/gradle.tsv"),
    )
    .expect("the lockfile this config names");
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);

    let artifact = project.join(".nts/build/sdk/android-29-aarch64/sdk.aar");
    assert!(
        artifact.is_file(),
        "no aar at {}:\n{}",
        artifact.display(),
        run.stdout
    );
    let listed = nts_codegen_jvm::toolchain::command("jar")
        .arg("--list")
        .arg("--file")
        .arg(&artifact)
        .output()
        .expect("jar --list");
    let inside = String::from_utf8_lossy(&listed.stdout);
    assert!(
        inside.contains("libs/greeter-1.0.0.jar"),
        "the pin was resolved and not carried:\n{inside}"
    );
    // And still where it was: a dependency must not displace the AAR's own
    // classes or the manifest a consumer merges.
    assert!(
        inside.contains("classes.jar"),
        "the AAR lost its own classes:\n{inside}"
    );
    assert!(
        inside.contains("AndroidManifest.xml"),
        "the AAR lost its manifest:\n{inside}"
    );
}

const APK_WITH_DEPENDENCY: &str = r#"
import { defineConfig, app } from "@nts/config";
export default defineConfig({
  products: {
    demo: app.android({
      entry: "./src/main.ts",
      id: "dev.nts.deps",
      minSdk: 29,
      compileSdk: 36,
    }),
  },
  dependencies: {
    "android-29": { from: "gradle", lockfile: "./deps/gradle.tsv" },
  },
});
"#;

/// An APK dexes its pinned jars in, because there is no resolver at install time.
///
/// The same argument the runtime jar already carries one level down: a class
/// that is not in the dex is a `NoClassDefFoundError` at the first call rather
/// than a build failure. An AAR can carry a jar because its consumer dexes it;
/// an APK *is* the consumer.
///
/// **The dex is read, not the build's exit status.** A build that resolved the
/// jar, verified its digest and then handed `d8` everything but it exits zero
/// and ships an app that dies on first use.
#[test]
fn an_apk_dexes_its_pinned_jars_into_itself() {
    let Some((tools, _)) = android_sdk() else {
        skip("an Android SDK with build-tools and platform 36");
        return;
    };
    if !jdk() {
        skip("a JDK");
        return;
    }
    let project = fixture("build-apk-dependency", APK_WITH_DEPENDENCY);
    if !vendored_jar(&project, "real") {
        skip("a JDK that can build the jar to depend on");
        return;
    }
    std::fs::rename(
        project.join("deps/maven.tsv"),
        project.join("deps/gradle.tsv"),
    )
    .expect("the lockfile this config names");
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);

    let apk = project.join(".nts/build/demo/android-36-aarch64/demo.apk");
    assert!(
        apk.is_file(),
        "no apk at {}:\n{}",
        apk.display(),
        run.stdout
    );
    let out = project.join("dex");
    std::fs::create_dir_all(&out).expect("a directory to unpack into");
    let unpacked = Command::new("unzip")
        .args(["-o", "-q"])
        .arg(&apk)
        .arg("classes.dex")
        .arg("-d")
        .arg(&out)
        .status();
    if !unpacked.is_ok_and(|status| status.success()) {
        skip("unzip, to read the dex out of the apk");
        return;
    }
    let dex = std::fs::read(out.join("classes.dex")).expect("the dex");
    let found = |needle: &str| {
        dex.windows(needle.len())
            .any(|window| window == needle.as_bytes())
    };
    assert!(
        found("Lcom/example/Greeter;"),
        "the pinned jar was verified and not dexed in"
    );
    // The control: the program's own class is there too, so the search is not
    // matching something every dex happens to contain.
    assert!(
        found("Lnts/gen/Program;"),
        "the program's own class is missing from the dex"
    );
    let resource = Command::new("unzip")
        .arg("-p")
        .arg(&apk)
        .arg("com/example/locale.dat")
        .output()
        .expect("reading dependency resources");
    assert!(
        resource.status.success(),
        "dependency resources were dropped from the APK"
    );
    assert_eq!(resource.stdout, b"pinned locale resource\n");
    let listed = nts_codegen_jvm::toolchain::command("jar")
        .arg("--list")
        .arg("--file")
        .arg(&apk)
        .output()
        .expect("listing the APK");
    let inside = String::from_utf8_lossy(&listed.stdout);
    assert!(
        inside.contains("greeter-1.0.0.jar/META-INF/LICENSE.txt"),
        "dependency notice was lost:\n{inside}"
    );
    assert!(
        !inside.contains("Greeter.class"),
        "JVM bytecode was copied as an Android resource:\n{inside}"
    );
    let _ = tools;
}

const AAR_ON_A_NATIVE_TARGET: &str = r#"
import { defineConfig, target } from "@nts/config";
export default defineConfig({
  products: {
    thing: { kind: "aar", entry: "./src/main.ts", targets: [target.linux()] } as never,
  },
});
"#;

/// A kind that exists for the *other* backend is told so, not told it cannot be built.
///
/// **The kinds are two sets, and the message used to speak as if they were one.**
/// `refuse_unpackaged` matches on `(kind, is_jvm)`, so `aar` with a native
/// target fell through to "which this build has no packaging for" -- and an AAR
/// is packaged, just not for a target on the C backend. The reachable case got
/// the message written for the unreachable one.
///
/// Found by sweeping every `bail!` in the CLI for whether it names a fix, which
/// is a thing the goal asks of each of them and nothing had ever checked.
#[test]
fn a_kind_belonging_to_the_other_backend_says_which_backend() {
    if !available() {
        skip("node, clang");
        return;
    }
    let project = fixture("build-kind-crossed", AAR_ON_A_NATIVE_TARGET);
    let run = build(&project, &[]);
    assert!(!run.ok, "an AAR on a native target built:\n{}", run.stdout);
    assert!(
        run.stderr.contains("is a JVM artifact"),
        "it does not say which backend the kind belongs to:\n{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("target.jvm"),
        "it does not say how to fix it:\n{}",
        run.stderr
    );
    assert!(
        !run.stderr.contains("no packaging for"),
        "it still reads as though an AAR cannot be built at all:\n{}",
        run.stderr
    );
}

/// The config is evaluated once per file, however many times the build asks.
///
/// **A build that re-evaluates it is correct, just slower** -- which is the
/// shape that hides. `resolve` is asked from eight call sites and once per
/// target, so `apps/android` spawned 35 `node` processes to answer six
/// questions; memoising it took that to 4. Nothing asserted it, so a key that
/// stopped matching would put the cost straight back with every test still
/// green -- and that is not hypothetical, it is exactly how the snapshot cache
/// died earlier today, from a key that stopped canonicalising.
///
/// Counted rather than timed. A `node` shim on `NTS_NODE` records each call and
/// executes the real one, so the assertion is the number of processes rather
/// than a duration that would flake.
///
/// One, because the fixture has one config. With memoisation disabled this
/// fixture spawns several, and `tests/workspace/apps/linux` goes from 3 to
/// 10 -- checked by disabling it.
#[test]
fn the_config_is_evaluated_once_however_often_it_is_asked() {
    if !available() {
        skip("node, clang");
        return;
    }
    let project = fixture("build-config-once", SHARED);
    let counts = project.join("node-calls");
    drop(std::fs::remove_file(&counts));
    let shim = project.join("node-shim");
    let real = std::env::var("NTS_NODE").unwrap_or_else(|_| "node".to_owned());
    scratch::write_executable(
        &shim,
        format!("#!/bin/sh\necho call >> \"$NTS_TEST_NODE_CALLS\"\nexec {real} \"$@\"\n"),
    )
    .expect("writing the executable shim");

    let run = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("NTS_NODE", &shim)
        .env("NTS_TEST_NODE_CALLS", &counts)
        .output()
        .expect("running nts build");
    assert!(
        run.status.success(),
        "the build failed:\n{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let calls = std::fs::read_to_string(&counts).map_or(0, |text| text.lines().count());
    assert_eq!(
        calls, 1,
        "the config was evaluated {calls} time(s) for a project that has one of them"
    );
}

/// The witness compiles with the include path the program compiles with.
///
/// **A binding over a header that includes a pkg-config package's header** --
/// `gtk/gtk.h` under `native/`, which is the first thing any GTK program writes.
/// The program and the package's own C got `--cflags`; the witness did not, so
/// the check that a binding matches its headers failed to find the headers,
/// and reported that as a mismatch.
///
/// `fakedep.h` is reachable *only* through the `.pc` file's `Cflags`, so a pass
/// cannot come from a system include directory. Against the compiler before
/// this test, the build stops with "does not match the headers" and
/// "'fakedep.h' file not found".
#[test]
fn the_witness_sees_a_header_that_only_a_dependency_claim_names() {
    let pkg_config = Command::new("pkg-config").arg("--version").output();
    if !available() || !pkg_config.is_ok_and(|o| o.status.success()) {
        skip("node, clang, nm and pkg-config");
        return;
    }
    let project = native_fixture("build-witness-cflags");
    let include = project.join("fakedep/include");
    std::fs::create_dir_all(&include).expect("the include directory");
    std::fs::write(
        include.join("fakedep.h"),
        "#ifndef FAKEDEP_H\n#define FAKEDEP_H\ntypedef unsigned int fakedep_word;\n#endif\n",
    )
    .expect("the dependency's header");
    std::fs::write(
        project.join("native/digest.h"),
        "#ifndef PROBE_DIGEST_H\n#define PROBE_DIGEST_H\n#include <stdint.h>\n#include <fakedep.h>\n#define DIGEST_PRIME 16777619u\nuint32_t digest_step(uint32_t seed, uint32_t value);\n#endif\n",
    )
    .expect("the header");
    let pc = project.join("pc");
    std::fs::create_dir_all(&pc).expect("the pkg-config directory");
    std::fs::write(
        pc.join("fakedep.pc"),
        format!(
            "prefix={}\nName: fakedep\nDescription: a header reachable only through a claim\n\
             Version: 1.0.0\nCflags: -I${{prefix}}/include\nLibs:\n",
            project.join("fakedep").display()
        ),
    )
    .expect("the pkg-config file");
    std::fs::write(
        project.join("nts.config.ts"),
        "import { defineConfig, library, sources, target } from \"@nts/config\";\nexport default defineConfig({\n  products: { probe: library.native({ targets: [target.linux({ backend: \"c\" })], entry: \"./src/main.ts\" }) },\n  native: [sources({ dir: \"native\", header: \"native/digest.h\" })],\n  dependencies: { \"linux-gnu\": { from: \"pkg-config\", packages: [\"fakedep\"] } },\n});\n",
    )
    .expect("config");

    let output = Command::new(env!("CARGO_BIN_EXE_nts"))
        .arg("build")
        .arg(project.join("tsconfig.json"))
        .env("PKG_CONFIG_PATH", &pc)
        .output()
        .expect("running nts build");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("does not match the headers"),
        "the witness did not get the dependency's include path:\n{stderr}"
    );
    assert!(output.status.success(), "{stderr}");
}

/// A program built for the gtk target gets `GLib`'s loop turning libuv's; the
/// same program built for the native target is refused by name (NTS1104); and
/// one that links no `GLib` is left exactly as it was.
///
/// The target's profile decides, and the link is checked against it: a GTK
/// program runs `g_application_run` from its own module code, and without the
/// adapter libuv never gets a turn while it does. The refused arm is what
/// makes the profile the decision: the link alone no longer chooses the loop.
/// The last arm must not attach anything, and must not turn on the
/// checkpoint after callbacks, which would move when promise jobs run for a
/// program that has no foreign loop at all.
#[test]
fn a_program_that_links_glib_is_driven_by_glib() {
    let glib = Command::new("pkg-config")
        .args(["--exists", "glib-2.0"])
        .status();
    if !available() || !glib.is_ok_and(|status| status.success()) {
        skip("node, clang, nm and glib-2.0's pkg-config entry");
        return;
    }
    let linked =
        "  dependencies: { \"linux-gnu\": { from: \"pkg-config\", packages: [\"glib-2.0\"] } },\n";
    let with = |name: &str, constructor: &str, dependencies: &str| {
        let project = fixture(
            name,
            &format!(
                "import {{ defineConfig, app }} from \"@nts/config\";\nexport default defineConfig({{\n  products: {{ tool: app.{constructor}({{ entry: \"./src/main.ts\", backend: \"c\" }}) }},\n{dependencies}}});\n"
            ),
        );
        // The scratch project goes with the run: dropping it deletes the build.
        (build(&project, &[]), project)
    };
    let built = |(run, project): (Run, scratch::StdScratchDir)| {
        assert!(run.ok, "{}{}", run.stdout, run.stderr);
        let out = project.join(".nts/build/tool/linux-gnu-x86_64");
        let main = std::fs::read_to_string(out.join("main.c")).expect("main.c");
        (main, out.join("nts_glib_host.c").exists())
    };
    let (main, source) = built(with("build-glib-driven", "gtk", linked));
    assert!(
        source,
        "the GLib adapter was not written beside the program"
    );
    assert!(
        main.contains("nts_glib_host_attach();"),
        "main.c does not attach to GLib:\n{main}"
    );
    assert!(
        main.contains("nts_checkpoint_after_callbacks(true);"),
        "main.c does not make a callback's return a checkpoint:\n{main}"
    );
    let attach = main.find("nts_glib_host_attach").unwrap_or(usize::MAX);
    let evaluate = main.find("module__init();").unwrap_or(0);
    assert!(
        attach < evaluate,
        "attached after module evaluation began:\n{main}"
    );

    let (refused, _) = with("build-glib-native", "cli", linked);
    assert!(!refused.ok, "GLib under the native profile built");
    assert!(
        refused.stderr.contains("NTS1104")
            && refused.stderr.contains("profile `native`")
            && refused.stderr.contains("glib-2.0")
            && refused.stderr.contains("target.gtk()"),
        "the refusal does not name the code, the profile, the binding and the fix:\n{}",
        refused.stderr
    );

    let (main, source) = built(with("build-glib-absent", "cli", ""));
    assert!(!source, "a program that does not link GLib got its adapter");
    assert!(
        !main.contains("glib"),
        "a program that does not link GLib mentions it:\n{main}"
    );
    assert!(!main.contains("nts_checkpoint_after_callbacks"), "{main}");
}

/// A bare emission resolves `--profile`'s loop for the backend and OS it
/// emits for: the JVM demands none, and Win32's loop is Windows's, so LLVM
/// for `--os windows` takes it where C for this Linux machine is refused.
#[test]
fn a_bare_emission_resolves_its_loop_for_the_backend_and_os_it_emits_for() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture(
        "bare-loop-backend",
        "import { defineConfig, app } from \"@nts/config\";\nexport default defineConfig({\n  products: { tool: app.cli({ entry: \"./src/main.ts\", backend: \"c\" }) },\n});\n",
    );
    let emit = |args: &[&str]| {
        let output = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .args(args)
                .arg(project.join("tsconfig.json"))
                .arg("--no-acquire"),
        )
        .expect("running nts");
        (
            output.status.success(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (ok, stderr) = emit(&["emit-jvm", "--text", "--profile", "jvm"]);
    assert!(ok, "the JVM was asked for a loop: {stderr}");
    let (ok, stderr) = emit(&["emit-llvm", "--os", "windows", "--profile", "windows"]);
    assert!(ok, "Win32's loop was refused for Windows: {stderr}");
    if cfg!(target_os = "linux") {
        let (ok, stderr) = emit(&["emit-c", "--profile", "windows"]);
        assert!(!ok, "Win32's loop was taken for Linux");
        assert!(stderr.contains("win32"), "{stderr}");
    }
    let (ok, stderr) = emit(&["emit-c", "--profile", "nonexistent"]);
    assert!(
        !ok && stderr.contains("no provider profile is named"),
        "{stderr}"
    );

    // An executable demands a loop of nts's: a profile whose loop is its
    // host's is refused by name before anything is written, to stdout or to
    // `--out`; the native profile, the control, writes the entry point.
    if cfg!(target_os = "linux") {
        let (ok, stderr) = emit(&["emit-c", "--main", "--profile", "node-addon"]);
        assert!(
            !ok && stderr.contains("`node-addon`") && stderr.contains("standalone program"),
            "an executable took the host's loop: {stderr}"
        );
        let out = project.join("bare-host-loop");
        drop(std::fs::remove_dir_all(&out));
        let out_flag = out.to_string_lossy().into_owned();
        let (ok, stderr) = emit(&[
            "emit-c",
            "--main",
            "--profile",
            "node-addon",
            "--out",
            &out_flag,
        ]);
        assert!(!ok && stderr.contains("`node-addon`"), "{stderr}");
        assert!(
            !out.join("program.c").exists(),
            "the refused executable was written"
        );
        let (ok, stderr) = emit(&[
            "emit-c",
            "--main",
            "--profile",
            "native",
            "--out",
            &out_flag,
        ]);
        assert!(ok, "{stderr}");
        assert!(
            out.join("main.c").exists(),
            "the native entry point was not written"
        );
    }
}

/// `nts providers <project>` reports an unknown reach on that target's row
/// and exits non-zero, after listing everything else. The trigger is a
/// library whose entry the program does not include; the control, the same
/// export at an included entry, lists what it reaches and exits zero.
///
/// The guard is #1431's case: under `target.chromium()`, a library export
/// calling `document.createElement` reaches `web:Document` through the DOM
/// declared by the target, where the reach pass used to fail.
#[test]
fn an_unknown_reach_is_named_on_its_row_and_fails_the_listing() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let listing = |name: &str, entry: &str, target: &str, body: &str| {
        let project = fixture(
            name,
            &format!(
                "import {{ defineConfig, library, target }} from \"@nts/config\";\nexport default defineConfig({{\n  products: {{ app: library.staticNative({{ entry: \"{entry}\", targets: [target.{target}()] }}) }},\n}});\n"
            ),
        );
        let source = format!("export function main(): number {{ {body} }}\n");
        std::fs::write(project.join("src/main.ts"), &source).expect("entry");
        std::fs::create_dir_all(project.join("lib")).expect("lib");
        std::fs::write(project.join("lib/main.ts"), &source).expect("excluded entry");
        providers(&project, &[])
    };
    let (ok, stdout, stderr) = listing(
        "providers-reach-unknown",
        "./lib/main.ts",
        "linux",
        "return Math.floor(1.5);",
    );
    assert!(!ok, "an unknown reach exited zero:\n{stdout}{stderr}");
    assert!(
        stdout.contains("profile native") && stdout.contains("host:loop"),
        "the target's other rows were not listed:\n{stdout}"
    );
    assert!(
        stdout.contains("(reach)") && stdout.contains("is no source in this program"),
        "the failure is not on the target's row:\n{stdout}"
    );
    assert!(
        stderr.contains("what these reach is unknown: `app` on "),
        "the exit does not name the product:\n{stderr}"
    );

    let (ok, stdout, stderr) = listing(
        "providers-reach-control",
        "./src/main.ts",
        "linux",
        "return Math.floor(1.5);",
    );
    assert!(ok, "{stdout}{stderr}");
    assert!(
        stdout.contains("es:Math") && !stdout.contains("(reach)"),
        "{stdout}"
    );

    let (ok, stdout, stderr) = listing(
        "providers-reach-dom",
        "./src/main.ts",
        "chromium",
        "return document.createElement(\"button\").childElementCount;",
    );
    assert!(ok, "{stdout}{stderr}");
    assert!(
        stdout.contains("web:Document") && !stdout.contains("(reach)"),
        "{stdout}"
    );
}

/// `nts providers <project> [args]`: whether it succeeded, stdout, stderr.
fn providers(project: &Path, args: &[&str]) -> (bool, String, String) {
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("providers")
            .arg(project.join("tsconfig.json"))
            .arg("--no-acquire")
            .args(args),
    )
    .expect("running nts providers");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// A listing generates the bindings a build would, and says so on stderr:
/// its stdout is the listing, and `--json`'s must parse.
#[test]
fn a_listing_that_generates_a_binding_keeps_its_json_clean() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = native_fixture("providers-binding");
    assert!(
        !project.join("types/c-digest.d.ts").exists(),
        "a stale binding"
    );
    let (ok, stdout, stderr) = providers(&project, &["--json"]);
    assert!(ok, "{stdout}{stderr}");
    assert!(
        stderr.contains("bound c:digest"),
        "the listing did not say it generated a binding:\n{stderr}"
    );
    let listing: serde_json::Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|error| panic!("stdout is not the listing's JSON ({error}):\n{stdout}"));
    assert_eq!(listing["project"][0]["product"], "probe", "{stdout}");
}

/// A product's roots are what `nts build` gives it: an executable is the
/// program its tsconfig names, whatever its config entry; a library whose
/// entry the program does not contain fails on its own rows, and the other
/// products still list. The profile filter applies before any product is
/// read, and targets that differ only in architecture say which they are.
#[test]
fn each_product_lists_from_its_own_roots_and_fails_alone() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture(
        "providers-own-roots",
        "import { defineConfig, app, library, target } from \"@nts/config\";\n\
         export default defineConfig({ products: {\n\
           outside: app.linux({ entry: \"./private/main.ts\", backend: \"c\" }),\n\
           jar: library.jvm({ entry: \"./src/main.ts\", javaPackage: \"nts.gen\" }),\n\
           unread: library.staticNative({ entry: \"./private/main.ts\", targets: [target.linux()] }),\n\
           windows: app({ kind: \"executable\", entry: \"./src/main.ts\", targets: [\n\
             target.windows({ arch: \"x86_64\", backend: \"c\" }),\n\
             target.windows({ arch: \"aarch64\", backend: \"c\" }),\n\
           ] }),\n\
         } });\n",
    );
    std::fs::write(
        project.join("src/main.ts"),
        format!("{ENTRY}console.log(label);\n"),
    )
    .expect("a program that logs at module evaluation");
    std::fs::create_dir_all(project.join("private")).expect("private");
    std::fs::write(
        project.join("private/main.ts"),
        "export function hidden(): string { return \"x\".repeat(2); }\n",
    )
    .expect("an entry outside the program");

    let (ok, stdout, stderr) = providers(&project, &[]);
    assert!(!ok, "an unreadable entry exited zero:\n{stdout}{stderr}");
    assert!(
        stdout.contains("product `outside`") && stdout.contains("product `windows`"),
        "the other products were not listed:\n{stdout}"
    );
    assert!(
        stdout.contains("its entry `./private/main.ts` is no source in this program"),
        "the library's failure is not on its row:\n{stdout}"
    );
    assert!(
        stderr.contains("`unread` on linux") && !stderr.contains("`outside`"),
        "the exit does not name the one failed product:\n{stderr}"
    );

    let (ok, stdout, stderr) = providers(&project, &["--product", "outside", "--json"]);
    assert!(ok, "{stdout}{stderr}");
    let listing: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
    let features = listing["project"][0]["features"].to_string();
    assert!(
        features.contains("web:console")
            && !features.contains("repeat")
            && !features.contains("(reach)"),
        "an executable is not rooted at its program:\n{stdout}"
    );

    let (ok, stdout, stderr) = providers(&project, &["--profile", "gtk"]);
    assert!(
        ok && stdout.is_empty(),
        "the filter read products outside it:\n{stdout}{stderr}"
    );

    let (ok, stdout, stderr) = providers(
        &project,
        &["--product", "windows", "--profile", "windows", "--json"],
    );
    assert!(ok, "{stdout}{stderr}");
    let listing: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
    let arches: Vec<&str> = listing["project"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|row| row["arch"].as_str().expect("an arch"))
        .collect();
    assert_eq!(arches, ["x86_64", "aarch64"], "{stdout}");

    // A jar is for every architecture: the listing names none for it.
    let (ok, stdout, stderr) = providers(&project, &["--product", "jar", "--json"]);
    assert!(ok, "{stdout}{stderr}");
    let listing: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
    assert!(listing["project"][0]["arch"].is_null(), "{stdout}");
    let (ok, stdout, stderr) = providers(&project, &["--product", "jar"]);
    assert!(ok, "{stdout}{stderr}");
    assert!(stdout.contains("(jvm, jvm)"), "{stdout}");
}

/// `nts hir --prepared` prepares with the loop `--profile` resolves, as the
/// emitters do: under the gtk profile a callback's return to `GLib`'s loop is
/// a checkpoint, so an `async` callback bridged to C is accepted, and under
/// the native profile, the control, the same program is refused (NTS2006).
#[test]
fn prepared_hir_takes_the_profiles_callback_checkpoint() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = native_fixture("prepared-hir-checkpoint");
    std::fs::write(
        project.join("native/digest.h"),
        "#ifndef PROBE_DIGEST_H\n#define PROBE_DIGEST_H\n\
         void each_upto(void (*f)(int, void *), void *data, int upto);\n#endif\n",
    )
    .expect("the header");
    std::fs::write(
        project.join("native/digest.c"),
        "#include \"digest.h\"\nvoid each_upto(void (*f)(int, void *), void *data, int upto) \
         { for (int n = 1; n <= upto; n++) f(n, data); }\n",
    )
    .expect("the body");
    std::fs::create_dir_all(project.join("types")).expect("types");
    std::fs::write(
        project.join("types/digest.d.ts"),
        "/**\n * @ntsHeader \"digest.h\"\n */\ndeclare module \"c:digest\" {\n\
           import type { ScopedClosure } from \"c:types\";\n\
           import type { c_int } from \"@nts/scalars\";\n\
           export function each_upto(f: ScopedClosure<(n: c_int) => void>, upto: c_int): void;\n\
         }\n",
    )
    .expect("the declaration");
    std::fs::write(
        project.join("src/main.ts"),
        "import { each_upto } from \"c:digest\";\nimport type { c_int } from \"@nts/scalars\";\n\
         let seen = 0;\nexport function count(): number {\n\
           each_upto(async (n) => {\n    await 0;\n    seen += n;\n  }, 3 as c_int);\n\
           return seen;\n}\n",
    )
    .expect("an async callback bridged to C");
    let refusals = |profile: &str| {
        let output = output_of(
            Command::new(env!("CARGO_BIN_EXE_nts"))
                .arg("hir")
                .arg(project.join("tsconfig.json"))
                .args([
                    "--no-acquire",
                    "--prepared",
                    "--backend",
                    "c",
                    "--profile",
                    profile,
                ]),
        )
        .expect("running nts hir");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (text.matches("NTS2006").count(), text)
    };
    let (refused, text) = refusals("gtk");
    assert_eq!(
        refused, 0,
        "the gtk profile's checkpoint was dropped:\n{text}"
    );
    let (refused, text) = refusals("native");
    assert!(
        refused > 0,
        "the control bridged without a checkpoint:\n{text}"
    );
}

/// What a product reaches starts at the evaluation `module#init` runs: a
/// module only an `import()` reaches is evaluated where a reached `import()`
/// asks, so one only an uncalled export imports adds nothing. The control
/// differs in one line, a module-scope `import()` of the same module.
#[test]
fn a_module_only_an_uncalled_import_reaches_is_not_listed() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = fixture(
        "providers-lazy-module",
        "import { defineConfig, app } from \"@nts/config\";\n\
         export default defineConfig({ products: {\n\
           probe: app.cli({ entry: \"./src/main.ts\", backend: \"c\" }),\n\
         } });\n",
    );
    std::fs::write(
        project.join("src/thrower.ts"),
        "export const before = 1;\nthrow new RangeError(\"thrower failed\");\n",
    )
    .expect("a module whose evaluation throws");
    let main = format!(
        "{ENTRY}export async function later(): Promise<number> {{\n\
           return (await import(\"./thrower.ts\")).before;\n\
         }}\n"
    );
    std::fs::write(project.join("src/main.ts"), &main).expect("an uncalled import");
    let (ok, stdout, stderr) = providers(&project, &["--json"]);
    assert!(ok, "{stdout}{stderr}");
    assert!(
        !stdout.contains("es:RangeError"),
        "a module no reached `import()` evaluates was listed:\n{stdout}"
    );

    std::fs::write(
        project.join("src/main.ts"),
        format!("{main}void import(\"./thrower.ts\").catch(() => 0);\n"),
    )
    .expect("a module-scope import");
    let (ok, stdout, stderr) = providers(&project, &["--json"]);
    assert!(ok, "{stdout}{stderr}");
    assert!(
        stdout.contains("es:RangeError"),
        "a reached `import()` did not evaluate its module:\n{stdout}"
    );

    // Options that are no object reject the import before the module is
    // looked for, so it is never evaluated; `{}`, the control, asks for none.
    let with = |options: &str| {
        std::fs::write(
            project.join("src/main.ts"),
            format!(
                "{main}// @ts-expect-error TS2559: a number is not `ImportCallOptions`\n\
                 void import(\"./thrower.ts\", {options}).catch(() => 0);\n"
            ),
        )
        .expect("an import with options");
        providers(&project, &["--json"])
    };
    let (ok, stdout, stderr) = with("23");
    assert!(ok, "{stdout}{stderr}");
    assert!(
        !stdout.contains("es:RangeError"),
        "an import that rejects its options evaluated its module:\n{stdout}"
    );
    std::fs::write(
        project.join("src/main.ts"),
        format!("{main}void import(\"./thrower.ts\", {{}}).catch(() => 0);\n"),
    )
    .expect("an import asking for no attributes");
    let (ok, stdout, stderr) = providers(&project, &["--json"]);
    assert!(ok, "{stdout}{stderr}");
    assert!(
        stdout.contains("es:RangeError"),
        "an import with empty options did not evaluate its module:\n{stdout}"
    );
}

/// A native static library publishing `src/main.ts`, for the listings of
/// [`a_builtin_is_listed_for_the_members_the_program_takes`] and its kin.
fn demand_fixture(name: &str) -> scratch::StdScratchDir {
    fixture(
        name,
        "import { defineConfig, library, target } from \"@nts/config\";\n\
         export default defineConfig({ products: {\n\
           lib: library.staticNative({ entry: \"./src/main.ts\", targets: [target.linux()] }),\n\
         } });\n",
    )
}

/// The project's listing with `source` as its entry.
fn listing_of(project: &Path, source: &str) -> String {
    std::fs::write(project.join("src/main.ts"), source).expect("a builtin read");
    let (ok, stdout, stderr) = providers(project, &[]);
    assert!(ok, "{stdout}{stderr}");
    stdout
}

/// A listing's row for `feature`, or nothing.
fn row_of(listing: &str, feature: &str) -> String {
    listing
        .lines()
        .find(|line| line.trim_start().starts_with(&format!("{feature} ")))
        .unwrap_or_default()
        .to_owned()
}

/// An exported function with `body`, taking a number `n`.
fn subject_returning(body: &str) -> String {
    format!("export function subject(n: number): number {{\n  {body}\n}}\n")
}

fn prepared_c_hir(project: &Path) -> String {
    let output = output_of(
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg("hir")
            .arg(project.join("tsconfig.json"))
            .args(["--no-acquire", "--prepared", "--backend", "c"]),
    )
    .expect("running nts hir");
    let hir = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}{hir}");
    assert!(
        stderr
            .lines()
            .all(|line| line
                == "nts.config.ts: product `lib` publishes what `./src/main.ts` exports"),
        "{stderr}"
    );
    hir.into_owned()
}

const UNPROVIDED_OBJECT_MEMBER: &str = "getOwnPropertySymbols";

fn listing_with_unprovided_object_call(project: &Path, source: &str) -> String {
    // The test uses an own-key array in branches that also return strings.
    let call = format!("(Object.{UNPROVIDED_OBJECT_MEMBER}({{x: 1}}) as unknown as string[])");
    listing_of(project, &source.replace("UNPROVIDED_OWN_KEYS", &call))
}

#[test]
fn providers_follow_lowerings_checked_constant_conditions() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-checked-condition");
    let source =
        include_str!("../../../tests/programs/a-decided-condition-takes-its-arm/src/main.ts")
            .replace(
                "Object.getOwnPropertyNames({ a: 1 })",
                "UNPROVIDED_OWN_KEYS",
            );
    let listing = listing_with_unprovided_object_call(&project, &source);
    assert!(row_of(&listing, "es:Object").is_empty(), "{listing}");
    let hir = prepared_c_hir(&project);
    assert!(hir.contains("nothing refused"), "{hir}");
    for function in ["deadHalfRefuses", "deadArmRefuses"] {
        assert!(hir.contains(&format!("func {function}(")), "{hir}");
    }
    assert!(!hir.contains(UNPROVIDED_OBJECT_MEMBER), "{hir}");

    // Each control switches one guard to the fixture's existing true binding.
    for operator in ["&&", "?"] {
        let live = source.replacen(
            &format!("return no {operator} UNPROVIDED_OWN_KEYS"),
            &format!("return yes {operator} UNPROVIDED_OWN_KEYS"),
            1,
        );
        let listing = listing_with_unprovided_object_call(&project, &live);
        let object = row_of(&listing, "es:Object");
        assert!(
            object.contains("unavailable") && object.contains(UNPROVIDED_OBJECT_MEMBER),
            "{listing}"
        );
        let hir = prepared_c_hir(&project);
        assert!(
            hir.lines()
                .any(|line| line.contains("NTS1001") && line.contains(UNPROVIDED_OBJECT_MEMBER)),
            "{hir}"
        );
    }
}

#[test]
fn providers_follow_arm_selection_in_statement_lowering() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-statement-guards");
    for (branch, reached) in [
        ("if (n && no) return UNPROVIDED_OWN_KEYS;", true),
        ("if (no && n) return UNPROVIDED_OWN_KEYS;", false),
        ("while (no) return UNPROVIDED_OWN_KEYS;", true),
        ("if (no) return UNPROVIDED_OWN_KEYS;", false),
        ("for (; no; UNPROVIDED_OWN_KEYS) {}", true),
        (
            "if (no) { var keep = 0; return UNPROVIDED_OWN_KEYS; }",
            true,
        ),
        (
            "if ((no && UNPROVIDED_OWN_KEYS.length > 0) || n) return ['yes'];",
            true,
        ),
        (
            "if ((no && UNPROVIDED_OWN_KEYS.length > 0) || (n = true)) return ['yes'];",
            false,
        ),
    ] {
        let source = format!(
            "const no = false;\nexport function subject(n: boolean): string[] {{\n  {branch}\n  return ['ok'];\n}}\n"
        );
        let listing = listing_with_unprovided_object_call(&project, &source);
        let object = row_of(&listing, "es:Object");
        let hir = prepared_c_hir(&project);
        if reached {
            assert!(
                object.contains("unavailable") && object.contains(UNPROVIDED_OBJECT_MEMBER),
                "{branch}\n{listing}"
            );
            assert!(
                hir.lines()
                    .any(|line| line.contains("NTS1001") && line.contains(UNPROVIDED_OBJECT_MEMBER)),
                "{branch}\n{hir}"
            );
        } else {
            assert!(object.is_empty(), "{branch}\n{listing}");
            assert!(
                hir.contains("func subject(") && hir.contains("nothing refused"),
                "{branch}\n{hir}"
            );
        }
    }
}

#[test]
fn providers_distinguish_deep_value_chains_from_jump_tests() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-deep-connectives");
    for copies in [15, 16, 24] {
        let expression = format!(
            "false && UNPROVIDED_OWN_KEYS.length > 0{}",
            " && n".repeat(copies)
        );
        let value =
            format!("export function subject(n: boolean): boolean {{ return {expression}; }}");
        let listing = listing_with_unprovided_object_call(&project, &value);
        assert!(
            row_of(&listing, "es:Object").is_empty(),
            "{value}\n{listing}"
        );
        let hir = prepared_c_hir(&project);
        assert!(
            hir.contains("func subject(") && hir.contains("nothing refused"),
            "{value}\n{hir}"
        );

        let test = format!(
            "export function subject(n: boolean): boolean {{ while ({expression}) {{ break; }} return false; }}"
        );
        let listing = listing_with_unprovided_object_call(&project, &test);
        let object = row_of(&listing, "es:Object");
        assert!(
            object.contains("unavailable") && object.contains(UNPROVIDED_OBJECT_MEMBER),
            "{test}\n{listing}"
        );
        let hir = prepared_c_hir(&project);
        assert!(
            hir.lines()
                .any(|line| line.contains("NTS1001") && line.contains(UNPROVIDED_OBJECT_MEMBER)),
            "{test}\n{hir}"
        );
    }
}

#[test]
fn providers_keep_parenthesized_true_loops_unconditional() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-unconditional-loops");
    for template in ["while (CONDITION)", "for (; CONDITION;)"] {
        for (condition, body, reached) in [
            ("true", "{}", false),
            ("(true)", "{}", false),
            ("(true)", "{ break; }", true),
        ] {
            let header = template.replace("CONDITION", condition);
            let source = format!(
                "export function subject(): string[] {{\n  {header} {body}\n  return UNPROVIDED_OWN_KEYS;\n}}\n"
            );
            let listing = listing_with_unprovided_object_call(&project, &source);
            let object = row_of(&listing, "es:Object");
            let hir = prepared_c_hir(&project);
            if reached {
                assert!(
                    object.contains("unavailable") && object.contains(UNPROVIDED_OBJECT_MEMBER),
                    "{source}{listing}"
                );
                assert!(
                    hir.lines()
                        .any(|line| line.contains("NTS1001")
                            && line.contains(UNPROVIDED_OBJECT_MEMBER)),
                    "{source}{hir}"
                );
            } else {
                assert!(object.is_empty(), "{source}{listing}");
                assert!(
                    hir.contains("func subject(") && hir.contains("nothing refused"),
                    "{source}{hir}"
                );
            }
        }
    }
}

#[test]
fn providers_follow_branches_reading_writable_pattern_bindings() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-writable-pattern");
    for binding in [
        "let flag = false",
        "let [flag] = [false]",
        "let { flags: [flag] } = { flags: [false] }",
    ] {
        let source = format!(
            "export function subject(n: number): string[] {{
                {binding};
                flag = false;
                const set = () => {{ flag = n > 0; }};
                set();
                return flag ? UNPROVIDED_OWN_KEYS : ['ok'];
            }}"
        );
        let listing = listing_with_unprovided_object_call(&project, &source);
        let object = row_of(&listing, "es:Object");
        assert!(
            object.contains("unavailable") && object.contains(UNPROVIDED_OBJECT_MEMBER),
            "{source}\n{listing}"
        );
        let hir = prepared_c_hir(&project);
        assert!(
            hir.lines()
                .any(|line| line.contains("NTS1001") && line.contains(UNPROVIDED_OBJECT_MEMBER)),
            "{source}\n{hir}"
        );
    }
}

#[test]
fn providers_keep_arms_reached_through_catch_bindings_and_live_imports() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-catch-and-live-import");
    let reached = |source: &str| {
        let listing = listing_with_unprovided_object_call(&project, source);
        let object = row_of(&listing, "es:Object");
        assert!(
            object.contains("unavailable") && object.contains(UNPROVIDED_OBJECT_MEMBER),
            "{source}\n{listing}"
        );
        let hir = prepared_c_hir(&project);
        assert!(
            hir.lines()
                .any(|line| line.contains("NTS1001") && line.contains(UNPROVIDED_OBJECT_MEMBER)),
            "{source}\n{hir}"
        );
    };

    for write in [
        "const set = () => { flag = n > 0; }; set();",
        "flag = n > 0;",
    ] {
        reached(&format!(
            "export function subject(n: number): string[] {{
                try {{ throw false; }} catch (flag) {{
                    if (flag === false) {{
                        {write}
                        return flag ? UNPROVIDED_OWN_KEYS : ['ok'];
                    }}
                }}
                return ['ok'];
            }}"
        ));
    }

    std::fs::write(
        project.join("src/state.ts"),
        include_str!("../../../tests/programs/a-live-import-a-call-changes/src/state.ts"),
    )
    .expect("live binding module");
    for condition in ["flag", "(flag as boolean)"] {
        reached(&format!(
            "import {{ flag, set }} from './state.js';
            export function subject(n: number): string[] {{
                if (flag === false) {{
                    set(n);
                    return {condition} ? UNPROVIDED_OWN_KEYS : ['ok'];
                }}
                return ['skip'];
            }}"
        ));
    }
    reached(
        "import * as C from './state.js';
        export function subject(n: number): string[] {
            if (C.flag === false) {
                C.set(n);
                return C.flag ? UNPROVIDED_OWN_KEYS : ['ok'];
            }
            return ['skip'];
        }",
    );
}

#[test]
fn providers_keep_folding_proved_immutable_bindings() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-immutable-bindings");
    std::fs::write(project.join("src/state.ts"), "export const flag = false;")
        .expect("immutable binding module");
    std::fs::write(
        project.join("src/forward.ts"),
        "export { flag } from './state.js';\nexport * as C from './state.js';",
    )
    .expect("re-export module");
    for (preamble, setup, condition) in [
        ("", "const [flag] = [false] as const;", "flag"),
        ("import { flag } from './state.js';", "", "flag"),
        ("import { flag } from './forward.js';", "", "flag"),
        ("import * as C from './state.js';", "", "C.flag"),
        ("import * as C from './state.js';", "", "C['flag']"),
        (
            "import * as C from './state.js';",
            "const key = 'flag';",
            "C[key]",
        ),
        ("import { C } from './forward.js';", "", "C.flag"),
        ("import * as R from './forward.js';", "", "R.C.flag"),
        ("enum Switch { On = 1 }", "", "!Switch.On"),
        ("const enum Switch { On = 1 }", "", "!Switch['On']"),
    ] {
        let source = format!(
            "{preamble}\nexport function subject(): string[] {{
                {setup}
                return {condition} ? UNPROVIDED_OWN_KEYS : ['ok'];
            }}"
        );
        let listing = listing_with_unprovided_object_call(&project, &source);
        assert!(
            row_of(&listing, "es:Object").is_empty(),
            "{source}\n{listing}"
        );
        let hir = prepared_c_hir(&project);
        assert!(
            hir.contains("func subject(")
                && hir.contains("nothing refused")
                && !hir.contains(UNPROVIDED_OBJECT_MEMBER),
            "{source}\n{hir}"
        );
    }
}

#[test]
fn providers_require_the_runtime_key_to_select_the_checked_namespace_export() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-checked-namespace-export");
    std::fs::write(
        project.join("src/state.ts"),
        "export const flag = false; export const other = true; export { flag as alias };",
    )
    .expect("namespace module");
    for (key, same_export) in [
        ("'flag'", true),
        ("'alias'", true),
        ("'other'", false),
        ("'missing'", false),
        ("choose()", false),
    ] {
        let listing = listing_with_unprovided_object_call(
            &project,
            &format!(
                "import * as C from './state.js';
                function choose(): 'flag' {{ return 'flag'; }}
                export function subject(): string[] {{
                    const key = {key} as 'flag';
                    return C[key] ? UNPROVIDED_OWN_KEYS : ['ok'];
                }}"
            ),
        );
        let hir = prepared_c_hir(&project);
        let object = row_of(&listing, "es:Object");
        if same_export {
            assert!(object.is_empty(), "{listing}");
            assert!(
                hir.contains("func subject(") && hir.contains("nothing refused"),
                "{hir}"
            );
        } else {
            assert!(
                object.contains("unavailable") && object.contains(UNPROVIDED_OBJECT_MEMBER),
                "{listing}"
            );
            assert!(
                hir.lines().any(|line| {
                    line.contains("NTS1001") && line.contains(UNPROVIDED_OBJECT_MEMBER)
                }),
                "{key}\n{hir}"
            );
        }
    }
}

#[test]
fn providers_and_lowering_agree_on_an_aliased_property_guard() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-aliased-property-guard");
    let source = "export function subject(n: number): string[] {\n\
      const state = {flag: false};\n\
      state.flag = false;\n\
      const alias = state;\n\
      alias.flag = n > 0;\n\
      return state.flag ? UNPROVIDED_OWN_KEYS : ['ok'];\n\
      }";
    let listing = listing_with_unprovided_object_call(&project, source);
    let object = row_of(&listing, "es:Object");
    let hir = prepared_c_hir(&project);
    assert!(
        object.contains("unavailable") && object.contains(UNPROVIDED_OBJECT_MEMBER),
        "{listing}"
    );
    assert!(
        hir.lines()
            .any(|line| line.contains("NTS1001") && line.contains(UNPROVIDED_OBJECT_MEMBER)),
        "{hir}"
    );
}

/// A listed builtin is resolved for what the program takes of it: `Date.now`
/// is a member the compiler's claim for `es:Date` leaves out, so no provider
/// covers it; the control, a constructed date's `getTime`, is covered.
#[test]
fn a_builtin_is_listed_for_the_members_the_program_takes() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-demand");
    let listed = |feature: &str, read: &str| {
        row_of(
            &listing_of(
                &project,
                &subject_returning(&format!("return {read} ? 1 : 0;")),
            ),
            feature,
        )
    };
    let now = listed("es:Date", "Date.now()");
    assert!(
        now.contains("unavailable")
            && now.contains("@nts/compiler")
            && now.contains("does not cover `now`"),
        "`Date.now` was listed as provided, or without the member: {now}"
    );
    let constructed = listed("es:Date", "new Date(1).getTime()");
    assert!(
        constructed.contains("@nts/compiler by"),
        "a constructed date's `getTime` was not provided: {constructed}"
    );
    // A primitive taken as a value has no surface for the program to reach.
    let infinity = listed("es:Infinity", "Infinity");
    assert!(
        infinity.contains("@nts/compiler by"),
        "`Infinity` read as a value was not provided: {infinity}"
    );
    // A well-known symbol naming a member is the compiler's key; read
    // anywhere else, it is a member of `Symbol` the claim does not list.
    let keyed = listed(
        "es:Symbol",
        "[...new (class { *[Symbol.iterator](): Generator<number> { yield 1; } })()].length",
    );
    assert!(
        keyed.contains("@nts/compiler by"),
        "a member named by `Symbol.iterator` was not provided: {keyed}"
    );
    let read = listed("es:Symbol", "String(Symbol.iterator).length");
    assert!(
        read.contains("does not cover `iterator`"),
        "`Symbol.iterator` read as a value was listed as provided: {read}"
    );
}

/// A claimed method covers its calls, not the method taken as a value, and a
/// data member's read is its ordinary use. The value wrappers lowering sees
/// through change nothing.
#[test]
fn a_claimed_method_covers_its_calls_through_the_wrappers_lowering_sees_through() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-method-takes");
    let math = |body: &str| row_of(&listing_of(&project, &subject_returning(body)), "es:Math");
    let called = math("return Math.floor(n);");
    assert!(
        called.contains("@nts/compiler by"),
        "`Math.floor(n)` was not provided: {called}"
    );
    let taken = math("const f = Math.floor;\n  return f(n);");
    assert!(
        taken.contains("unavailable") && taken.contains("does not cover `floor` read as a value"),
        "`Math.floor` taken as a value was listed as provided: {taken}"
    );
    let constant = math("return Math.PI * n;");
    assert!(
        constant.contains("@nts/compiler by"),
        "`Math.PI` was not provided: {constant}"
    );
    // The checked-in reduction whose prepared HIR refuses both namespaces'
    // methods taken as values (lines 44 and 53).
    let patched = listing_of(
        &project,
        include_str!("../../../tests/refusals/a-patched-builtin-namespace-member/src/main.ts"),
    );
    for (feature, member) in [("es:Math", "floor"), ("es:JSON", "stringify")] {
        let line = row_of(&patched, feature);
        assert!(
            line.contains("unavailable")
                && line.contains(&format!("does not cover `{member}` read as a value")),
            "{feature}'s `{member}` taken as a value was listed as provided: {line}"
        );
    }
    let plain = listing_of(&project, &subject_returning("return Math.floor(n);"));
    for wrapped in [
        "return (Math as Math).floor(n);",
        "return (Math satisfies Math).floor(n);",
        "return Math!.floor(n);",
        "return (<Math>Math).floor(n);",
        "return (Math.floor as (x: number) => number)(n);",
    ] {
        assert_eq!(
            listing_of(&project, &subject_returning(wrapped)),
            plain,
            "{wrapped}"
        );
    }
}

#[test]
fn providers_take_function_typed_member_reads_but_not_writes() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-member-write");
    let math = |expression| {
        let body = format!("let f = (x: number) => x; {expression}; return f(n);");
        row_of(&listing_of(&project, &subject_returning(&body)), "es:Math")
    };
    for assignment in [
        "Math.floor = f",
        "(Math[\"floor\"]) = f",
        "[Math.floor] = [f]",
        "({ f: Math.floor } = { f })",
        "for (Math.floor of [f]) {}",
        "([{ f: Math.floor }] = [{ f }])",
        "f = (Math as { floor: any }).floor",
    ] {
        let row = math(assignment);
        assert!(row.contains("@nts/compiler by"), "{assignment}: {row}");
    }
    for read in [
        "f = Math.floor",
        "f = (Math[\"floor\"])",
        "[f] = [Math.floor]",
        "({ f } = { f: Math.floor })",
        "for (f of [Math.floor]) {}",
        "([{ f }] = [{ f: Math.floor }])",
        "[f = Math.floor] = []",
        "f = (Math as { floor: (x: number) => number }).floor",
    ] {
        let row = math(read);
        assert!(
            row.contains("does not cover `floor` read as a value"),
            "{read}: {row}"
        );
    }
}

#[test]
fn providers_list_only_the_function_members_lowering_supplies() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-function-members");
    let listing = |member| {
        listing_of(
            &project,
            &format!(
                "export function subject(n: number) {{ const f = (x: number) => x + n; return f.{member}; }}\n"
            ),
        )
    };
    let supported = listing("name");
    assert!(
        row_of(&supported, "es:Function").contains("@nts/compiler by"),
        "{supported}"
    );
    let hir = prepared_c_hir(&project);
    assert!(
        hir.contains("func subject(") && hir.contains("nothing refused"),
        "{hir}"
    );

    let unsupported = listing("length");
    let row = row_of(&unsupported, "es:Function");
    assert!(
        row.contains("unavailable") && row.contains("does not cover `prototype.length`"),
        "{unsupported}"
    );
    let hir = prepared_c_hir(&project);
    assert!(hir.contains("NTS1001") && hir.contains("`length`"), "{hir}");
}

#[test]
fn providers_list_function_members_with_strict_bind_call_apply() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-function-calls");
    for expression in [
        "f.call(null, 1)",
        "f.apply(null, [1])",
        "f.bind(null, 1)()",
        "f.name",
    ] {
        let source = format!(
            "export function subject(n: number) {{ const f = (x: number) => x + n; return {expression}; }}\n"
        );
        let listing = listing_of(&project, &source);
        let hir = prepared_c_hir(&project);
        assert!(
            hir.contains("func subject(") && hir.contains("nothing refused"),
            "{expression}: {hir}"
        );
        assert!(
            row_of(&listing, "es:Function").contains("@nts/compiler by"),
            "{expression}: {listing}"
        );
    }
}

#[test]
fn providers_list_es_function_members_alongside_package_augmentation() {
    if !available() {
        skip("node, clang and nm");
        return;
    }
    let project = demand_fixture("providers-function-augmentation");
    let config_file = project.join("tsconfig.json");
    let mut config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&config_file).expect("fixture config"))
            .expect("fixture config JSON");
    config["compilerOptions"]["types"] = serde_json::json!(["extension"]);
    config["compilerOptions"]["strictBindCallApply"] = true.into();
    std::fs::write(config_file, config.to_string()).expect("fixture config with augmentation");
    let extension = project.join("node_modules/@types/extension");
    std::fs::create_dir_all(&extension).expect("package directory");
    std::fs::write(
        extension.join("index.d.ts"),
        "interface CallableFunction { packageMethod(): number }",
    )
    .expect("package declaration");

    let features = |expression| {
        std::fs::write(
            project.join("src/main.ts"),
            format!(
                "declare global {{ interface CallableFunction {{ sourceMethod(): number }} }}\n\
                 export function subject(f: (x: number) => number) {{ return {expression}; }}\n"
            ),
        )
        .expect("entry with source augmentation");
        let (ok, stdout, stderr) = providers(&project, &["--json"]);
        assert!(ok, "{expression}: {stdout}{stderr}");
        let listing: serde_json::Value = serde_json::from_str(&stdout).expect("provider listing");
        listing["project"][0]["features"].clone()
    };
    let package_only = features("f.packageMethod()");
    assert_eq!(package_only.as_array().expect("feature rows").len(), 1);
    assert_eq!(package_only[0]["feature"], "host:loop");
    let builtin = features("f.call(null, 1)");
    assert!(
        builtin
            .as_array()
            .expect("feature rows")
            .iter()
            .any(|row| row["feature"] == "es:Function"
                && row["answer"]
                    .as_str()
                    .is_some_and(|answer| answer.starts_with("@nts/compiler by"))),
        "{builtin}"
    );
    for expression in [
        "f.call(null, 1) + f.packageMethod()",
        "f.packageMethod() + f.call(null, 1)",
    ] {
        assert_eq!(features(expression), builtin, "{expression}");
    }
}

/// The Demo library's header, for [`gir_library`].
const DEMO_HEADER: &str = "#ifndef DEMO_H\n#define DEMO_H\n#include <stddef.h>\n#include <stdint.h>\n\
         typedef struct demo_thing_impl DemoThing;\n\
         typedef void (*DemoTick)(DemoThing *thing, void *user_data);\n\
         typedef enum { DEMO_FLAG_A = 1, DEMO_FLAG_HIGH = (int)(1u << 31) } DemoFlags;\n\
         DemoThing *demo_thing_new(const char *name);\n\
         int demo_thing_count(const DemoThing *thing);\n\
         int demo_label_is_null(const char *label);\n\
         unsigned int demo_on_tick(DemoThing *thing, DemoTick tick, void *user_data, void (*notify)(void *));\n\
         void demo_flags(DemoFlags flags);\n\
         long demo_wrong(int x);\n\
         void demo_thing_size(const DemoThing *thing, int *width, int *height);\n\
         void demo_thing_name(const DemoThing *thing, char **name);\n\
         int demo_count_args(int argc, char **argv);\n\
         char **demo_split(const char *text);\n\
         int demo_checksum(const uint8_t *data, size_t length);\n\
         int demo_sum(const int *values, int length);\n\
         typedef struct _DemoWidget { int size; } DemoWidget;\n\
         typedef struct _DemoWidgetClass { long (*wrong)(DemoWidget *widget); int (*measure)(DemoWidget *widget, int for_size); } DemoWidgetClass;\n\
         unsigned long demo_widget_get_type(void);\n\
         #endif\n";

/// The C behind [`DEMO_HEADER`].
const DEMO_SOURCE: &str = "#include <demo.h>\n#include <stdlib.h>\n#include <string.h>\n\
         struct demo_thing_impl { int count; };\n\
         DemoThing *demo_thing_new(const char *name) { DemoThing *t = malloc(sizeof *t); t->count = (int)strlen(name); return t; }\n\
         int demo_thing_count(const DemoThing *thing) { return thing->count; }\n\
         int demo_label_is_null(const char *label) { return label == NULL; }\n\
         unsigned int demo_on_tick(DemoThing *thing, DemoTick tick, void *user_data, void (*notify)(void *)) { tick(thing, user_data); notify(user_data); return 1; }\n\
         void demo_flags(DemoFlags flags) { (void)flags; }\n\
         long demo_wrong(int x) { return x; }\n\
         void demo_thing_size(const DemoThing *thing, int *width, int *height) { *width = thing->count; if (height) *height = 2 * thing->count; }\n\
         static char demo_name[] = \"thing\";\n\
         void demo_thing_name(const DemoThing *thing, char **name) { (void)thing; *name = demo_name; }\n\
         int demo_count_args(int argc, char **argv) { return argv == NULL ? -1 : argc; }\n\
         char **demo_split(const char *text) { (void)text; return NULL; }\n\
         int demo_checksum(const uint8_t *data, size_t length) { int sum = 0; for (size_t i = 0; i < length; i++) sum += data[i]; return sum; }\n\
         int demo_sum(const int *values, int length) { int sum = 0; for (int i = 0; i < length; i++) sum += values[i]; return sum; }\n\
         unsigned long demo_widget_get_type(void) { return 1; }\n";

/// A class with a class struct, for [`demo_gir`]: two virtual functions, one
/// whose GIR agrees with the header and one, `wrong`, whose GIR does not.
const DEMO_WIDGET_GIR: &str = r#"    <class name="Widget" c:type="DemoWidget" glib:type-name="DemoWidget" glib:get-type="demo_widget_get_type" glib:type-struct="WidgetClass">
      <virtual-method name="measure">
        <return-value><type name="gint" c:type="int"/></return-value>
        <parameters>
          <instance-parameter name="widget"><type name="Widget" c:type="DemoWidget*"/></instance-parameter>
          <parameter name="for_size"><type name="gint" c:type="int"/></parameter>
        </parameters>
      </virtual-method>
      <virtual-method name="wrong">
        <return-value><type name="gint" c:type="gint"/></return-value>
        <parameters>
          <instance-parameter name="widget"><type name="Widget" c:type="DemoWidget*"/></instance-parameter>
        </parameters>
      </virtual-method>
    </class>
    <record name="WidgetClass" c:type="DemoWidgetClass" glib:is-gtype-struct-for="Widget"/>
"#;

/// The Demo library's GIR, for [`gir_library`]: `high` is the flags' high
/// member as GIR writes it.
/// A scalar-element array with its length after it, for [`demo_gir`].
const DEMO_SUM_GIR: &str = r#"    <function name="sum" c:identifier="demo_sum">
      <return-value><type name="gint" c:type="int"/></return-value>
      <parameters>
        <parameter name="values" transfer-ownership="none">
          <array length="1" zero-terminated="0" c:type="const int*"><type name="gint"/></array>
        </parameter>
        <parameter name="length" transfer-ownership="none"><type name="gint" c:type="int"/></parameter>
      </parameters>
    </function>
"#;

fn demo_gir(high: &str) -> String {
    let widget = DEMO_WIDGET_GIR;
    let sum = DEMO_SUM_GIR;
    format!(
        r#"<?xml version="1.0"?>
<repository version="1.2" xmlns="http://www.gtk.org/introspection/core/1.0"
            xmlns:c="http://www.gtk.org/introspection/c/1.0"
            xmlns:glib="http://www.gtk.org/introspection/glib/1.0">
  <package name="demo"/>
  <c:include name="demo.h"/>
  <namespace name="Demo" version="1.0">
    <record name="Thing" c:type="DemoThing">
      <constructor name="new" c:identifier="demo_thing_new">
        <return-value transfer-ownership="full"><type name="Thing" c:type="DemoThing*"/></return-value>
        <parameters><parameter name="name"><type name="utf8" c:type="const char*"/></parameter></parameters>
      </constructor>
      <method name="count" c:identifier="demo_thing_count">
        <return-value><type name="gint" c:type="int"/></return-value>
        <parameters><instance-parameter name="thing"><type name="Thing" c:type="const DemoThing*"/></instance-parameter></parameters>
      </method>
      <method name="on_tick" c:identifier="demo_on_tick">
        <return-value><type name="guint" c:type="unsigned int"/></return-value>
        <parameters>
          <instance-parameter name="thing"><type name="Thing" c:type="DemoThing*"/></instance-parameter>
          <parameter name="tick" scope="notified" closure="1" destroy="2"><type name="Tick" c:type="DemoTick"/></parameter>
          <parameter name="user_data" nullable="1"><type name="gpointer" c:type="void*"/></parameter>
          <parameter name="notify" scope="async"><type name="GLib.DestroyNotify" c:type="GDestroyNotify"/></parameter>
        </parameters>
      </method>
      <method name="size" c:identifier="demo_thing_size">
        <return-value><type name="none" c:type="void"/></return-value>
        <parameters>
          <instance-parameter name="thing"><type name="Thing" c:type="const DemoThing*"/></instance-parameter>
          <parameter name="width" direction="out" caller-allocates="0" transfer-ownership="full"><type name="gint" c:type="int*"/></parameter>
          <parameter name="height" direction="out" caller-allocates="0" transfer-ownership="full" optional="1"><type name="gint" c:type="int*"/></parameter>
        </parameters>
      </method>
      <method name="name" c:identifier="demo_thing_name">
        <return-value><type name="none" c:type="void"/></return-value>
        <parameters>
          <instance-parameter name="thing"><type name="Thing" c:type="const DemoThing*"/></instance-parameter>
          <parameter name="name" direction="out" caller-allocates="0" transfer-ownership="none"><type name="utf8" c:type="char**"/></parameter>
        </parameters>
      </method>
    </record>
{widget}    <callback name="Tick" c:type="DemoTick">
      <return-value><type name="none" c:type="void"/></return-value>
      <parameters>
        <parameter name="thing"><type name="Thing" c:type="DemoThing*"/></parameter>
        <parameter name="user_data" closure="1"><type name="gpointer" c:type="void*"/></parameter>
      </parameters>
    </callback>
    <bitfield name="Flags" c:type="DemoFlags">
      <member name="a" value="1" c:identifier="DEMO_FLAG_A"/>
      <member name="high" value="{high}" c:identifier="DEMO_FLAG_HIGH"/>
    </bitfield>
    <function name="label_is_null" c:identifier="demo_label_is_null">
      <return-value><type name="gint" c:type="int"/></return-value>
      <parameters><parameter name="label" nullable="1"><type name="utf8" c:type="const char*"/></parameter></parameters>
    </function>
    <function name="flags" c:identifier="demo_flags">
      <return-value><type name="none" c:type="void"/></return-value>
      <parameters><parameter name="flags"><type name="Flags" c:type="DemoFlags"/></parameter></parameters>
    </function>
    <function name="count_args" c:identifier="demo_count_args">
      <return-value><type name="gint" c:type="int"/></return-value>
      <parameters>
        <parameter name="argc" transfer-ownership="none"><type name="gint" c:type="int"/></parameter>
        <parameter name="argv" transfer-ownership="none" nullable="1">
          <array length="0" zero-terminated="0" c:type="char**"><type name="utf8"/></array>
        </parameter>
      </parameters>
    </function>
    <function name="split" c:identifier="demo_split">
      <return-value transfer-ownership="full">
        <array c:type="gchar**"><type name="utf8"/></array>
      </return-value>
      <parameters><parameter name="text" transfer-ownership="none"><type name="utf8" c:type="const char*"/></parameter></parameters>
    </function>
    <function name="checksum" c:identifier="demo_checksum">
      <return-value><type name="gint" c:type="int"/></return-value>
      <parameters>
        <parameter name="data" transfer-ownership="none">
          <array length="1" zero-terminated="0" c:type="const guint8*"><type name="guint8"/></array>
        </parameter>
        <parameter name="length" transfer-ownership="none"><type name="gsize" c:type="gsize"/></parameter>
      </parameters>
    </function>
{sum}    <function name="wrong" c:identifier="demo_wrong">
      <return-value><type name="gint" c:type="gint"/></return-value>
      <parameters><parameter name="x"><type name="gint" c:type="int"/></parameter></parameters>
    </function>
    <function name="missing" c:identifier="demo_missing">
      <return-value><type name="gint" c:type="gint"/></return-value>
    </function>
  </namespace>
</repository>
"#
    )
}

/// A small library with the shapes `bind-gir` decides on, laid out the way a
/// real one is: a header, the C behind it, a `.pc` whose `Cflags` reach the
/// header, and a GIR describing it. Written to `root`; the GIR goes in
/// `root/gir`, the `.pc` in `root/pc`.
///
/// Two things are wrong on purpose. `DemoThing`'s struct tag is not the
/// `_DemoThing` convention, so a binder that assumed it would declare a
/// different struct; and the GIR claims `demo_wrong` returns a `gint` where
/// the header says `long`, which only a check against the header can catch.
/// A third, `demo_missing`, is in the GIR and in no header -- a declaration
/// the binding would otherwise supply itself, and so always agree with.
fn gir_library(root: &Path, flag_signed: bool) {
    let include = root.join("include");
    for dir in [
        &include,
        &root.join("gir"),
        &root.join("pc"),
        &root.join("native"),
    ] {
        std::fs::create_dir_all(dir).expect("the fixture's directories");
    }
    std::fs::write(include.join("demo.h"), DEMO_HEADER).expect("the header");
    std::fs::write(root.join("native/demo.c"), DEMO_SOURCE).expect("the library");
    std::fs::write(
        root.join("pc/demo.pc"),
        format!(
            "Name: demo\nDescription: a fixture\nVersion: 1.0\nCflags: -I{}\nLibs:\n",
            include.display()
        ),
    )
    .expect("the pkg-config file");
    // The flags' high member as GIR writes it: unsigned, although the header
    // made it an `int`. Which spelling is right is the compiler's answer.
    let high = if flag_signed {
        "2147483648"
    } else {
        "1073741824"
    };
    std::fs::write(root.join("gir/Demo-1.0.gir"), demo_gir(high)).expect("the GIR");
}

/// `nts bind-gir` writes what the headers confirm and drops, with the header's
/// words, what they contradict.
///
/// Each assertion is a decision the binder could get wrong in a way that still
/// produces a plausible file: the struct tag read from the header rather than
/// guessed, `const` kept, a callback's context and destroy function hidden,
/// a nullable string, a string C writes into an out slot copied by the
/// values form, an enum signed because the compiler says so although GIR's
/// value looks unsigned -- and `demo_wrong`, whose GIR is false about the
/// header, absent from the binding and named in the report.
#[test]
fn bind_gir_writes_what_the_headers_confirm_and_drops_what_they_contradict() {
    let pkg_config = Command::new("pkg-config").arg("--version").output();
    if !available() || !pkg_config.is_ok_and(|o| o.status.success()) {
        skip("node, clang, nm and pkg-config");
        return;
    }
    let root = scratch::StdScratchDir::in_std_target("bind-gir-demo");
    gir_library(&root, true);
    let out = root.join("out");
    let run = Command::new(env!("CARGO_BIN_EXE_nts"))
        .args(["bind-gir", "Demo-1.0", "--gir-dir"])
        .arg(root.join("gir"))
        .arg("--out")
        .arg(&out)
        .env("PKG_CONFIG_PATH", root.join("pc"))
        .output()
        .expect("running nts bind-gir");
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let binding = std::fs::read_to_string(out.join("Demo-1.0.d.ts")).expect("the binding");
    for expected in [
        "export type DemoThing = Class<\"demo_thing_impl\"> & DemoThingMethods;",
        // GIR's methods, as methods of the handle: `thing.count()` is
        // `demo_thing_count(thing)`, its instance `this`.
        "     * @ntsSymbol demo_thing_count\n     */\n    count(this: Const<DemoThing>): c_int;",
        "  export type DemoThingMethods = DemoThingOwnMethods;",
        "export function demo_thing_new(name: string): DemoThing;",
        "export function demo_thing_count(thing: Const<DemoThing>): c_int;",
        "export function demo_on_tick(thing: DemoThing, tick: Closure<(thing: DemoThing) => void>): c_uint;",
        "export function demo_label_is_null(label: string | null): c_int;",
        // A bitfield's flags, which a caller may leave out: none is `0`. The
        // enum is declared in the module by its GIR name and aliased by its
        // C name, which is what the signature spells.
        "   * @ntsDefault flags=0\n   */\n  export function demo_flags(flags?: CEnum<DemoFlags, c_int>): void;",
        "  export type DemoFlags = Flags;",
        // Out parameters: a slot each, both stack storage the callee may not
        // keep, and the optional one left out unless a slot is given.
        "   * @ntsNoEscape width\n   * @ntsNoEscape height\n   * @ntsDefault height=null\n   */\n  \
         export function demo_thing_size(thing: Const<DemoThing>, width: Ptr<c_int>, height?: Ptr<c_int> | null): void;",
        // Bytes borrowed in place, their length after them and hidden.
        "   * @ntsNoEscape data\n   */\n  \
         export function demo_checksum(data: Counted<CBytes<\"const uint8_t\">, AsNumber<c_size_t>, \"after\">): c_int;",
        // Scalar elements borrowed in place as a typed array, counted.
        "   * @ntsNoEscape values\n   */\n  \
         export function demo_sum(values: Counted<CElements<Int32Array, \"const int32_t\">, c_int, \"after\">): c_int;",
        // A returned `gchar **` the caller frees.
        "   * @ntsFree g_strfreev\n   */\n  export function demo_split(text: string): string[];",
        // `argc` before `argv`: hidden, and filled from the array.
        "   * @ntsNoEscape argv\n   */\n  \
         export function demo_count_args(argv: Counted<CStrings<\"char\">, c_int, \"before\"> | null): c_int;",
    ] {
        assert!(
            binding.contains(expected),
            "missing `{expected}` from:\n{binding}"
        );
    }
    // The same out parameters returned, as GJS returns them: an overload
    // declared before the method, bodied by a wrapper in the companion
    // module, which passes both slots -- the optional one too, since a
    // caller asking for the values wants every one.
    assert!(
        binding.contains(
            "     * @ntsCall demo_thing_size_values\n     */\n    \
             size(this: Const<DemoThing>): [c_int, c_int];\n    /**\n     * @ntsNoEscape width"
        ),
        "no values form before `size`:\n{binding}"
    );
    let values = std::fs::read_to_string(out.join("Demo-1.0.values.ts")).expect("the companion");
    assert!(
        values.contains(
            "export function demo_thing_size_values(thing: Const<DemoThing>): [c_int, c_int] {\n  \
             const width = local<c_int>();\n  const height = local<c_int>();\n  \
             demo_thing_size(thing, width, height);\n  return [width[0], height[0]];\n}"
        ),
        "no values wrapper for `demo_thing_size`:\n{values}"
    );
    assert!(
        !values.contains("demo_thing_count_values"),
        "a method with no out parameter has a values form:\n{values}"
    );
    // A virtual function: its class struct's member, with no symbol, at the
    // offset clang gives (8: `wrong` is first), written as the `vfunc_` method
    // a subclass overrides -- and checked
    // against the member's type in the header as a function is against its
    // prototype, so GIR's `gint` for a `long` member is refused.
    assert!(
        binding.contains(
            "     * @ntsVfunc DemoWidgetClass measure 8\n     */\n    vfunc_measure(this: DemoWidget, for_size: c_int): c_int;"
        ),
        "no `vfunc_measure`:\n{binding}"
    );
    assert!(
        !binding.contains("vfunc_wrong"),
        "a virtual function the header contradicts was kept:\n{binding}"
    );
    assert!(
        !binding.contains("export function DemoWidgetClass_"),
        "a virtual function was exported as a function:\n{binding}"
    );
    assert!(
        !binding.contains("demo_wrong"),
        "a declaration the header contradicts was kept:\n{binding}"
    );
    let refused = std::fs::read_to_string(out.join("Demo-1.0.refused.txt")).expect("the report");
    assert!(
        refused
            .lines()
            .any(|line| line.starts_with("demo_wrong\t") && line.contains("the header disagrees")),
        "demo_wrong was not reported as contradicted:\n{refused}"
    );
    assert!(
        !binding.contains("demo_missing"),
        "a function no header declares was kept:\n{binding}"
    );
    assert!(
        refused
            .lines()
            .any(|line| line == "demo_missing\tdeclared by none of the headers GIR names"),
        "demo_missing was not reported as undeclared:\n{refused}"
    );
    assert!(
        refused
            .lines()
            .any(|line| line.starts_with("DemoWidgetClass_wrong\t")
                && line.contains("the header disagrees")),
        "the contradicted virtual function was not reported as one:\n{refused}"
    );
    // The static string `demo_thing_name` writes, borrowed: copied by the
    // values form, and not freed.
    assert!(
        !refused.contains("demo_thing_name") && binding.contains("@ntsCall demo_thing_name_values"),
        "a string out parameter was not copied:\n{refused}"
    );
}

/// `nts build` binds a `c:Name-Version` import from GIR into the platform
/// store, links it into the project, reuses it while nothing it was made from
/// changed, and binds again when the GIR does.
#[test]
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn a_gir_import_is_bound_by_the_build_and_rebound_when_its_gir_changes() {
    let pkg_config = Command::new("pkg-config").arg("--version").output();
    if !available() || !pkg_config.is_ok_and(|o| o.status.success()) {
        skip("node, clang, nm and pkg-config");
        return;
    }
    let project = fixture(
        "build-gir-import",
        "import { defineConfig, app, sources } from \"@nts/config\";\n\
         export default defineConfig({\n\
         \x20 products: { tool: app.cli({ entry: \"./src/main.ts\", backend: \"c\" }) },\n\
         \x20 native: [sources({ dir: \"native\" })],\n\
         \x20 dependencies: { \"linux-gnu\": { from: \"pkg-config\", packages: [\"demo\"] } },\n\
         });\n",
    );
    gir_library(&project, true);
    std::fs::write(
        project.join("src/main.ts"),
        "import { demo_label_is_null, demo_thing_count, demo_thing_new } from \"c:Demo-1.0\";\n\
         function main(): number {\n\
         \x20 return demo_thing_count(demo_thing_new(\"four\")) * 10 + demo_label_is_null(null);\n\
         }\n\
         export const answer = main();\n",
    )
    .expect("the program");
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository");
    std::fs::write(
        project.join("tsconfig.json"),
        format!(
            r#"{{"extends":{:?},"compilerOptions":{{"noEmit":false}},"include":["src","types",{:?}]}}"#,
            repo.join("tsconfig.fixtures.json").to_string_lossy(),
            repo.join("runtime/native/libc.d.ts").to_string_lossy(),
        ),
    )
    .expect("tsconfig");
    // A store of the test's own, so that what is found there is this
    // test's doing.
    let store = project.join("store");
    // `nts <command>` on the project, with its GIR, pkg-config and store.
    let nts = |binary: &Path, command: &str| {
        let mut nts = Command::new(binary);
        nts.arg(command)
            .arg(project.join("tsconfig.json"))
            .env("PKG_CONFIG_PATH", project.join("pc"))
            .env("GI_GIR_PATH", project.join("gir"))
            .env("NTS_TYPES_ROOT", &store);
        nts
    };
    let build_with = |binary: &Path| {
        let output = output_of(&mut nts(binary, "build")).expect("running nts build");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
        stdout
    };
    let build = || build_with(Path::new(env!("CARGO_BIN_EXE_nts")));
    // The store's entries, each `identity/version/inputs` with the time its
    // manifest was written: an entry made again is a new key, or the same
    // key rewritten.
    let entries = || -> Vec<(std::path::PathBuf, std::time::SystemTime)> {
        let mut found = Vec::new();
        let children = |dir: &Path| {
            std::fs::read_dir(dir)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
        };
        for identity in children(&store) {
            for version in children(&identity) {
                for key in children(&version) {
                    if let Ok(modified) =
                        std::fs::metadata(key.join("manifest.json")).and_then(|m| m.modified())
                    {
                        found.push((key, modified));
                    }
                }
            }
        }
        found
    };
    // What an older `nts` generated into the project, stamped as its own: a
    // module of the same name, which the checker would find instead of the
    // store's, with nothing to say it is stale.
    let old = project.join("types/gir");
    std::fs::create_dir_all(&old).expect("the old bindings' directory");
    std::fs::write(old.join(".nts-stamp"), "root Demo-1.0\n").expect("the old stamp");
    std::fs::write(
        old.join("Demo-1.0.d.ts"),
        "declare module \"c:Demo-1.0\" {}\n",
    )
    .expect("the old binding");
    let _ = std::fs::remove_dir_all(&store);
    build();
    assert!(
        !old.exists(),
        "the bindings an older nts generated into the project were left to shadow the store's"
    );
    let first = entries();
    assert_eq!(
        first.len(),
        1,
        "the first build did not bind from GIR into one store entry: {first:?}"
    );
    let run = Command::new(project.join(".nts/build/tool/linux-gnu-x86_64/tool"))
        .output()
        .expect("running the program");
    assert!(run.status.success(), "the program failed");
    // `nts frontend` reads the program the build compiled, the generated
    // binding included, and not one without it.
    let frontend = output_of(&mut nts(Path::new(env!("CARGO_BIN_EXE_nts")), "frontend"))
        .expect("running nts frontend");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&frontend.stdout),
        String::from_utf8_lossy(&frontend.stderr)
    );
    assert_eq!(frontend.status.code(), Some(0), "{said}");
    assert!(
        !said.contains("Cannot find module"),
        "nts frontend read a program without its generated binding:\n{said}"
    );
    build();
    assert_eq!(entries(), first, "an unchanged GIR was bound again");
    // A different GIR -- not merely a newer one -- so that a key comparing
    // only modification times at a coarse resolution cannot miss it.
    gir_library(&project, false);
    build();
    let third = entries();
    assert!(
        third.len() == 1 && third[0].0 != first[0].0,
        "a changed GIR was not bound again, or its old entry kept: {third:?}"
    );
    assert!(
        std::fs::read_to_string(project.join("node_modules/@nts/gir-demo-1.0/index.d.ts"))
            .expect("the rebound binding, linked into the project")
            .contains("export function demo_flags(flags?: CEnum<DemoFlags, c_int>): void;"),
        "the rebound binding is not the new GIR's"
    );
    // Another `nts` built from the same source -- here a copy elsewhere --
    // reuses the entry: the store keys a binding by the binder's source
    // (`gir_surface::GENERATOR`), not by the executable that ran it, so a
    // rebuild that changes nothing it is made from keeps the packages.
    let other = project.join("other-nts");
    scratch::copy_executable(env!("CARGO_BIN_EXE_nts"), &other).expect("a second nts");
    build_with(&other);
    assert_eq!(entries(), third, "a copy of the same nts bound again");
}

#[test]
fn unused_native_interface_declarations_do_not_make_a_build_partial() {
    if !available() || !jdk() {
        skip("node, clang and a JDK");
        return;
    }
    let project = fixture(
        "clean-native-declarations",
        r"
import { defineConfig, library, target } from '@nts/config';
export default defineConfig({ products: {
  c: library.native({ entry: './src/main.ts', targets: [target.linux({ backend: 'c' })] }),
  llvm: library.native({ entry: './src/main.ts', targets: [target.linux({ backend: 'llvm' })] }),
  jvm: library.jvm({ entry: './src/main.ts', release: 8 })
} });
",
    );
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo");
    std::fs::write(project.join("tsconfig.json"), format!(
        r#"{{"compilerOptions":{{"target":"ESNext","module":"ESNext","strict":true,"types":[]}},"files":["src/main.ts",{:?}]}}"#,
        repo.join("runtime/native/libc.d.ts"),
    )).expect("tsconfig");
    std::fs::write(
        project.join("src/main.ts"),
        "export function good(n: number): number { return n + 1; }\n",
    )
    .expect("clean source");
    let clean = build(&project, &[]);
    assert!(clean.ok, "{}{}", clean.stdout, clean.stderr);
    assert!(!clean.stdout.contains("PARTIAL:"), "{}", clean.stdout);
    assert!(!clean.stderr.contains("declined:"), "{}", clean.stderr);
    assert!(
        project
            .join(".nts/build/c/linux-gnu-x86_64/libc.so")
            .exists()
    );
    assert!(
        project
            .join(".nts/build/llvm/linux-gnu-x86_64/libllvm.so")
            .exists()
    );
    assert!(project.join(".nts/build/jvm/java-8/jvm.jar").exists());
}

/// What `report_command_line` prints: the runtime's `process.argv`,
/// `argv0` and `execArgv`, read through the `nts_command_line_*` ABI, and
/// whether a second read of `argv` answers the same array.
const COMMAND_LINE_REPORT: &str = r#"#include "nts_runtime.h"
#include "report.h"
#include <stdio.h>

static void line(const char *label, NtsString *value) {
    const char *text = nts_string_to_cstring(value);
    printf("%s [%s]\n", label, text);
    nts_cstring_release(value, text);
}

/* Objects the program holds beyond what the runtime holds by design. */
static size_t held(void) { return nts_live_count() - nts_permanent_count(); }

void report_command_line(void) {
    size_t before = held();
    NtsArray *argv = nts_command_line_argv();
    NtsArray *again = nts_command_line_argv();
    for (uint32_t at = 0; at < argv->header.length; at++) {
        char label[32];
        snprintf(label, sizeof label, "argv[%u]", at);
        line(label, NTS_ITEMS(argv, NtsString *)[at]);
    }
    NtsString *argv0 = nts_command_line_argv0();
    line("argv0", argv0);
    NtsArray *exec_argv = nts_command_line_exec_argv();
    printf("execArgv %u\nsame %d\n", exec_argv->header.length, argv == again);
    uint32_t length = argv->header.length;
    nts_release((NtsHeader *)exec_argv);
    nts_release((NtsHeader *)argv0);
    nts_release((NtsHeader *)again);
    nts_release((NtsHeader *)argv);
    /* What the runtime made is counted as its own, so once the reader gives
     * its references back the program holds what it held before. */
    printf("unchanged %d\n", held() == before);
    /* Another environment makes its own, and gives it back when destroyed:
     * one left behind is a leak `nts_environment_destroy` aborts on. */
    NtsEnvironment *other = nts_environment_create();
    NtsEnvironmentScope scope = nts_environment_enter(other);
    NtsArray *there = nts_command_line_argv();
    printf("other %d %d\n", there != argv, there->header.length == length);
    nts_release((NtsHeader *)there);
    nts_environment_leave(&scope);
    nts_environment_destroy(other);
    printf("destroyed\n");
    fflush(stdout);
}
"#;

/// Arguments that a shell would mangle and a careless split would lose: a
/// space, non-ASCII text, a flag shape and an empty argument.
const COMMAND_LINE_ARGUMENTS: [&str; 5] = ["a", "b c", "ünï", "--flag", ""];

/// The report node's single-executable rule promises (docs/targets/native.md,
/// Products): `execPath` first, `argv[0]` as invoked second and as `argv0`,
/// then each argument verbatim, and no `execArgv`.
fn command_line_expected(exec_path: &Path, invoked: &str) -> String {
    use std::fmt::Write as _;
    let mut expected = format!("argv[0] [{}]\nargv[1] [{invoked}]\n", exec_path.display());
    for (at, argument) in COMMAND_LINE_ARGUMENTS.iter().enumerate() {
        writeln!(expected, "argv[{}] [{argument}]", at + 2).expect("expected line");
    }
    writeln!(
        expected,
        "argv0 [{invoked}]\nexecArgv 0\nsame 1\nunchanged 1\nother 1 1\ndestroyed"
    )
    .expect("expected tail");
    expected
}

/// Run `program` with the hard arguments, once by its absolute path and once
/// with `argv[0]` spelled as a shell would leave a relative invocation, and
/// check both against the rule. Linux only: on Windows the passed `argv` is
/// advisory and the line is read from `GetCommandLineW`.
fn command_line_agrees(what: &str, program: &Path) {
    use std::os::unix::process::CommandExt as _;
    let exec_path = program.canonicalize().expect("the program's real path");
    let absolute = program.to_string_lossy().into_owned();
    let relative = format!(
        "./{}",
        program.file_name().expect("a file").to_string_lossy()
    );
    for (invoked, renamed) in [(absolute.as_str(), false), (relative.as_str(), true)] {
        let mut command = Command::new(program);
        if renamed {
            command.arg0(invoked);
        }
        let ran = output_of(command.args(COMMAND_LINE_ARGUMENTS)).expect("running the program");
        assert!(ran.status.success(), "{what} invoked as {invoked}: {ran:?}");
        assert_eq!(
            String::from_utf8_lossy(&ran.stdout),
            command_line_expected(&exec_path, invoked),
            "{what} invoked as {invoked} broke node's single-executable rule"
        );
    }
}

/// An executable's `main` captures its command line, on both native backends,
/// and the runtime answers node's single-executable rule. The program reads it
/// through a C source of its own, since the TypeScript `process` global waits
/// for the `node:process` provider (builtins stage 9).
#[test]
fn an_executable_reads_its_command_line_by_node_single_executable_rule() {
    if !cfg!(all(target_os = "linux", target_env = "gnu")) || !available() {
        skip("Linux with glibc, node, clang and nm");
        return;
    }
    let project = fixture(
        "build-command-line",
        r#"
import { app, defineConfig, sources, target } from "@nts/config";
export default defineConfig({
  products: {
    viaC: app({ kind: "executable", entry: "./src/main.ts", targets: [target.linux({ backend: "c" })] }),
    viaLlvm: app({ kind: "executable", entry: "./src/main.ts", targets: [target.linux({ backend: "llvm" })] }),
  },
  native: [sources({ dir: "native" })],
});
"#,
    );
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the repository root");
    std::fs::write(
        project.join("tsconfig.json"),
        format!(
            r#"{{"extends":{:?},"compilerOptions":{{"noEmit":false}},"include":["src","types"]}}"#,
            repo.join("tsconfig.fixtures.json").to_string_lossy(),
        ),
    )
    .expect("tsconfig");
    std::fs::remove_file(project.join("src/internal.ts")).expect("unused sibling");
    std::fs::write(
        project.join("src/main.ts"),
        "import { report_command_line } from \"c:report\";\nreport_command_line();\n",
    )
    .expect("entry");
    for (directory, file, text) in [
        (
            "types",
            "report.d.ts",
            "/** @ntsHeader \"report.h\" */\ndeclare module \"c:report\" {\n  export function report_command_line(): void;\n}\n",
        ),
        ("native", "report.h", "void report_command_line(void);\n"),
        ("native", "report.c", COMMAND_LINE_REPORT),
    ] {
        std::fs::create_dir_all(project.join(directory)).expect("fixture directory");
        std::fs::write(project.join(directory).join(file), text).expect("fixture file");
    }
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    for product in ["viaC", "viaLlvm"] {
        command_line_agrees(
            product,
            &project.join(format!(".nts/build/{product}/linux-gnu-x86_64/{product}")),
        );
    }
}

/// A host embedding a library hands it the command line through
/// `nts_command_line_capture`, and gets the same rule; one that never does is
/// refused at the first read, since a library's process is its host's and an
/// empty line would be a wrong answer that looks right.
#[test]
fn a_library_host_supplies_the_command_line_or_its_read_is_refused() {
    if !cfg!(all(target_os = "linux", target_env = "gnu")) || !available() {
        skip("Linux with glibc, node, clang and nm");
        return;
    }
    let project = fixture(
        "build-command-line-host",
        "import {defineConfig,library,target} from '@nts/config';\n\
         export default defineConfig({products:{embedded:library.staticNative({entry:'./src/main.ts',targets:[target.linux({backend:'c'})]})}});\n",
    );
    let run = build(&project, &[]);
    assert!(run.ok, "the build failed:\n{}{}", run.stdout, run.stderr);
    let directory = project.join(".nts/build/embedded/linux-gnu-x86_64");
    let archive = directory.join("libembedded.a");
    let hosts = project.join("hosts");
    std::fs::create_dir_all(&hosts).expect("hosts");
    std::fs::write(hosts.join("report.h"), "void report_command_line(void);\n").expect("header");
    std::fs::write(hosts.join("report.c"), COMMAND_LINE_REPORT).expect("report");
    for (name, body) in [
        (
            "captures",
            "int main(int argc, char **argv) { nts_command_line_capture(argc, argv); report_command_line(); return 0; }\n",
        ),
        (
            "forgets",
            "int main(void) { report_command_line(); return 0; }\n",
        ),
    ] {
        compile_host(
            &hosts,
            name,
            &format!("#include \"nts_runtime.h\"\n#include \"report.h\"\n{body}"),
            &[
                "-std=c11".as_ref(),
                "-I".as_ref(),
                directory.as_os_str(),
                "-I".as_ref(),
                hosts.as_os_str(),
                hosts.join("report.c").as_os_str(),
                archive.as_os_str(),
                "-lm".as_ref(),
                "-o".as_ref(),
                hosts.join(name).as_os_str(),
            ],
        );
    }
    command_line_agrees("the capturing host", &hosts.join("captures"));
    // The refusal aborts, so no core is kept (AGENTS.md: deliberate crashes).
    // Through the shell's `ulimit`: setting RLIMIT_CORE in `pre_exec` is
    // `unsafe`, which the workspace forbids.
    let forgot = Command::new("sh")
        .args(["-c", "ulimit -c 0 && exec \"$0\""])
        .arg(hosts.join("forgets"))
        .output()
        .expect("running the forgetful host");
    assert!(!forgot.status.success(), "{forgot:?}");
    assert!(forgot.stdout.is_empty(), "{forgot:?}");
    assert!(
        String::from_utf8_lossy(&forgot.stderr)
            .contains("nts: refused: the command line was read where no `main` captured it"),
        "{forgot:?}"
    );
}
