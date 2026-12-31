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

use crate::repo_input;
use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir;
use nts_core::hir::backend::Backend;
use nts_frontend_ts::Frontend;
use std::path::PathBuf;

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

fn frontend() -> Frontend {
    Frontend::new(env!("CARGO_MANIFEST_DIR")).with_checkers(std::num::NonZeroU16::MIN)
}

fn prepare_config_for(tsconfig: &Utf8Path, backend: Backend) -> hir::Prepared {
    let snapshot = frontend()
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
fn a_deferred_cut_includes_unresolved_calls_and_reached_handler_writes() {
    let fixture =
        repo_input::project("tests/programs/a-raising-check-in-a-catch-keeps-its-source-owner");
    let fixture_config = repo_input::file("tsconfig.fixtures.json");
    let root = crate::scratch::ScratchDir::in_target("deferred-cut-effects");
    for file in [
        "src/main.ts",
        "src/cycle.ts",
        "src/raise.ts",
        "src/visits.ts",
    ] {
        let staged = root.join(file);
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::copy(fixture.join(file), staged).unwrap();
    }
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        format!(
            r#"{{"extends":"{}","include":["src/**/*.ts"]}}"#,
            fixture_config.display()
        ),
    )
    .unwrap();
    let control = std::fs::read_to_string(fixture.join("src/late.ts")).unwrap();
    let unresolved = control.replace("present(1)", "eval(\"throw 1\")");
    let handler = control.replace("catch { lost = 98; }", "catch { lost = 98; note(); }");
    for (label, late, keeps_reader) in [
        ("resolved call and handler", &control, true),
        ("unresolved call", &unresolved, false),
        ("handler writes visits", &handler, false),
    ] {
        std::fs::write(root.join("src/late.ts"), late).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_eq!(
                has(&prepared, "probeLazy"),
                keeps_reader,
                "{backend:?}: {label}: {:?}",
                prepared.diagnostics
            );
            if keeps_reader {
                assert_eq!(
                    prepared.program.module_evaluation_cuts.len(),
                    3,
                    "{backend:?}: {label}: {:?}",
                    prepared.diagnostics
                );
            } else {
                assert!(
                    prepared
                        .diagnostics
                        .iter()
                        .any(|d| { d.code == "NTS1003" && d.message.contains("reads `visits`") }),
                    "{backend:?}: {label}: {:?}",
                    prepared.diagnostics
                );
            }
        }
    }
}

#[test]
fn a_null_constant_read_depends_on_its_initializer_statement() {
    let fixture = Utf8PathBuf::try_from(repo_input::project(
        "tests/refusals/a-null-constant-with-a-skipped-initializer",
    ))
    .expect("a UTF-8 fixture path");
    let fixture_config = repo_input::file("tsconfig.fixtures.json");
    let subject = fixture.join("tsconfig.json");
    let control = crate::scratch::ScratchDir::in_target("null-initializer-delimiter");
    let control_source = control.join("src/main.ts");
    std::fs::create_dir(control_source.parent().unwrap()).unwrap();
    let source = std::fs::read_to_string(fixture.join("src/main.ts")).unwrap();
    let split = source.replacen(", published = null;", "; const published = null;", 1);
    assert_ne!(split, source, "the delimiter is the only control edit");
    std::fs::write(control_source, split).unwrap();
    std::fs::copy(fixture.join("src/reader.ts"), control.join("src/reader.ts")).unwrap();
    let control_config = control.join("tsconfig.json");
    std::fs::write(
        &control_config,
        format!(
            r#"{{"extends":"{}","include":["src"]}}"#,
            fixture_config.display()
        ),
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

#[test]
fn an_unused_initializer_without_storage_names_the_cut() {
    let root = crate::scratch::ScratchDir::in_target("module-initializer-disposition");
    let config = root.join("tsconfig.json");
    let source = root.join("main.js");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[],"allowJs":true},"files":["main.js"]}"#,
    )
    .unwrap();
    for (body, reason, has_work) in [
        (
            "var unused = new WeakRef([]);",
            Some("unrepresentable type (`WeakRef`)"),
            false,
        ),
        (
            "var unused = new WeakRef([]); console.log(42);",
            Some("unrepresentable type (`WeakRef`)"),
            true,
        ),
        (
            "var { unused } = { unused: new WeakRef([]) };",
            Some("unrepresentable type"),
            false,
        ),
        (
            "class C { static unused = new WeakRef([]); }",
            Some("unrepresentable type"),
            false,
        ),
        (
            "const C = class { static unused = new WeakRef([]); };",
            Some("unrepresentable type (`WeakRef`)"),
            false,
        ),
        (
            "var unused = new Function(\"return 1\");",
            Some("a `new` of unrepresentable type (`Function`)"),
            false,
        ),
        (
            "export const unused = await function () { return 1; };",
            None,
            true,
        ),
        ("const unused = 42;", None, false),
        ("var unused = Boolean(true); console.log(42);", None, true),
        ("var unused = undefined;", None, false),
        ("var unused = undefined; console.log(42);", None, true),
        ("var unused = (console.log(42), undefined);", None, true),
    ] {
        std::fs::write(&source, body).unwrap();
        let snapshot = frontend().snapshot(&config).unwrap();
        assert!(!snapshot.has_errors(), "{body}: {:?}", snapshot.diagnostics);
        let raw = hir::lower::lower(&snapshot);
        assert_eq!(
            raw.program.module_evaluation_cuts.len(),
            usize::from(reason.is_some()),
            "{body}: {:?}",
            raw.diagnostics
        );
        if let Some(reason) = reason {
            assert!(
                raw.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == "NTS1001" && diagnostic.message.contains(reason)
                }),
                "{body}: {reason}: {:?}",
                raw.diagnostics
            );
        }
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = hir::prepare(&snapshot, backend, hir::EntryUnwind::Terminal).unwrap();
            assert_eq!(
                prepared.program.module_evaluation_cuts,
                raw.program.module_evaluation_cuts
            );
            let init = prepared
                .program
                .funcs
                .iter()
                .find(|func| func.name == hir::lower::MODULE_INIT)
                .expect("module initializer");
            assert_eq!(
                init.blocks.iter().any(|block| !block.ops.is_empty()),
                has_work,
                "{backend:?}: {body}"
            );
        }
    }
}

/// The control is the same graph without an `await`: one straight initializer,
/// with nothing of the machinery in any product.
#[test]
fn a_module_that_waits_belongs_to_an_executable() {
    let waits = |name: &'static str, unwind| {
        let config = repo_input::project(name).join("tsconfig.json");
        let config = Utf8PathBuf::from_path_buf(config).unwrap();
        let snapshot = frontend().snapshot(&config).unwrap();
        assert!(!snapshot.has_errors(), "{name}: {:?}", snapshot.diagnostics);
        [Backend::C, Backend::Llvm, Backend::Jvm].map(|backend| {
            let prepared = hir::prepare(&snapshot, backend, unwind).unwrap();
            let refused = prepared.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "NTS1001"
                    && diagnostic
                        .message
                        .contains("a top-level `await` in a library, a Node addon or a JVM class")
            });
            (
                has(&prepared, hir::lower::MODULE_INIT),
                has(&prepared, hir::lower::MODULES_UNSETTLED),
                refused,
            )
        })
    };
    let waiting = "tests/programs/modules-that-wait-run-beside-their-siblings";
    assert_eq!(
        waits(waiting, hir::EntryUnwind::Terminal),
        [(true, true, false); 3]
    );
    assert_eq!(
        waits(waiting, hir::EntryUnwind::Resuming),
        [(false, false, true); 3]
    );
    for unwind in [hir::EntryUnwind::Terminal, hir::EntryUnwind::Resuming] {
        assert_eq!(
            waits("tests/programs/a-module-chain-that-never-waits", unwind),
            [(true, false, false); 3]
        );
    }
}

#[test]
fn a_published_string_constant_keeps_its_global_and_folds_at_reads() {
    // A string `const` initialized by a literal folds at every read in its
    // own module. One published, by its own `export` or by an export list,
    // keeps a global for readers outside; an unpublished one has none.
    let root = crate::scratch::ScratchDir::in_target("module-string-constants");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        "const LISTED = \"listed \";
         const HIDDEN = \"hidden \";
         export const MARKED = \"marked \";
         export { LISTED };
         export function demo(seed: number): string { return LISTED + HIDDEN + MARKED + seed; }",
    )
    .unwrap();
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let prepared = prepare_config_for(&config, backend);
        let global = |name: &str| {
            prepared
                .program
                .globals
                .iter()
                .find(|global| global.name == name)
        };
        for published in ["LISTED", "MARKED"] {
            assert!(
                global(published).is_some_and(|global| global.exported),
                "{backend:?}: {published} keeps a published global"
            );
        }
        assert!(global("HIDDEN").is_none(), "{backend:?}: HIDDEN folds away");
        let demo = prepared
            .program
            .funcs
            .iter()
            .find(|func| func.name == "demo")
            .expect("demo compiles");
        assert!(
            demo.values
                .iter()
                .all(|value| !matches!(value.kind, hir::OpKind::GlobalGet(_))),
            "{backend:?}: every read in the module is its literal"
        );
    }
}

#[test]
fn every_folded_constant_an_export_list_names_keeps_its_global() {
    // Each kind of `const` lowering folds, published both ways and not at all.
    // A folded value needs storage only for readers outside the module, and an
    // export list makes them as surely as an `export` modifier does.
    let root = crate::scratch::ScratchDir::in_target("module-listed-constants");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        "const NUMBER = 42; const FLAG = true; const DERIVED = NUMBER * 2; const NOTHING = null;
         const ASKED = typeof Math.hypot === \"function\";
         const HIDDEN = 7;
         export const MARKED = 43;
         export { NUMBER, FLAG, DERIVED, NOTHING, ASKED };
         export function demo(seed: number): number { return NUMBER + DERIVED + HIDDEN + MARKED + seed; }",
    )
    .unwrap();
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let prepared = prepare_config_for(&config, backend);
        let global = |name: &str| {
            prepared
                .program
                .globals
                .iter()
                .find(|global| global.name == name)
        };
        for published in ["NUMBER", "FLAG", "DERIVED", "NOTHING", "ASKED", "MARKED"] {
            assert!(
                global(published).is_some_and(|global| global.exported),
                "{backend:?}: {published} keeps a published global"
            );
        }
        assert!(global("HIDDEN").is_none(), "{backend:?}: HIDDEN folds away");
        let demo = prepared
            .program
            .funcs
            .iter()
            .find(|func| func.name == "demo")
            .expect("demo compiles");
        assert!(
            demo.values
                .iter()
                .all(|value| !matches!(value.kind, hir::OpKind::GlobalGet(_))),
            "{backend:?}: every read in the module is its number"
        );
    }
}

#[test]
fn a_named_function_alias_only_needs_storage_when_consumed_as_a_value() {
    let root = crate::scratch::ScratchDir::in_target("module-alias-disposition");
    let config = root.join("tsconfig.json");
    let source = root.join("main.ts");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (body, refuses) in [
        (
            "const callback = indirect; export function work(n: string) { return callback(n); }",
            false,
        ),
        (
            "const escaped = escapedWriter; export function work(n: string) { return escaped(n); }",
            false,
        ),
        ("const callback = indirect; export { callback };", false),
        (
            "const callback = indirect; export function work() { return callback; }",
            true,
        ),
    ] {
        std::fs::write(
            &source,
            format!(
                "function indirect(n: string) {{ return n + \"!\"; }}\n\
                 function escapedWriter(n: string) {{ return n + \"?\"; }}\n{body}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_eq!(
                prepared.program.module_evaluation_cuts.as_slice(),
                [],
                "{backend:?}: {body}"
            );
            if refuses {
                assert!(prepared.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == "NTS1001" && diagnostic.message.contains("closure layout")
                }));
            } else {
                assert!(
                    prepared.diagnostics.is_empty(),
                    "{:?}",
                    prepared.diagnostics
                );
            }
        }
    }
}

#[test]
fn a_typed_constructor_alias_has_no_storage_for_a_value_read() {
    let root = crate::scratch::ScratchDir::in_target("module-constructor-alias-disposition");
    let config = root.join("tsconfig.json");
    let source = root.join("main.ts");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    let control = include_str!(
        "../../../tests/programs/a-constructor-reached-through-a-typed-const-alias/src/main.ts"
    );
    for read_alias in ["", "\nexport function readAlias() { return C; }\n"] {
        std::fs::write(&source, format!("{control}{read_alias}")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_eq!(
                prepared.program.module_evaluation_cuts.as_slice(),
                [],
                "{backend:?}: {read_alias}"
            );
            assert_eq!(
                prepared.diagnostics.len(),
                usize::from(!read_alias.is_empty()),
                "{backend:?}: {:?}",
                prepared.diagnostics
            );
            if let Some(diagnostic) = prepared.diagnostics.first() {
                assert_eq!(diagnostic.code, "NTS1001");
                assert!(diagnostic.message.contains("closure layout"));
                assert!(diagnostic.primary.span.start as usize > control.len());
            }
        }
    }
}

#[test]
fn a_closure_carries_a_static_initializer_throw_back_to_its_caller() {
    let root = crate::scratch::ScratchDir::in_target("class-static-raising");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for class in [
        "class Subject { static value = raises(); }",
        "const Subject = class { static { raises(); } };",
    ] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "function raises(): number {{ throw 42; }}\n\
                 function attempt(run: () => void): unknown {{\n\
                   try {{ run(); }} catch (error) {{ return error; }}\n\
                   return 0;\n\
                 }}\n\
                 export function caught(): unknown {{ return attempt(() => {{ {class} }}); }}\n"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert!(
                prepared.diagnostics.is_empty(),
                "{backend:?}: {:?}",
                prepared.diagnostics
            );
            assert!(has(&prepared, "caught"), "{backend:?}: {class}");
            assert!(prepared.program.funcs.iter().any(|func| {
                func.name.contains("@raises") && func.values.iter().any(|value| {
                    matches!(&value.kind, hir::OpKind::Call { callee: hir::Callee::Direct(name), .. }
                             if name == "raises@raises")
                })
            }), "{backend:?}: the caller needs the actual raising initializer: {class}");
        }
    }
}

#[test]
fn a_cut_class_accounts_for_writes_in_an_unsupported_static_initializer() {
    let root = crate::scratch::ScratchDir::in_target("class-static-cut-effects");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for (effect, writes_count) in [("count = 7, ", true), ("", false)] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "let count = 0;\n\
                 class C {{\n\
                   static ignored = ({effect}new WeakRef([]));\n\
                   static fail = eval(\"1\");\n\
                 }}\n\
                 console.log(42);\n\
                 export function read() {{ return count; }}\n"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert!(prepared.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "NTS1001" && diagnostic.message.contains("`WeakRef`")
            }));
            assert!(prepared.diagnostics.iter().any(|diagnostic| {
                diagnostic.code == "NTS1005"
                    && prepared
                        .program
                        .module_evaluation_cuts
                        .contains(&diagnostic.primary)
            }));
            assert_eq!(
                has(&prepared, "read"),
                !writes_count,
                "{backend:?}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                prepared.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == "NTS1003" && diagnostic.message.contains("reads `count`")
                }),
                writes_count
            );
            let init = prepared
                .program
                .funcs
                .iter()
                .find(|func| func.name == hir::lower::MODULE_INIT)
                .unwrap();
            assert!(
                init.values.iter().any(|value| matches!(
                    &value.kind,
                    hir::OpKind::Call { callee: hir::Callee::External(name), .. }
                        if name == "nts_console_write"
                )),
                "{backend:?}: the sibling print must survive"
            );
        }
    }
}

#[test]
fn a_cut_class_accounts_only_for_callable_bodies_it_enters() {
    let root = crate::scratch::ScratchDir::in_target("class-static-cut-callable");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for (initializer, writes_count) in [
        ("() => {}", false),
        ("() => { count = 7; }", false),
        ("(() => { count = 7; })()", true),
        ("new Promise((resolve) => { count = 7; resolve(0); })", true),
        ("(() => { try {} catch { count = 7; } })()", false),
        (
            "(() => { try { if (false) throw 1; } catch { count = 7; } })()",
            false,
        ),
        ("(() => { try { throw 1; } catch { count = 7; } })()", true),
    ] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "let count = 0;\n\
                 class C {{\n\
                   static ignored = {initializer};\n\
                   static fail = new WeakRef([]);\n\
                 }}\n\
                 console.log(42);\n\
                 export function read() {{ return count; }}\n"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert!(
                prepared.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == "NTS1001" && diagnostic.message.contains("`WeakRef`")
                }),
                "{backend:?}: {initializer}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                has(&prepared, "read"),
                !writes_count,
                "{backend:?}: {initializer}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                prepared.diagnostics.iter().any(|diagnostic| {
                    diagnostic.code == "NTS1003" && diagnostic.message.contains("reads `count`")
                }),
                writes_count,
                "{backend:?}: {initializer}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_accounts_for_calls_through_receivers_and_computed_class_keys() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-receiver-and-key");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for (statement, control, refusal) in [
        (
            "((function () { count = 7; }).call(undefined), new WeakRef([]));",
            "((function () { count = 7; }).call(undefined), true);",
            "`WeakRef`",
        ),
        (
            "(({ run() { count = 7; } }).run(), new WeakRef([]));",
            "(({ run() { count = 7; } }).run(), true);",
            "`WeakRef`",
        ),
        (
            "class C { static [(count = 7, String(count))] = 3; }",
            "class C { static fixed = 3; }",
            "a member whose name the program computes",
        ),
        (
            "class C { [(count = 7, String(count))]() {} }",
            "class C { fixed() {} }",
            "a member whose name the program computes",
        ),
    ] {
        for (arm, cut) in [(statement, true), (control, false)] {
            std::fs::write(
                root.join("main.js"),
                format!(
                    "let count = 0;\n{arm}\nconsole.log(42);\n\
                     export function read() {{ return count; }}\n"
                ),
            )
            .unwrap();
            for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
                let prepared = prepare_config_for(&config, backend);
                assert_eq!(
                    prepared.program.module_evaluation_cuts.len(),
                    usize::from(cut),
                    "{backend:?}: {arm}: {:?}",
                    prepared.diagnostics
                );
                assert_eq!(
                    has(&prepared, "read"),
                    !cut,
                    "{backend:?}: {arm}: {:?}",
                    prepared.diagnostics
                );
                if cut {
                    for (code, message) in [("NTS1001", refusal), ("NTS1003", "reads `count`")] {
                        assert!(
                            prepared.diagnostics.iter().any(|diagnostic| {
                                diagnostic.code == code && diagnostic.message.contains(message)
                            }),
                            "{backend:?}: {arm}: {code}: {:?}",
                            prepared.diagnostics
                        );
                    }
                } else {
                    assert!(
                        prepared.diagnostics.is_empty(),
                        "{:?}",
                        prepared.diagnostics
                    );
                }
                let init = prepared
                    .program
                    .funcs
                    .iter()
                    .find(|func| func.name == hir::lower::MODULE_INIT)
                    .unwrap();
                assert!(
                    init.values.iter().any(|value| matches!(
                        &value.kind,
                        hir::OpKind::Call { callee: hir::Callee::External(name), .. }
                            if name == "nts_console_write"
                    )),
                    "{backend:?}: {arm}: the sibling print must survive"
                );
            }
        }
    }
}

// Source statement, whether it is cut, whether its reader is stale, and whether a store survives.
const CUT_EFFECT_CASES: &[(&str, bool, bool, bool)] = &[
    (
        "class C { static [Symbol.iterator] = (count = 7, new WeakRef([])); }",
        true,
        true,
        false,
    ),
    (
        "class C { static [Symbol.iterator] = (count = 7, true); }",
        false,
        false,
        true,
    ),
    (
        "class C { static field = (count = 7, new WeakRef([])); }",
        true,
        true,
        false,
    ),
    (
        "class C { static field = (count = 7, true); }",
        false,
        false,
        true,
    ),
    (
        "{ const write = () => { count = 7; }; (write(), new WeakRef([])); }",
        true,
        true,
        false,
    ),
    (
        "{ const write = () => { count = 7; }; (write(), true); }",
        false,
        false,
        true,
    ),
    (
        "((() => { count = 7; }).bind(undefined)(), new WeakRef([]));",
        true,
        true,
        false,
    ),
    (
        "((() => { count = 7; }).bind(undefined)(), true);",
        false,
        false,
        true,
    ),
    (
        "(({ get run() { count = 7; return 0; } }).run, new WeakRef([]));",
        true,
        true,
        false,
    ),
    (
        "(({ get run() { count = 7; return 0; } }).run, true);",
        false,
        false,
        true,
    ),
    (
        "class C { static fail = new WeakRef([]); static { try {} catch { count = 7; } } }",
        true,
        false,
        false,
    ),
    (
        "class C { static fail = new WeakRef([]); static { try {} catch {} } }",
        true,
        false,
        false,
    ),
    (
        "class C { static fail = new WeakRef([]); static { try { throw 1; } catch { count = 7; } } }",
        true,
        true,
        false,
    ),
];

#[test]
fn module_cuts_use_resolved_effects_or_keep_possible_writes() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-effects");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for &(statement, cuts, stale, write) in CUT_EFFECT_CASES {
        std::fs::write(
            root.join("main.js"),
            format!("let count = 0;\n{statement}\nconsole.log(42);\nexport function read() {{ return count; }}\n"),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_eq!(
                prepared.program.module_evaluation_cuts.len(),
                usize::from(cuts),
                "{backend:?}: {statement}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {statement}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                prepared
                    .diagnostics
                    .iter()
                    .any(|d| d.code == "NTS1003" && d.message.contains("reads `count`")),
                stale
            );
            assert_eq!(
                prepared
                    .diagnostics
                    .iter()
                    .any(|d| d.code == "NTS1001" && d.message.contains("`WeakRef`")),
                cuts
            );
            let init = prepared
                .program
                .funcs
                .iter()
                .find(|f| f.name == hir::lower::MODULE_INIT)
                .unwrap();
            assert!(
                init.values.iter().any(|value| matches!(
                    &value.kind, hir::OpKind::Call { callee: hir::Callee::External(name), .. }
                        if name == "nts_console_write"
                )),
                "{backend:?}: {statement}"
            );
            if write {
                assert!(
                    prepared.program.funcs.iter().any(|func| {
                        func.values.iter().any(|op| {
                            matches!(op.kind, hir::OpKind::GlobalSet { global, .. }
                        if prepared.program.globals[global as usize].name == "count")
                        })
                    }),
                    "{backend:?}: {statement}"
                );
            }
        }
    }
}

const BUILTIN_CUT_CASES: &[(&str, bool)] = &[
    ("const ignored = new WeakMap();", false),
    (
        "const ignored = new FinalizationRegistry(() => { count = 7; });",
        true,
    ),
    (
        "{ while (false) { new FinalizationRegistry(() => { count = 7; }); break; } new WeakRef([]); }",
        false,
    ),
    (
        "{ while (true) { new FinalizationRegistry(() => { count = 7; }); break; } new WeakRef([]); }",
        true,
    ),
    (
        "const ignored = new WeakMap({ *[Symbol.iterator]() { count = 7; } });",
        true,
    ),
    ("Object.getOwnPropertyNames(C.prototype);", false),
    (
        "const descriptor = {__proto__: null, value: 1}; Object.defineProperty(C.prototype, 'p', descriptor);",
        false,
    ),
    ("(({ p: 0 })['p'] = 7, new WeakRef([]));", false),
    (
        "(({ set p(n) { count = n; } })['p'] = 7, new WeakRef([]));",
        true,
    ),
    (
        "Object.getOwnPropertyNames(new Proxy(C.prototype, {}));",
        true,
    ),
    (
        "Object.defineProperty(C.prototype, 'p', {get: () => { count = 7; }});",
        true,
    ),
    (
        "{ while (false) { Object.defineProperty(C.prototype, 'p', {get: () => { count = 7; }}); break; } new WeakRef([]); }",
        false,
    ),
    (
        "{ while (true) { Object.defineProperty(C.prototype, 'p', {get: () => { count = 7; }}); break; } new WeakRef([]); }",
        true,
    ),
    (
        "Object.defineProperty(new Proxy(C.prototype, {}), 'p', {get: () => { count = 7; }});",
        true,
    ),
    (
        "Object.defineProperty(C.prototype, 'p', {get value() { count = 7; return 1; }});",
        true,
    ),
    (
        "Object.defineProperty(new Proxy({ set p(n) { count = n; } }, {defineProperty(target, key, d) { return Reflect.set(target, key, d.value); }}), 'p', {value: 7});",
        true,
    ),
    (
        "{ ({ set p(n) { count = n; } }).p = 7; Object.defineProperty(C.prototype, 'p', {value: 1}); }",
        true,
    ),
    (
        "for (const key of Object.getOwnPropertyNames(C.prototype)) { const d = Object.getOwnPropertyDescriptor(C.prototype, key); if (d === undefined || d.enumerable) continue; d.enumerable = true; Object.defineProperty(C.prototype, key, d); }",
        false,
    ),
    (
        "for (const key of Object.getOwnPropertyNames(C.prototype)) { const d = Object.getOwnPropertyDescriptor(C.prototype, key); if (d === undefined || d.enumerable) continue; count = 7; Object.defineProperty(C.prototype, key, d); }",
        true,
    ),
    (
        "Object.defineProperty(C.prototype, 'other', {value: 1}); Object.defineProperty(C.prototype.p, 'length', {value: 1});",
        false,
    ),
    (
        "Object.defineProperty(C.prototype, 'p', {get: () => { count = 7; return () => {}; }}); Object.defineProperty(C.prototype.p, 'length', {value: 1});",
        true,
    ),
    (
        "function define(target, key, d) { if (key === 'other') Object.defineProperty(target, key, d); } Object.defineProperty(C.prototype.p, 'length', {value: 1});",
        false,
    ),
    (
        "function define(target, key, d) { if (key === 'other') { key = 'p'; Object.defineProperty(target, key, d); } } Object.defineProperty(C.prototype.p, 'length', {value: 1});",
        true,
    ),
    (
        "export function define(target, key, d) { Object.defineProperty(target, key, d); } Object.defineProperty(C.prototype.p, 'length', {value: 1});",
        false,
    ),
    (
        "export function define(target, key, d) { Object.defineProperty(target, key, d); } define(C.prototype, 'p', {get: () => { count = 7; return () => {}; }}); Object.defineProperty(C.prototype.p, 'length', {value: 1});",
        true,
    ),
    ("function f() {} (f['option'] = 1, new WeakRef([]));", false),
    (
        "function f() {} Object.defineProperty(Function.prototype, 'option', {set: () => { count = 7; }}); (f['option'] = 1, new WeakRef([]));",
        true,
    ),
];

#[test]
fn a_host_call_cut_keeps_only_the_writes_visible_to_module_evaluation() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-host-call");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        "declare function host(message: unknown): boolean;
         let written = 0;
         let escaped = 0;
         function callback() { escaped = 1; }
         (host(callback), written = 1);
         export function readWritten() { return written; }
         export function readEscaped() { return escaped; }",
    )
    .unwrap();

    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let prepared = prepare_config_for(&config, backend);
        let cuts = &prepared.program.module_evaluation_cuts;
        assert_eq!(cuts.len(), 1, "{backend:?}: {:?}", prepared.diagnostics);
        assert!(
            prepared.diagnostics.iter().any(|d| {
                d.code == "NTS1005" && d.primary == cuts[0] && d.message.contains("`written`")
            }),
            "{backend:?}: {:?}",
            prepared.diagnostics
        );
        assert!(!has(&prepared, "readWritten"), "{backend:?}");
        // #1590 owns the write through the callback passed to the host.
        assert!(has(&prepared, "readEscaped"), "{backend:?}: {cuts:?}");
    }
}

#[test]
fn a_cut_builtin_only_narrows_resolved_ordinary_operations() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-builtin-effects");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for &(statement, stale) in BUILTIN_CUT_CASES {
        std::fs::write(
            root.join("main.js"),
            format!(
                "let count = 0;\nclass C {{ p() {{}} }}\n\
                 export function write() {{ count = 7; }}\n{statement}\n\
                 console.log(42);\nexport function read() {{ return count; }}\n"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_ne!(
                prepared.program.module_evaluation_cuts,
                Vec::new(),
                "{backend:?}: {statement}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {statement}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                prepared
                    .diagnostics
                    .iter()
                    .any(|d| { d.code == "NTS1003" && d.message.contains("reads `count`") }),
                stale,
                "{backend:?}: {statement}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_typed_array_update_only_tracks_its_operand_writes() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-typed-array-update");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (index, stale) in [("0", false), ("write()", true)] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "let count = 0;
                 const bytes = new Uint8Array(4);
                 export function write() {{ count = 7; return 0; }}
                 bytes[{index}]! |= 1;
                 export function read() {{ return count; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert!(
                !prepared.program.module_evaluation_cuts.is_empty(),
                "{backend:?}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {index}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_implicit_constructor_tracks_registered_callback_writes() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-registered-constructor");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (callback, stale) in [("", false), ("count = 7;", true)] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "let count = 0;
                 class Base {{ map = new WeakMap<object, number>(); }}
                 class Holder extends Base {{
                     #held = new WeakMap<object, number>();
                     #references = new Map<number, WeakRef<object>>();
                     hold(value: object) {{ this.#references.set(0, new WeakRef(value)); }}
                     finalizer = new FinalizationRegistry<{{ ref: WeakRef<object> }}>((held) => {{
                         void held;
                         void this.#held;
                         if (this.#references.get(0)?.deref() === undefined)
                             this.#references.delete(0);
                         {callback}
                     }});
                 }}
                 const holder = new Holder();
                 export function write() {{ count = 8; }}
                 export function read() {{ return count; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert!(
                !prepared.program.module_evaluation_cuts.is_empty(),
                "{backend:?}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {callback}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                prepared
                    .diagnostics
                    .iter()
                    .any(|d| { d.code == "NTS1003" && d.message.contains("reads `count`") }),
                stale,
                "{backend:?}: {callback}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_keeps_constructor_identity_separate_from_constructor_escape() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-constructor-membership");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        "export { consume } from './identities';
         let count = 0;
         class Registry {
             #map = new Map<number, WeakRef<object>>();
             remember(value: object) { this.#map.set(0, new WeakRef(value)); }
             #finalizer = new FinalizationRegistry<number>((key) => {
                 if (this.#map.get(key)?.deref() === undefined) this.#map.delete(key);
             });
         }
         const registry = new Registry();
         export function write() { count = 8; }
         export function read() { return count; }",
    )
    .unwrap();
    for (use_set, stale) in [("known.has(value)", false), ("known", true)] {
        std::fs::write(
            root.join("identities.ts"),
            format!(
                "export function consume(value: unknown): unknown {{
                     const known = new Set<unknown>([Map, Set]);
                     return {use_set};
                 }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_ne!(prepared.program.module_evaluation_cuts, Vec::new());
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {use_set}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_keeps_namespace_publication_on_its_resolved_module() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-namespace-publication");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(root.join("data.ts"), "export const flag = 1;").unwrap();
    std::fs::write(
        root.join("configure.ts"),
        "export const flag = 1;
         export function install(target: object, parent: object) {
             Object.setPrototypeOf(target, parent);
         }",
    )
    .unwrap();
    for (namespace, stale) in [("data", false), ("configure", true)] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "import * as ns from './{namespace}';
                 export {{ install }} from './configure';
                 let count = 0;
                 const source = {{ flag: ns.flag }};
                 function callable() {{ return 1; }}
                 (callable as unknown as Record<PropertyKey, unknown>)['custom'] = source.flag;
                 export function write() {{ count = 7; }}
                 export function read() {{ return count; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_ne!(prepared.program.module_evaluation_cuts, Vec::new());
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {namespace}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_finalizer_reads_the_data_its_registry_delivers() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-finalizer-data");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (held, stale) in [
        ("{ ref: new WeakRef(value) }", false),
        (
            "{ get ref() { count = 7; return new WeakRef(value); } }",
            true,
        ),
    ] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "let count = 0;
                 const registry = new FinalizationRegistry<{{ ref: WeakRef<object> }}>((held) => {{
                     void held.ref.deref();
                 }});
                 export function register(value: object) {{ registry.register(value, {held}); }}
                 export function write() {{ count = 8; }}
                 export function read() {{ return count; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_ne!(prepared.program.module_evaluation_cuts, Vec::new());
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {held}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_follows_the_branch_selected_by_a_resolved_call() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-call-arguments");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (body, argument, stale) in [
        ("apply(options?.run);", "", false),
        ("apply(options?.run);", "{ run: true }", true),
        (
            r#"if (typeof options !== "object") return; count = 7;"#,
            "",
            false,
        ),
        (
            r#"if (typeof options !== "object") return; count = 7;"#,
            "{ run: true }",
            true,
        ),
    ] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "let count = 0;
                 function apply(run: boolean | undefined) {{ if (run) count = 7; }}
                 function init(options?: {{ run: boolean }}) {{ {body} }}
                 (init({argument}), new WeakRef([]));
                 export function read() {{ return count; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_ne!(prepared.program.module_evaluation_cuts, Vec::new());
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {body}: {argument}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_uses_the_field_supplier_before_requesting_the_record_layout() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-unrepresented-record");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (member, stale) in [
        ("mark: 1", false),
        ("get mark() { count = 7; return 1; }", true),
    ] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "let count = 0;
                 interface Held {{ weak: WeakRef<object> | null; mark: number }}
                 const registry = new FinalizationRegistry<{{ record: Held }}>((held) => {{
                     void held.record.mark;
                 }});
                 export function register(value: object) {{
                     const record: Held = {{ weak: null, {member} }};
                     registry.register(value, {{ record }});
                 }}
                 export function write() {{ count = 8; }}
                 export function read() {{ return count; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_ne!(prepared.program.module_evaluation_cuts, Vec::new());
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {member}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_calls_the_body_of_a_method_without_instance_storage() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-unrepresented-method");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (write, stale) in [("", false), ("count = 7;", true)] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "let count = 0;
                 class C {{
                     #storage = new WeakMap<object, number>();
                     run() {{ void this.#storage; {write} }}
                 }}
                 let invoke!: (value: C) => void;
                 class Owner {{ static {{ invoke = (value) => {{ value.run(); }}; }} }}
                 invoke(new C());
                 export function write() {{ count = 8; }}
                 export function read() {{ return count; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_ne!(prepared.program.module_evaluation_cuts, Vec::new());
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {write}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_constructor_resolves_callback_writes_across_imports() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-imported-callback");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("counter.ts"),
        "export let count = 0; export function update() { count = 7; }",
    )
    .unwrap();
    std::fs::write(
        root.join("main.ts"),
        "import { count } from './counter.js';
         import { Holder } from './holder.js';
         const holder = new Holder();
         export function read() { return count; }",
    )
    .unwrap();
    for (callback, stale) in [("", false), ("update();", true)] {
        std::fs::write(
            root.join("holder.ts"),
            format!(
                "import {{ update }} from './counter.js';
                 export class Holder {{
                     map = new WeakMap<object, number>();
                     finalizer = new FinalizationRegistry<number>(() => {{ {callback} }});
                 }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert!(
                !prepared.program.module_evaluation_cuts.is_empty(),
                "{backend:?}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                has(&prepared, "read"),
                !stale,
                "{backend:?}: {callback}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

#[test]
fn a_cut_downcast_leaves_unrelated_bindings_live() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-downcast");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (initializer, resolved) in [
        ("base", true),
        ("(globalThis as any).getLeaf() as Leaf", false),
    ] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "class Base {{ kind = 1; }}
                 class Leaf extends Base {{ extra = 2; }}
                 function make(): Base {{ return new Leaf(); }}
                 const base = make();
                 let assigned = 0;
                 let direct = 0;
                 let unrelated = 0;
                 export function write() {{ unrelated = 7; }}
                 if (base instanceof Leaf) {{
                     const alias = {initializer};
                     assigned = alias.extra;
                 }}
                 if (base instanceof Leaf) direct = base.extra;
                 export function readAssigned() {{ return assigned; }}
                 export function readDirect() {{ return direct; }}
                 export function readUnrelated() {{ return unrelated; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let cuts = &prepared.program.module_evaluation_cuts;
            assert!(
                if resolved {
                    cuts.len() == 1
                } else {
                    !cuts.is_empty()
                },
                "{backend:?}: {initializer}: {:?}",
                prepared.diagnostics
            );
            for (name, binding, kept) in [
                ("readAssigned", "assigned", false),
                ("readDirect", "direct", resolved),
                ("readUnrelated", "unrelated", resolved),
            ] {
                assert_eq!(
                    has(&prepared, name),
                    kept,
                    "{backend:?}: {initializer}: {:?}",
                    prepared.diagnostics
                );
                assert_eq!(
                    prepared.diagnostics.iter().any(|d| {
                        d.code == "NTS1003" && d.message.contains(&format!("reads `{binding}`"))
                    }),
                    !kept,
                    "{backend:?}: {initializer}: {:?}",
                    prepared.diagnostics
                );
            }
        }
    }
}

const CUT_CALLEE_ROUTES: &[(&str, &str, &str)] = &[
    (
        "function declaration",
        "function write() { BODY }",
        "write()",
    ),
    (
        "function expression",
        "const write = function () { BODY };",
        "write()",
    ),
    ("arrow", "const write = () => { BODY };", "write()"),
    (
        "static method",
        "class Writer { static write() { BODY } }",
        "Writer.write()",
    ),
    (
        "instance method",
        "class Writer { write() { BODY } } const writer = new Writer();",
        "writer.write()",
    ),
    (
        "forwarded function",
        "function write() { BODY } function forward() { write(); }",
        "forward()",
    ),
    (
        "function alias",
        "function body() { BODY } const write = body;",
        "write()",
    ),
];

const CUT_CALLEE_EFFECTS: &[(&str, &str)] = &[
    ("no effect", ""),
    (
        "reflection",
        r#"Object.defineProperty(C, "field", { value: 7 });"#,
    ),
    ("plain write", "C.field = 7;"),
    (
        "callback install",
        r#"Object.defineProperty(C.prototype, "later", { get: () => { C.field = 7; return 0; } });"#,
    ),
];

#[test]
fn selected_callees_keep_their_writes_in_module_cut_replay() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-callee-identity");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for &(route, declaration, invoke) in CUT_CALLEE_ROUTES {
        for &(effect, body) in CUT_CALLEE_EFFECTS {
            std::fs::write(
                root.join("main.js"),
                format!(
                    "class C {{ static field = 1; }}\n\
                     let unrelated = 0;\n\
                     export function writeUnrelated() {{ unrelated = 9; }}\n\
                     export function readUnrelated() {{ return unrelated; }}\n\
                     {}\n\
                     {{ {invoke}; new WeakRef([]); }}\n\
                     console.log(42);\n\
                     export function read() {{ return C.field; }}\n",
                    declaration.replace("BODY", body)
                ),
            )
            .unwrap();
            for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
                let prepared = prepare_config_for(&config, backend);
                let diagnostics = &prepared.diagnostics;
                let context = || format!("{backend:?} {route}, {effect}: {diagnostics:?}");
                assert_eq!(
                    diagnostics
                        .iter()
                        .filter(|d| {
                            d.code == "NTS1005"
                                && prepared.program.module_evaluation_cuts.contains(&d.primary)
                        })
                        .count(),
                    1,
                    "{}",
                    context()
                );
                assert_eq!(has(&prepared, "read"), body.is_empty(), "{}", context());
                assert!(
                    has(&prepared, "readUnrelated"),
                    "the unresolved census would count the unrelated write: {}",
                    context()
                );
                assert_eq!(
                    diagnostics
                        .iter()
                        .any(|d| { d.code == "NTS1003" && d.message.contains("reads `C.field`") }),
                    !body.is_empty(),
                    "{}",
                    context()
                );
                let init = prepared
                    .program
                    .funcs
                    .iter()
                    .find(|f| f.name == hir::lower::MODULE_INIT)
                    .unwrap();
                assert!(init.values.iter().any(|op| matches!(
                    &op.kind, hir::OpKind::Call { callee: hir::Callee::External(name), .. }
                        if name == "nts_console_write"
                )));
            }
        }
    }
}

#[test]
fn a_private_data_store_in_a_cut_needs_no_owner_layout() {
    let cases = [
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut"),
            true,
            Some(true),
            true,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-module-write"),
            false,
            Some(true),
            false,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-closure-call"),
            false,
            Some(false),
            false,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-setter"),
            false,
            None,
            false,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-loop-closure"),
            false,
            Some(true),
            true,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-recursive"),
            true,
            Some(true),
            true,
        ),
    ];
    for (project, keeps_count, keeps_unrelated, resolves_region) in cases {
        let config = Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let context = || format!("{backend:?} {config}: {:?}", prepared.diagnostics);
            assert_eq!(
                prepared.program.module_evaluation_cuts.len(),
                1,
                "{}",
                context()
            );
            assert!(
                prepared.diagnostics.iter().any(|d| {
                    d.code == "NTS1001" && d.message.contains("an array of `WeakRef`")
                }),
                "{}",
                context()
            );
            assert_eq!(has(&prepared, "readCount"), keeps_count, "{}", context());
            assert_eq!(
                prepared
                    .diagnostics
                    .iter()
                    .any(|d| { d.code == "NTS1003" && d.message.contains("reads `count`") }),
                !keeps_count,
                "{}",
                context()
            );
            if let Some(keeps_unrelated) = keeps_unrelated {
                assert_eq!(
                    has(&prepared, "readUnrelated"),
                    keeps_unrelated,
                    "{}",
                    context()
                );
            }
            if resolves_region {
                let cut = prepared
                    .diagnostics
                    .iter()
                    .find(|d| d.code == "NTS1005")
                    .unwrap();
                assert_eq!(
                    cut.labels
                        .iter()
                        .filter(|label| label.message.starts_with("opaque replay"))
                        .count(),
                    1,
                    "{}",
                    context()
                );
                assert!(
                    cut.labels
                        .iter()
                        .all(|label| !label.message.starts_with("full binding-write set")),
                    "{}",
                    context()
                );
            }
        }
    }
}

#[test]
fn ordinary_cut_replay_recovers_a_coercion_operand_through_an_asserted_alias() {
    let cases = [
        (
            repo_input::project("tests/programs/a-cut-coercion-through-an-asserted-alias"),
            true,
        ),
        (
            repo_input::project("tests/programs/a-cut-coercion-through-an-asserted-alias-control"),
            false,
        ),
        (
            repo_input::project(
                "tests/programs/a-cut-coercion-through-an-asserted-alias-primitive-control",
            ),
            false,
        ),
    ];
    for (project, writes_count) in cases {
        let config = Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let context = || format!("{backend:?} {config}: {:?}", prepared.diagnostics);
            assert_eq!(has(&prepared, "readCount"), !writes_count, "{}", context());
            assert!(has(&prepared, "readUnrelated"), "{}", context());
            assert_eq!(
                prepared.program.module_evaluation_cuts.len(),
                1,
                "{}",
                context()
            );
            let cut = prepared
                .diagnostics
                .iter()
                .find(|d| d.code == "NTS1005")
                .unwrap();
            assert_eq!(
                cut.message.contains("leaving `count` as it was"),
                writes_count,
                "{}",
                context()
            );
            assert!(
                cut.labels
                    .iter()
                    .all(|label| !label.message.starts_with("full binding-write set")),
                "{}",
                context()
            );
        }
    }
}

#[test]
fn cut_replay_checks_the_source_at_type_based_conversions() {
    let subject = repo_input::project("tests/programs/a-cut-coercion-through-an-asserted-alias");
    let control = repo_input::project(
        "tests/programs/a-cut-coercion-through-an-asserted-alias-primitive-control",
    );
    let fixture_config = repo_input::file("tsconfig.fixtures.json");
    let root = crate::scratch::ScratchDir::in_target("cut-conversion");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        format!(
            r#"{{"extends":"{}","files":["main.ts"]}}"#,
            fixture_config.display()
        ),
    )
    .unwrap();
    let numeric = [
        ("{ void +typed; }", false),
        ("{ let value = typed; value++; }", true),
        ("{ void Number(typed); }", false),
        ("{ void Math.max(typed); }", false),
        ("{ void (typed < 4); }", false),
        ("{ void (typed - 1); }", false),
        ("{ void (typed ** 2); }", false),
        ("{ void (typed | 1); }", false),
        ("{ void ~typed; }", false),
        ("{ let value = typed; value -= 1; }", true),
        ("{ void (typed == 7); }", false),
    ];
    let string = ["{ void (`${typed}`); }", "{ void String(typed); }"];
    let cases = numeric
        .into_iter()
        .map(|(replacement, fallback)| (replacement, fallback, "valueOf"))
        .chain(
            string
                .into_iter()
                .map(|replacement| (replacement, false, "toString")),
        );
    for (fixture, writes_count) in [(subject, true), (control, false)] {
        let source = std::fs::read_to_string(fixture.join("src/main.ts")).unwrap();
        for (replacement, needs_fallback, hook) in cases.clone() {
            let program = source
                .replace("valueOf(): number", &format!("{hook}(): number"))
                .replace("void (typed + 1);", replacement);
            std::fs::write(root.join("main.ts"), program).unwrap();
            for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
                let prepared = prepare_config_for(&config, backend);
                let context = || format!("{backend:?} {replacement}: {:?}", prepared.diagnostics);
                let fallback = writes_count && needs_fallback;
                assert_eq!(has(&prepared, "readCount"), !writes_count, "{}", context());
                assert_eq!(has(&prepared, "readUnrelated"), !fallback, "{}", context());
                let cut = prepared
                    .diagnostics
                    .iter()
                    .find(|d| d.code == "NTS1005")
                    .unwrap();
                if !fallback {
                    assert_eq!(
                        cut.message.contains("leaving `count` as it was"),
                        writes_count,
                        "{}",
                        context()
                    );
                }
                assert_eq!(
                    cut.labels.iter().any(|label| label.message
                        == "full binding-write set: an unresolved conversion to a primitive"),
                    fallback,
                    "{}",
                    context()
                );
            }
        }
    }
}

#[test]
fn a_raising_copy_keeps_its_cut_replay_conversion() {
    let fixture = repo_input::project("tests/programs/a-cut-coercion-through-an-asserted-alias");
    let fixture_config = repo_input::file("tsconfig.fixtures.json");
    let root = crate::scratch::ScratchDir::in_target("raising-cut-conversion");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        format!(
            r#"{{"extends":"{}","files":["main.ts"]}}"#,
            fixture_config.display()
        ),
    )
    .unwrap();
    let source = std::fs::read_to_string(fixture.join("src/main.ts"))
        .unwrap()
        .replace("class Owner", "export class Owner")
        .replace("run(): void", "run(fail: boolean): void")
        .replace(
            "void (typed + 1);",
            "void (typed + 1);\n    if (fail) throw new RangeError('raised');",
        );
    let subject = source.replace(
        "new Owner().run(), new WeakRef({});",
        "try { new Owner().run(false), new WeakRef({}); } catch {}",
    );
    let control = subject.replace(", new WeakRef({})", "");
    std::fs::write(root.join("main.ts"), control).unwrap();
    let prepared = prepare_config(&config);
    assert!(prepared.program.funcs.iter().any(|f| {
        f.name == "module#init"
            && f.values.iter().any(|op| {
                matches!(&op.kind, hir::OpKind::Call { callee: hir::Callee::Direct(name), .. }
            if name == "Owner#run@raises")
            })
    }));

    std::fs::write(root.join("main.ts"), subject).unwrap();
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let prepared = prepare_config_for(&config, backend);
        assert!(has(&prepared, "Owner#run@raises"));
        assert!(!has(&prepared, "readCount"), "{:?}", prepared.diagnostics);
        assert!(
            has(&prepared, "readUnrelated"),
            "{:?}",
            prepared.diagnostics
        );
    }
}

#[test]
fn conversion_sources_follow_the_replayed_call_entries_and_returns() {
    let root = crate::scratch::ScratchDir::in_target("conversion-source-calls");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    let cases = [
        (
            "parameter",
            "export function present(n: number) { void (n > 20); }",
            "present(INPUT), new WeakRef({});",
            ["1", "asserted"],
        ),
        (
            "return",
            "function prefix(): number { if (asserted !== undefined) return INPUT; return 0; }",
            "void (prefix() + 1), new WeakRef({});",
            ["11", "asserted"],
        ),
        (
            "recursive return",
            "function prefix(again: boolean): number { if (again) return prefix(again); return 11; }",
            "void (prefix(INPUT) + 1), new WeakRef({});",
            ["false", "true"],
        ),
        (
            "recursive return with a normal producer",
            "function prefix(again: boolean): number {
                if (again) return prefix(again);
                if (asserted !== undefined) return INPUT;
                return 0;
             }",
            "void (prefix(1 < 0) + 1), new WeakRef({});",
            ["11", "asserted"],
        ),
        (
            "callback entry",
            "export function present(n: number) { void (n > 20); }",
            "present(1), new FinalizationRegistry<number>(INPUT), new WeakRef({});",
            ["() => {}", "present"],
        ),
    ];
    for (name, declaration, statement, inputs) in cases {
        for (imprecise, input) in [(false, inputs[0]), (true, inputs[1])] {
            let source = format!(
                "let count = 10;
                 const object = {{ toString(): string {{ count = 7; return '3'; }} }};
                 const asserted = object as unknown as number | undefined;
                 {declaration}
                 if (asserted !== undefined) {{ {statement} }}
                 export function readCount(): number {{ return count; }}
                 export function writeCount(n: number) {{ count = n; }}"
            )
            .replace("INPUT", input);
            std::fs::write(root.join("main.ts"), source).unwrap();
            let prepared = prepare_config(&config);
            let context = || format!("{name} / {input}: {:?}", prepared.diagnostics);
            assert_eq!(has(&prepared, "readCount"), !imprecise, "{}", context());
            let cut = prepared
                .diagnostics
                .iter()
                .find(|d| d.code == "NTS1005")
                .unwrap();
            assert_eq!(
                cut.labels.iter().any(|label| label.message
                    == "full binding-write set: an unresolved conversion to a primitive"),
                imprecise,
                "{}",
                context()
            );
        }
    }
}

#[test]
fn conversion_sources_allow_primitive_loop_arguments_without_escaping_the_binding() {
    let root = crate::scratch::ScratchDir::in_target("conversion-source-arguments");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (before, argument, preserved) in [
        ("", "i", true),
        (
            "invoke(() => { if (asserted !== undefined) i = asserted; });",
            "i",
            false,
        ),
        ("if (asserted !== undefined) i = asserted;", "i", false),
        ("", "indexed.index", false),
    ] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "let count = 10;
                 const object = {{ valueOf(): number {{ count = 7; return 3; }} }};
                 const asserted = object as unknown as number | undefined;
                 const indexed = {{ get index(): number {{ count = 7; return 0; }} }};
                 function invoke(callback: () => void): void {{ callback(); }}
                 const text = 'AB';
                 const lookup = new Uint8Array(256);
                 {{
                     let i = 0;
                     for (; i < text.length; i++) {{
                         {before}
                         lookup[text.charCodeAt({argument})]! |= 1;
                     }}
                     new WeakRef({{}});
                 }}
                 export function readCount(): number {{ return count; }}
                 export function writeCount(n: number) {{ count = n; }}"
            ),
        )
        .unwrap();
        let prepared = prepare_config(&config);
        assert_eq!(
            has(&prepared, "readCount"),
            preserved,
            "{before} {argument}: {:?}",
            prepared.diagnostics
        );
    }
}

#[test]
fn conversion_sources_use_the_earlier_initializers_selected_body_and_inputs() {
    let root = crate::scratch::ScratchDir::in_target("conversion-source-initializers");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    for (declaration, initializer, reassignment, preserved) in [
        (
            "/** @ntsAbi managed */ declare function supply(): string;",
            "const result = earlier(true);",
            "",
            true,
        ),
        (
            "/** @ntsAbi managed */ declare function supply(): { valueOf(): number };",
            "const result = earlier(true);",
            "",
            false,
        ),
        (
            "/** @ntsAbi managed */ declare function supply(): string;",
            "let result = earlier(true);",
            "result = asserted;",
            false,
        ),
        (
            "/** @ntsAbi managed */ declare function supply(): string;",
            "const result = earlier(false);",
            "",
            false,
        ),
    ] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "let count = 10;
                 const object = {{ valueOf(): number {{ count = 7; return 3; }} }};
                 const asserted = object as unknown as string | undefined;
                 {declaration}
                 function earlier(flag: true): string | undefined;
                 function earlier(flag: false): string | undefined;
                 function earlier(flag: boolean): string | undefined {{
                     return flag ? supply() as unknown as string | undefined : asserted;
                 }}
                 {initializer}
                 {reassignment}
                 if (result !== undefined) {{
                     void Number(result);
                     new WeakRef({{}});
                 }}
                 export function readCount(): number {{ return count; }}
                 export function writeCount(n: number) {{ count = n; }}"
            ),
        )
        .unwrap();
        let prepared = prepare_config(&config);
        assert_eq!(
            has(&prepared, "readCount"),
            preserved,
            "{declaration} {initializer} {reassignment}: {:?}",
            prepared.diagnostics
        );
    }
}

#[test]
fn conversion_sources_prove_own_lengths_from_the_value() {
    let root = crate::scratch::ScratchDir::in_target("conversion-source-lengths");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    let cases = [
        ("number[]", "[]", "", true),
        ("number[]", "new Array<number>()", "", true),
        ("number[]", "Array<number>()", "", true),
        ("number[]", "Array.from([1])", "", true),
        ("number[]", "Array.of(1)", "", true),
        ("number[]", "[1].slice(0)", "", true),
        (
            "number[]",
            "[]",
            "this.#listeners = impostor as unknown as number[];",
            false,
        ),
        ("string", "'abc'", "", true),
    ];
    for (ty, initializer, write, precise) in cases {
        let source = format!(
            "let count = 10;
             const impostor = {{ get length(): number {{ count = 7; return 0; }} }};
             class Owner {{
                 readonly #listeners: {ty} = {initializer};
                 constructor() {{ {write} }}
                 run(): void {{
                     const alias = this.#listeners;
                     for (let i = 0; i < this.#listeners.length; i++) {{
                         void alias.length;
                     }}
                 }}
             }}
             new Owner().run(), new WeakRef({{}});
             export function readCount(): number {{ return count; }}
             export function writeCount(n: number) {{ count = n; }}"
        );
        std::fs::write(root.join("main.ts"), source).unwrap();
        let prepared = prepare_config(&config);
        assert_eq!(
            has(&prepared, "readCount"),
            precise,
            "{initializer} / {write}: {:?}",
            prepared.diagnostics
        );
        assert_eq!(
            prepared.diagnostics.iter().any(|d| d.code == "NTS1005"
                && d.labels.iter().any(|label| label.message
                    == "full binding-write set: an unresolved conversion to a primitive")),
            !precise,
            "{initializer} / {write}: {:?}",
            prepared.diagnostics
        );
    }
}

#[test]
fn opaque_operations_use_value_sources_for_implicit_dispatch() {
    let cases = [
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-coercion"),
            Some("an unresolved binary operator dispatch"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-coercion-alias"),
            Some("an unresolved binary operator dispatch"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-casted-receiver"),
            None,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-parameter"),
            Some("an unresolved receiver for method `write`"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-dispatch"),
            None,
        ),
    ];
    for (project, fallback) in cases {
        let config = Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let context = || format!("{backend:?} {config}: {:?}", prepared.diagnostics);
            assert!(!has(&prepared, "readCount"), "{}", context());
            assert_eq!(
                has(&prepared, "readUnrelated"),
                fallback.is_none(),
                "{}",
                context()
            );
            let read_was_tainted = |binding: &str| {
                prepared.diagnostics.iter().any(|d| {
                    d.code == "NTS1003" && d.message.contains(&format!("reads `{binding}`"))
                })
            };
            assert!(read_was_tainted("count"), "{}", context());
            if project.ends_with("a-private-store-in-a-cut-dispatch") {
                assert!(read_was_tainted("alternate"), "{}", context());
            }
            assert_eq!(
                prepared.program.module_evaluation_cuts.len(),
                1,
                "{}",
                context()
            );
            let cut = prepared
                .diagnostics
                .iter()
                .find(|d| d.code == "NTS1005")
                .unwrap();
            assert!(
                cut.labels
                    .iter()
                    .any(|label| label.message.starts_with("opaque replay")),
                "{}",
                context()
            );
            assert_eq!(
                cut.labels
                    .iter()
                    .find_map(|label| { label.message.strip_prefix("full binding-write set: ") }),
                fallback,
                "{}",
                context()
            );
        }
    }
}

fn own_data_supplier_projects() -> [(PathBuf, bool); 14] {
    [
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-argument-escape",
            ),
            false,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-arguments",
            ),
            false,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-supplier-closed"),
            true,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-define-property",
            ),
            false,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-supplier-delete"),
            false,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-supplier-getter"),
            false,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-supplier-linked"),
            true,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-method-callback",
            ),
            false,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-method-value",
            ),
            false,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-prototype",
            ),
            false,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-supplier-spread"),
            false,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-this-parameter",
            ),
            false,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-this-parameter-control",
            ),
            true,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-review-supplier-unknown-argument",
            ),
            false,
        ),
    ]
}

#[test]
fn opaque_module_regions_require_closed_own_data_suppliers() {
    for (project, resolved) in own_data_supplier_projects() {
        let config = Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let context = || format!("{backend:?} {config}: {:?}", prepared.diagnostics);
            assert_eq!(
                prepared.program.module_evaluation_cuts.len(),
                1,
                "{}",
                context()
            );
            assert_eq!(has(&prepared, "readCount"), resolved, "{}", context());
            assert_eq!(has(&prepared, "readUnrelated"), resolved, "{}", context());
            let cut = prepared
                .diagnostics
                .iter()
                .find(|notice| notice.code == "NTS1005")
                .unwrap();
            assert!(
                cut.labels.iter().any(|label| {
                    label
                        .message
                        .starts_with("opaque replay reached refused authored body Owner#")
                }),
                "{}",
                context()
            );
            let fallback = cut
                .labels
                .iter()
                .find_map(|label| label.message.strip_prefix("full binding-write set: "));
            assert_eq!(
                fallback,
                (!resolved).then_some("an unresolved receiver for property active"),
                "{}",
                context()
            );
        }
    }
}

fn implicit_operation_projects() -> impl Iterator<Item = (PathBuf, bool, Option<&'static str>)> {
    let subjects = [
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-getter"),
            Some("an unresolved receiver for property"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-setter"),
            Some("an unresolved receiver for property"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-literal-getter"),
            Some("an unresolved receiver for property"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-mutable-getter"),
            Some("an unresolved receiver for property"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-loop-call"),
            None,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-catch-call"),
            Some("an unresolved callable supplier"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-array-includes"),
            Some("an unresolved array includes fromIndex conversion"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-array-indexof"),
            Some("an unresolved array indexOf fromIndex conversion"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-array-length"),
            Some("an unresolved array length conversion"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-using"),
            Some("unresolved scope-exit disposal"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-await-using"),
            Some("unresolved scope-exit disposal"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-async-return"),
            Some("an unresolved thenable adoption at async completion"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-review-async-arrow"),
            Some("an unresolved thenable adoption at async completion"),
        ),
    ];
    let controls = [
        repo_input::project("tests/programs/a-private-store-in-a-cut-review-getter-control"),
        repo_input::project("tests/programs/a-private-store-in-a-cut-review-setter-control"),
        repo_input::project(
            "tests/programs/a-private-store-in-a-cut-review-literal-getter-control",
        ),
        repo_input::project(
            "tests/programs/a-private-store-in-a-cut-review-mutable-getter-control",
        ),
        repo_input::project("tests/programs/a-private-store-in-a-cut-review-loop-call-control"),
        repo_input::project("tests/programs/a-private-store-in-a-cut-review-catch-call-control"),
        repo_input::project(
            "tests/programs/a-private-store-in-a-cut-review-array-includes-control",
        ),
        repo_input::project("tests/programs/a-private-store-in-a-cut-review-array-indexof-control"),
        repo_input::project("tests/programs/a-private-store-in-a-cut-review-array-length-control"),
        repo_input::project("tests/programs/a-private-store-in-a-cut-review-async-return-control"),
        repo_input::project("tests/programs/a-private-store-in-a-cut-review-async-arrow-control"),
    ];
    subjects
        .into_iter()
        .map(|(project, fallback)| (project, false, fallback))
        .chain(controls.into_iter().map(|project| (project, true, None)))
}

#[test]
fn opaque_module_regions_account_for_implicit_operations() {
    for (project, keeps_count, fallback) in implicit_operation_projects() {
        let config = Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let context = || format!("{backend:?} {config}: {:?}", prepared.diagnostics);
            assert_eq!(
                prepared.program.module_evaluation_cuts.len(),
                1,
                "{}",
                context()
            );
            assert_eq!(has(&prepared, "readCount"), keeps_count, "{}", context());
            assert_eq!(
                has(&prepared, "readUnrelated"),
                fallback.is_none(),
                "{}",
                context()
            );
            let cut = prepared
                .diagnostics
                .iter()
                .find(|d| d.code == "NTS1005")
                .unwrap();
            assert!(
                cut.labels
                    .iter()
                    .any(|label| label.message.starts_with("opaque replay")),
                "{}",
                context()
            );
            let reason = cut
                .labels
                .iter()
                .find_map(|label| label.message.strip_prefix("full binding-write set: "));
            assert_eq!(reason.is_some(), fallback.is_some(), "{}", context());
            if let Some(expected) = fallback {
                assert!(
                    reason.is_some_and(|reason| reason.starts_with(expected)),
                    "{}",
                    context()
                );
            }
        }
    }
}

fn reviewed_array_reference_cases() -> [(PathBuf, bool, Option<&'static str>); 9] {
    [
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-array-destructured",
            ),
            false,
            Some(""),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-round2-array-for-head"),
            false,
            Some(""),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-round2-array-logical"),
            false,
            Some(""),
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-array-object-target",
            ),
            false,
            Some(""),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-round2-array-pattern"),
            false,
            Some(""),
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-array-pattern-control",
            ),
            true,
            None,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-array-plain-control",
            ),
            false,
            None,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-round2-array-weakref"),
            false,
            Some(""),
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-array-weakref-control",
            ),
            true,
            None,
        ),
    ]
}

fn reviewed_key_and_wrapper_cases() -> [(PathBuf, bool, Option<&'static str>); 12] {
    [
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-computed-declaration",
            ),
            false,
            Some("an unresolved property key conversion"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-round2-computed-head"),
            false,
            Some("an unresolved property key conversion"),
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-round2-computed-key"),
            false,
            Some("an unresolved property key conversion"),
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-computed-key-control",
            ),
            true,
            None,
        ),
        (
            repo_input::project("tests/programs/a-private-store-in-a-cut-round2-computed-name"),
            false,
            Some(""),
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-computed-name-control",
            ),
            true,
            None,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-instantiation-arguments",
            ),
            false,
            Some("an unresolved receiver for property active"),
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-instantiation-arguments-control",
            ),
            true,
            None,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-instantiation-assignment",
            ),
            false,
            None,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-instantiation-assignment-control",
            ),
            false,
            None,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-instantiation-getter",
            ),
            false,
            None,
        ),
        (
            repo_input::project(
                "tests/programs/a-private-store-in-a-cut-round2-instantiation-getter-control",
            ),
            false,
            None,
        ),
    ]
}

#[test]
fn opaque_module_regions_classify_reference_uses_and_computed_keys() {
    for (project, keeps_count, fallback) in reviewed_array_reference_cases()
        .into_iter()
        .chain(reviewed_key_and_wrapper_cases())
    {
        let config = Utf8PathBuf::from_path_buf(project.join("tsconfig.json")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let context = || format!("{backend:?} {config}: {:?}", prepared.diagnostics);
            assert_eq!(
                prepared.program.module_evaluation_cuts.len(),
                1,
                "{}",
                context()
            );
            assert_eq!(has(&prepared, "readCount"), keeps_count, "{}", context());
            assert_eq!(
                has(&prepared, "readUnrelated"),
                fallback.is_none(),
                "{}",
                context()
            );

            let cut = prepared
                .diagnostics
                .iter()
                .find(|notice| notice.code == "NTS1005")
                .unwrap();
            assert!(
                cut.labels
                    .iter()
                    .any(|label| label.message.starts_with("opaque replay")),
                "{}",
                context()
            );
            let mut reasons = cut
                .labels
                .iter()
                .filter_map(|label| label.message.strip_prefix("full binding-write set: "));
            if let Some(expected) = fallback {
                assert!(
                    reasons.any(|reason| reason.starts_with(expected)),
                    "{}",
                    context()
                );
            } else {
                assert!(reasons.next().is_none(), "{}", context());
            }
        }
    }
}

#[test]
fn unresolved_replay_keeps_reflected_writes_in_the_census() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-census-reflection");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for effect in [
        "",
        r#"Object.defineProperty(C, "field", { value: 7 });"#,
        r#"Object.defineProperty(C.prototype, "later", { get: () => { Object.defineProperty(C, "field", { value: 7 }); return 0; } });"#,
        r#"new FinalizationRegistry(() => { Object.defineProperty(C, "field", { value: 7 }); });"#,
    ] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "class C {{ static field = 1; }}\n\
                 function write() {{ eval('1'); {effect} }}\n\
                 {{ write(); new WeakRef([]); }}\n\
                 console.log(42);\n\
                 export function read() {{ return C.field; }}\n"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_eq!(
                has(&prepared, "read"),
                effect.is_empty(),
                "{backend:?}: {effect}: {:?}",
                prepared.diagnostics
            );
            assert_eq!(
                prepared
                    .diagnostics
                    .iter()
                    .any(|d| { d.code == "NTS1003" && d.message.contains("reads `C.field`") }),
                !effect.is_empty(),
                "{backend:?}: {effect}: {:?}",
                prepared.diagnostics
            );
        }
    }
}

const CUT_ASYNC_ROUTES: &[(&str, &str)] = &[
    ("async function write() { BODY }", "write()"),
    ("const write = async () => { BODY };", "write()"),
    (
        "class Writer { static async write() { BODY } }",
        "Writer.write()",
    ),
];

#[test]
fn async_callee_replay_follows_fulfilment_and_rejection() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-async-replay");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    let reflection = r#"Object.defineProperty(C, "field", { value: 7 });"#;
    for &(declaration, invoke) in CUT_ASYNC_ROUTES {
        for setup in [
            "EFFECT await 0;",
            "await 0; EFFECT",
            "try { await Promise.reject('reason'); } catch { EFFECT }",
        ] {
            for effect in ["", reflection] {
                let body = setup.replace("EFFECT", effect);
                std::fs::write(
                    root.join("main.js"),
                    format!(
                        "class C {{ static field = 1; }}\n\
                         let unrelated = 0;\n\
                         export function writeUnrelated() {{ unrelated = 9; }}\n\
                         export function readUnrelated() {{ return unrelated; }}\n\
                         {}\n\
                         {{ {invoke}; new WeakRef([]); }}\n\
                         console.log(42);\n\
                         export function read() {{ return C.field; }}\n",
                        declaration.replace("BODY", &body)
                    ),
                )
                .unwrap();
                for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
                    let prepared = prepare_config_for(&config, backend);
                    let diagnostics = &prepared.diagnostics;
                    assert!(
                        has(&prepared, "readUnrelated"),
                        "a private async result must not force the census: {backend:?}: {declaration}: {body}: {diagnostics:?}"
                    );
                    assert_eq!(
                        has(&prepared, "read"),
                        effect.is_empty(),
                        "{backend:?}: {declaration}: {body}: {diagnostics:?}"
                    );
                    assert_eq!(
                        diagnostics.iter().any(|d| {
                            d.code == "NTS1003" && d.message.contains("reads `C.field`")
                        }),
                        !effect.is_empty(),
                        "{backend:?}: {declaration}: {body}: {diagnostics:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn advancing_generators_keeps_written_bindings_in_the_cut() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-generator-write");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    let reflection = r#"Object.defineProperty(C, "field", { value: 7 });"#;
    for (mode, suspend) in [("", "yield 0;"), ("async ", "await 0;")] {
        for after in [false, true] {
            for effect in ["", reflection] {
                let (before, after) = if after { ("", effect) } else { (effect, "") };
                for invoke in ["write();", "const g = write(); g.next(); g.next();"] {
                    std::fs::write(
                        root.join("main.js"),
                        format!(
                            "class C {{ static field = 1; }}\n\
                             {mode}function* write() {{ {before} {suspend} {after} }}\n\
                             {{ {invoke} new WeakRef([]); }}\n\
                             console.log(42);\n\
                             export function read() {{ return C.field; }}\n"
                        ),
                    )
                    .unwrap();
                    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
                        let prepared = prepare_config_for(&config, backend);
                        let diagnostics = &prepared.diagnostics;
                        if effect.is_empty() || invoke.contains(".next()") {
                            assert_eq!(
                                has(&prepared, "read"),
                                effect.is_empty(),
                                "{backend:?}: {mode} {invoke} {before} {after}: {diagnostics:?}"
                            );
                            assert_eq!(
                                diagnostics.iter().any(|d| {
                                    d.code == "NTS1003" && d.message.contains("reads `C.field`")
                                }),
                                !effect.is_empty(),
                                "{backend:?}: {mode} {invoke} {before} {after}: {diagnostics:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn a_cut_reflection_write_must_be_reachable() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-reflection-reach");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for entered in [false, true] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "class C {{ static field = 1; }}\n\
                 {{ while ({entered}) {{ Object.defineProperty(C, \"field\", {{ value: 7 }}); break; }} new WeakRef([]); }}\n\
                 console.log(42);\n\
                 export function read() {{ return C.field; }}\n"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_eq!(prepared.program.module_evaluation_cuts.len(), 1);
            assert_eq!(
                prepared
                    .diagnostics
                    .iter()
                    .any(|d| { d.code == "NTS1003" && d.message.contains("reads `C.field`") }),
                entered,
                "{backend:?}: while ({entered}): {:?}",
                prepared.diagnostics
            );
            let read = prepared.program.funcs.iter().find(|f| f.name == "read");
            if entered {
                assert!(read.is_none(), "{backend:?}: while (true)");
            } else {
                let read = read.expect("the unentered loop must keep the reader");
                assert!(read.blocks.iter().any(|block| {
                    matches!(block.terminator, hir::Terminator::Return(Some(value))
                        if matches!(read.value(value).kind, hir::OpKind::ConstFloat(1.0)))
                }));
            }
        }
    }
}

#[test]
fn module_cut_replays_only_reachable_writes() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-reachable-writes");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    let write = r#"Object.defineProperty(C, "field", { value: 7 });"#;
    let conflict = r#"Object.defineProperty(C, "field", { value: 7, get: () => 9 });"#;
    let member = "static write(flag) { if (flag) WRITE }";
    let call_lexical = "try { write(); } catch {}";
    let async_write = "async function write() { try { await INPUT; } catch { WRITE } }";
    let cases = [
        ("", "", "while (0) { WRITE break; }", "", false),
        ("", "", "while (1) { WRITE break; }", "", true),
        ("", "", "if ('') { WRITE }", "", false),
        ("", "", "if ('x') { WRITE }", "", true),
        ("", "", "try { CONFLICT } catch {}", "", false),
        ("", "", "try { WRITE } catch {}", "", true),
        ("", "", "try { CONFLICT_OPERAND } catch {}", "", true),
        ("", "", "try { CONFLICT } catch { WRITE }", "", true),
        ("", "", "try { CONFLICT WRITE } catch {}", "", false),
        (member, "", "C.write(false);", "", false),
        (member, "", "C.write(true);", "", true),
        (member, "", "C.write(false); C.write(true);", "", true),
        ("", "function* write() { WRITE }", "write();", "", false),
        ("", "function write() { WRITE }", "write();", "", true),
        (
            "",
            "function* write(x = (C.field = 7)) {}",
            "write();",
            "",
            true,
        ),
        ("", async_write, "write();", "0", false),
        ("", async_write, "write();", "Promise.resolve(0)", false),
        ("", async_write, "write();", "Promise.reject(0)", true),
        (
            "",
            "let write;",
            call_lexical,
            "write = () => { WRITE };",
            false,
        ),
        (
            "",
            "let write; write = () => { WRITE };",
            call_lexical,
            "",
            true,
        ),
    ];
    for (members, start, cut, end, writes) in cases {
        let members = members.replace("WRITE", write);
        let (start, end) = if start == async_write {
            (start.replace("INPUT", end), "")
        } else {
            (start.to_owned(), end)
        };
        let start = start.replace("WRITE", write);
        let end = end.replace("WRITE", write);
        let cut = cut
            .replace(
                "CONFLICT_OPERAND",
                &conflict.replace("value: 7", "value: (C.field = 7)"),
            )
            .replace("CONFLICT", conflict)
            .replace("WRITE", write);
        let name = format!("{members} {start} {cut} {end}");
        std::fs::write(
            root.join("main.js"),
            format!(
                "class C {{ static field = 1; {members} }}\n\
                 {start}\n\
                 {{ {cut} new WeakRef([]); }}\n\
                 {end}\n\
                 console.log(42);\n\
                 export function read() {{ return C.field; }}\n"
            ),
        )
        .unwrap();
        assert_replayed_reader(&config, &name, writes);
    }
}

/// Whether an object has a key is asked by a function no body of the program
/// wrote, and the question writes nothing.
#[test]
fn module_cut_passes_a_question_about_a_key() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-key-question");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for (object, argument) in [("o", "{ a: 1 }"), ("o = { a: 1 }", "")] {
        for question in [
            "Object.prototype.hasOwnProperty.call(o, typeof o)",
            "Object.hasOwn(o, typeof o)",
            "Object.prototype.propertyIsEnumerable.call(o, typeof o)",
            "typeof o in o",
        ] {
            for write in ["", r#"Object.defineProperty(C, "field", { value: 7 });"#] {
                std::fs::write(
                    root.join("main.js"),
                    format!(
                        "class C {{ static field = 1; }}\n\
                         function ask({object}) {{ {write} return {question}; }}\n\
                         {{ ask({argument}); new WeakRef([]); }}\n\
                         console.log(42);\n\
                         export function read() {{ return C.field; }}\n"
                    ),
                )
                .unwrap();
                let name = format!("({object}) {write} {question}");
                assert_replayed_reader(&config, &name, !write.is_empty());
            }
        }
    }
}

#[test]
fn module_cut_respects_execution_and_completion_boundaries() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-execution-boundaries");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    let conflict = r#"Object.defineProperty(C, "field", { value: 7, get: () => 9 })"#;
    let valid = r#"Object.defineProperty(C, "field", { value: 1 })"#;
    let write = r#"Object.defineProperty(C, "field", { value: 7 })"#;
    let deferred = "class D { value = class { static { write(); } }; }";
    let store = "write = () => { C.field = 7; };";
    for (setup, statement, writes) in [
        (
            format!("let write; {deferred} {store}"),
            "new D();".into(),
            true,
        ),
        (
            format!("let write; {store} {deferred}"),
            "new D();".into(),
            true,
        ),
        (
            String::new(),
            format!("try {{ ({conflict}, {write}); }} catch {{}}"),
            false,
        ),
        (
            String::new(),
            format!("try {{ ({valid}, {write}); }} catch {{}}"),
            true,
        ),
        (
            String::new(),
            format!("try {{ ((0, {conflict}), (0, {write})); }} catch {{}}"),
            false,
        ),
        (
            String::new(),
            format!(
                r#"try {{ Object.defineProperty(C, "field", {{value: ({conflict}, 7)}}); }} catch {{}}"#
            ),
            false,
        ),
    ] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "class C {{ static field = 1; }}
                 {setup}
                 {{ {statement} new WeakRef([]); }}
                 export function read() {{ return C.field; }}
"
            ),
        )
        .unwrap();
        assert_replayed_reader(&config, &format!("{setup} {statement}"), writes);
    }
}

#[test]
fn module_cut_orders_eager_sibling_statements() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-sibling-order");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    let call = "try { write(); } catch {}";
    let assign = "write = () => { C.field = 7; };";
    for (statement, writes) in [
        (format!("{call} {assign}"), false),
        (format!("{assign} {call}"), true),
        (
            format!("for (let i = 0; i < 2; i++) {{ {call} {assign} }}"),
            true,
        ),
        (
            format!("for (let i = 0; i < 2; i++) {{ {call} }} {assign}"),
            false,
        ),
    ] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "class C {{ static field = 1; }}
                 let write;
                 {{ {statement} new WeakRef([]); }}
                 export function read() {{ return C.field; }}"
            ),
        )
        .unwrap();
        assert_replayed_reader(&config, &statement, writes);
    }
}

#[test]
fn module_cut_replays_value_used_definitions_before_their_consumers() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-reflection-result");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for (descriptor, binding, handler, writes) in [
        ("value: 7, get: () => 9", "DEFINE", "", false),
        ("value: 7", "DEFINE", "", true),
        ("value: 7, get: () => 9", "(0, DEFINE)", "", false),
        (
            "value: 7, get: () => 9",
            "DEFINE, skipped = (C.field = 7)",
            "",
            false,
        ),
        ("value: 7, get: () => 9", "DEFINE", "C.field = 7;", true),
    ] {
        let binding = binding.replace(
            "DEFINE",
            &format!(r#"Object.defineProperty(C, "field", {{ {descriptor} }})"#),
        );
        std::fs::write(
            root.join("main.js"),
            format!(
                "class C {{ static field = 1; }}
                 {{ try {{ const changed = {binding}; if (changed === C) C.field = 7; }}
                    catch {{ {handler} }} new WeakRef([]); }}
                 export function read() {{ return C.field; }}"
            ),
        )
        .unwrap();
        assert_replayed_reader(&config, &format!("{binding} catch {{ {handler} }}"), writes);
    }
}

#[test]
fn module_cut_stops_a_definition_when_its_key_throws() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-throwing-reflection-key");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for (key, writes) in [
        (
            r#"Object.defineProperty(C, "field", { value: 1, get: () => 9 })"#,
            false,
        ),
        (r#""field""#, true),
    ] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "class C {{ static field = 1; }}
                 {{ try {{ Object.defineProperty(C, {key}, {{ value: 7 }}); }}
                    catch {{}} new WeakRef([]); }}
                 export function read() {{ return C.field; }}"
            ),
        )
        .unwrap();
        assert_replayed_reader(&config, key, writes);
    }
}

#[test]
fn module_cut_replays_closure_inputs_receiver_throws_and_awaits() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-placed-operands");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    let closure =
        r#"const write = flag => { if (flag) Object.defineProperty(C, "field", { value: 7 }); };"#;
    let throwing_receiver = r#"Object.defineProperty(C, "field", { value: 1, get: () => 9 })"#;
    let awaiting = "/** @param {boolean|Promise<number>} value */
        async function write(value) { try { await value; } catch { C.field = 7; } }";
    for (setup, statement, writes) in [
        ("", format!("{closure} write(false);"), false),
        ("", format!("{closure} write(true);"), true),
        ("", format!("{closure} write(false); write(true);"), true),
        (
            "",
            format!(
                r#"try {{ Object.defineProperty({throwing_receiver}, "field", {{ value: 7 }}); }} catch {{}}"#
            ),
            false,
        ),
        (
            "",
            r#"try { Object.defineProperty(C, "field", { value: 7 }); } catch {}"#.into(),
            true,
        ),
        (awaiting, "write(false);".into(), false),
        (awaiting, "write(Promise.reject(0));".into(), true),
        (awaiting, "write(false); write(true);".into(), false),
        (
            awaiting,
            "write(false); write(Promise.reject(0));".into(),
            true,
        ),
    ] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "class C {{ static field = 1; }}
                 {setup}
                 {{ {statement} new WeakRef([]); }}
                 export function read() {{ return C.field; }}"
            ),
        )
        .unwrap();
        assert_replayed_reader(&config, &statement, writes);
    }
}

fn assert_replayed_reader(config: &Utf8Path, name: &str, writes: bool) {
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let prepared = prepare_config_for(config, backend);
        let diagnostics = &prepared.diagnostics;
        assert!(
            !prepared.program.module_evaluation_cuts.is_empty(),
            "{backend:?}: {name}: {diagnostics:?}"
        );
        assert_eq!(
            diagnostics
                .iter()
                .any(|d| d.code == "NTS1003" && d.message.contains("reads `C.field`")),
            writes,
            "{backend:?}: {name}: {diagnostics:?}"
        );
        let read = prepared.program.funcs.iter().find(|f| f.name == "read");
        if writes {
            assert!(read.is_none(), "{backend:?}: {name}");
        } else {
            let read = read.unwrap_or_else(|| panic!("{backend:?}: {name}: {diagnostics:?}"));
            assert!(
                read.blocks.iter().any(|block| {
                    matches!(block.terminator, hir::Terminator::Return(Some(value))
                    if matches!(read.value(value).kind, hir::OpKind::ConstFloat(1.0)))
                }),
                "{backend:?}: {name}"
            );
        }
    }
}

#[test]
fn a_cut_class_accounts_for_writes_to_another_static_field() {
    let root = crate::scratch::ScratchDir::in_target("class-static-cut-property");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for target in ["C.f", "C[\"f\"]"] {
        for (result, cuts) in [("new WeakRef([])", true), ("true", false)] {
            std::fs::write(
                root.join("main.js"),
                format!(
                    "class C {{ static f = 1; }}\n\
                     class D {{ static ignored = ({target} = 7, {result}); }}\n\
                     console.log(42);\n\
                     export function read() {{ return C.f; }}\n"
                ),
            )
            .unwrap();
            for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
                let prepared = prepare_config_for(&config, backend);
                assert_eq!(
                    has(&prepared, "read"),
                    !cuts,
                    "{backend:?}: {target}: {:?}",
                    prepared.diagnostics
                );
                if cuts {
                    assert!(
                        prepared.diagnostics.iter().any(|diagnostic| {
                            diagnostic.code == "NTS1003"
                                && diagnostic.message.contains("reads `C.f`")
                        }),
                        "{backend:?}: {target}: {:?}",
                        prepared.diagnostics
                    );
                } else {
                    assert!(
                        prepared.diagnostics.is_empty(),
                        "{:?}",
                        prepared.diagnostics
                    );
                    let init = prepared
                        .program
                        .funcs
                        .iter()
                        .find(|func| func.name == hir::lower::MODULE_INIT)
                        .unwrap();
                    assert!(
                        init.values.iter().any(|value| matches!(
                            &value.kind,
                            hir::OpKind::GlobalSet { global, .. }
                                if prepared.program.globals[*global as usize].name == "C.f"
                        )),
                        "{backend:?}: the control must store into C.f through {target}"
                    );
                }
            }
        }
    }
}

#[test]
fn repeated_static_field_initializers_write_one_property_in_source_order() {
    let root = crate::scratch::ScratchDir::in_target("class-static-repeated-field");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for (first, second) in [("++n", "++n"), ("1", "2")] {
        std::fs::write(
            root.join("main.js"),
            format!(
                "let n = 0;\n\
                 class C {{\n\
                   static f = {first};\n\
                   static {{ console.log(C.f); }}\n\
                   static f = {second};\n\
                 }}\n\
                 console.log(C.f);\n\
                 export {{}};\n"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert!(
                prepared.diagnostics.is_empty(),
                "{backend:?}: {:?}",
                prepared.diagnostics
            );
            let slots: Vec<_> = prepared
                .program
                .globals
                .iter()
                .enumerate()
                .filter_map(|(slot, global)| global.name.starts_with("C.f").then_some(slot))
                .collect();
            let [slot] = slots.as_slice() else {
                panic!("{backend:?}: C.f must have one slot, found {slots:?}");
            };
            let slot = u32::try_from(*slot).unwrap();
            let init = prepared
                .program
                .funcs
                .iter()
                .find(|func| func.name == hir::lower::MODULE_INIT)
                .unwrap();
            let writes: Vec<_> = init
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .filter_map(|&op| match init.value(op).kind {
                    hir::OpKind::GlobalSet { global, .. } if global == slot => Some("write"),
                    hir::OpKind::GlobalGet(global) if global == slot => Some("read"),
                    _ => None,
                })
                .collect();
            assert_eq!(
                writes,
                ["write", "read", "write", "read"],
                "{backend:?}: field initializers {first}/{second}"
            );
        }
    }
}

#[test]
fn a_discarded_binding_reads_builtin_data_properties_and_runs_getters() {
    let root = crate::scratch::ScratchDir::in_target("module-pattern-effects");
    let config = root.join("tsconfig.json");
    let source = root.join("main.ts");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    let bind = "const { max }: { max: (...values: number[]) => number } = Math;";
    let direct = format!("{bind}\nexport function check() {{ return Math.max(-3, 5); }}");
    let read = format!("{bind}\nexport function check() {{ return max(-3, 5); }}");
    let accessor = r"
        const Math = { get max(): undefined { console.log(7); return undefined; } };
        const { max } = Math;
        export {};
    ";
    for (body, reason, getter) in [
        (direct.as_str(), None, false),
        (
            read.as_str(),
            Some("a module-scope destructuring with a name of unrepresentable type"),
            false,
        ),
        ("const { stringify } = JSON; export {};", None, false),
        (accessor, None, true),
    ] {
        std::fs::write(&source, body).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert!(
                prepared.program.module_evaluation_cuts.is_empty(),
                "{backend:?}: {body}"
            );
            assert_eq!(
                prepared.diagnostics.len(),
                usize::from(reason.is_some()),
                "{backend:?}: {body}: {:?}",
                prepared.diagnostics
            );
            if let Some(reason) = reason {
                assert!(prepared.diagnostics[0].message.contains(reason));
            }
            if getter {
                let init = prepared
                    .program
                    .funcs
                    .iter()
                    .find(|func| func.name == hir::lower::MODULE_INIT)
                    .unwrap();
                assert!(init.values.iter().any(|value| matches!(&value.kind, hir::OpKind::Call { callee: hir::Callee::Direct(name), .. } if name.contains("#get max"))), "{backend:?}: the destructuring must call the getter");
            }
        }
    }
}

/// Whether any function of `prepared` still raises the string limit's
/// `RangeError`: a kept test's throw, wherever preparation moved it.
fn raises_the_string_limit(prepared: &hir::Prepared) -> bool {
    prepared.program.funcs.iter().any(|func| {
        func.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .any(|value| matches!(
                &func.values[value.0 as usize].kind,
                hir::OpKind::ConstString(text) if text.as_utf8() == Some("Invalid string length")
            ))
    })
}

/// A string the source builds at module scope tests its length against the
/// string limit and raises past it. That test is the building operation's own
/// (`GeneratedReason::RaiseCheck`), so a statement that builds a string from
/// a refused call is cut with its tests and the rest of evaluation still runs
/// (#1709). The tests of one function share one throw block: cutting one
/// statement takes only its own branches, and the block stays while any other
/// statement's test reaches it. A branch the source wrote that decides a
/// statement's shape still drops evaluation whole, as before the string
/// limit was tested.
#[test]
fn a_cut_takes_a_string_limit_test_with_its_statement() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-raise-check");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    // (statements, whether evaluation survives, whether a test still raises)
    for (body, survives, raises) in [
        // Two tests in the cut statement and a third in a kept one, all
        // sharing the throw block.
        (
            r#"console.log(describe() + " " + kept);
               console.log(kept + kept);"#,
            true,
            true,
        ),
        // The cut statement's tests were the only ones.
        (
            r#"console.log(kept + describe());
               console.log("after");"#,
            true,
            false,
        ),
        // The control: a throw the source wrote, under a condition read from
        // the refused call.
        (
            r#"if (describe().length > 0) { throw new Error("long"); } else { kept = "y"; }
               console.log(kept + kept);"#,
            false,
            false,
        ),
    ] {
        std::fs::write(
            root.join("main.ts"),
            format!(
                "function describe(): string {{
                   const p = new Proxy({{ a: 1 }}, {{}});
                   return String(p.a);
                 }}
                 let kept = 'k';
                 {body}
                 export function read() {{ return kept; }}"
            ),
        )
        .unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let said = |text: &str| {
                prepared
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.message.contains(text))
            };
            let context = format!("{backend:?}: {body}: {:?}", prepared.diagnostics);
            assert_eq!(
                has(&prepared, hir::lower::MODULE_INIT),
                survives,
                "{context}"
            );
            assert_eq!(
                said("module evaluation was dropped whole rather than cut here"),
                !survives,
                "{context}"
            );
            assert_eq!(
                said("this module-scope statement was dropped because it calls `describe`"),
                survives,
                "{context}"
            );
            assert_eq!(raises_the_string_limit(&prepared), raises, "{context}");
        }
    }
}
