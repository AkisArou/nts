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

export function total(texts: string[], state: number, pos: number, field: number): number {
  let sum = 0;
  for (let i = 0; i < texts.length; i++) {
    const reader = new Reader(texts[i]!);
    reader.state = state;
    reader.pos = pos;
    reader.field = field;
    reader.finish();
    sum += reader.text.length;
  }
  return sum;
}

export function rethrow(e: Error, x: number): number {
  if (x < 0) throw e;
  return x;
}

function parts(n: number): string[] {
  if (n > 1e9) throw new RangeError("too big");
  return [String(n), "x"];
}

export function raise(n: number, saved: { value: string }): never {
  const list = parts(n);
  try {
    throw n;
  } finally {
    saved.value = list[0]!;
  }
}

export function attempt(n: number): string {
  const saved = { value: "" };
  try {
    raise(n, saved);
  } catch {
    return saved.value;
  }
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
    prepared_with(name, backend, hir::EntryUnwind::Terminal)
}

fn prepared_with(name: &str, backend: Backend, entry: hir::EntryUnwind) -> hir::Prepared {
    let root = scratch::ScratchDir::in_target(&format!("cold-regions-{name}"));
    std::fs::create_dir_all(&root).expect("fixture directory");
    std::fs::write(root.join("main.ts"), SOURCE).expect("source");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .expect("tsconfig");
    let snapshot = Frontend::new(root.to_path_buf())
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("capture");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    hir::prepare(&snapshot, backend, entry).expect("valid HIR")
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
    // Each message's concatenation checks the string limit, and the
    // function's one RangeError, which both checks throw, moves with the
    // TypeErrors it builds the messages for.
    assert_eq!(
        calls(cold, throws),
        3,
        "both throws and their message length checks moved together"
    );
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

/// A `never` function raises by a bare return, as a `void` one does: its
/// stub returns bare and calls a `void` function, where a returned `never`
/// value is one no backend can emit. `raise`'s raising variant (it is called
/// inside `attempt`'s `try`) keeps its entry: `parts` may raise first.
#[test]
fn a_never_function_raises_through_a_bare_return() {
    let program = prepared("never", Backend::C).program;
    let (outlined, from) = program
        .outlined
        .iter()
        .find(|(_, from)| from.starts_with("raise"))
        .expect("raise's finally and throw are outlined");
    let raise = program
        .funcs
        .iter()
        .find(|f| &f.name == from)
        .expect("raise");
    let cold = program
        .funcs
        .iter()
        .find(|f| &f.name == outlined)
        .expect("the outlined function");
    assert_eq!(raise.return_type, hir::HirType::Never);
    assert_eq!(cold.return_type, hir::HirType::Void);
    let stub = raise
        .blocks
        .iter()
        .find(|b| {
            b.ops.iter().any(|v| {
                matches!(&raise.value(*v).kind, OpKind::Call { callee: Callee::Direct(n), .. } if n == outlined)
            })
        })
        .expect("the stub");
    assert!(matches!(stub.terminator, hir::Terminator::Return(None)));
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
fn a_thrown_frame_object_is_invalid_where_a_host_can_resume() {
    // A terminal `nts_uncaught` never returns and keeps no payload, so only a
    // resuming product makes a thrown frame object outlive its frame
    // (memory.md, M9: the product's entry contract governs the lifetime of an
    // uncaught payload).
    for (entry, invalid) in [
        (hir::EntryUnwind::Resuming, true),
        (hir::EntryUnwind::Terminal, false),
    ] {
        thrown_frame_object(entry, invalid);
    }
}

fn thrown_frame_object(entry: hir::EntryUnwind, invalid: bool) {
    let mut program = prepared_with("verify", Backend::C, entry).program;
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
        kind: OpKind::ObjectNew {
            frame: true,
            region: None,
        },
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
    let problems = hir::verify::verify(&program).err().unwrap_or_default();
    assert_eq!(
        invalid,
        problems.iter().any(|problem| matches!(
            problem,
            hir::verify::Invalid::OutlinedFrameStorage { func, value }
                if *func == outlined && *value == object
        )),
        "{problems:?}"
    );
}
