//! A function `hir::cold_regions` made of throw-only blocks is declared and
//! defined `cold` and never inlined, so clang keeps it out of its caller's
//! machine code (#1481).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::scratch::ScratchDir;

use nts_core::hir;
use nts_frontend_ts::Frontend;

const SOURCE: &str = r#"
class Reader {
  pos = 0;
  state = 0;
  field = -1;
  finish(): void {
    if (this.state !== 0) {
      let where = "";
      if (this.pos >= 0) where = " at " + this.pos;
      if (this.field === 7) throw new TypeError("bad field" + where);
      throw new TypeError("unexpected end" + where);
    }
  }
}

export function total(n: number, state: number): number {
  let sum = 0;
  for (let i = 0; i < n; i++) {
    const reader = new Reader();
    reader.state = state;
    reader.finish();
    sum += reader.pos;
  }
  return sum;
}
"#;

#[test]
fn an_outlined_throw_region_is_cold_and_never_inlined() {
    let dir = ScratchDir::in_target("cold-regions-c");
    std::fs::write(
        dir.join("tsconfig.json"),
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(dir.join("main.ts"), SOURCE).unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "fixture must typecheck");
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options::new(
            nts_core::hir::backend::Backend::C,
            nts_core::hir::EntryUnwind::Terminal,
        ),
    )
    .unwrap();
    let outlined = prepared
        .program
        .outlined
        .iter()
        .find(|(_, from)| from.starts_with("Reader#finish"))
        .map(|(into, _)| into.clone())
        .expect("finish's throws are outlined");
    let emitted = nts_codegen_c::emit(&prepared.program, nts_core::hir::native::NativeAbi::LP64);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    let text = emitted.writer.text();
    let symbol = crate::c_function_symbol::function_symbol(text, &outlined);
    let definition = text
        .lines()
        .find(|line| line.ends_with('{') && line.contains(&format!(" {symbol}(")))
        .expect("a definition");
    assert!(
        definition.starts_with("__attribute__((cold, noinline)) static "),
        "{definition}"
    );
    assert!(
        text.lines()
            .any(|line| line.starts_with(char::is_whitespace)
                && line.contains(&format!("{symbol}("))),
        "its caller calls it"
    );
}
