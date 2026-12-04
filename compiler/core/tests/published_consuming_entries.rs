//! Publication borrows; direct calls hand a reference to the one stored body.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, Callee, Func, OpKind};
use nts_frontend_ts::Frontend;

fn prepared(provider: hir::Memory) -> hir::Prepared {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs/a-direct-call-hands-an-argument-to-a-published-method/tsconfig.json")
        .canonicalize_utf8()
        .unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::C,
                nts_core::hir::EntryUnwind::Terminal,
            )
        },
    )
    .unwrap()
}

fn operations(func: &Func) -> impl Iterator<Item = &OpKind> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .map(|id| &func.value(*id).kind)
}

fn argument_counts(func: &Func, target: &str) -> (usize, usize) {
    let argument = operations(func)
        .find_map(|op| match op {
            OpKind::Call {
                callee: Callee::Direct(callee),
                args,
                ..
            } if callee == target => args.first().copied(),
            _ => None,
        })
        .unwrap();
    let retained = operations(func)
        .filter(|op| matches!(op, OpKind::Retain(value) if *value == argument))
        .count();
    let released = operations(func)
        .filter(|op| matches!(op, OpKind::Release(value) if *value == argument))
        .count();
    (retained, released)
}

#[test]
fn published_entries_borrow_and_direct_calls_consume_the_single_body() {
    let prepared = prepared(hir::Memory::ReferenceCounting);
    assert!(prepared.rejected.is_empty(), "{:?}", prepared.rejected);
    let program = &prepared.program;
    let find = |name: &str| program.funcs.iter().find(|func| func.name == name).unwrap();
    let summaries = hir::own::summarize(program, &program.layouts);
    assert!(summaries.consumes("publish").is_none());
    assert!(
        summaries
            .consumes("@consuming:publish")
            .unwrap()
            .contains(&0)
    );
    let entry = find("publish");
    assert_eq!(
        operations(entry)
            .filter(|op| matches!(op, OpKind::Call { .. }))
            .count(),
        1
    );
    assert!(!operations(entry).any(|op| matches!(op, OpKind::GlobalSet { .. })));
    assert_eq!(
        operations(entry)
            .filter(|op| matches!(op, OpKind::Retain(_)))
            .count(),
        1
    );
    assert_eq!(
        operations(entry)
            .filter(|op| matches!(op, OpKind::Release(_)))
            .count(),
        0
    );
    assert!(
        operations(find("@consuming:publish")).any(|op| matches!(op, OpKind::GlobalSet { .. }))
    );
    assert!(!operations(find("@consuming:publish")).any(|op| matches!(op, OpKind::Retain(_))));
    for name in ["direct", "stillUsed"] {
        assert!(
            operations(find(name)).any(|op| matches!(op,
            OpKind::Call { callee: Callee::Direct(target), .. } if target == "@consuming:publish"))
        );
        assert_eq!(
            argument_counts(find(name), "@consuming:publish"),
            if name == "direct" { (0, 0) } else { (1, 1) },
            "{name}: a dying argument moves; a later use needs a caller-owned reference"
        );
    }
    assert!(
        !program
            .funcs
            .iter()
            .any(|func| func.name == "@consuming:onlyPublished")
    );
    assert!(
        !program
            .funcs
            .iter()
            .any(|func| func.name.starts_with("@consuming:") && func.name.ends_with("#whole")),
        "a guarded specialization has no borrowed caller"
    );
    assert!(
        !program
            .funcs
            .iter()
            .any(|func| func.name.starts_with("@consuming:") && func.name.contains("#constructor"))
    );
    for layout in &program.layouts {
        assert!(
            layout
                .methods
                .iter()
                .flatten()
                .all(|name| !name.starts_with("@consuming:"))
        );
    }
}

#[test]
fn recursive_direct_calls_use_the_same_consuming_body() {
    let prepared = prepared(hir::Memory::ReferenceCounting);
    let body = prepared
        .program
        .funcs
        .iter()
        .find(|func| func.name == "@consuming:recurse")
        .unwrap();
    assert!(operations(body).any(|op| matches!(op,
        OpKind::Call { callee: Callee::Direct(target), .. } if target == "@consuming:recurse")));
    assert!(!operations(body).any(|op| matches!(op,
        OpKind::Call { callee: Callee::Direct(target), .. } if target == "recurse")));
}

#[test]
fn a_storage_permission_moves_to_the_body_and_leaves_the_adapter() {
    let before = prepared(hir::Memory::NoGc).program;
    let after = prepared(hir::Memory::ReferenceCounting).program;
    let moved: Vec<_> = before
        .interface_access
        .storage_bodies
        .iter()
        .filter(|(name, _)| {
            after
                .funcs
                .iter()
                .any(|func| func.name == format!("@consuming:{name}"))
        })
        .collect();
    assert_ne!(
        moved.len(),
        0,
        "the interface setter exercises body-owned authority"
    );
    for (name, owner) in moved {
        assert!(!after.interface_access.storage_bodies.contains_key(name));
        assert_eq!(
            after
                .interface_access
                .storage_bodies
                .get(&format!("@consuming:{name}")),
            Some(owner)
        );
        assert!(after.dispatch_targets().any(|target| target == name));
    }
}

#[test]
fn the_body_is_moved_without_copying_or_changing_its_signature() {
    let before = prepared(hir::Memory::NoGc).program;
    let after = prepared(hir::Memory::ReferenceCounting).program;
    for body in after
        .funcs
        .iter()
        .filter(|func| func.name.starts_with("@consuming:"))
    {
        let name = body.name.strip_prefix("@consuming:").unwrap();
        let original = before.funcs.iter().find(|func| func.name == name).unwrap();
        let entry = after.funcs.iter().find(|func| func.name == name).unwrap();
        assert_eq!(body.params.len(), original.params.len());
        assert_eq!(body.return_type, original.return_type);
        assert_eq!(entry.params.len(), original.params.len());
        for (actual, expected) in entry.params.iter().zip(&original.params) {
            assert_eq!(actual.ty, expected.ty);
            assert_eq!(actual.shape, expected.shape);
        }
        assert_eq!(
            operations(body)
                .filter(|op| matches!(op, OpKind::GlobalSet { .. } | OpKind::FieldSet { .. }))
                .count(),
            operations(original)
                .filter(|op| matches!(op, OpKind::GlobalSet { .. } | OpKind::FieldSet { .. }))
                .count()
        );
        assert!(
            !operations(entry)
                .any(|op| matches!(op, OpKind::GlobalSet { .. } | OpKind::FieldSet { .. }))
        );
    }
}

fn resumable_fixture() -> hir::Program {
    let config = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/programs/resumable-consuming/tsconfig.json")
        .canonicalize_utf8()
        .unwrap();
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            provider: hir::Memory::NoGc,
            roots: hir::reachable::Roots::EntrySurface,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::C,
                nts_core::hir::EntryUnwind::Terminal,
            )
        },
    )
    .unwrap();
    assert!(prepared.rejected.is_empty(), "{:?}", prepared.rejected);
    prepared.program
}

const ENTRY_UNWINDS: [Option<hir::EntryUnwind>; 3] = [
    Some(hir::EntryUnwind::Terminal),
    Some(hir::EntryUnwind::Resuming),
    None,
];

#[test]
fn an_open_entry_borrows_across_a_relay_that_can_skip_the_store() {
    use hir::reachable::Roots;

    let entries = vec!["work".to_owned(), "module#init".to_owned()];
    let declared = vec![
        "published".to_owned(),
        "work".to_owned(),
        "read".to_owned(),
        "module#init".to_owned(),
    ];
    let mut program = resumable_fixture();
    let relay = program
        .funcs
        .iter()
        .find(|func| func.name == "relayThrow")
        .unwrap();
    assert!(operations(relay).any(|op| matches!(op,
        OpKind::Call { callee: Callee::Direct(target), .. }
            if target == "nestedThrow")));
    for (name, helper) in [
        ("storeAfterRelay", "relayThrow"),
        ("storeAfterQuietRead", "quietRead"),
    ] {
        let body = program.funcs.iter().find(|func| func.name == name).unwrap();
        let placed = operations(body).collect::<Vec<_>>();
        let call = placed
            .iter()
            .position(|op| {
                matches!(op, OpKind::Call { callee: Callee::Direct(target), .. } if target == helper)
            })
            .expect("the helper call must survive preparation");
        let store = placed
            .iter()
            .position(|op| matches!(op, OpKind::GlobalSet { .. }))
            .expect("the consuming store must survive preparation");
        assert!(call < store, "{name} must call before storing");
    }
    // Keep the placed calls fixed. Separate preparations can specialize away
    // the raising edge before ownership sees it.
    for unwind in ENTRY_UNWINDS {
        program.entry_unwind = unwind;
        let terminal = unwind == Some(hir::EntryUnwind::Terminal);
        for roots in [
            Roots::Entry(&entries),
            Roots::EveryExport,
            Roots::EntrySurface,
            Roots::Declared(&declared),
        ] {
            program.roots = Some(roots.to_owned());
            let summaries = hir::own::summarize(&program, &program.layouts);
            assert_eq!(
                summaries.consumes("storeAfterRelay").is_some(),
                terminal && matches!(roots, Roots::Entry(_)),
                "{unwind:?}, {roots:?}: the relay can stop before the store"
            );
            assert!(
                summaries.consumes("storeAfterQuietRead").is_some(),
                "{unwind:?}, {roots:?}: the quiet read has no escaping outcome"
            );
        }
    }
}

#[test]
fn a_terminal_throw_needs_no_transfer_or_borrow_fence() {
    let program = resumable_fixture();
    let [terminal, resuming, unknown] = ENTRY_UNWINDS.map(|unwind| {
        let mut program = program.clone();
        program.entry_unwind = unwind;
        hir::rc::insert(&mut program).unwrap();
        program
    });
    let throw_counts = |program: &hir::Program| {
        let function = program
            .funcs
            .iter()
            .find(|func| func.name == "throwPayload")
            .unwrap();
        let block = function
            .blocks
            .iter()
            .find(|block| {
                block.ops.iter().any(|id| {
                    matches!(&function.value(*id).kind,
                OpKind::Call { callee: Callee::External(name), .. } if name == "nts_uncaught")
                })
            })
            .expect("the ordinary throw must reach the reporter");
        block
            .ops
            .iter()
            .filter(|id| {
                matches!(
                    function.value(**id).kind,
                    OpKind::Retain(_) | OpKind::Release(_)
                )
            })
            .count()
    };
    assert_eq!(throw_counts(&terminal), 0);
    assert!(throw_counts(&resuming) > 0);
    assert_eq!(throw_counts(&resuming), throw_counts(&unknown));
    let borrow_across_relay = |program: &hir::Program| {
        let function = program
            .funcs
            .iter()
            .find(|func| func.name == "readAcrossRelay")
            .unwrap();
        let element = function
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .find(|id| matches!(function.value(**id).kind, OpKind::ArrayGet { .. }))
            .expect("an element must be loaded before the relay");
        assert!(operations(function).any(|op| matches!(op, OpKind::Call {
            callee: Callee::Direct(callee), ..
        } if callee == "relayThrow")));
        operations(function).all(|op| !matches!(op, OpKind::Retain(value) if value == element))
    };
    assert!(borrow_across_relay(&terminal));
    assert!(!borrow_across_relay(&resuming));
    assert!(!borrow_across_relay(&unknown));
    for name in ["catchPayload", "finallyReadsLive"] {
        let body = |program: &hir::Program| {
            let function = program.funcs.iter().find(|func| func.name == name).unwrap();
            function
                .blocks
                .iter()
                .filter(|block| !matches!(block.terminator, hir::Terminator::Unreachable))
                .flat_map(|block| &block.ops)
                .map(|id| function.value(*id).kind.clone())
                .collect::<Vec<_>>()
        };
        let operations = body(&resuming);
        assert!(operations.iter().any(|op| matches!(op,
            OpKind::Call { callee: Callee::External(callee), .. } if callee == "nts_raise_take")));
        assert!(
            operations
                .iter()
                .any(|op| matches!(op, OpKind::ArrayGet { .. }))
        );
        assert_eq!(body(&terminal), operations, "{name}");
        assert_eq!(body(&unknown), operations, "{name}");
    }
}
