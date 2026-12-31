//! What a program does with a refused function that something holds.
//!
//! `docs/language/boundaries.md`, "A refused statement at module scope". What
//! the built programs print is checked by the outcomes fixtures
//! `a-refused-function-called-through-*`; here, which statements module
//! evaluation keeps, and in which products and modules.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::{Utf8Path, Utf8PathBuf};
use nts_core::hir::{self, Callee, OpKind, backend::Backend, reachable::Roots};
use nts_frontend_ts::Frontend;

const BACKENDS: [Backend; 3] = [Backend::C, Backend::Llvm, Backend::Jvm];

/// `gone` is refused, and `works` is not.
const HEAD: &str = r"
    type Named = (tag: string) => string;
    export function works(tag: string): string { return tag; }
    export function gone(tag: string): string { return tag + String(Object.setPrototypeOf({}, null) === null); }
    export function run(make: Named, wanted: boolean): string { return wanted ? make('x') : 'none'; }
";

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

/// Every string in the functions `wanted` names, in order.
fn strings(prepared: &hir::Prepared, wanted: impl Fn(&hir::Func) -> bool) -> Vec<String> {
    let funcs = prepared.program.funcs.iter().filter(|func| wanted(func));
    funcs
        .flat_map(|func| {
            let placed = func.blocks.iter().flat_map(|block| &block.ops);
            placed.map(|value| &func.values[value.0 as usize].kind)
        })
        .filter_map(|op| match op {
            OpKind::ConstString(text) => text.as_utf8().map(ToOwned::to_owned),
            _ => None,
        })
        .collect()
}

/// The words of every stop the program can reach.
fn stops(prepared: &hir::Prepared) -> Vec<String> {
    let stops = |func: &hir::Func| {
        func.values.iter().any(|op| {
            matches!(&op.kind, OpKind::Call { callee: Callee::External(name), .. } if name == "nts_refused")
        })
    };
    let mut words = strings(prepared, stops);
    words.retain(|word| word.contains("refused"));
    words
}

fn cuts(prepared: &hir::Prepared) -> usize {
    let messages = prepared.diagnostics.iter().map(|said| &said.message);
    messages
        .filter(|said| {
            said.contains("module-scope statement was dropped") || said.contains("the initializer")
        })
        .count()
}

const STOP: &str = "calling `gone`, which was refused: `Object.setPrototypeOf`";

/// Everything that can hold a function holds a refused one: evaluation keeps
/// each statement, and the one body it has stops by name.
#[test]
fn an_executable_keeps_what_holds_one() {
    let root = crate::scratch::ScratchDir::in_target("held-functions-entry");
    let main = [hir::lower::MODULE_INIT.to_owned()];
    for (made, used) in [
        ("const api = { works, gone };", "api.gone('x')"),
        ("const api = { deep: { gone } };", "api.deep.gone('x')"),
        ("const list: Named[] = [works, gone];", "list[1]!('x')"),
        (
            "const table = new Map<string, Named>(); table.set('gone', gone);",
            "table.get('gone')!('x')",
        ),
        ("", "run(gone, true)"),
        (
            "class Held { make: Named; constructor(make: Named) { this.make = make; } } const held = new Held(gone);",
            "held.make('x')",
        ),
        (
            "const api: { late: Named | null } = { late: null }; api.late = gone;",
            "api.late!('x')",
        ),
    ] {
        let source = format!("{HEAD}{made}\nconsole.log({used});\nconsole.log('past it');");
        let config = project(&root, &[("main.ts", &source)]);
        for backend in BACKENDS {
            let prepared = prepare(&config, backend, Roots::Entry(&main));
            let context = format!("{backend:?} {made} {used}: {:?}", prepared.diagnostics);
            assert_eq!(cuts(&prepared), 0, "{context}");
            let stops = stops(&prepared);
            assert!(!stops.is_empty(), "{context}");
            assert!(
                stops.iter().all(|said| said.starts_with(STOP)),
                "{stops:?} {context}"
            );
        }
    }
}

/// A binding that only a function reads holds nothing: the function is refused
/// for reading it, and the program has no stop to pay for.
#[test]
fn a_function_nothing_holds_leaves_no_stop() {
    let root = crate::scratch::ScratchDir::in_target("held-functions-unheld");
    let main = [hir::lower::MODULE_INIT.to_owned()];
    let source = format!(
        "{HEAD}const held: Named = (tag) => gone(tag); export function reads(): string {{ return held('x'); }} console.log(works('a'));"
    );
    let config = project(&root, &[("main.ts", &source)]);
    for backend in BACKENDS {
        let prepared = prepare(&config, backend, Roots::Entry(&main));
        let context = format!("{backend:?}: {:?}", prepared.diagnostics);
        assert_eq!(stops(&prepared), Vec::<String>::new(), "{context}");
        assert!(
            prepared
                .diagnostics
                .iter()
                .any(|said| said.message.contains("`reads` cannot be compiled")),
            "{context}"
        );
    }
}

/// A function reading a binding that evaluation keeps one in is refused, and
/// evaluation is not.
#[test]
fn a_function_reading_a_held_one_is_refused() {
    let root = crate::scratch::ScratchDir::in_target("held-functions-read");
    let main = [hir::lower::MODULE_INIT.to_owned()];
    let source = format!(
        "{HEAD}const held: Named = (tag) => gone(tag); export function reads(): string {{ return held('x'); }} const list = [held, works]; console.log(String(list.length));"
    );
    let config = project(&root, &[("main.ts", &source)]);
    for backend in BACKENDS {
        let prepared = prepare(&config, backend, Roots::Entry(&main));
        let context = format!("{backend:?}: {:?}", prepared.diagnostics);
        assert_eq!(cuts(&prepared), 0, "{context}");
        assert!(
            prepared.diagnostics.iter().any(|said| said.message.contains(
                "`reads` cannot be compiled because it reads `held`, which holds a function that was refused"
            )),
            "{context}"
        );
    }
}

/// A module the program imports keeps the table, and goes on without the
/// statement that passes the function to code that may call it.
#[test]
fn an_imported_module_only_holds_one() {
    let root = crate::scratch::ScratchDir::in_target("held-functions-imported");
    let library = format!(
        "{HEAD}export const api = {{ works, gone }}; console.log(run(gone, true)); console.log('library ends');"
    );
    let config = project(
        &root,
        &[
            ("library.ts", &library),
            (
                "main.ts",
                "import { api } from './library.ts'; console.log(api.works('main')); console.log(typeof api.gone);",
            ),
        ],
    );
    let main = [hir::lower::MODULE_INIT.to_owned()];
    for backend in BACKENDS {
        let prepared = prepare(&config, backend, Roots::Entry(&main));
        let context = format!("{backend:?}: {:?}", prepared.diagnostics);
        assert_eq!(cuts(&prepared), 1, "{context}");
        let evaluated = strings(&prepared, |func| {
            hir::lower::evaluates_module_scope(&func.name)
        });
        for text in ["library ends", "main"] {
            assert!(evaluated.iter().any(|held| held == text), "{evaluated:?}");
        }
        assert!(!evaluated.iter().any(|held| held.contains("refused")));
    }
}
