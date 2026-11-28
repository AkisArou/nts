//! A stack check goes only on a call that can come back to its caller.
//!
//! The checks are placed before closure calls are made direct, so a call
//! through a closure would enter any body its slot holds, and every closure
//! of one signature would share a cycle. `twice` below calls `mix` through a
//! module-scope `const`: the receiver can hold only `mix`, and reading that
//! call as the whole slot made `twice` a cycle of its own, checked on every
//! call. `benchmarks/cases/module-closures` paid 5.5 times its count for it.
//!
//! The control is `down`, which calls itself through its own `const` and is
//! a cycle, so it keeps its check.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::scratch;
use scratch::ScratchDir;

use camino::Utf8Path;
use nts_core::hir::{self, Callee, OpKind};
use nts_frontend_ts::Frontend;

const SOURCE: &str = r"
const mix = (x: number): number => (x * 3 + 1) | 0;

const twice = (x: number): number => mix(mix(x)) | 0;

const down = (n: number): number => (n <= 0 ? 0 : down(n - 1) + 1);

function drive(f: (x: number) => number, times: number): number {
  let total = 0;
  for (let i = 0; i < times; i++) {
    total = (total ^ f(i)) | 0;
  }
  return total;
}

export function work(seed: number): number {
  return (twice(seed) + drive(mix, 8) + drive(twice, 8) + down(seed & 7)) | 0;
}
";

/// Whether the body declared at `marker` in [`SOURCE`] checks the stack.
fn checks(program: &hir::Program, marker: &str) -> bool {
    let start = u32::try_from(SOURCE.find(marker).expect("the marker is in the source")).unwrap();
    let func = program
        .funcs
        .iter()
        .find(|func| {
            let span = func.origin.location.span;
            span.start <= start && start < span.end && func.name.contains("#call")
        })
        .unwrap_or_else(|| panic!("the closure at `{marker}` is in the program"));
    func.values.iter().any(|op| {
        matches!(
            &op.kind,
            OpKind::Call { callee: Callee::External(name), .. } if name.starts_with("nts_stack_")
        )
    })
}

#[test]
fn a_closure_call_whose_receiver_holds_one_closure_is_not_read_as_its_slot() {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .unwrap();
    let dir = ScratchDir::in_target("stack-check-placement");
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), SOURCE).unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    let prepared = hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("prepared HIR should verify");

    assert!(
        !checks(&prepared.program, "(x: number): number => mix"),
        "`twice` calls only `mix`, which calls nothing: no cycle passes it",
    );
    assert!(
        checks(&prepared.program, "(n: number): number =>"),
        "`down` calls itself through its `const`, and keeps its check",
    );
}
