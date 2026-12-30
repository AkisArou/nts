use crate::runtime_objects::RuntimeObjects as _;
use nts_core::hir;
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
    size_t before = nts_live_count();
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
    nts_collect_cycles();
    return nts_live_count() != before;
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

fn check(dir: &crate::scratch::ScratchDir, site: &str, compact: bool) {
    let snapshot = fixture::frontend()
        .snapshot(&dir.join("tsconfig.json"))
        .expect("capture");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider: hir::Memory::ReferenceCounting,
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
    for (name, code) in [
        ("program.c", c.writer.text()),
        ("program.ll", llvm.text.as_str()),
    ] {
        assert_eq!(
            code.contains(&format!("__nts_literal_{site}_")),
            compact,
            "{name} {site}"
        );
        if compact {
            assert!(code.len() < 130_000, "{name} emitted {} bytes", code.len());
        }
        std::fs::write(dir.join(name), code).expect("write program");
        let mut build = Command::new("clang");
        build.current_dir(dir).args([
            "-std=c11",
            "-O1",
            "-Wno-override-module",
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
        ]);
        if cfg!(target_os = "linux") && compact {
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
}
