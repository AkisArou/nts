//! One refused statement must not cost a module its whole evaluation.
//!
//! `module#init` is lowered as a single function, so a module-scope statement
//! calling something refused made the *whole* initializer a caller of a refused
//! function. `drop_callers_of_refused` dropped it, every module-scope binding
//! stayed at its zero, and every export reading one was dropped as reading an
//! unwritten global.
//!
//! Twelve of the twenty-two modules in `runtime/node` lost their evaluation
//! that way, and the shape was always the same: one statement near the end
//! calls something refused. `os` lost ten exports to a `readConstants` on its
//! last line, and `channel` darkened five modules by itself.
//!
//! # Why this is a test and not only an example
//!
//! `tests/programs/module-evaluation` checks that what survives *computes what node
//! computes*, which is the invariant that matters and is not this one. It
//! cannot check that anything survived: with the excision removed the harness
//! compares two functions instead of five and reports agreement on both, which
//! is a green step that measured less. So the count is asserted here, where
//! losing it fails rather than shrinks.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir;
use nts_core::hir::backend::Backend;
use nts_frontend_ts::Frontend;

fn prepared() -> hir::Prepared {
    prepared_program("module-evaluation")
}

fn prepared_program(name: &str) -> hir::Prepared {
    prepared_at(&format!("../../tests/programs/{name}"))
}

fn prepared_at(relative: &str) -> hir::Prepared {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(relative)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("{relative} is checked in"));
    prepare_config(&tsconfig)
}

fn prepare_config(tsconfig: &Utf8Path) -> hir::Prepared {
    prepare_config_for(tsconfig, Backend::C)
}

fn prepare_config_for(tsconfig: &Utf8Path, backend: Backend) -> hir::Prepared {
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(tsconfig)
        .expect("snapshot should succeed");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    hir::prepare(&snapshot, backend, hir::EntryUnwind::Terminal)
        .expect("prepared HIR should verify")
}

fn has(prepared: &hir::Prepared, name: &str) -> bool {
    prepared.program.funcs.iter().any(|func| func.name == name)
}

#[test]
fn a_null_constant_read_depends_on_its_initializer_statement() {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize_utf8()
        .unwrap();
    let fixture = root.join("tests/refusals/a-null-constant-with-a-skipped-initializer");
    let subject = fixture.join("tsconfig.json");
    let control = crate::scratch::ScratchDir::in_target("null-initializer-delimiter");
    std::fs::create_dir(control.join("src")).unwrap();
    let source = std::fs::read_to_string(fixture.join("src/main.ts")).unwrap();
    let split = source.replacen(", published = null;", "; const published = null;", 1);
    assert_ne!(split, source, "the delimiter is the only control edit");
    std::fs::write(control.join("src/main.ts"), split).unwrap();
    std::fs::copy(fixture.join("src/reader.ts"), control.join("src/reader.ts")).unwrap();
    let control_config = control.join("tsconfig.json");
    std::fs::write(
        &control_config,
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","include":["src"]}}"#),
    )
    .unwrap();

    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let joined = prepare_config_for(&subject, backend);
        let separate = prepare_config_for(&control_config, backend);
        for (prepared, unwritten) in [(&joined, "`d`, `e`, `published`"), (&separate, "`d`, `e`")] {
            let cut = format!("leaving {unwritten} unwritten");
            assert!(
                prepared.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == "NTS1005" && diagnostic.message.contains(&cut)
                }),
                "{backend:?}: {cut}: {:?}",
                prepared.diagnostics
            );
            assert!(
                has(prepared, "control"),
                "{backend:?}: control must survive"
            );
        }
        for (name, binding) in [
            ("sentinelRead", "X"),
            ("publishedRead", "published"),
            ("aliasedRead", "published"),
            ("dependentRead", "dependent"),
        ] {
            let read = format!("`{name}` cannot be compiled because it reads `{binding}`");
            assert!(!has(&joined, name), "{backend:?}: {name} survived the cut");
            assert!(
                joined.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == "NTS1003" && diagnostic.message.contains(&read)
                }),
                "{backend:?}: {read}: {:?}",
                joined.diagnostics
            );
        }

        assert!(
            has(&separate, "publishedRead"),
            "{backend:?}: the separate declaration survives"
        );
        let reader = separate
            .program
            .funcs
            .iter()
            .find(|func| func.name == "aliasedRead")
            .unwrap_or_else(|| panic!("{backend:?}: the aliased reader must compile"));
        let ops: Vec<_> = reader
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .map(|&value| reader.value(value))
            .collect();
        assert!(
            ops.iter()
                .any(|op| matches!(op.kind, hir::OpKind::ConstNull) && op.ty.is_managed()),
            "{backend:?}: the alias must lower to a managed null"
        );
        assert!(
            ops.iter()
                .all(|op| !matches!(op.kind, hir::OpKind::GlobalGet(_))),
            "{backend:?}: the alias must not load a global"
        );
    }
}

#[test]
fn a_cut_static_block_keeps_its_class_members() {
    let prepared = prepared_program("a-cut-static-block-keeps-its-class");
    for name in [
        "module#init",
        "Subject#constructor",
        "Subject#value",
        "Control#constructor",
        "Control#value",
        "probe",
        "control",
    ] {
        assert!(has(&prepared, name), "`{name}` survives");
    }
    let cuts: Vec<_> = prepared
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "NTS1005")
        .collect();
    assert_eq!(cuts.len(), 1, "{cuts:?}");
    assert!(
        cuts[0]
            .message
            .contains("The cut includes calls to `present`")
    );
    assert!(prepared.program.uncompiled.iter().any(|entry| {
        entry.name == "readCount"
            && entry
                .reason
                .contains("which a module statement evaluation skips")
    }));
}

#[test]
fn a_catch_raising_check_refuses_its_source_statement_or_body() {
    let prepared = prepared_program("a-raising-check-in-a-catch-keeps-its-source-owner");
    for name in ["module#init", "probe", "live", "probeLazy"] {
        assert!(has(&prepared, name), "`{name}` survives");
    }
    let cut_messages: Vec<_> = prepared
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == "NTS1005")
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert_eq!(cut_messages.len(), 3, "{cut_messages:?}");
    assert!(cut_messages.iter().any(|cut| {
        cut.contains("`hoisted`") && cut.contains("`changed`") && cut.contains("`assigned`")
    }));
    assert!(
        !has(&prepared, "prefix"),
        "the cut takes the statement's preceding effects with it",
    );
    let init = prepared
        .program
        .funcs
        .iter()
        .find(|func| func.name == "module#init")
        .unwrap();
    assert!(
        init.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .all(|&value| {
                !matches!(init.value(value).kind, hir::OpKind::GlobalSet { global, .. }
            if prepared.program.globals[global as usize].name == "changed")
            })
    );

    let reason = |name: &str| {
        prepared
            .program
            .uncompiled
            .iter()
            .find(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("`{name}` must refuse under its source name"))
            .reason
            .as_str()
    };
    for name in ["readChanged", "readAssigned", "readHoisted"] {
        assert!(reason(name).contains("which a module statement evaluation skips"));
    }
    assert!(reason("readHoistedCallback").contains("a statement module evaluation skips"));
    for name in ["ordinary", "generator", "suspended"] {
        assert!(reason(name).contains("whose `throw` would not reach this handler"));
        assert!(!has(&prepared, &format!("{name}__resume")));
    }
    assert!(reason("readGenerator").contains("it calls `generator`"));
    assert!(reason("readSuspended").contains("it calls `suspended`"));
}

#[test]
fn catch_raising_checks_do_not_depend_on_declaration_order() {
    const LIVE: &str = r"
class Picker<V> {
  constructor(readonly stored: V) {}
  pick<T>(n: number, throws: boolean): number { if (throws) throw 22; return n; }
}
function g(n: number): number { return new Picker(n).pick<number>(n, n > 20); }
export function live(n: number): number { return g(n); }
";
    const FIRST: &str = r"
function first(n: number): number {
  try { if (n > 20) throw n; }
  catch { try { return second(n - 1); } catch { return 98; } }
  return g(n);
}
";
    const SECOND: &str = r"
function second(n: number): number {
  try { if (n > 20) throw n; }
  catch { try { return first(n - 1); } catch { return 98; } }
  return g(n);
}
";
    let signature = |first, second| {
        let dir = crate::scratch::ScratchDir::in_target("catch-raising-declaration-order");
        std::fs::write(
            dir.join("tsconfig.json"),
            r#"{"compilerOptions":{"target":"ES2022","strict":true},"files":["main.ts"]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("main.ts"),
            format!(
                "{LIVE}{first}{second}export function probe(n: number): number {{ return first(n); }}"
            ),
        )
        .unwrap();
        let prepared = prepare_config(&dir.join("tsconfig.json"));
        let refusals: std::collections::BTreeMap<_, _> = prepared
            .program
            .uncompiled
            .into_iter()
            .map(|entry| (entry.name, entry.reason))
            .collect();
        for name in ["first", "second", "probe"] {
            assert!(
                refusals[name].contains("whose `throw` would not reach this handler"),
                "`{name}` retains its raising refusal",
            );
        }
        let bodies: Vec<_> = prepared
            .program
            .funcs
            .iter()
            .map(|func| {
                let ops: Vec<_> = func.values.iter().map(|op| (&op.kind, &op.ty)).collect();
                format!("{} {:?} {ops:?}", func.name, func.blocks)
            })
            .collect();
        (bodies, refusals)
    };
    assert_eq!(signature(FIRST, SECOND), signature(SECOND, FIRST));
}

/// The statements that do not depend on the refused call still run, and the
/// exports that read them are still compiled.
#[test]
fn a_refused_statement_costs_only_what_depends_on_it() {
    let prepared = prepared();
    for name in [
        "readDoubled",
        "readLabel",
        "readTotal",
        "readFromTable",
        "readScaled",
    ] {
        assert!(
            has(&prepared, name),
            "`{name}` reads nothing that depends on the refused call and must survive",
        );
    }
    assert!(
        has(&prepared, "module#init"),
        "the module initializer itself must survive; without it every global \
         stays at its zero and the exports above are answering from one",
    );
}

/// And the one that *does* depend on it is dropped rather than left answering
/// from an unwritten global.
///
/// The half that makes the other half safe. Keeping the initializer while
/// letting a reader of an excised binding compile is worse than dropping
/// everything: the program runs and answers zero, which is a wrong answer where
/// the old behaviour was a missing one.
#[test]
fn the_export_that_reads_the_excised_binding_is_dropped() {
    let prepared = prepared();
    assert!(
        !has(&prepared, "readPattern"),
        "`readPattern` reads a binding whose initializer was excised, so it \
         would answer from the global's zero rather than from what node computes",
    );
}

/// The excision declines where it cannot be sound, and says so by keeping the
/// old behaviour rather than by inventing one.
///
/// Not asserted against a fixture, because the shape needs a module-scope
/// branch whose condition came from the refused call and that is a second
/// example's worth of setup. Recorded here so the next reader knows the
/// fallback exists and is deliberate: `runtime/node/http` takes it.
#[test]
fn the_initializer_writes_every_binding_that_survived() {
    let prepared = prepared();
    let Some(init) = prepared
        .program
        .funcs
        .iter()
        .find(|func| func.name == "module#init")
    else {
        return;
    };
    let written: Vec<u32> = init
        .blocks
        .iter()
        .flat_map(|block| block.ops.iter())
        .filter_map(|value| match init.values[value.0 as usize].kind {
            hir::OpKind::GlobalSet { global, .. } => Some(global),
            _ => None,
        })
        .collect();
    for (at, global) in prepared.program.globals.iter().enumerate() {
        if !global.deferred {
            continue;
        }
        let at = u32::try_from(at).unwrap_or(u32::MAX);
        assert!(
            written.contains(&at) || global.name == "pattern",
            "`{}` is deferred and the surviving initializer never assigns it, \
             so anything reading it answers from its zero",
            global.name,
        );
    }
}

/// An exported `const` with a folding initializer is still a global.
///
/// A `const` that folds is a value rather than storage, which is right for a
/// name only this module reads and wrong for one it publishes: `publish_surface`
/// publishes a **global**, so folding the constant away left nothing for the
/// export table to point at and the name was silently absent from the artifact.
///
/// The asymmetry is what makes it a defect rather than a policy. `export const
/// a = 50` vanished and `export const b = 50 + 0` did not, differing only in
/// whether the value was written down or arrived at — and a backend declining
/// to export values would have declined both. The node lane found it by
/// isolating one variable at a time; a first pass with nine exports in one file
/// gave the opposite answer and read as a rule about small integers.
///
/// `buffer` published one of its fifteen exports and two of the missing
/// fourteen were this.
///
/// Asserted here rather than in the example because a differential drives
/// exported *functions*: it cannot see an export table at all, so the example
/// agreeing says nothing about whether the name is in the artifact.
#[test]
fn an_exported_literal_constant_is_a_global() {
    let prepared = prepared();
    for name in ["literalConst", "computedConst"] {
        let global = prepared
            .program
            .globals
            .iter()
            .find(|global| global.name == name)
            .unwrap_or_else(|| {
                panic!(
                    "`{name}` is exported and needs a global to publish: {:?}",
                    prepared
                        .program
                        .globals
                        .iter()
                        .map(|g| &g.name)
                        .collect::<Vec<_>>()
                )
            });
        assert!(
            global.exported,
            "`{name}` is published, so its global carries external linkage",
        );
    }

    // And the folded one keeps its value as the global's initial, so nothing
    // has to run for a reader outside to see 50 rather than zero.
    let literal = prepared
        .program
        .globals
        .iter()
        .find(|global| global.name == "literalConst")
        .expect("checked above");
    assert!(
        (literal.initial - 50.0).abs() < f64::EPSILON,
        "the constant is the global's initial value, not something `module#init` assigns: {}",
        literal.initial,
    );
}

/// Where the cut statement is, as a fact of the program and not only a
/// sentence: a whole-program comparison (`tooling/differential`) runs the
/// program only when evaluation runs every statement its source does.
#[test]
fn a_cut_statement_is_recorded_as_a_change_to_module_evaluation() {
    let prepared = prepared();
    assert!(
        !prepared.program.module_evaluation_cuts.is_empty(),
        "the refused statement was cut from module evaluation"
    );
    for cut in &prepared.program.module_evaluation_cuts {
        assert!(
            prepared
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.primary == *cut),
            "each cut is also a diagnostic at the same place: {cut:?}"
        );
    }
}

/// The control: a refusal no evaluation reaches -- an exported generic no
/// call instantiates -- is a diagnostic and changes nothing evaluation runs.
#[test]
fn a_refusal_evaluation_never_reaches_cuts_nothing() {
    let prepared = prepared_program("advanced");
    assert!(
        !prepared.diagnostics.is_empty(),
        "`advanced` still refuses its uninstantiated generic exports"
    );
    assert_eq!(prepared.program.module_evaluation_cuts, Vec::new());
}

/// An initializer lowering refuses is skipped by evaluation, so it is a cut,
/// though no statement was excised: `refused_initializers` marks its binding,
/// and `lower_module_binding` stores nothing for it.
#[test]
fn a_refused_module_initializer_is_recorded_as_a_cut() {
    let prepared =
        prepared_at("tests/programs/an-unlowerable-initializer-is-cut-from-module-evaluation");
    assert!(
        has(&prepared, "module#init"),
        "the rest of evaluation still runs"
    );
    assert_eq!(
        prepared.program.module_evaluation_cuts.len(),
        1,
        "the one refused initializer: {:?}",
        prepared.diagnostics
    );
}
