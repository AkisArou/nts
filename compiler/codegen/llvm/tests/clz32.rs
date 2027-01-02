use crate::repo_input;
use camino::Utf8PathBuf;
use nts_codegen_common::compile_flags::NativeCpu;
use nts_codegen_llvm::Platform;
use nts_core::hir::{self, backend::Backend};
use nts_frontend_ts::Frontend;

#[test]
fn scalar_clz32_is_emitted_only_for_a_target_with_scalar_lzcnt() {
    let project = Utf8PathBuf::from_path_buf(repo_input::project("tests/programs/math-clz32"))
        .expect("UTF-8 fixture path");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&project.join("tsconfig.json"))
        .expect("capture clz32 and its shift-loop control");
    let prepared = hir::prepare(&snapshot, Backend::Llvm, hir::EntryUnwind::Terminal)
        .expect("prepare clz32 fixture");

    let portable = Platform::SYSV_X86_64;
    let baseline = portable.for_cpu(NativeCpu::for_target("x86_64", true));
    let v3 = portable.for_cpu(NativeCpu::for_target("x86_64", false));
    let arm = Platform::LINUX_ARM64.for_cpu(NativeCpu::for_target("aarch64", false));
    for (platform, scalar) in [
        (portable, false),
        (baseline, false),
        (v3, true),
        (arm, false),
    ] {
        let emitted = nts_codegen_llvm::emit(&prepared.program, platform);
        assert!(emitted.diagnostics.is_empty(), "{:?}", emitted.diagnostics);
        assert_eq!(emitted.text.contains("asm \"lzcntl"), scalar);
        assert_eq!(emitted.text.contains("@llvm.ctlz.i32("), !scalar);
        let control = emitted
            .text
            .split_once("define double @counted(")
            .and_then(|(_, tail)| tail.split_once("\n}"))
            .expect("emitted shift-loop control")
            .0;
        assert!(!control.contains("lzcntl") && !control.contains("@llvm.ctlz"));
    }

    let c = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
    assert!(c.is_complete(), "{:?}", c.diagnostics);
    assert!(
        c.writer
            .text()
            .contains("#if defined(__LZCNT__) && !defined(__AVX512CD__)")
    );
    assert!(
        c.writer
            .text()
            .contains("== 0 ? 32u : (uint32_t)__builtin_clz(")
    );
}
