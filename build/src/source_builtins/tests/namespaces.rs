//! A library namespace supplied by a source module: which programs select it,
//! what its closure holds, and which of its refusals a program hears.

use super::*;

/// An application whose library declares `Temporal`.
fn application(folder: &ScratchDir, text: &str) -> Utf8PathBuf {
    let path = super::application(folder, text);
    std::fs::write(
        &path,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .expect("write the fixture tsconfig");
    path
}

fn captured(name: &str, text: &str) -> SemanticSnapshot {
    let folder = ScratchDir::in_target(name);
    let config = application(&folder, text);
    let builtins = Builtins::load().expect("load the builtin catalogue");
    with_sources(&config, &builtins, source_closure).expect("capture the application")
}

fn provider_files(snapshot: &SemanticSnapshot) -> Vec<&str> {
    snapshot
        .sources
        .iter()
        .filter(|source| source.bundled.is_some())
        .filter_map(|source| source.display_path.file_name())
        .collect()
}

#[test]
fn a_use_of_the_namespace_links_its_module() {
    let snapshot = captured(
        "source-namespace-selected",
        "export function run(hour: number): number { return new Temporal.PlainTime(hour).hour; }",
    );
    assert_eq!(snapshot.source_builtin_modules.len(), 1);
    assert!(provider_files(&snapshot).contains(&"plain-time.ts"));
}

#[test]
fn a_program_without_the_namespace_reads_no_file_of_it() {
    for (name, text) in [
        (
            "source-namespace-date",
            "export function run(at: number): string { return new Date(at).toISOString(); }",
        ),
        (
            "source-namespace-type",
            "export function run(time: Temporal.PlainTime | number): boolean { return typeof time === \"number\"; }",
        ),
        (
            "source-namespace-own",
            "export {}; namespace Temporal { export class PlainTime { hour = 1; } }
             export function run(): number { return new Temporal.PlainTime().hour; }",
        ),
    ] {
        let snapshot = captured(name, text);
        assert!(snapshot.source_builtin_modules.is_empty(), "{name}");
        let files = provider_files(&snapshot);
        assert!(!files.contains(&"plain-time.ts"), "{name}: {files:?}");
    }
}

/// `PlainTime` with one member whose body nothing here compiles, in each
/// place a program can reach it from. `MEMBER` is where it goes.
macro_rules! provider_with {
    ($name:ident, $member:literal) => {
        fn $name(_package: &str, path: &str) -> Option<SourceClosure> {
            (path == "temporal.ts").then_some(&[(
                "temporal.ts",
                concat!(
                    r#"
                    function refused(): string { return new Function("return 'x'")() as string; }
                    export class PlainTime {
                        readonly #hour: number;
                        constructor(hour: number = 0) { this.#hour = hour; }
                        get hour(): number { return this.#hour; }
                    "#,
                    $member,
                    "}",
                ),
            )])
        }
    };
}

provider_with!(method, "equals(): boolean { return refused() === \"x\"; }");
provider_with!(getter, "get minute(): number { return refused().length; }");
provider_with!(printer, "toString(): string { return refused(); }");
provider_with!(json, "toJSON(): string { return refused(); }");
provider_with!(
    primitive,
    "valueOf(): never { throw new TypeError(refused()); }"
);
provider_with!(
    tag,
    "get [Symbol.toStringTag](): string { return refused(); }"
);

type Sources = fn(&str, &str) -> Option<SourceClosure>;

/// Whether the body of `refused`, in the provider, is among what was heard.
fn names_the_body(heard: &[String]) -> bool {
    heard
        .iter()
        .any(|message| message == "a computed callee is not supported by this lowering yet")
}

/// What a program using `sources` hears of the refused body.
fn refusals(name: &str, sources: Sources, text: &str) -> Vec<String> {
    let folder = ScratchDir::in_target(name);
    let config = application(&folder, text);
    let builtins = catalogue(&[("es:Temporal", "temporal.ts", &["PlainTime"])]);
    let snapshot = with_sources(&config, &builtins, sources).expect("capture the application");
    let options = hir::Options::new(hir::backend::Backend::C, hir::EntryUnwind::Terminal);
    let prepared = hir::prepare_unverified(&snapshot, &options);
    prepared
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect()
}

#[test]
fn a_refused_member_nothing_reaches_is_not_reported() {
    for (name, sources) in [
        ("method", method as Sources),
        ("getter", getter),
        ("printer", printer),
        ("json", json),
        ("primitive", primitive),
        ("tag", tag),
    ] {
        let heard = refusals(
            &format!("source-namespace-quiet-{name}"),
            sources,
            "export function run(hour: number): number { return new Temporal.PlainTime(hour).hour; }",
        );
        assert_eq!(heard, [] as [String; 0], "{name}");
    }
}

#[test]
fn a_refused_member_is_reported_by_every_route_to_it() {
    const MADE: &str = "const time = new Temporal.PlainTime(1);";
    let mut silent = Vec::new();
    for (name, sources, body) in [
        ("call", method as Sources, "return time.equals(time);"),
        (
            "optional-call",
            method,
            "const one: Temporal.PlainTime | undefined = time; return one?.equals(time);",
        ),
        ("getter", getter, "return time.minute;"),
        ("element", getter, "return time[\"minute\"];"),
        (
            "destructured",
            getter,
            "const { minute } = time; return minute;",
        ),
        ("to-string", printer, "return time.toString();"),
        ("template", printer, "return `${time}`;"),
        ("string-call", printer, "return String(time);"),
        ("concatenated", printer, "return \"\" + time.toString();"),
        (
            "erased-template",
            printer,
            "const one: unknown = time; return `${one}`;",
        ),
        ("joined", printer, "return [time].join();"),
        ("value-of", primitive, "time.valueOf(); return 0;"),
        ("relational", primitive, "return time < time;"),
        (
            "erased-number",
            primitive,
            "const one: any = time; return +one;",
        ),
    ] {
        let heard = refusals(
            &format!("source-namespace-heard-{name}"),
            sources,
            &format!("export function run(): unknown {{ {MADE} {body} }}"),
        );
        if !names_the_body(&heard) {
            silent.push((name, heard));
        }
    }
    assert!(silent.is_empty(), "{silent:#?}");
}

/// Some uses are refused of any class, before the provider's body matters:
/// `JSON.stringify` calls no `toJSON` yet, and a getter with a computed name
/// is not read.
#[test]
fn a_use_no_class_supports_refuses_by_name() {
    for (name, sources, body, refusal) in [
        (
            "whole",
            json as Sources,
            "return JSON.stringify(time);",
            "`JSON.stringify`",
        ),
        (
            "member",
            json,
            "return JSON.stringify({ time });",
            "`JSON.stringify`",
        ),
        (
            "tag",
            tag,
            "return time[Symbol.toStringTag];",
            "a computed property name",
        ),
    ] {
        let heard = refusals(
            &format!("source-namespace-unsupported-{name}"),
            sources,
            &format!(
                "export function run(): unknown {{ const time = new Temporal.PlainTime(1); {body} }}"
            ),
        );
        assert!(
            heard.iter().any(|message| message.contains(refusal)),
            "{name}: {heard:?}"
        );
    }
}

#[test]
fn a_refused_member_is_reported_through_an_interface_and_a_subclass() {
    for (name, text) in [
        (
            "interface",
            "interface Same { equals(other: Same): boolean }
             class Other implements Same { equals(): boolean { return true; } }
             export function run(): boolean {
                 const all: Same[] = [new Temporal.PlainTime(1) as Same, new Other()];
                 return all.every((one) => one.equals(one));
             }",
        ),
        (
            "subclass",
            "class Slot extends Temporal.PlainTime {}
             export function run(): boolean { const slot = new Slot(1); return slot.equals(slot); }",
        ),
        (
            "super",
            "class Slot extends Temporal.PlainTime { equals(): boolean { return super.equals(this); } }
             export function run(): boolean { const slot = new Slot(1); return slot.equals(); }",
        ),
    ] {
        let heard = refusals(&format!("source-namespace-heard-{name}"), method, text);
        assert!(names_the_body(&heard), "{name}: {heard:?}");
    }
}

fn with_its_own_parameters(_package: &str, path: &str) -> Option<SourceClosure> {
    (path == "temporal.ts").then_some(&[(
        "temporal.ts",
        r"
        export class PlainTime {
            readonly #hour: number;
            constructor(hour: number = 0, minute: number = 0, second: number = 0, millisecond: number = 0,
                microsecond: number = 0, nanosecond: number = 0, source: number = 1) {
                this.#hour = hour * source;
            }
            get hour(): number { return this.#hour; }
            static compare(one: PlainTime, two: PlainTime, source: number = 1): number {
                return (one.hour - two.hour) * source;
            }
        }
        ",
    )])
}

/// A provider body may take parameters the library does not declare, for what
/// nts hands it. An argument the program writes there is evaluated and goes
/// no further.
#[test]
fn an_argument_past_the_librarys_never_fills_a_providers_parameter() {
    let folder = ScratchDir::in_target("source-namespace-arity");
    let config = application(
        &folder,
        r"
        let evaluated = 0;
        function past(): number { evaluated += 1; return 100; }
        export function run(hour: number): number {
            // @ts-expect-error: one more argument than the library declares
            const time = new Temporal.PlainTime(hour, 0, 0, 0, 0, 0, past());
            // @ts-expect-error: one more argument than the library declares
            const order = Temporal.PlainTime.compare(time, new Temporal.PlainTime(0), past());
            return order * 10 + (hour > 0 ? evaluated : 0);
        }
        ",
    );
    let builtins = catalogue(&[("es:Temporal", "temporal.ts", &["PlainTime"])]);
    let snapshot =
        with_sources(&config, &builtins, with_its_own_parameters).expect("capture the application");
    #[cfg(target_os = "linux")]
    assert_eq!(run_natively(&folder, &snapshot), "-50 54\n");
}
