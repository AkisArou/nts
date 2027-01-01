use crate::runtime_objects::RuntimeObjects as _;
use crate::scratch::ScratchDir;
use nts_core::hir;
use std::fmt::Write as _;
use std::process::Command;

#[path = "../../common/test-support/literal_data.rs"]
mod fixture;

const DRIVER: &str = r#"
#include "program.h"
#include <stdio.h>

#ifdef COLLECT_IN_BUILDER
static const NtsDescriptor cycle_desc = {
    .kind = NTS_KIND_ARRAY, .size = sizeof(NtsHeader *), .references = 1,
    .cyclic = 1, .element = NTS_ARRAY_REFERENCE,
};
static unsigned remaining, collected;
extern NtsArray *__real_nts_array_new(const NtsDescriptor *, double);
NtsArray *__wrap_nts_array_new(const NtsDescriptor *descriptor, double length) {
    NtsArray *value = __real_nts_array_new(descriptor, length);
    if (remaining && --remaining == 0) {
        size_t before = nts_live_count();
        nts_collect_cycles();
        collected = nts_live_count() + 1 == before;
    }
    return value;
}
#endif

int main(void) {
#ifdef NTS_PROVIDER_RC
    size_t before = nts_live_count();
#endif
#ifdef COLLECT_IN_BUILDER
    NtsArray *cycle = __real_nts_array_new(&cycle_desc, 1);
    nts_retain(&cycle->header);
    NTS_ITEMS(cycle, NtsHeader *)[0] = &cycle->header;
    nts_release(&cycle->header);
    remaining = 3;
    NtsArray *built = BUILD_LITERAL();
    nts_release(&built->header);
#endif
    printf("%.0f\n", (double)work(2));
#ifdef COLLECT_IN_BUILDER
    if (!collected) return 2;
#endif
#ifdef NTS_PROVIDER_RC
    nts_collect_cycles();
    return nts_live_count() != before;
#else
    return 0;
#endif
}
"#;

#[test]
fn large_constant_array_construction_is_data_on_both_native_backends() {
    for control in [None, Some(10), Some(269)] {
        check(&fixture::project(control), "matrix", control.is_none());
    }
}

#[test]
fn large_constant_records_with_ragged_fields_are_data_on_both_native_backends() {
    for control in [false, true] {
        check(&fixture::record_project(control), "records", !control);
    }
}

#[test]
fn string_keyed_literal_trees_use_data_and_keep_evaluation_order() {
    let small = check(&tree_project(128, false), "tree", true);
    let large = check(&tree_project(256, false), "tree", true);
    for (small, large) in small.into_iter().zip(large) {
        assert!(
            large <= 2 * small,
            "doubling the tree grew {small} bytes to {large}"
        );
    }
    check(&tree_project(128, true), "tree", false);
}

#[test]
fn literal_trees_keep_the_callable_tag_in_dictionaries_and_arrays() {
    for (width, compact) in [(20, false), (1100, true)] {
        let project = callable_tree_project(width);
        for provider in [hir::Memory::NoGc, hir::Memory::ReferenceCounting] {
            check_with_provider(&project, "tree", compact, provider);
        }
    }
}

fn callable_tree_project(width: usize) -> ScratchDir {
    let mut source = String::from(
        "type Dict = { [key: string]: unknown };\n\
         export function tree(): Dict {\nconst k = 5;\nreturn {\n",
    );
    for row in 0..width {
        let _ = writeln!(source, "[\"row{row}\"]: {row},");
    }
    source.push_str(
        r#"["fn"]: () => 7,
["cap"]: () => k,
["arr"]: [() => 1, 2] as unknown[],
}; }
export function work(_n: number): number {
    const value = tree();
    const array = value["arr"] as unknown[];
    const typed = (typeof value["fn"] === "function" ? 1 : 0)
        + (typeof value["cap"] === "function" ? 2 : 0)
        + (typeof array[0] === "function" ? 4 : 0);
    const json = JSON.stringify(value);
    const omitted = json.endsWith('"arr":[null,2]}')
        && !json.includes('"fn":') && !json.includes('"cap":');
    return typed + (omitted ? 8 : 0);
}
"#,
    );
    fixture::write_project("literal-callable-tree", &source)
}

fn tree_project(width: usize, control: bool) -> ScratchDir {
    let mut source = String::from(
        "type Dict = { [key: string]: unknown };\n\
         let seen = 0;\nfunction mark(n: number) { seen++; return n; }\n\
         export function tree(): Dict { return {\n\
         [\"2\"]: true, [\"1\"]: null, [\"repeat\"]: false,\n",
    );
    for row in 0..width {
        let last = if control && row + 1 == width {
            format!("mark({row})")
        } else {
            row.to_string()
        };
        let _ = writeln!(
            source,
            "[\"row{row}\"]: [null, true, false, -0, \"a\", [1, 2], {{n: {last}}}],"
        );
    }
    source.push_str(
        r#"// @ts-ignore Duplicate spelling is intentional.
["repeat"]: "last"
}; }
export function work(_n: number): number {
    const value = tree();
    const text = JSON.stringify(value);
    let hash = 0;
    for (let at = 0; at < text.length; ++at) {
        hash = ((hash * 31 + text.charCodeAt(at)) | 0);
    }
    return hash + seen;
}
"#,
    );
    fixture::write_project("literal-tree", &source)
}

fn check(dir: &ScratchDir, site: &str, compact: bool) -> [usize; 2] {
    check_with_provider(dir, site, compact, hir::Memory::ReferenceCounting)
}

fn check_with_provider(
    dir: &ScratchDir,
    site: &str,
    compact: bool,
    provider: hir::Memory,
) -> [usize; 2] {
    let snapshot = fixture::frontend()
        .snapshot(&dir.join("tsconfig.json"))
        .expect("capture");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider,
            ..hir::Options::new(hir::backend::Backend::Llvm, hir::EntryUnwind::Terminal)
        },
    )
    .expect("prepare");
    assert!(
        prepared.diagnostics.is_empty(),
        "{:?}",
        prepared.diagnostics
    );
    let c = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
    assert!(c.is_complete(), "{:?}", c.diagnostics);
    for file in c.support_files() {
        file.write(dir.as_std_path())
            .expect("write runtime support");
    }
    let llvm = nts_codegen_llvm::emit(&prepared.program, nts_codegen_llvm::Platform::SYSV_X86_64);
    assert!(llvm.diagnostics.is_empty(), "{:?}", llvm.diagnostics);
    let want = fixture::oracle(dir);
    std::fs::write(dir.join("caller.c"), DRIVER).expect("write driver");
    let mut sizes = [0; 2];
    for (at, (name, code)) in [
        ("program.c", c.writer.text()),
        ("program.ll", llvm.text.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        sizes[at] = code.len();
        assert_eq!(
            code.contains(&format!("__nts_literal_{site}_")),
            compact,
            "{name} {site}"
        );
        if compact && site != "tree" {
            assert!(code.len() < 130_000, "{name} emitted {} bytes", code.len());
        }
        std::fs::write(dir.join(name), code).expect("write program");
        let mut build = Command::new("clang");
        build
            .current_dir(dir)
            .args(["-std=c11", "-O1", "-Wno-override-module", "-DNTS_POISON=1"]);
        if provider == hir::Memory::ReferenceCounting {
            build.arg("-DNTS_PROVIDER_RC");
        }
        if cfg!(target_os = "linux") && compact && site != "tree" {
            build
                .args(["-DCOLLECT_IN_BUILDER", "-Wl,--wrap=nts_array_new"])
                .arg(format!("-DBUILD_LITERAL={site}"));
        }
        let output = build
            .args([name, "nts_runtime.c", "caller.c", "-lm", "-o", "run"])
            .output_with_runtime_objects()
            .expect("clang");
        assert!(output.status.success(), "{name}: {output:?}");
        let run = Command::new(dir.join("run"))
            .output()
            .expect("native fixture");
        assert!(run.status.success(), "{name}: {run:?}");
        assert_eq!(run.stdout, want, "{name}");
    }
    sizes
}
