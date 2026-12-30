//! A class test on an object that is there compares its descriptor in place;
//! one on a value that may be no object asks the runtime (#1919).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::scratch::ScratchDir;

use nts_core::hir;
use nts_frontend_ts::Frontend;

const SOURCE: &str = r"
interface Point { x: number; y: number }
class Flat { x: number; y: number; constructor(x: number) { this.x = x; this.y = 1; } }
class Moved { tag = 1; x: number; y: number; constructor(x: number) { this.x = x; this.y = 1; } }
export function through(n: number): number {
  const all: Point[] = [new Flat(n), new Moved(n)];
  let sum = 0;
  for (let i = 0; i < n; i++) sum += all[i % 2]!.x;
  return sum;
}
export function erased(value: unknown): boolean { return value instanceof Moved; }
";

#[test]
fn the_operand_picks_the_form_of_a_class_test() {
    let dir = ScratchDir::in_target("class-tests-c");
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), SOURCE).unwrap();
    let snapshot = Frontend::new(dir.to_path_buf())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal),
    )
    .unwrap();
    let emitted = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    let text = emitted.writer.text();
    let named = text.matches(")->descriptor == &").count();
    let asked = text.matches("nts_is_class(").count();
    // However many copies `through` is compiled to, no test in it calls.
    assert!(named > 0, "no class test names its object: {text}");
    assert_eq!(asked, 1, "only `erased` asks the runtime: {text}");
}
