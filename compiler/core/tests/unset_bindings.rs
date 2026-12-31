//! What a program does about a module binding whose assignment was refused.
//!
//! `docs/language/boundaries.md`, "A refused statement at module scope". What
//! the built programs print is checked by
//! `tests/outcomes/a-read-of-what-a-refused-statement-left-unset`; here, which
//! products and which modules stop, and which go on without the statement.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir::{self, Callee, OpKind, backend::Backend, reachable::Roots};
use nts_frontend_ts::Frontend;

const BACKENDS: [Backend; 3] = [Backend::C, Backend::Llvm, Backend::Jvm];

/// `t` is unset from the call of `reset` on, and the last line reads it.
const READS: &str = r#"
    let t = "a";
    const say = (): string => t;
    function reset(v: object): void { t = String(v === null); }
    export function greet(): string { return say(); }
    export function plain(): string { return "plain"; }
    console.log("before " + t);
    reset(Object.setPrototypeOf({}, null));
    console.log("between");
    console.log("after " + t);
    console.log("past it");
"#;

fn project(root: &Utf8Path, files: &[(&str, &str)]) -> Utf8PathBuf {
    for (name, text) in files {
        std::fs::write(root.join(name), text).unwrap();
    }
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","module":"ESNext","moduleResolution":"Bundler","allowImportingTsExtensions":true,"noEmit":true,"strict":true,"lib":["ESNext","DOM"],"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    config
}

fn prepare(config: &Utf8Path, backend: Backend, roots: Roots<'_>) -> hir::Prepared {
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(config)
        .expect("snapshot should succeed");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    hir::prepare_with(
        &snapshot,
        &hir::Options {
            roots,
            ..hir::Options::new(backend, hir::EntryUnwind::Terminal)
        },
    )
    .expect("prepared HIR should verify")
}

/// Every string module evaluation holds, in order, whichever function it is in.
fn strings(prepared: &hir::Prepared) -> Vec<String> {
    prepared
        .program
        .funcs
        .iter()
        .filter(|func| hir::lower::evaluates_module_scope(&func.name))
        .flat_map(|func| {
            func.blocks
                .iter()
                .flat_map(|block| &block.ops)
                .map(|value| &func.values[value.0 as usize].kind)
        })
        .filter_map(|op| match op {
            OpKind::ConstString(text) => text.as_utf8().map(ToOwned::to_owned),
            _ => None,
        })
        .collect()
}

fn stops(prepared: &hir::Prepared) -> usize {
    prepared
        .program
        .funcs
        .iter()
        .flat_map(|func| {
            func.blocks
                .iter()
                .flat_map(|block| &block.ops)
                .map(|value| &func.values[value.0 as usize].kind)
        })
        .filter(|op| {
            matches!(op, OpKind::Call { callee: Callee::External(name), .. } if name == "nts_refused")
        })
        .count()
}

fn said(prepared: &hir::Prepared, text: &str) -> bool {
    prepared
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.message.contains(text))
}

const STOPS_HERE: &str = "the program this builds stops here by name when it runs";

/// An executable's own module stops where it reads the binding. What stands
/// before the read runs, a read before the skipped statement included, and
/// nothing after it is kept.
#[test]
fn an_executable_stops_at_the_read() {
    let root = crate::scratch::ScratchDir::in_target("unset-bindings-entry");
    let config = project(&root, &[("main.ts", READS)]);
    let main = [hir::lower::MODULE_INIT.to_owned()];
    for backend in BACKENDS {
        let prepared = prepare(&config, backend, Roots::Entry(&main));
        let context = format!("{backend:?}: {:?}", prepared.diagnostics);
        let strings = strings(&prepared);
        let holds = |text: &str| strings.iter().any(|held| held.contains(text));
        assert_eq!(stops(&prepared), 1, "{context}");
        assert!(said(&prepared, STOPS_HERE), "{context}");
        assert!(holds("before "), "{strings:?} {context}");
        assert!(holds("between"), "{strings:?} {context}");
        assert!(holds("reading `t`"), "{strings:?} {context}");
        assert!(!holds("past it"), "{strings:?} {context}");
    }
}

/// An addon or a library lives in a program that may never need the binding, so
/// its evaluation goes on without the statement that reads it.
#[test]
fn a_library_goes_on_without_the_statement() {
    let root = crate::scratch::ScratchDir::in_target("unset-bindings-library");
    let config = project(&root, &[("main.ts", READS)]);
    for backend in BACKENDS {
        for roots in [Roots::EveryExport, Roots::EntrySurface] {
            let prepared = prepare(&config, backend, roots);
            let context = format!("{backend:?} {roots:?}: {:?}", prepared.diagnostics);
            let strings = strings(&prepared);
            let holds = |text: &str| strings.iter().any(|held| held.contains(text));
            assert_eq!(stops(&prepared), 0, "{context}");
            assert!(!said(&prepared, STOPS_HERE), "{context}");
            assert!(said(&prepared, "`greet` cannot be compiled"), "{context}");
            assert!(holds("before "), "{strings:?} {context}");
            assert!(!holds("after "), "{strings:?} {context}");
            assert!(holds("past it"), "{strings:?} {context}");
            assert!(
                prepared
                    .program
                    .funcs
                    .iter()
                    .any(|func| func.name == "plain"),
                "{context}"
            );
        }
    }
}

/// A program that imports a module with such a statement runs: the statement is
/// the imported module's, and the build reports it. `node:process` is one, whose
/// last statement reads a `process` its refused constructor never made.
#[test]
fn an_imported_module_goes_on_without_the_statement() {
    let root = crate::scratch::ScratchDir::in_target("unset-bindings-imported");
    let config = project(
        &root,
        &[
            ("library.ts", READS),
            (
                "main.ts",
                r#"import { plain } from "./library.ts"; console.log("main " + plain());"#,
            ),
        ],
    );
    let main = [hir::lower::MODULE_INIT.to_owned()];
    for backend in BACKENDS {
        let prepared = prepare(&config, backend, Roots::Entry(&main));
        let context = format!("{backend:?}: {:?}", prepared.diagnostics);
        let strings = strings(&prepared);
        let holds = |text: &str| strings.iter().any(|held| held.contains(text));
        assert_eq!(stops(&prepared), 0, "{context}");
        assert!(!said(&prepared, STOPS_HERE), "{context}");
        assert!(holds("past it"), "{strings:?} {context}");
        assert!(holds("main "), "{strings:?} {context}");
    }
}

/// What fills an object while it is made is part of making it. Lost, the object
/// is lost with the binding it goes to, and the program stops only where
/// something reads that binding. It used to stay half made, and `made.a` was a
/// null pointer.
#[test]
fn an_object_that_cannot_be_filled_is_not_made() {
    let root = crate::scratch::ScratchDir::in_target("unset-bindings-made");
    let main = [hir::lower::MODULE_INIT.to_owned()];
    // (the initializer, what reads it for an effect)
    for (made, read) in [
        ("{ a: t, b: 1 }", "made.a"),
        ("{ outer: { a: t } }", "made.outer.a"),
        ("[t, 'b']", "made.join('-')"),
        ("[['x', t]]", "made[0].join('-')"),
        ("new Map<string, string>([[t, 'b']])", "String(made.size)"),
        ("new Held(t)", "made.value"),
    ] {
        for reads in [false, true] {
            let reader = if reads {
                format!("console.log({read});")
            } else {
                String::new()
            };
            let source = format!(
                r#"
                class Held {{ value: string; constructor(value: string) {{ this.value = value; }} }}
                let t = "a";
                function reset(v: object): void {{ t = String(v === null); }}
                reset(Object.setPrototypeOf({{}}, null));
                const made = {made};
                console.log("between");
                {reader}
                console.log("past it");
                export function later() {{ return made; }}
                "#
            );
            let config = project(&root, &[("main.ts", &source)]);
            for backend in BACKENDS {
                let prepared = prepare(&config, backend, Roots::Entry(&main));
                let context = format!("{backend:?} {made} {reads}: {:?}", prepared.diagnostics);
                let strings = strings(&prepared);
                let holds = |text: &str| strings.iter().any(|held| held.contains(text));
                assert!(
                    said(&prepared, "the initializer of `made` was not compiled"),
                    "{context}"
                );
                assert_eq!(stops(&prepared), usize::from(reads), "{context}");
                // By the refusal's name, not only the binding's.
                assert_eq!(
                    strings
                        .iter()
                        .any(|held| held.contains("reading `made`")
                            && held.contains("setPrototypeOf")),
                    reads,
                    "{strings:?} {context}"
                );
                assert!(holds("between"), "{strings:?} {context}");
                assert_eq!(holds("past it"), !reads, "{strings:?} {context}");
            }
            let library = prepare(&config, Backend::C, Roots::EveryExport);
            assert!(
                said(&library, "`later` cannot be compiled"),
                "{made}: {:?}",
                library.diagnostics
            );
        }
    }
}

/// The control: a store after the making is a statement of its own. It is what
/// evaluation skips, or stops at, and the object stays.
#[test]
fn a_store_after_the_making_leaves_the_object() {
    let root = crate::scratch::ScratchDir::in_target("unset-bindings-stored-after");
    let main = [hir::lower::MODULE_INIT.to_owned()];
    for (made, store) in [
        ("{ a: 'x', b: 1 }", "made.a = t;"),
        ("['x', 'b']", "made[0] = t;"),
        ("new Held('x')", "made.value = t;"),
    ] {
        let source = format!(
            r#"
            class Held {{ value: string; constructor(value: string) {{ this.value = value; }} }}
            let t = "a";
            function reset(v: object): void {{ t = String(v === null); }}
            reset(Object.setPrototypeOf({{}}, null));
            const made = {made};
            console.log("between");
            {store}
            console.log("past it");
            export function later() {{ return made; }}
            "#
        );
        let config = project(&root, &[("main.ts", &source)]);
        for (roots, stopped) in [(Roots::Entry(&main), true), (Roots::EveryExport, false)] {
            let prepared = prepare(&config, Backend::C, roots);
            let context = format!("{made} {roots:?}: {:?}", prepared.diagnostics);
            let strings = strings(&prepared);
            let holds = |text: &str| strings.iter().any(|held| held.contains(text));
            assert!(!said(&prepared, "the initializer of `made`"), "{context}");
            assert!(!said(&prepared, "`later` cannot be compiled"), "{context}");
            assert_eq!(stops(&prepared), usize::from(stopped), "{context}");
            assert!(holds("between"), "{strings:?} {context}");
            assert_eq!(holds("past it"), !stopped, "{strings:?} {context}");
        }
    }
}

/// The other control: a table keeps its other functions when one it was given is
/// refused, as an object keeps nothing when a value it was given is.
#[test]
fn a_table_keeps_its_functions_beside_a_refused_one() {
    let root = crate::scratch::ScratchDir::in_target("unset-bindings-table");
    let main = [hir::lower::MODULE_INIT.to_owned()];
    for (table, kept) in [
        ("{ works, fails }", true),
        ("{ works, fails: (): string => fails() }", true),
        ("{ works, value: fails() }", false),
    ] {
        let source = format!(
            r#"
            function works(): string {{ return "works"; }}
            function fails(): string {{ return String(Object.getPrototypeOf({{}}) === null); }}
            const table = {table};
            console.log(table.works());
            console.log("past it");
            export function later(): string {{ return table.works(); }}
            "#
        );
        let config = project(&root, &[("main.ts", &source)]);
        // A table that is kept has one stop, the refused function's own entry
        // (`held_functions`); one that is lost has one where it is read.
        for (roots, stopped) in [(Roots::Entry(&main), true), (Roots::EveryExport, kept)] {
            let prepared = prepare(&config, Backend::C, roots);
            let context = format!("{table} {roots:?}: {:?}", prepared.diagnostics);
            assert_eq!(
                said(&prepared, "the initializer of `table` was not compiled"),
                !kept,
                "{context}"
            );
            assert_eq!(
                said(&prepared, "`later` cannot be compiled"),
                !kept,
                "{context}"
            );
            let holds = |text: &str| strings(&prepared).iter().any(|held| held == text);
            assert_eq!(holds("past it"), kept || !stopped, "{context}");
            assert_eq!(stops(&prepared), usize::from(stopped), "{context}");
        }
    }
}

/// A table lost because one of its entries is loses the others too, and says so
/// once: not a line for each entry.
#[test]
fn a_lost_table_is_reported_once() {
    let root = crate::scratch::ScratchDir::in_target("unset-bindings-reported-once");
    let source = r"
        function fails(x: number): number { Object.getPrototypeOf({}); return x; }
        class Row { constructor(public value: number) {} }
        const table: Record<string, Row> = {
            a: new Row(1), b: new Row(fails(2)), c: new Row(3), d: new Row(4),
        };
        export function later(): number { return table.a!.value; }
    ";
    let config = project(&root, &[("main.ts", source)]);
    let prepared = prepare(&config, Backend::C, Roots::EveryExport);
    let context = format!("{:?}", prepared.diagnostics);
    assert!(
        said(&prepared, "the initializer of `table` was not compiled"),
        "{context}"
    );
    for (at, one) in prepared.diagnostics.iter().enumerate() {
        assert!(
            !prepared.diagnostics[..at].contains(one),
            "{one:?} {context}"
        );
    }
}

/// Each closure of the chain is what the next one's body calls through, so each
/// unsets the next one's binding. All are found, however long the chain, and a
/// chain beside it that starts at nothing unset is kept whole. That one starts at a
/// `const`: the refused call's receiver is unresolved, so it may write any
/// binding a function writes.
#[test]
fn a_chain_of_closures_is_followed_to_its_end() {
    use std::fmt::Write as _;
    const LENGTH: usize = 300;
    let root = crate::scratch::ScratchDir::in_target("unset-bindings-chain");
    let mut source = String::from(
        r#"
        let t = "a";
        const kept: string[] = ["k"];
        function reset(v: object): void { t = String(v === null); }
        reset(Object.setPrototypeOf({}, null));
        const lost0 = (): string => t;
        const kept0 = (): string => kept.join("");
        "#,
    );
    for at in 1..LENGTH {
        let before = at - 1;
        writeln!(
            source,
            "const lost{at} = (): string => lost{before}() + 'x';"
        )
        .unwrap();
        writeln!(
            source,
            "const kept{at} = (): string => kept{before}() + 'x';"
        )
        .unwrap();
    }
    let last = LENGTH - 1;
    writeln!(
        source,
        "export function readsLost(): string {{ return lost{last}(); }}"
    )
    .unwrap();
    writeln!(
        source,
        "export function readsKept(): string {{ return kept{last}(); }}"
    )
    .unwrap();
    let config = project(&root, &[("main.ts", &source)]);
    let prepared = prepare(&config, Backend::C, Roots::EveryExport);
    let has = |name: &str| prepared.program.funcs.iter().any(|func| func.name == name);
    assert!(has("readsKept"), "{:?}", prepared.diagnostics);
    assert!(!has("readsLost"));
    for at in [0, 1, LENGTH / 2, last] {
        assert!(
            said(
                &prepared,
                &format!("the initializer of `lost{at}` was not compiled")
            ),
            "lost{at}"
        );
        assert!(
            !said(
                &prepared,
                &format!("the initializer of `kept{at}` was not compiled")
            ),
            "kept{at}"
        );
    }
}
