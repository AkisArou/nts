//! A program built for a string limit, on the JVM.
//!
//! The over-long string fixture's cases, built for a limit of kilobytes
//! (`string_limit_escapes`), throw node's `RangeError` at each escape of a
//! refused string, the cases that build onto a builder included: at the
//! language's limit those hold more heap than a test may take. The runtime
//! holds no limit of its own; the program passes its own to each refusing
//! helper, and a program built by default passes the language's.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use nts_core::hir::{self, string_limit::StringLimit};
use nts_frontend_ts::Frontend;

use crate::common;
use crate::string_limit_escapes::{self, EXPECTED, LIMIT};

const DRIVER: &str = "import nts.gen.Program;
import nts.rt.NtsValue;
import nts.rt.NtsView;
import nts.rt.NtsViewF64;

public final class Drive {
    public static void main(String[] args) throws Exception {
        Program.class.getMethod(args[0]).invoke(null);
        System.out.print(Program.escapes());

        // The view fits in the test heap. Growing its decimal text up to the
        // limit would exhaust the heap before the join could signal overflow.
        NtsView view = NtsViewF64.of(1_200_000);
        NtsView.fill(view, -0.0000012345678901234567, 0, 1_200_000);
        if (NtsValue.valueToString(NtsValue.ofObject(view), 16_000_000) != null) {
            throw new AssertionError(\"the join must refuse before allocating its output\");
        }
    }
}
";

fn emitted(dir: &std::path::Path, source: &str, limit: StringLimit) -> nts_codegen_jvm::Emitted {
    let tsconfig = string_limit_escapes::write_project(dir, source);
    let snapshot = Frontend::new(tsconfig.parent().expect("the project directory"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    assert!(!snapshot.has_errors(), "the program should typecheck");
    let provider = nts_codegen_common::provider::host_gc("jvm", false)
        .expect("the JVM prepares with the host's collector");
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider,
            string_limit: limit,
            ..hir::Options::new(hir::backend::Backend::Jvm, hir::EntryUnwind::Terminal)
        },
    )
    .expect("prepared HIR should verify");
    assert_eq!(prepared.program.string_limit, limit);
    let emitted = nts_codegen_jvm::emit(&prepared.program);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    emitted
}

#[test]
fn each_escape_of_a_refused_string_throws_at_a_small_limit_on_the_jvm() {
    let (Some(javac), Some(java)) = (common::tool("javac"), common::tool("java")) else {
        eprintln!("SKIP: no JDK");
        return;
    };
    let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-jvm-string-limit-escapes");
    let _ = std::fs::remove_dir_all(&dir);
    let emitted = emitted(
        &dir,
        &string_limit_escapes::source(),
        StringLimit::new(LIMIT),
    );
    let classes = dir.join("classes");
    for class in &emitted.classes {
        let path = classes.join(class.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, &class.bytes).unwrap();
    }
    let jar = dir.join(nts_codegen_jvm::RUNTIME_JAR_NAME);
    std::fs::write(&jar, nts_codegen_jvm::runtime_jar().as_ref()).unwrap();
    std::fs::write(dir.join("Drive.java"), DRIVER).unwrap();
    let classpath = format!("{}:{}", classes.display(), jar.display());
    let compiled = nts_codegen_jvm::toolchain::command(javac)
        .args(["-cp", &classpath, "-d"])
        .arg(&classes)
        .arg(dir.join("Drive.java"))
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    // A heap a tenth of what the language's limit would need for one string.
    let ran = nts_codegen_jvm::toolchain::command(java)
        .args(["-Xmx32m", "-Xverify:all", "-cp", &classpath, "Drive"])
        .arg(nts_codegen_jvm::module_init_method())
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(String::from_utf8(ran.stdout).unwrap(), EXPECTED);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Built by default, a program passes the language's limit to the runtime:
/// a constant of the program's own class, which the runtime has none of.
#[test]
fn a_program_built_by_default_passes_the_languages_limit() {
    let dir = crate::scratch::StdScratchDir::path_in_std_target("nts-jvm-string-limit-default");
    let _ = std::fs::remove_dir_all(&dir);
    let source = "export function joined(a: string, b: string): string { return a + b; }\n";
    let emitted = emitted(&dir, source, StringLimit::default());
    // `CONSTANT_Integer`, then the limit, big-endian.
    let mut constant = vec![3u8];
    constant.extend(536_870_888_i32.to_be_bytes());
    let holds = |bytes: &[u8]| {
        bytes
            .windows(constant.len())
            .any(|at| at == constant.as_slice())
    };
    assert!(
        emitted.classes.iter().any(|class| holds(&class.bytes)),
        "the program's class holds the language's limit"
    );
    let runtime = std::fs::read_to_string(crate::repo_input::file(
        "runtime/jvm/member-templates/src/nts/rt/NtsRuntime.java.in",
    ))
    .unwrap();
    assert!(
        !runtime.contains("536870888"),
        "the runtime holds no limit of its own"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
