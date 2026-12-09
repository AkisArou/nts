//! Throw-only blocks leave their function in native preparation, and the
//! verifier holds the frame boundary between the two (`hir::cold_regions`).
use crate::scratch;

use nts_core::hir::{self, Callee, OpKind, backend::Backend};
use nts_frontend_ts::Frontend;

const SOURCE: &str = r#"
class Reader {
  pos = 0;
  state = 0;
  field = -1;
  text: string;
  constructor(text: string) {
    this.text = text;
  }
  finish(): void {
    if (this.state !== 0) {
      let where = "";
      if (this.pos >= 0) where = " at " + this.pos;
      if (this.field === 7) throw new TypeError("bad field" + where);
      throw new TypeError("unexpected end" + where);
    }
  }
}

export function total(texts: string[], state: number): number {
  let sum = 0;
  for (let i = 0; i < texts.length; i++) {
    const reader = new Reader(texts[i]!);
    reader.state = state;
    reader.finish();
    sum += reader.text.length;
  }
  return sum;
}

export function rethrow(e: Error, x: number): number {
  if (x < 0) throw e;
  return x;
}

export function caught(x: number): number {
  try {
    if (x < 0) throw new RangeError("negative " + x);
    return x;
  } catch {
    return 0;
  }
}
"#;

fn prepared(name: &str, backend: Backend) -> hir::Prepared {
    let root = scratch::ScratchDir::in_target(&format!("cold-regions-{name}"));
    std::fs::create_dir_all(&root).expect("fixture directory");
    std::fs::write(root.join("main.ts"), SOURCE).expect("source");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .expect("tsconfig");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("capture");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    hir::prepare(&snapshot, backend, hir::EntryUnwind::Terminal).expect("valid HIR")
}

fn calls(func: &hir::Func, wanted: impl Fn(&Callee) -> bool) -> usize {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter(|value| {
            matches!(&func.value(**value).kind, OpKind::Call { callee, .. } if wanted(callee))
        })
        .count()
}

fn throws(callee: &Callee) -> bool {
    matches!(callee, Callee::External(name) if name == "nts_uncaught" || name == "nts_raise")
}

#[test]
fn message_building_that_feeds_two_throws_leaves_its_function() {
    let program = prepared("native", Backend::C).program;
    let (outlined, from) = program
        .outlined
        .iter()
        .find(|(_, from)| from.starts_with("Reader#finish"))
        .expect("finish's throw region is outlined");
    let finish = program
        .funcs
        .iter()
        .find(|f| &f.name == from)
        .expect("finish");
    let cold = program
        .funcs
        .iter()
        .find(|f| &f.name == outlined)
        .expect("the outlined function is in the program");
    assert_eq!(calls(finish, throws), 0, "no throw stays in finish");
    assert_eq!(calls(cold, throws), 2, "both throws moved together");
    assert_eq!(
        calls(
            finish,
            |callee| matches!(callee, Callee::Direct(n) if n == outlined)
        ),
        1
    );
    assert!(!cold.exported);
    assert_eq!(cold.origin, finish.origin, "diagnostics name the source");
}

#[test]
fn a_bare_rethrow_and_a_locally_caught_throw_stay() {
    let program = prepared("stays", Backend::Llvm).program;
    for from in program.outlined.values() {
        assert!(
            !from.starts_with("rethrow") && !from.starts_with("caught"),
            "{from} lost blocks it should keep"
        );
    }
    let caught = program
        .funcs
        .iter()
        .find(|f| f.name == "caught")
        .expect("caught");
    assert!(
        hir::cold_regions::doomed_blocks(caught).iter().all(|d| !d),
        "a throw its own handler catches reaches a return"
    );
}

#[test]
fn the_jvm_keeps_its_functions_whole() {
    let program = prepared("jvm", Backend::Jvm).program;
    assert!(program.outlined.is_empty());
}

/// The outlined function may place storage in its own frame (the message's
/// number text does), but nothing it throws may hold that storage.
#[test]
fn a_thrown_frame_object_is_invalid() {
    let mut program = prepared("verify", Backend::C).program;
    assert!(
        hir::verify::verify(&program).is_ok(),
        "the outlined program verifies"
    );
    let outlined = program
        .outlined
        .keys()
        .next()
        .expect("an outlined function")
        .clone();
    let cold = program
        .funcs
        .iter_mut()
        .find(|f| f.name == outlined)
        .expect("outlined");
    let object = hir::ValueId(u32::try_from(cold.values.len()).expect("fits"));
    let origin = cold.origin.clone();
    cold.values.push(hir::Op {
        kind: OpKind::ObjectNew { frame: true },
        ty: hir::HirType::Erased,
        origin,
    });
    let (block, at) = cold
        .blocks
        .iter()
        .enumerate()
        .find_map(|(block, body)| {
            body.ops
                .iter()
                .position(|v| {
                    matches!(&cold.values[v.0 as usize].kind, OpKind::Call { callee, .. } if throws(callee))
                })
                .map(|at| (block, at))
        })
        .expect("a throw");
    let call = cold.blocks[block].ops[at];
    if let OpKind::Call { args, .. } = &mut cold.values[call.0 as usize].kind {
        args[0] = object;
    }
    cold.blocks[block].ops.insert(at, object);
    let problems = hir::verify::verify(&program).expect_err("a frame object thrown");
    assert!(
        problems.iter().any(|problem| matches!(
            problem,
            hir::verify::Invalid::OutlinedFrameStorage { func, value }
                if *func == outlined && *value == object
        )),
        "{problems:?}"
    );
}
