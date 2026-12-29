//! Heap callback cycles must have a final root decrement, with both emitters.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime_objects::RuntimeObjects as _;
use camino::Utf8Path;
use nts_core::hir::{self, OpKind};
use nts_frontend_ts::Frontend;
use std::process::Command;

use crate::scratch;
use scratch::ScratchDir;

const SOURCE: &str = include_str!(
    "../../../../tests/programs/a-dropped-object-whose-callback-captures-it/src/main.ts"
);
const DRIVER: &str = r#"
#include "nts_runtime.h"
#include <stdio.h>
extern double captured(double);
extern double notCaptured(double);
extern double framePlaced(double);
extern double peek(double);
int main(void) {
  double (*cases[])(double) = {captured, notCaptured, framePlaced, peek};
  for (int i = 0; i < 32; ++i) {
    for (size_t j = 0; j < sizeof(cases) / sizeof(cases[0]); ++j) {
      printf("%.0f\n", cases[j](i));
      nts_collect_cycles();
      if (nts_live_count() != 0 || nts_live_bytes() != 0) {
        fprintf(stderr, "case %zu input %d: %zu objects, %zu bytes remain\n",
                j, i, nts_live_count(), nts_live_bytes());
        return 3;
      }
    }
  }
  return 0;
}
"#;

fn checked(command: &mut Command) -> Vec<u8> {
    let output = command
        .output_with_runtime_objects()
        .expect("execute toolchain");
    assert!(
        output.status.success(),
        "{command:?}: {:?}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty(), "{command:?}: {:?}", output.stderr);
    output.stdout
}

#[test]
fn abandoned_callback_cycles_leave_no_live_storage() {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let dir = ScratchDir::in_target("native");
    std::fs::write(dir.join("main.ts"), SOURCE).unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .unwrap();
    std::fs::write(dir.join("drive.c"), DRIVER).unwrap();
    std::fs::write(
        dir.join("expected.mjs"),
        "import * as m from './main.ts';\nfor(let i=0;i<32;i++) for(const name of ['captured','notCaptured','framePlaced','peek']) process.stdout.write(String(m[name](i))+'\\n');\n",
    )
    .unwrap();
    let expected = checked(Command::new("node").arg(dir.join("expected.mjs")));
    let prepared = prepare_counted(&dir);
    for (name, frame) in [("captured", false), ("framePlaced", true)] {
        let func = prepared
            .program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .unwrap();
        assert!(
            func.values.iter().any(
                |op| matches!(op.kind, OpKind::ObjectNew { frame: actual, .. } if actual == frame)
            ),
            "{name} must exercise its storage mode"
        );
    }
    run_counted(&dir, &prepared.program, &expected);
}

#[test]
fn counted_array_append_and_overwrite_leave_no_live_storage() {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let dir = ScratchDir::in_target("counted-array-write");
    std::fs::write(
        dir.join("main.ts"),
        include_str!(
            "../../../../tests/programs/a-reference-array-write-at-the-next-slot/src/main.ts"
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .unwrap();
    std::fs::write(
        dir.join("drive.c"),
        r#"
#include "nts_runtime.h"
#include <stdio.h>
extern double writeReferenceSlot(double);
extern double writeManagedSlot(double);
int main(void) {
  double (*stores[])(double) = {writeReferenceSlot, writeManagedSlot};
  for (int i = 0; i < 32; ++i) {
    for (size_t store = 0; store < sizeof(stores) / sizeof(stores[0]); ++store) {
      for (int at = 1; at <= 2; ++at) {
        const double length = stores[store](at);
        if (length != (at == 1 ? 2.0 : 3.0)) return 1;
        nts_collect_cycles();
        if (nts_live_count() != 0 || nts_live_bytes() != 0) {
          fprintf(stderr, "store %zu index %d: %zu objects, %zu bytes remain\n",
                  store, at, nts_live_count(), nts_live_bytes());
          return 2;
        }
      }
    }
  }
  return 0;
}
"#,
    )
    .unwrap();
    let prepared = prepare_counted(&dir);
    run_counted(&dir, &prepared.program, b"");
}

fn prepare_counted(dir: &Utf8Path) -> hir::Prepared {
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider: hir::Memory::ReferenceCounting,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::Llvm,
                nts_core::hir::EntryUnwind::Terminal,
            )
        },
    )
    .expect("prepared HIR");
    assert!(
        prepared.diagnostics.is_empty(),
        "{:?}",
        prepared.diagnostics
    );
    prepared
}

fn run_counted(dir: &Utf8Path, program: &hir::Program, expected: &[u8]) {
    let c = nts_codegen_c::emit(program, hir::native::NativeAbi::LP64);
    let llvm = nts_codegen_llvm::emit(program, nts_codegen_llvm::Platform::SYSV_X86_64);
    assert!(c.is_complete(), "{:?}", c.diagnostics);
    assert!(llvm.diagnostics.is_empty(), "{:?}", llvm.diagnostics);
    std::fs::write(dir.join("program.c"), c.writer.text()).unwrap();
    std::fs::write(dir.join("program.ll"), llvm.text).unwrap();
    let mut runtime = Vec::new();
    for file in c.support_files() {
        let path = file.write(dir.as_std_path()).unwrap();
        if file.compiled {
            runtime.push(path);
        }
    }
    for input in ["program.c", "program.ll"] {
        for poison in [false, true] {
            let binary = dir.join(format!("run-{input}-{poison}"));
            let mut cc = Command::new("clang");
            cc.current_dir(dir.as_std_path()).args([
                "-std=c11",
                "-O1",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-Wno-override-module",
                "-DNTS_PROVIDER_RC",
                "-I.",
            ]);
            if poison {
                cc.args([
                    "-DNTS_POISON=1",
                    "-fsanitize=address",
                    "-fno-sanitize-recover=all",
                ]);
            }
            checked(
                cc.arg(input)
                    .arg("drive.c")
                    .args(&runtime)
                    .args(["-lm", "-o"])
                    .arg(&binary),
            );
            assert_eq!(
                crate::bounded_run::command(&binary, 120)
                    .run()
                    .clean_stdout(&binary),
                expected,
                "{input} poison={poison}"
            );
        }
    }
}
