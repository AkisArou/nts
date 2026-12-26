//! The public census route produces JSON and names unavailable host-GC facts.
#![allow(clippy::unwrap_used)]
use crate::repo_input;
use std::path::Path;
use std::process::{Command, Output};

fn succeeded(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

#[test]
fn census_is_json_and_host_gc_is_not_an_empty_graph() {
    let project = repo_input::project("tests/memory/traversal");
    let run = |flags: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .args(["regions", "--census", "--no-acquire", "--checkers", "1"])
            .args(flags)
            .arg(&project)
            .output()
            .unwrap()
    };
    let output = run(&["--rc"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["census"]["schema"], 1);
    assert_ne!(
        json["census"]["sites"].as_array().unwrap().as_slice(),
        [] as [serde_json::Value; 0]
    );
    assert_ne!(
        json["sources"].as_array().unwrap().as_slice(),
        [] as [serde_json::Value; 0]
    );
    let unavailable = run(&["--backend", "jvm"]);
    assert!(!unavailable.status.success());
    assert_eq!(unavailable.stdout, [] as [u8; 0]);
    assert!(
        String::from_utf8_lossy(&unavailable.stderr)
            .contains("memory census is unavailable for the host-GC provider")
    );
}

#[test]
fn instrumented_native_sites_and_runtime_agree() {
    let project = repo_input::project("tests/memory/allocation-census");
    let scratch = crate::scratch::ScratchDir::in_target("allocation-census");
    let root = &*scratch;
    let driver = root.join("driver.c");
    std::fs::write(
        &driver,
        r#"#include <stdio.h>
#include <stdint.h>
#include <stdlib.h>
extern double work(double);
extern void nts_process_start(void);
#ifdef TEST_CENSUS_REUSE
extern void *nts_region_open(void);
extern void nts_region_reset(void *);
extern void *nts_alloc(size_t);
extern uint64_t nts_census_site(uint64_t);
#endif
int main(int argc, char **argv) {
    nts_process_start();
    printf("%.0f\n", work(0));
#ifdef TEST_CENSUS_REUSE
    if (argc != 2) return 2;
    void *region = nts_region_open();
    uint64_t previous = nts_census_site(strtoull(argv[1], NULL, 10));
    nts_alloc(40);
    nts_census_site(previous);
    nts_region_reset(region);
#else
    (void)argc;
    (void)argv;
#endif
    return 0;
}
"#,
    )
    .unwrap();
    let node = succeeded(
        Command::new("node")
            .current_dir(&project)
            .args([
                "--input-type=module",
                "--eval",
                "import {work, seed} from './src/main.ts'; console.log(work(seed))",
            ])
            .output()
            .unwrap(),
    );
    assert_eq!(node.stdout, b"29\n");
    let native_slot = root.join("native-slot.ts");
    std::fs::write(
        &native_slot,
        r#"
import type { Uint32 } from "@nts/scalars";
import { addrOf, local, pointerBits } from "c:memory";
export function work(_seed: number): number {
    const ptr = local<Uint32>(2);
    return Number(pointerBits(addrOf(ptr[1])) - pointerBits(ptr));
}
"#,
    )
    .unwrap();
    for (name, declarations) in [
        (
            "libc.d.ts",
            include_str!("../../../runtime/native/libc.d.ts"),
        ),
        (
            "scalars.d.ts",
            include_str!("../../../runtime/native/scalars.d.ts"),
        ),
    ] {
        std::fs::write(root.join(name), declarations).unwrap();
    }
    let slot_project = root.join("tsconfig.json");
    std::fs::write(
        &slot_project,
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"types":[]},"files":["native-slot.ts","libc.d.ts"]}"#,
    )
    .unwrap();
    for (backend, unit) in [("c", "program.c"), ("llvm", "program.ll")] {
        check_backend(root, &driver, &project, &node.stdout, backend, unit);
        check_native_frame(root, &driver, slot_project.as_std_path(), backend, unit);
    }
}

fn check_native_frame(
    root: &camino::Utf8Path,
    driver: &camino::Utf8Path,
    project: &Path,
    backend: &str,
    unit: &str,
) {
    let dir = root.join(format!("{backend}-native-slot"));
    emit(project, &dir, backend, "work", true);
    let stats = run_census_source(
        &dir,
        unit,
        &std::fs::read_to_string(driver).unwrap(),
        b"4\n",
    );
    let manifest = read_json(&dir.join("memory-census.json"));
    assert_eq!(
        manifest["census"]["sites"].as_array().unwrap().as_slice(),
        [] as [serde_json::Value; 0]
    );
    let row = &stats["unattributed"];
    assert_eq!(row["allocations"], "1", "{backend}");
    assert_eq!(row["allocated_bytes"], "8", "{backend}");
    assert_eq!(row["peak_live_bytes"], "8", "{backend}");
    assert_eq!(row["peak_reserved_bytes"], "8", "{backend}");
    assert_eq!(row["live_bytes"], "0", "{backend}");
    assert_eq!(row["reserved_bytes"], "0", "{backend}");
    assert_eq!(stats["total"], *row, "{backend}");
}

#[test]
fn default_sort_counts_backing_without_allocating_its_alias() {
    let scratch = crate::scratch::ScratchDir::in_target("census-sort");
    let project = source_project(
        &scratch,
        include_str!("../../../tests/programs/an-array-sorted-by-the-default-order/src/main.ts"),
    );
    let answer = node_answer(&scratch, "surrogateBeforePrivateUse(0)");
    assert_eq!(answer, b"1\n");
    for (backend, unit) in [("c", "program.c"), ("llvm", "program.ll")] {
        let dir = scratch.join(backend);
        emit(
            project.as_std_path(),
            &dir,
            backend,
            "surrogateBeforePrivateUse",
            true,
        );
        let stats = run_census_source(
            &dir,
            unit,
            r#"#include <stdio.h>
extern double surrogateBeforePrivateUse(double);
int main(void) {
    printf("%.0f\n", surrogateBeforePrivateUse(0));
}
"#,
            &answer,
        );
        let manifest = read_json(&dir.join("memory-census.json"));
        let sites = manifest["census"]["sites"].as_array().unwrap();
        let counters = |storage: &str| {
            let index = sites
                .iter()
                .position(|row| {
                    row["id"]["function"] == "surrogateBeforePrivateUse"
                        && row["id"]["storage"] == storage
                })
                .unwrap();
            &stats["sites"][index]["counts"]
        };
        assert_eq!(counters("call_result")["allocations"], "0", "{backend}");
        let backing = counters("call_storage");
        for (key, meaning) in [
            ("allocations", "1"),
            ("allocated_bytes", "16"),
            ("live_bytes", "0"),
            ("peak_live_bytes", "16"),
            ("reserved_bytes", "0"),
            ("peak_reserved_bytes", "16"),
        ] {
            assert_eq!(backing[key], meaning, "{backend} {key}");
        }
        assert_eq!(stats["total"]["allocations"], "2", "{backend}");
        assert_eq!(stats["total"]["allocated_bytes"], "96", "{backend}");
        assert_eq!(stats["unattributed"]["allocated_bytes"], "0", "{backend}");
    }
}

#[test]
fn counts_both_promise_task_slots_over_the_frame_lifetime() {
    let scratch = crate::scratch::ScratchDir::in_target("census-task");
    let project = source_project(
        &scratch,
        include_str!("../../../tests/memory/a-reaction-that-holds-its-own-promise/src/main.ts"),
    );
    let answer = node_answer(&scratch, "work(3)");
    assert_eq!(answer, b"3\n");
    for (backend, unit, start, task) in [
        ("c", "program.c", "double work(", "NtsTask __nts_v"),
        (
            "llvm",
            "program.ll",
            "define double @work(",
            "alloca %struct.NtsTask",
        ),
    ] {
        let dir = scratch.join(backend);
        emit(project.as_std_path(), &dir, backend, "work", true);
        let source = std::fs::read_to_string(dir.join(unit)).unwrap();
        let work = source
            .lines()
            .skip_while(|line| !line.starts_with(start) || !line.ends_with(" {"))
            .take_while(|line| *line != "}")
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(work.matches(task).count(), 2, "{backend}");
        assert_eq!(work.matches("nts_census_frame(").count(), 4, "{backend}");
        let stats = run_census_source(
            &dir,
            unit,
            r#"#include <stdio.h>
#include "nts_runtime.h"
extern void module__init(void);
extern double work(double);
int main(void) {
    nts_process_start();
    module__init();
    printf("%.0f\n", work(3));
    nts_checkpoint();
}
"#,
            &answer,
        );
        // Two reaction slots and two suspensions make up 96 ephemeral bytes.
        // The checkpoint empties the ring and keeps its capacity.
        assert_eq!(
            stats["unattributed"]["allocated_bytes"], "2208",
            "{backend}"
        );
        assert_eq!(stats["unattributed"]["live_bytes"], "1920", "{backend}");
        assert_eq!(stats["unattributed"]["reserved_bytes"], "2208", "{backend}");
    }
}

#[test]
fn counts_each_materialized_suspension_task_until_return() {
    let scratch = crate::scratch::ScratchDir::in_target("census-suspend");
    let project = source_project(
        &scratch,
        include_str!("../../../tests/programs/async/src/main.ts"),
    );
    let answer = node_answer(&scratch, "looped(5)");
    assert_eq!(answer, b"11\n");
    for (backend, unit) in [("c", "program.c"), ("llvm", "program.ll")] {
        let dir = scratch.join(backend);
        emit(project.as_std_path(), &dir, backend, "looped", true);
        let stats = run_census_source(
            &dir,
            unit,
            r#"#include <assert.h>
#include <stdio.h>
#include "program.h"
int main(void) {
    nts_process_start();
    NtsPromise *answer = looped(5);
    nts_checkpoint();
    assert(nts_promise_state(answer) == NTS_PROMISE_FULFILLED);
    printf("%.0f\n", nts_value_number(nts_promise_value(answer)));
    nts_release((NtsHeader *)answer);
    return 0;
}
"#,
            &answer,
        );
        let row = &stats["unattributed"];
        assert_eq!(row["allocations"], "6", "{backend}");
        assert_eq!(row["allocated_bytes"], "1480", "{backend}");
        assert_eq!(row["live_bytes"], "1408", "{backend}");
        assert_eq!(row["reserved_bytes"], "1408", "{backend}");
    }
}

#[test]
fn census_counts_replaced_and_retained_microtask_capacity() {
    let scratch = crate::scratch::ScratchDir::in_target("census-queue");
    let project = source_project(&scratch, "export function work(n: number) { return n; }");
    let dir = scratch.join("c");
    emit(project.as_std_path(), &dir, "c", "work", true);
    let stats = run_census_source(
        &dir,
        "program.c",
        r#"#include <stdio.h>
#include "nts_runtime.h"

static unsigned processed;
static void run(void *state) {
    (void)state;
    ++processed;
}

int main(void) {
    nts_process_start();
    for (unsigned i = 0; i < 17; ++i) {
        nts_enqueue_microtask((NtsTask){run, NULL, NULL});
    }
    nts_checkpoint();
    printf("%u\n", processed);
    return nts_has_pending_work() ? 2 : 0;
}
"#,
        b"17\n",
    );
    let queue = &stats["unattributed"];
    assert_eq!(stats["total"], *queue);
    assert_eq!(queue["allocations"], "2");
    assert_eq!(queue["allocated_bytes"], "1152");
    assert_eq!(queue["live_bytes"], "768");
    assert_eq!(queue["peak_live_bytes"], "1152");
    assert_eq!(queue["reserved_bytes"], "768");
    assert_eq!(queue["peak_reserved_bytes"], "1152");
}

#[test]
fn repeat_allocates_only_its_results() {
    let scratch = crate::scratch::ScratchDir::in_target("census-repeat");
    let project = source_project(
        &scratch,
        include_str!("../../../tests/programs/a-repeat-count-that-truncates-to-zero/src/main.ts"),
    );
    let answer = node_answer(&scratch, "ordinary(0)");
    assert_eq!(answer, b"6\n");
    for (backend, unit) in [("c", "program.c"), ("llvm", "program.ll")] {
        let dir = scratch.join(backend);
        emit(project.as_std_path(), &dir, backend, "ordinary", true);
        let stats = run_census_source(
            &dir,
            unit,
            r#"#include <stdio.h>
extern double ordinary(double);
int main(void) {
    printf("%.0f\n", ordinary(0));
}
"#,
            &answer,
        );
        // The two results, `"ab".repeat(3)` and `"ab".repeat(0)`, are each a
        // string header with its units inline and one terminator unit. The
        // repeat writes its copies into the result itself, so nothing else is
        // allocated: no scratch buffer of units copied once more.
        let string = |units: u32| nts_core::hir::layout::STRING_UNITS + units + 1;
        let results = string(6) + string(0);
        assert_eq!(stats["total"]["allocations"], "2", "{backend}");
        assert_eq!(
            stats["total"]["allocated_bytes"],
            results.to_string(),
            "{backend}"
        );
        let manifest = read_json(&dir.join("memory-census.json"));
        let sites = manifest["census"]["sites"].as_array().unwrap();
        assert_eq!(sites.len(), 1, "{backend}");
        assert_eq!(sites[0]["id"]["storage"], "call_result", "{backend}");
        let result = &stats["sites"][0]["counts"];
        assert_eq!(result["allocations"], "2", "{backend}");
        assert_eq!(result["allocated_bytes"], results.to_string(), "{backend}");
        let scratch = &stats["unattributed"];
        assert_eq!(scratch["allocations"], "0", "{backend}");
        assert_eq!(scratch["peak_live_bytes"], "0", "{backend}");
    }
}

/// The libuv host's storage is in the census, as unattributed runtime-owned
/// storage, and leaves it when the host shuts down.
///
/// Twenty timeouts and one cleared interval, driven by the host as the
/// launcher drives a program. The host's share of the unattributed row is
/// exact: 21 timers of 184 bytes each, and a slot table of 16 slots (256
/// bytes) grown in place to 32 (another 256), one allocation per timer and
/// one for the table: 22 allocations and 4,376 bytes over the runtime's own 21
/// and 840. The program's site rows are the ones it had before the host was
/// counted. A run that exits without shutting the host down still holds the
/// slot table's 512 bytes; shutdown gives them back, so nothing is live.
#[test]
fn the_libuv_host_storage_is_counted_until_shutdown() {
    let scratch = crate::scratch::ScratchDir::in_target("census-uv-host");
    let project = source_project(
        &scratch,
        r"let fired = 0;

export function work(n: number): number {
    for (let i = 0; i < n; i++) {
        setTimeout(() => {
            fired++;
            if (fired === n) {
                console.log(fired);
            }
        }, 0);
    }
    clearInterval(setInterval(() => {}, 1000));
    return n;
}
",
    );
    let answer = node_answer(&scratch, "work(20)");
    assert_eq!(answer, b"20\n20\n");
    let dir = scratch.join("c");
    emit(project.as_std_path(), &dir, "c", "work", true);
    std::fs::write(
        dir.join("driver.c"),
        r#"#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#include <stdio.h>
#include <string.h>
#include "nts_runtime.h"
#include "nts_uv_host.h"
extern void module__init(void);
extern double work(double);
int main(int argc, char **argv) {
    nts_process_start();
    nts_uv_host_install(NULL);
    module__init();
    nts_enter();
    nts_leave();
    printf("%.0f\n", work(20));
    fflush(stdout);
    nts_uv_host_run();
    if (argc < 2 || strcmp(argv[1], "held") != 0) {
        nts_uv_host_shutdown();
    }
    return 0;
}
"#,
    )
    .unwrap();
    let exe = dir.join("run");
    let libuv = bundled_libuv();
    succeeded(
        Command::new("clang")
            .current_dir(&dir)
            .args(["-std=c11", "-O1", "-D_GNU_SOURCE"])
            .args(["-DNTS_PROVIDER_RC", "-DNTS_MEMORY_CENSUS", "-I."])
            .args(&libuv.include_flags)
            .args(["driver.c", "program.c", "nts_runtime.c", "nts_uv_host.c"])
            .args(&libuv.link_flags)
            .args(["-lm", "-o"])
            .arg(&exe)
            .output()
            .unwrap(),
    );
    let run = |arm: &str| {
        let counters = dir.join(format!("{arm}.json"));
        let output = succeeded(
            Command::new(&exe)
                .arg(arm)
                .env("NTS_MEMORY_CENSUS_OUTPUT", &counters)
                .output()
                .unwrap(),
        );
        assert_eq!(output.stdout, answer, "{arm}");
        read_json(&counters)
    };
    let released = run("released");
    let held = run("held");
    assert_eq!(released["sites"], held["sites"]);
    let sites: Vec<&str> = released["sites"]
        .as_array()
        .unwrap()
        .iter()
        .map(|site| site["counts"]["allocations"].as_str().unwrap())
        .collect();
    assert_eq!(
        sites,
        ["1", "0", "0", "0", "0", "0", "0", "20", "0", "1", "0", "0"]
    );
    for (arm, stats, live) in [("released", &released, "0"), ("held", &held, "512")] {
        let row = &stats["unattributed"];
        assert_eq!(row["allocations"], "43", "{arm}");
        assert_eq!(row["allocated_bytes"], "5216", "{arm}");
        assert_eq!(row["peak_live_bytes"], "5216", "{arm}");
        assert_eq!(row["live_bytes"], live, "{arm}");
        assert_eq!(stats["total"]["live_bytes"], live, "{arm}");
    }
}

/// The libuv `nts build` links: the repository's bundled build, from the
/// cache every native dependency client shares, never a system package.
fn bundled_libuv() -> nts_build::node_deps::Artifacts {
    let recipe = nts_build::node_deps::recipe();
    nts_build::node_deps::ensure(&nts_build::node_deps::Request {
        target: recipe.target.clone(),
        compiler: vec!["clang".into()],
        archiver: vec!["llvm-ar".into()],
        flags: vec![],
        libraries: vec!["uv".into()],
        cache: nts_build::node_deps::cache_from_environment(|name| std::env::var_os(name))
            .expect("the native dependency cache"),
        jobs: 2,
    })
    .expect("the bundled libuv")
}

#[test]
fn uri_scratch_is_attributed_and_freed_on_success_and_error() {
    let scratch = crate::scratch::ScratchDir::in_target("census-uri");
    let project = source_project(
        &scratch,
        concat!(
            include_str!("../../../tests/programs/uri-encoding/src/main.ts"),
            r"
export function encMalformed(n: number): number {
    try {
        return encodeURIComponent(String.fromCharCode(0xd800 + n)).length;
    } catch {
        return -1;
    }
}
"
        ),
    );
    let answer = node_answer(
        &scratch,
        "encComp(0) + ' ' + p.decComp(9) + ' ' + p.decComp(11) + ' ' + p.encMalformed(0)",
    );
    assert_eq!(answer, b"3 1 -1 -1\n");
    for (backend, unit) in [("c", "program.c"), ("llvm", "program.ll")] {
        let dir = scratch.join(backend);
        emit(
            project.as_std_path(),
            &dir,
            backend,
            "encComp,decComp,encMalformed",
            true,
        );
        let stats = run_census_source(
            &dir,
            unit,
            r#"#include <stdio.h>
extern double encComp(double);
extern double decComp(double);
extern double encMalformed(double);
int main(void) {
    double encoded = encComp(0);
    double decoded = decComp(9);
    double bad_escape = decComp(11);
    double bad_surrogate = encMalformed(0);
    printf("%.0f %.0f %.0f %.0f\n", encoded, decoded, bad_escape, bad_surrogate);
}
"#,
            &answer,
        );
        let manifest = read_json(&dir.join("memory-census.json"));
        let sites = manifest["census"]["sites"].as_array().unwrap();
        for (function, allocations, volume, peak) in [
            ("encComp", "1", "74", "74"),
            ("decComp", "2", "30", "20"),
            ("encMalformed", "1", "26", "26"),
        ] {
            let index = sites
                .iter()
                .position(|site| {
                    site["id"]["function"] == function && site["id"]["storage"] == "call_storage"
                })
                .unwrap();
            let counters = &stats["sites"][index]["counts"];
            for (counter, value) in [
                ("allocations", allocations),
                ("allocated_bytes", volume),
                ("peak_live_bytes", peak),
                ("peak_reserved_bytes", peak),
                ("live_bytes", "0"),
                ("reserved_bytes", "0"),
                ("reset_bytes", "0"),
            ] {
                assert_eq!(counters[counter], value, "{backend} {function} {counter}");
            }
        }
    }
}

/// System V passes an erased value that finds no registers left as a
/// by-value copy on the stack; LLVM lowers it through a slot of the
/// function's, which the census counts as unattributed frame storage for the
/// call's activation. Its control has registers for the value and no slot.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn a_by_value_argument_copy_is_a_counted_frame_slot() {
    let scratch = crate::scratch::ScratchDir::in_target("census-abi-copy");
    let project = source_project(
        &scratch,
        "/** @ntsAbi managed */
declare function tagged_4(p0: string, p1: string, p2: string, p3: string, v: unknown, tail: string): number;
/** @ntsAbi managed */
declare function tagged_5(p0: string, p1: string, p2: string, p3: string, p4: string, v: unknown, tail: string): number;
export function run_4(n: number): number {
    return tagged_4(\"x\", \"x\", \"x\", \"x\", n, \"end\");
}
export function run_5(n: number): number {
    return tagged_5(\"x\", \"x\", \"x\", \"x\", \"x\", n, \"end\");
}
",
    );
    let stubs = r#"#include <stdio.h>
#include "nts_runtime.h"
double tagged_4(NtsString *p0, NtsString *p1, NtsString *p2, NtsString *p3, NtsValue v, NtsString *tail) {
    (void)p0; (void)p1; (void)p2; (void)p3;
    return nts_value_number(v) + tail->length;
}
double tagged_5(NtsString *p0, NtsString *p1, NtsString *p2, NtsString *p3, NtsString *p4, NtsValue v, NtsString *tail) {
    (void)p0; (void)p1; (void)p2; (void)p3; (void)p4;
    return nts_value_number(v) + tail->length;
}
"#;
    for (entry, slots, bytes) in [("run_4", 0, "0"), ("run_5", 1, "16")] {
        let dir = scratch.join(entry);
        emit(project.as_std_path(), &dir, "llvm", entry, true);
        let source = std::fs::read_to_string(dir.join("program.ll")).unwrap();
        assert_eq!(
            source
                .matches(".storage = alloca { i32, i64 }, align 8\n  call void @nts_census_frame(")
                .count(),
            slots,
            "{entry}"
        );
        let stats = run_census_source(
            &dir,
            "program.ll",
            &format!(
                "{stubs}extern double {entry}(double);\nint main(void) {{\n    printf(\"%.2f\\n\", {entry}(3.75));\n}}\n"
            ),
            b"6.75\n",
        );
        let row = &stats["unattributed"];
        assert_eq!(row["allocations"], slots.to_string(), "{entry}");
        assert_eq!(row["allocated_bytes"], bytes, "{entry}");
        assert_eq!(row["peak_live_bytes"], bytes, "{entry}");
        assert_eq!(row["live_bytes"], "0", "{entry}");
    }
}

/// Win64 passes a sixteen-byte value to C as the address of a copy in a
/// scratch slot. The function's frame-slot owner issues the slot only where a
/// call uses it, and the census counts it there; `emit` audits every alloca.
#[cfg(target_arch = "x86_64")]
#[test]
fn win64_scratch_is_a_counted_frame_slot_only_where_a_call_uses_it() {
    let scratch = crate::scratch::ScratchDir::in_target("census-win64");
    let project = repo_input::project("tests/programs/an-object-converted-to-a-string");
    emit_on(
        &project,
        &scratch,
        "llvm",
        "arrays",
        true,
        &["--os", "windows"],
    );
    let source = std::fs::read_to_string(scratch.join("program.ll")).unwrap();
    let body = |symbol: &str| {
        source
            .lines()
            .skip_while(|line| {
                !(line.starts_with("define") && line.contains(&format!(" @{symbol}(")))
            })
            .take_while(|line| *line != "}")
            .collect::<Vec<_>>()
            .join("\n")
    };
    let erased = body("__nts_fn_erased_2");
    assert!(
        erased.contains(
            "%win64.a0 = alloca [16 x i8], align 16\n  call void @nts_census_frame(ptr %win64.a0, i32 0, i64 16, i32 1)"
        ),
        "{erased}"
    );
    let constructor = body("__nts_fn_Labelled__constructor_0");
    assert!(
        !constructor.is_empty() && !constructor.contains("win64"),
        "{constructor}"
    );
}

fn source_project(dir: &camino::Utf8Path, source: &str) -> camino::Utf8PathBuf {
    std::fs::write(dir.join("case.ts"), source).unwrap();
    let config = dir.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"types":[]},"files":["case.ts"]}"#,
    )
    .unwrap();
    config
}

fn node_answer(dir: &camino::Utf8Path, invocation: &str) -> Vec<u8> {
    succeeded(
        Command::new("node")
            .current_dir(dir)
            .args(["--input-type=module", "--eval"])
            .arg(format!(
                "import * as p from './case.ts'; console.log(await p.{invocation})"
            ))
            .output()
            .unwrap(),
    )
    .stdout
}

fn run_census_source(
    dir: &camino::Utf8Path,
    unit: &str,
    driver: &str,
    answer: &[u8],
) -> serde_json::Value {
    let input = dir.join("driver.c");
    std::fs::write(&input, driver).unwrap();
    let runtime = compile_runtime(dir, true);
    let exe = dir.join("run");
    succeeded(
        Command::new("clang")
            .args(["-O1", "-Wno-override-module"])
            .args([&input, &dir.join(unit), &runtime])
            .args(["-lm", "-o"])
            .arg(&exe)
            .output()
            .unwrap(),
    );
    let counters = dir.join("counters.json");
    let output = succeeded(
        Command::new(&exe)
            .env("NTS_MEMORY_CENSUS_OUTPUT", &counters)
            .output()
            .unwrap(),
    );
    assert_eq!(output.stdout, answer);
    read_json(&counters)
}

fn check_backend(
    root: &camino::Utf8Path,
    driver: &camino::Utf8Path,
    project: &Path,
    answer: &[u8],
    backend: &str,
    unit: &str,
) {
    let observed = root.join(format!("{backend}-instrumented"));
    let ordinary = root.join(format!("{backend}-ordinary"));
    emit(project, &observed, backend, "work", true);
    emit(project, &ordinary, backend, "work", false);
    let instrumented_runtime = compile_runtime(&observed, true);
    let ordinary_runtime = compile_runtime(&ordinary, false);
    let link = |program: &camino::Utf8Path, runtime: &camino::Utf8Path, name: &str| {
        let executable = root.join(format!("{backend}-{name}"));
        let mut command = Command::new("clang");
        command.args(["-O1", "-Wno-override-module"]);
        if name == "reuse" {
            command.arg("-DTEST_CENSUS_REUSE");
        }
        let output = command
            .args([driver, program, runtime])
            .args(["-lm", "-o"])
            .arg(&executable)
            .output()
            .unwrap();
        (executable, output)
    };
    let program = observed.join(unit);
    let control = ordinary.join(unit);
    let (executable, output) = link(&program, &instrumented_runtime, "census");
    succeeded(output);
    let (reuse_exe, output) = link(&program, &instrumented_runtime, "reuse");
    succeeded(output);
    let (control_exe, output) = link(&control, &ordinary_runtime, "control");
    succeeded(output);
    for (program, runtime, missing) in [
        (&program, &ordinary_runtime, "nts_census_site"),
        (
            &control,
            &instrumented_runtime,
            "nts_census_program_site_count",
        ),
    ] {
        let (_, output) = link(program, runtime, "mixed");
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(missing), "{backend}: {stderr}");
    }

    let counter_file = root.join(format!("{backend}-counters.json"));
    let run = |program: &camino::Utf8Path, args: &[&str]| {
        succeeded(
            Command::new(program)
                .args(args)
                .env("NTS_MEMORY_CENSUS_OUTPUT", &counter_file)
                .output()
                .unwrap(),
        )
    };
    assert_eq!(run(&control_exe, &[]).stdout, answer);
    assert!(!counter_file.exists());
    assert!(!ordinary.join("memory-census.json").exists());
    assert!(
        !std::fs::read_to_string(control)
            .unwrap()
            .contains("nts_census_")
    );
    assert_eq!(run(&executable, &[]).stdout, answer);

    let manifest = read_json(&observed.join("memory-census.json"));
    let sites = manifest["census"]["sites"].as_array().unwrap();
    check_counters(sites, &read_json(&counter_file), false);
    let next_site = sites
        .iter()
        .position(|site| site["id"]["function"] == "work")
        .unwrap()
        + 1;
    assert_eq!(run(&reuse_exe, &[&next_site.to_string()]).stdout, answer);
    check_counters(sites, &read_json(&counter_file), true);
}

fn emit(project: &Path, dir: &camino::Utf8Path, backend: &str, entry: &str, census: bool) {
    emit_on(project, dir, backend, entry, census, &[]);
}

/// [`emit`] for a target other than the host's, named by `target` flags.
fn emit_on(
    project: &Path,
    dir: &camino::Utf8Path,
    backend: &str,
    entry: &str,
    census: bool,
    target: &[&str],
) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nts"));
    command
        .arg(format!("emit-{backend}"))
        .arg(project)
        .args([
            "--no-acquire",
            "--checkers",
            "1",
            "--main",
            "--entry",
            entry,
            "--rc",
            "--out",
        ])
        .arg(dir)
        .args(target);
    if census {
        command.arg("--memory-census");
    }
    succeeded(command.output().unwrap());
    if census {
        let audit = include_str!("../../bench/census-frames.ts");
        let extension = if backend == "llvm" { "ll" } else { "c" };
        succeeded(
            Command::new("node")
                .args(["--input-type=module-typescript", "--eval"])
                .arg(format!(
                    "{audit}\nimport {{readFileSync}} from 'node:fs';\n\
                     assertCensusFrameSlots(readFileSync(process.argv[1], 'utf8'), process.argv[2]);"
                ))
                .arg(dir.join(format!("program.{extension}")))
                .arg(backend)
                .output()
                .unwrap(),
        );
    }
}

fn compile_runtime(dir: &camino::Utf8Path, census: bool) -> camino::Utf8PathBuf {
    let object = dir.join("runtime.o");
    let mut command = Command::new("clang");
    command.args(["-O1", "-DNTS_PROVIDER_RC", "-c"]);
    if census {
        command.arg("-DNTS_MEMORY_CENSUS");
    }
    succeeded(
        command
            .arg(dir.join("nts_runtime.c"))
            .arg("-o")
            .arg(&object)
            .output()
            .unwrap(),
    );
    object
}

fn read_json(file: &camino::Utf8Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
}

fn check_counters(sites: &[serde_json::Value], stats: &serde_json::Value, reused: bool) {
    assert_eq!(stats["region_resets"], if reused { "2" } else { "1" });
    assert_eq!(
        stats["total"]["allocations"],
        if reused { "10" } else { "9" }
    );
    assert_eq!(stats["unattributed"]["allocations"], "1");
    assert_eq!(stats["shared_region_reserved_bytes"], "0");
    assert_eq!(stats["total"]["reserved_bytes"], "1048640");
    let counts = stats["sites"].as_array().unwrap();
    assert_eq!(sites.len(), 2);
    assert_eq!(sites.len(), counts.len());
    for (index, (site, measured)) in sites.iter().zip(counts).enumerate() {
        assert_eq!(measured["ordinal"].as_u64(), u64::try_from(index + 1).ok());
        assert_eq!(site["id"]["storage"], "object");
        let row = &measured["counts"];
        let (n, bytes, peak, reset, reserved) =
            match (site["id"]["function"].as_str().unwrap(), reused) {
                ("chain", false) => ("7", "280", "280", "280", "1048576"),
                ("chain", true) => ("7", "280", "280", "280", "0"),
                ("work", false) => ("1", "40", "40", "0", "64"),
                ("work", true) => ("2", "80", "40", "40", "1048640"),
                (function, _) => panic!("unexpected allocation producer {function}"),
            };
        assert_eq!(row["allocations"], n, "{site}");
        assert_eq!(row["allocated_bytes"], bytes, "{site}");
        assert_eq!(row["peak_live_bytes"], peak, "{site}");
        assert_eq!(row["reset_bytes"], reset, "{site}");
        assert_eq!(row["reserved_bytes"], reserved, "{site}");
        assert_eq!(row["live_bytes"], "0", "{site}");
    }
}

fn compare(project: impl AsRef<Path>, flags: &[&str]) -> Output {
    regions_projection(project, "--compare", flags)
}

fn regions_projection(project: impl AsRef<Path>, projection: &str, flags: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_nts"))
        .args(["regions", projection, "--no-acquire", "--checkers", "1"])
        .args(["--main", "--entry", "work"])
        .args(flags)
        .arg(project.as_ref())
        .output()
        .unwrap()
}

fn assert_buffered_tuple_instances(flags: &[&str]) {
    let census = succeeded(regions_projection(
        repo_input::project("tests/memory/tuple-cycle"),
        "--census",
        flags,
    ));
    let census: serde_json::Value = serde_json::from_slice(&census.stdout).unwrap();
    let sites = census["census"]["sites"].as_array().unwrap();
    for function in ["work", "work#whole"] {
        let loop_node = sites
            .iter()
            .find(|site| site["id"]["function"] == function && site["id"]["storage"] == "object")
            .unwrap_or_else(|| panic!("{flags:?}: no loop allocation in {function}"));
        let contexts = loop_node["contexts"].as_array().unwrap();
        assert!(!contexts.is_empty(), "{flags:?}: {loop_node}");
        for context in contexts {
            // Dropping the HIR local does not end the buffered cycle.
            assert_eq!(context["home"], "heap", "{flags:?}: {context}");
            let count = &context["multiplicity"];
            assert_eq!(count["kind"], "unbounded", "{flags:?}: {count}");
            assert!(count["limit"].is_null(), "{flags:?}: {count}");
            let obligations = context["obligations"].as_array().unwrap();
            for kind in ["repeated_instances", "runtime_root_contract"] {
                assert!(
                    obligations.iter().any(|reason| reason["kind"] == kind),
                    "{flags:?}: {context}"
                );
            }
        }
    }
}

/// The board in `a-field-behind-an-assertion` still has a repetition
/// obligation at its unknown frontier. The projection lists the placement
/// difference with its witness, the same way each run.
#[test]
fn the_placement_comparison_lists_each_difference_with_its_witness() {
    for flags in [
        &["--backend", "c"][..],
        &["--backend", "c", "--rc"],
        &["--backend", "llvm"],
        &["--backend", "llvm", "--rc"],
    ] {
        let project = repo_input::project("tests/memory/a-field-behind-an-assertion");
        let output = succeeded(compare(&project, flags));
        let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let comparison = &json["comparison"];
        assert_eq!(comparison["schema"], 3);
        let differences = comparison["differences"].as_array().unwrap();
        assert_eq!(
            differences.len() as u64,
            comparison["contexts"].as_u64().unwrap() - comparison["agreeing"].as_u64().unwrap()
        );
        let repeated = differences
            .iter()
            .find(|row| row["reason"]["kind"] == "repeated_instances")
            .unwrap_or_else(|| panic!("{flags:?}: {comparison}"));
        assert_eq!(repeated["agreement"], "conservative");
        assert_eq!(
            repeated["placement"]["home"], "heap",
            "{flags:?}: {repeated}"
        );
        assert_eq!(repeated["today"][0]["home"], "frame");
        assert_eq!(repeated["witness"]["multiplicity"]["kind"], "unbounded");
        for _ in 0..2 {
            assert_eq!(
                succeeded(compare(&project, flags)).stdout,
                output.stdout,
                "{flags:?}: the projection is not byte-stable"
            );
        }

        let control = succeeded(compare(
            repo_input::project("tests/memory/abstract-dispatch"),
            flags,
        ));
        let control: serde_json::Value = serde_json::from_slice(&control.stdout).unwrap();
        let control = &control["comparison"];
        assert_ne!(control["contexts"], 0, "{flags:?}");
        assert_eq!(control["agreeing"], control["contexts"], "{flags:?}");
        assert_eq!(control["differences"], serde_json::json!([]), "{flags:?}");

        let tuples = succeeded(compare(
            repo_input::project("tests/memory/tuple-cycle"),
            flags,
        ));
        let tuples: serde_json::Value = serde_json::from_slice(&tuples.stdout).unwrap();
        let tuples = &tuples["comparison"];
        assert_ne!(tuples["contexts"], 0, "{flags:?}");
        if flags.contains(&"--rc") {
            // Both placements keep the buffered tuples on the heap.
            assert_eq!(tuples["agreeing"], tuples["contexts"], "{flags:?}");
            assert_eq!(tuples["differences"], serde_json::json!([]), "{flags:?}");

            assert_buffered_tuple_instances(flags);
        } else {
            let differences = tuples["differences"].as_array().unwrap();
            assert!(!differences.is_empty(), "{flags:?}");
            for row in differences {
                assert_eq!(row["agreement"], "proved", "{flags:?}: {row}");
                let count = &row["witness"]["multiplicity"];
                assert_eq!(count["kind"], "one", "{flags:?}: {row}");
                assert!(
                    count["witness"]
                        .as_str()
                        .unwrap()
                        .contains("reach no older instance through points-to or slots"),
                    "{flags:?}: {row}"
                );
            }
        }
    }
    let abstract_dispatch = repo_input::project("tests/memory/abstract-dispatch");
    let host = compare(&abstract_dispatch, &["--backend", "jvm"]);
    assert!(!host.status.success());
    assert_eq!(host.stdout, [] as [u8; 0]);
    assert!(
        String::from_utf8_lossy(&host.stderr)
            .contains("placement comparison is unavailable for the host-GC provider")
    );
    let both = compare(&abstract_dispatch, &["--census", "--rc"]);
    assert!(!both.status.success());
    assert!(String::from_utf8_lossy(&both.stderr).contains("two projections"));
}

/// Ordinary builds never run the stage-2 memory solver: the process-wide
/// trace counts each run, and the comparison of the same project is the
/// control that shows the trace fires.
#[test]
fn ordinary_builds_run_the_memory_solver_zero_times() {
    for (tool, flag) in [("node", "--version"), ("clang", "--version")] {
        if !Command::new(tool)
            .arg(flag)
            .output()
            .is_ok_and(|out| out.status.success())
        {
            assert!(
                std::env::var_os("NTS_TESTS_REQUIRE_TOOLING").is_none(),
                "{tool} is required"
            );
            eprintln!("SKIP solver demand: {tool} is not available");
            return;
        }
    }
    let scratch = crate::scratch::StdScratchDir::in_std_target("memory-solver-demand");
    let app = scratch.to_path_buf();
    std::fs::create_dir_all(app.join("src")).unwrap();
    std::fs::create_dir_all(app.join("node_modules/@nts")).unwrap();
    let package = Path::new(env!("CARGO_MANIFEST_DIR")).join("../config");
    let link = app.join("node_modules/@nts/config");
    if !link.exists() {
        std::os::unix::fs::symlink(package, link).unwrap();
    }
    std::fs::write(
        app.join("src/main.ts"),
        "class Cell { constructor(public value: number) {} }\n\
         export function work(n: number): number { let sum = 0; for (let i = 0; i < n; i++) { const cell = new Cell(i); sum += cell.value; } return sum; }\n",
    )
    .unwrap();
    std::fs::write(
        app.join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"bundler","strict":true,"types":[],"noEmit":true},"files":["src/main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        app.join("nts.config.ts"),
        "import { defineConfig, library, target } from '@nts/config';\n\
         export default defineConfig({ build: { cache: { local: false } }, products: {\n\
         c: library.native({ entry: './src/main.ts', targets: [target.linux({backend: 'c'})] }),\n\
         llvm: library.native({ entry: './src/main.ts', targets: [target.linux({backend: 'llvm'})] }) } });\n",
    )
    .unwrap();
    let runs = |output: &Output| {
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .filter(|line| line.starts_with("memory-solver-run\t"))
            .count()
    };
    let nts = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_nts"))
            .arg(args[0])
            .arg(app.join("tsconfig.json"))
            .args(&args[1..])
            .current_dir(&app)
            .env("NTS_MEMORY_SOLVER_TRACE", "1")
            .env("NTS_CHECKERS", "1")
            .output()
            .unwrap()
    };
    for backend in ["c", "llvm"] {
        let built = succeeded(nts(&["build", "--product", backend]));
        assert_eq!(
            runs(&built),
            0,
            "{backend}: an ordinary build ran the solver"
        );
        let compared = succeeded(nts(&[
            "regions",
            "--compare",
            "--rc",
            "--backend",
            backend,
            "--product",
            backend,
        ]));
        assert_eq!(
            runs(&compared),
            1,
            "{backend}: the trace control did not fire"
        );
    }
}
