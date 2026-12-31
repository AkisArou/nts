//! Sites that read many fields of several types by a key share the arms
//! (`hir::keyed_arms`). Fields of one type and short lists keep their own: the
//! C compiler folds the first, and a call costs what the second do.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, Callee, OpKind};
use nts_frontend_ts::Frontend;

fn prepared() -> hir::Program {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs/keyed-arms/tsconfig.json")
        .canonicalize_utf8()
        .expect("the program is checked in");
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&tsconfig)
        .expect("snapshot should succeed");
    hir::prepare(
        &snapshot,
        nts_core::hir::backend::Backend::C,
        nts_core::hir::EntryUnwind::Terminal,
    )
    .expect("valid HIR")
    .program
}

/// The shared arms `name` calls, and the fields it reads by itself.
fn reads(program: &hir::Program, name: &str) -> (Vec<String>, usize) {
    let func = program.funcs.iter().find(|func| func.name == name).unwrap();
    let mut shared = Vec::new();
    let mut fields = 0;
    for id in func.blocks.iter().flat_map(|block| &block.ops) {
        match &func.value(*id).kind {
            OpKind::Call {
                callee: Callee::Direct(callee),
                ..
            } if callee.starts_with("keyed@") => shared.push(callee.clone()),
            OpKind::FieldGet { .. } => fields += 1,
            _ => {}
        }
    }
    (shared, fields)
}

#[test]
fn only_long_lists_of_several_types_share_their_arms() {
    let program = prepared();
    let first = reads(&program, "longFirst");
    assert_eq!(first, (vec!["keyed@0".to_owned()], 0));
    assert_eq!(reads(&program, "longSecond"), first);
    for (name, fields) in [
        ("evenFirst", 10),
        ("evenSecond", 10),
        ("shortFirst", 4),
        ("shortSecond", 4),
    ] {
        assert_eq!(reads(&program, name), (Vec::new(), fields), "{name}");
    }
    assert_eq!(
        reads(&program, "keyed@0"),
        (Vec::new(), 10),
        "the shared arms are the reads themselves"
    );
}
