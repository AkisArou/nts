//! A refused method of a module's helper object refuses the program only where
//! something can reach it.
//!
//! Each row is one program around the same two members: `good`, which
//! compiles, and `bad`, whose body is refused for good
//! (`Object.setPrototypeOf`: a value's shape is fixed when it is laid out).
//! A held row must report nothing; every other row differs from one by the use
//! it names, and must still report the refusal.
use crate::scratch;

use nts_core::hir::{self, UncompiledKind};
use nts_frontend_ts::Frontend;

const REFUSED: &str = "Object.setPrototypeOf({}, null); return 1;";

fn prepare_files(name: &str, files: &[(&str, &str)]) -> hir::Prepared {
    let root = scratch::ScratchDir::in_target(&format!("unreached-{name}"));
    std::fs::create_dir_all(&root).expect("fixture directory");
    for (file, source) in files {
        std::fs::write(root.join(file), source).expect("source");
    }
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
    assert!(!snapshot.has_errors(), "{name}: {:?}", snapshot.diagnostics);
    hir::prepare(
        &snapshot,
        hir::backend::Backend::C,
        hir::EntryUnwind::Terminal,
    )
    .expect("valid HIR")
}

fn prepare(name: &str, source: &str) -> hir::Prepared {
    prepare_files(name, &[("main.ts", source)])
}

/// Whether the refused body is reported, as opposed to whatever else the
/// program's own use of the object is refused for.
fn reports(prepared: &hir::Prepared) -> bool {
    prepared
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.message.contains("Object.setPrototypeOf"))
}

fn helpers(other: &str) -> String {
    format!(
        "const Helpers = {{\n  good(n: number): number {{ return n + 1; }},\n  \
         bad(): number {{ {REFUSED} }},\n  other(): number {{ {other} }},\n}};\n"
    )
}

/// The object above, and `run` with this body.
fn using(body: &str) -> String {
    format!(
        "{}export function run(): unknown {{ {body} }}\n",
        helpers("return this.good(3);")
    )
}

#[test]
fn a_method_nothing_reaches_refuses_nothing() {
    let rows = [
        ("called", using("return Helpers.good(1);")),
        ("named-by-string", using("return Helpers['good'](1);")),
        ("optional", using("return Helpers?.good(1);")),
        (
            "wrapped",
            using("return (Helpers!).good(1) + (Helpers.good)(1);"),
        ),
        ("through-this", using("return Helpers.other();")),
        ("never-used", using("return 1;")),
        (
            "in-a-type",
            using(
                "type Bad = ReturnType<typeof Helpers.bad>; const n: Bad = 1; return Helpers.good(n);",
            ),
        ),
        (
            "through-an-arrow",
            format!(
                "{}export function run(): number {{ return Helpers.other(); }}\n",
                helpers("return [1].map((n) => this.good(n)).length;")
            ),
        ),
        (
            "from-unreached",
            format!(
                "{}export function run(): number {{ return Helpers.good(1); }}\n",
                helpers("return this.bad() + Object.keys(Helpers).length;")
            ),
        ),
        (
            "a-var",
            using("return Helpers.good(1);").replace("const Helpers", "var Helpers"),
        ),
        (
            "a-function-only-it-calls",
            format!(
                "function deep(): number {{ {REFUSED} }}\n\
                 function helper(): number {{ return deep(); }}\n\
                 {}export function run(): number {{ return Helpers.good(1); }}\n",
                helpers("return helper();")
            ),
        ),
        (
            "an-accessor",
            format!(
                "const Helpers = {{\n  held: 1,\n  get good(): number {{ return this.held; }},\n  \
                 set good(n: number) {{ this.held = n; }},\n  \
                 get bad(): number {{ {REFUSED} }},\n}};\n\
                 export function run(): number {{ Helpers.good = 4; return Helpers.good; }}\n"
            ),
        ),
        (
            "nested-code",
            format!(
                "const Helpers = {{\n  good(n: number): number {{ return n; }},\n  \
                 bad(p = () => {{ {REFUSED} }}): number {{\n    \
                 class Local {{ m(): number {{ {REFUSED} }} }}\n    \
                 function inner(): number {{ {REFUSED} }}\n    \
                 return new Local().m() + inner() + p();\n  }},\n}};\n\
                 export function run(): number {{ return Helpers.good(1); }}\n"
            ),
        ),
    ];
    for (name, source) in rows {
        let prepared = prepare(&format!("held-{name}"), &source);
        assert!(
            prepared.diagnostics.is_empty(),
            "{name}: {:?}",
            prepared.diagnostics
        );
        assert_eq!(prepared.program.refused_bodies().count(), 0, "{name}");
        assert!(
            prepared.program.uncompiled.iter().any(|entry| {
                entry.name.ends_with("bad") && entry.kind == UncompiledKind::ExplanationOnly
            }),
            "{name}: the cut member keeps its name: {:?}",
            prepared.program.uncompiled
        );
    }
}

#[test]
fn a_method_source_reaches_is_reported() {
    let rows = [
        ("called", using("return Helpers.bad();")),
        ("read", using("return typeof Helpers.bad;")),
        ("read-by-string", using("return typeof Helpers['bad'];")),
        (
            "written",
            using("Helpers.bad = () => 2; return Helpers.bad();"),
        ),
        (
            "by-this",
            format!(
                "{}export function run(): number {{ return Helpers.other(); }}\n",
                helpers("return this.bad();")
            ),
        ),
        (
            "by-this-where-a-class-is-evaluated",
            format!(
                "{}export function run(): number {{ return Helpers.other(); }}\n",
                helpers("class Local extends (this.bad(), Object) {} return 1;")
            ),
        ),
        (
            "by-an-uncalled-function",
            format!(
                "{}function unused(): number {{ return Helpers.bad(); }}\n",
                using("return 1;")
            ),
        ),
        (
            "a-function-reached-elsewhere",
            format!(
                "function helper(): number {{ {REFUSED} }}\n\
                 const Helpers = {{ good(n: number): number {{ return n; }}, \
                 bad(): number {{ return helper(); }} }};\n\
                 export function run(): number {{ return Helpers.good(1) + helper(); }}\n"
            ),
        ),
        (
            "a-function-with-type-arguments",
            format!(
                "function helper<T>(): number {{ {REFUSED} }}\n\
                 const Helpers = {{ good(n: number): number {{ return n; }}, \
                 bad(): number {{ return helper<string>(); }} }};\n\
                 const kept = helper<number>;\n\
                 export function run(): unknown {{ return typeof kept + Helpers.good(1); }}\n"
            ),
        ),
        (
            "an-uncalled-function",
            format!("function unused(): number {{ {REFUSED} }}\nexport const n = 1;\n"),
        ),
    ];
    for (name, source) in rows {
        let prepared = prepare(&format!("reached-{name}"), &source);
        assert!(reports(&prepared), "{name}: {:?}", prepared.diagnostics);
    }
}

#[test]
fn an_object_that_leaves_its_name_keeps_every_refusal() {
    let uses = [
        ("passed", "return String(typeof consume(Helpers));"),
        ("returned", "return Helpers;"),
        ("aliased", "const held = Helpers; return held.good(1);"),
        ("stored", "const box = [Helpers]; return box.length;"),
        (
            "a-shorthand",
            "const box = { Helpers }; return box.Helpers.good(1);",
        ),
        ("destructured", "const { good } = Helpers; return good(1);"),
        (
            "spread",
            "const copy = { ...Helpers }; return copy.good(1);",
        ),
        ("enumerated", "return Object.keys(Helpers).length;"),
        (
            "for-in",
            "let n = 0; for (const k in Helpers) n += k.length; return n;",
        ),
        ("asked-for-a-key", "return 'bad' in Helpers;"),
        ("a-computed-key", "return typeof Helpers[key];"),
        ("compared", "return Helpers === other;"),
        ("tested", "return Helpers instanceof Object;"),
        ("typeof", "return typeof Helpers;"),
        ("printed", "return `${Helpers}`;"),
        (
            "cast",
            "return (Helpers as { good(n: number): number }).good(1);",
        ),
        ("inherited", "return Helpers.hasOwnProperty('bad');"),
        ("awaited", "return (async () => (await Helpers).good(1))();"),
        ("thrown", "throw Helpers;"),
        (
            "a-class-key",
            "class Local { static [`${Helpers}`](): void {} } return 1;",
        ),
        (
            "a-static-block",
            "class Local { static { consume(Helpers); } } return 1;",
        ),
        (
            "a-method-replaced",
            "Helpers.good = (n) => n; return Helpers.good(1);",
        ),
        ("rebound", "return Helpers.good(1);"),
    ];
    for (name, body) in uses {
        let mut source = format!(
            "declare const key: 'good' | 'bad';\ndeclare const other: object;\n\
             function consume(value: unknown): unknown {{ return value; }}\n{}\
             export function kept(): unknown {{ return consume(1); }}\n",
            using(body)
        );
        if name == "rebound" {
            source = source.replace("const Helpers", "let Helpers");
            source.push_str(
                "export function rebind(): void { \
                 Helpers = { good: (n) => n, bad: () => 1, other: () => 2 }; }\n",
            );
        }
        let prepared = prepare(&format!("escapes-{name}"), &source);
        assert!(reports(&prepared), "{name}: {:?}", prepared.diagnostics);
    }
}

#[test]
fn a_literal_whose_members_are_not_only_its_own_keeps_every_refusal() {
    let member = format!("good(n: number): number {{ return n; }}, bad(): number {{ {REFUSED} }}");
    let run = "export function run(): unknown { return Helpers.good(1); }\n";
    let rows = [
        (
            "this-leaves",
            format!(
                "{}export function run(): number {{ return Helpers.other(); }}\n",
                helpers("const me = this; return me.good(1);")
            ),
        ),
        (
            "super",
            format!(
                "{}export function run(): number {{ return Helpers.other(); }}\n",
                helpers("return super.toString().length;")
            ),
        ),
        (
            "another-function-gets-this",
            format!(
                "function alien(this: object): number {{ return Object.keys(this).length; }}\n\
                 const Helpers = {{ {member}, alien }};\n\
                 export function run(): number {{ return Helpers.alien(); }}\n"
            ),
        ),
        (
            "another-function-gets-this-through-a-cast",
            format!(
                "function alien(this: object): number {{ return Object.keys(this).length; }}\n\
                 const Helpers = {{ {member}, alien }};\n\
                 export function run(): number {{ return (Helpers.alien as () => number)(); }}\n"
            ),
        ),
        (
            "a-spread",
            format!("const base = {{ x: 1 }};\nconst Helpers = {{ ...base, {member} }};\n{run}"),
        ),
        (
            "an-annotation",
            format!(
                "interface Face {{ good(n: number): number; bad(): number }}\n\
                 const Helpers: Face = {{ {member} }};\n{run}"
            ),
        ),
        (
            "destructured-by-the-module",
            format!(
                "const Helpers = {{ {member} }};\nconst {{ bad }} = Helpers;\n\
                 export function run(): unknown {{ return typeof bad; }}\n"
            ),
        ),
        (
            "published",
            format!("export const Helpers = {{ {member} }};\n{run}"),
        ),
        (
            "published-by-list",
            format!("const Helpers = {{ {member} }};\nexport {{ Helpers }};\n{run}"),
        ),
    ];
    for (name, source) in rows {
        let prepared = prepare(&format!("literal-{name}"), &source);
        assert!(reports(&prepared), "{name}: {:?}", prepared.diagnostics);
    }
}

/// An export another module imports by name is one more spelling of the
/// binding; a namespace object holds it, and a re-export publishes it.
#[test]
fn a_binding_is_followed_through_its_imports() {
    let helpers = format!(
        "export const Helpers = {{ good(n: number): number {{ return n; }}, \
         bad(): number {{ {REFUSED} }} }};\n"
    );
    for (name, main, reported) in [
        (
            "named",
            "import { Helpers } from './helpers';\n\
             export function run(): number { return Helpers.good(1); }\n",
            false,
        ),
        (
            "renamed",
            "import { Helpers as H } from './helpers';\n\
             export function run(): number { return H.good(1); }\n",
            false,
        ),
        (
            "renamed-and-stored",
            "import { Helpers as H } from './helpers';\n\
             export function run(): unknown { const box = { H }; return box.H.good(1); }\n",
            true,
        ),
        (
            "renamed-and-reached",
            "import { Helpers as H } from './helpers';\n\
             export function run(): number { return H.bad(); }\n",
            true,
        ),
        (
            "namespace",
            "import * as helpers from './helpers';\n\
             export function run(): number { return helpers.Helpers.good(1); }\n",
            true,
        ),
        (
            "namespace-passed-on",
            "import * as helpers from './helpers';\n\
             export function run(): unknown { return helpers; }\n",
            true,
        ),
        (
            "imported-dynamically",
            "export async function run(): Promise<unknown> { return import('./helpers'); }\n",
            true,
        ),
        (
            "re-exported",
            "export * from './helpers';\nexport const n = 1;\n",
            true,
        ),
    ] {
        let prepared = prepare_files(
            &format!("imported-{name}"),
            &[("main.ts", main), ("helpers.ts", &helpers)],
        );
        assert_eq!(
            reports(&prepared),
            reported,
            "{name}: {:?}",
            prepared.diagnostics
        );
    }
}
