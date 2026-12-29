//! A structural cast's stop quotes the cast from the text the program was
//! written in, wherever that text is.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::repo_input;
use camino::Utf8PathBuf;
use nts_core::hir::{self, OpKind};
use nts_diagnostics::BundledText;
use nts_frontend_ts::Frontend;
use nts_semantic_schema::SemanticSnapshot;

/// How the program's one cast is described in the stops lowering writes.
fn described(snapshot: &SemanticSnapshot) -> String {
    let prepared = hir::prepare(
        snapshot,
        hir::backend::Backend::C,
        hir::EntryUnwind::Terminal,
    )
    .expect("prepared HIR verifies");
    let stops: Vec<String> = prepared
        .program
        .funcs
        .iter()
        .flat_map(|func| &func.values)
        .filter_map(|op| match &op.kind {
            OpKind::ConstString(text) => text.as_utf8().map(std::string::ToString::to_string),
            _ => None,
        })
        .collect();
    stops
        .iter()
        .find_map(|stop| {
            let (_, cast) = stop.split_once("through structural cast ")?;
            let (cast, _) = cast.split_once(" on a non-object")?;
            Some(cast.to_owned())
        })
        .unwrap_or_else(|| panic!("no cast is described in {stops:#?}"))
}

/// A bundled source's path names no file, so a cast in one is read from the
/// text the snapshot carries. The control is the same source read from disk.
#[test]
fn a_cast_in_a_bundled_source_is_quoted_from_its_bundled_text() {
    let project = Utf8PathBuf::try_from(repo_input::project(
        "compiler/core/tests/programs/a-structural-cast-names-its-source",
    ))
    .unwrap();
    let mut snapshot = Frontend::new(&project)
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&project.join("tsconfig.json"))
        .unwrap();
    let on_disk = "`{ side: number }` at nts-workspace:///src/main.ts:4:25";
    assert_eq!(described(&snapshot), on_disk);

    let source = snapshot
        .sources
        .iter_mut()
        .find(|source| source.uri == "nts-workspace:///src/main.ts")
        .unwrap();
    source.bundled = Some(BundledText {
        provider: "a-provider".to_owned(),
        text: source.written_text().unwrap().into_owned(),
    });
    source.display_path = project.join(".nts/bundled/main.ts");
    assert_eq!(
        described(&snapshot),
        format!("{on_disk} (a source nts bundles, from a-provider)")
    );
}
