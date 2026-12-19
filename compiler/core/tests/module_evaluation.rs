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

const HOST_REACH_CASES: [(&str, &str, bool); 13] = [
    ("data", "host({ data: 2 });", true),
    (
        "array brand test",
        "const flags = { isArray: false }; flags.isArray = true;
         Array.isArray(writeCounter); host({ data: 2 });",
        true,
    ),
    (
        "registered",
        "setTimeout(writeCounter, 0); host({ data: 2 });",
        false,
    ),
    (
        "toJSON",
        "host({ toJSON() { writeCounter(); return 2; } });",
        false,
    ),
    (
        "getter",
        "host({ get data() { writeCounter(); return 2; } });",
        false,
    ),
    ("shorthand callback", "host({ writeCounter });", false),
    (
        "widened",
        "const payload: unknown = () => writeCounter(); host(payload);",
        false,
    ),
    (
        "widened parameter default",
        "function payload(value: unknown = () => writeCounter()): unknown { return value; }
             host(payload());",
        false,
    ),
    (
        "data parameter default",
        "function payload(value: unknown = 2): unknown { return value; }
             host(payload());",
        true,
    ),
    (
        "array element",
        "const payload: Array<() => void> = []; payload.push(writeCounter); host(payload);",
        false,
    ),
    (
        "local array element",
        "const payload: Array<() => void> = []; payload.push(writeCounter); host({ data: 2 });",
        true,
    ),
    (
        "array index store",
        "const payload: Array<() => void> = []; payload[0] = writeCounter; host(payload);",
        false,
    ),
    (
        "array spread",
        "const payload: Array<() => void> = []; payload.push(writeCounter); host([...payload]);",
        false,
    ),
];

const HOST_REACH_PRELUDE: &str = r"
    declare function host(value: unknown): void;
    let counter = 0;
    let unrelated = 0;
    export function readCounter(): number { return counter; }
    export function readUnrelated(): number { return unrelated; }
    export function writeCounter(): void { counter = 1; }
    export function writeUnrelated(value: number): void { unrelated = value; }
";

fn host_reach_config(root: &crate::scratch::ScratchDir, unchecked_indexes: bool) -> Utf8PathBuf {
    let config = root.join("tsconfig.json");
    let base = repo_input::file("tsconfig.fixtures.json");
    std::fs::write(
        &config,
        format!(
            r#"{{"extends":"{}","files":["subject.ts"],"compilerOptions":{{"noUncheckedIndexedAccess":{unchecked_indexes}}}}}"#,
            base.display()
        ),
    )
    .unwrap();
    config
}

#[test]
fn a_host_call_cut_follows_authored_writers() {
    let root = crate::scratch::ScratchDir::in_target("module-cut-host");
    let config = host_reach_config(&root, false);
    let source = root.join("subject.ts");
    for (name, body, keeps_reader) in HOST_REACH_CASES {
        std::fs::write(&source, format!("{HOST_REACH_PRELUDE}\n{body}")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            assert_eq!(
                has(&prepared, "readCounter"),
                keeps_reader,
                "{backend:?} {name}: {:?}",
                prepared.diagnostics,
            );
            assert!(
                has(&prepared, "readUnrelated"),
                "{backend:?} {name}: {:?}",
                prepared.diagnostics,
            );
            let cut = prepared
                .diagnostics
                .iter()
                .find(|diagnostic| diagnostic.code == "NTS1005")
                .expect("the declaration has no native ABI, so its call is cut");
            assert!(
                !cut.labels
                    .iter()
                    .any(|label| label.message.contains("full binding-write set")),
                "{backend:?} {name}: {cut:?}"
            );
            assert_eq!(
                cut.labels
                    .iter()
                    .any(|label| label.message == "writes `counter`"),
                !keeps_reader,
                "{backend:?} {name}: {cut:?}"
            );
        }
    }
}

fn check_host_cuts(cases: &[(&str, &str, bool, Option<&str>)]) {
    check_host_cuts_with_indexing(cases, false);
}

fn check_host_cuts_with_indexing(
    cases: &[(&str, &str, bool, Option<&str>)],
    unchecked_indexes: bool,
) {
    let root = crate::scratch::ScratchDir::in_target("module-cut-boundaries");
    let config = host_reach_config(&root, unchecked_indexes);
    let source = root.join("subject.ts");
    for &(name, body, keeps_counter, fallback) in cases {
        std::fs::write(&source, format!("{HOST_REACH_PRELUDE}\n{body}")).unwrap();
        for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
            let prepared = prepare_config_for(&config, backend);
            let context = || format!("{backend:?} {name}: {:?}", prepared.diagnostics);
            assert_eq!(
                has(&prepared, "readCounter"),
                keeps_counter,
                "{}",
                context()
            );
            assert_eq!(
                has(&prepared, "readUnrelated"),
                fallback.is_none(),
                "{}",
                context()
            );
            let reasons: Vec<_> = prepared
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.code == "NTS1005")
                .flat_map(|diagnostic| &diagnostic.labels)
                .filter_map(|label| label.message.strip_prefix("full binding-write set: "))
                .collect();
            if let Some(expected) = fallback {
                assert!(
                    reasons.iter().any(|reason| reason.contains(expected)),
                    "{}",
                    context()
                );
            } else {
                assert!(reasons.is_empty(), "{}", context());
            }
        }
    }
}

#[test]
fn host_reach_projects_a_checked_missing_supplier_to_the_union_arms() {
    let case = (
        "regex capture",
        r#"export function publish(): void {
             const match = /^(\d)$/.exec("5");
             if (match) Number(match[1]);
         }
         host(2);"#,
        true,
        None,
    );
    for unchecked_indexes in [false, true] {
        check_host_cuts_with_indexing(&[case], unchecked_indexes);
    }

    check_host_cuts_with_indexing(
        &[
            (
                "asserted primitive union",
                "const erased: unknown = { valueOf(): number { writeCounter(); return 2; } };
                 export function publish(): void { Number(erased as string | undefined); }
                 host(2);",
                false,
                None,
            ),
            (
                "boxed object union",
                "const items: { readonly [index: number]: {} | undefined } = {
                     1: { valueOf(): number { writeCounter(); return 2; } }
                 };
                 export function publish(): void { Number(items[1]); }
                 host(2);",
                false,
                Some("host reach cannot resolve a member supplier"),
            ),
            (
                "callable member union",
                "const items: { readonly [index: number]: (() => void) | undefined } = {
                     1: writeCounter
                 };
                 export function publish(): void { host(items[1]); }
                 host(2);",
                false,
                Some("host reach cannot resolve a member supplier"),
            ),
            (
                "ambient receiver",
                "declare const captures: RegExpExecArray;
                 const alias = captures;
                 export function publish(): void { Number(alias[1]); }
                 host(2);",
                false,
                Some("host reach cannot resolve a member supplier"),
            ),
            (
                "replaced regex method",
                "export function publish(): void {
                     const exec = RegExp.prototype.exec;
                     const result = { 1: { valueOf(): number { writeCounter(); return 2; } } };
                     RegExp.prototype.exec = () => result as unknown as RegExpExecArray;
                     try {
                         const match = /5/.exec('5');
                         if (match) Number(match[1]);
                     } finally {
                         RegExp.prototype.exec = exec;
                     }
                 }
                 host(2);",
                false,
                Some("host reach cannot resolve a member supplier"),
            ),
        ],
        true,
    );
}

#[test]
fn table_lookups_and_stores_publish_only_through_a_host_edge() {
    check_host_cuts(&[
        (
            "lookup",
            "const table = new Set<() => void>(); table.has(writeCounter); host({ data: 2 });",
            true,
            None,
        ),
        (
            "local",
            "const table = new Set<() => void>(); table.add(writeCounter); host({ data: 2 });",
            true,
            None,
        ),
        (
            "passed",
            "const table = new Set<() => void>(); table.add(writeCounter); host(table);",
            false,
            None,
        ),
        (
            "array constructor, local",
            "const table = new Set([writeCounter]); host({ data: 2 });",
            true,
            None,
        ),
        (
            "array constructor, passed",
            "const table = new Set([writeCounter]); host(table);",
            false,
            None,
        ),
        (
            "erased payload",
            "const table = new Set<unknown>(); table.add(writeCounter); host(table);",
            false,
            Some("host reach cannot resolve a table's payload types"),
        ),
    ]);
}

#[test]
fn a_closed_membership_table_does_not_expose_array_intrinsics() {
    let setup = r"
        const identities: ReadonlySet<unknown> = new Set<unknown>([Array]);
        export function isKnown(value: unknown): boolean { return identities.has(value); }
        class Retirement {
            readonly #references: WeakRef<object>[] = [];
            retire(): void {
                for (const reference of this.#references) void reference;
            }
        }
        const retirement = new Retirement();
        const registry = new FinalizationRegistry<number>(() => retirement.retire());
    ";
    let published = format!("{setup}\nhost(identities);");
    let replaced = format!(
        "{setup}
        export function replaceIterator(): void {{
            const original = Array.prototype[Symbol.iterator];
            Array.prototype[Symbol.iterator] = function (this: unknown[]) {{
                writeCounter();
                return original.call(this);
            }};
        }}"
    );
    check_host_cuts(&[
        ("closed Set", setup, true, None),
        (
            "published Set",
            &published,
            false,
            Some("an unresolved iteration protocol"),
        ),
        (
            "replaced iterator",
            &replaced,
            false,
            Some("an unresolved iteration protocol"),
        ),
    ]);
}

#[test]
fn a_host_cut_keeps_table_overrides_and_iterators_in_the_effect_walk() {
    check_host_cuts(&[
        (
            "overridden lookup",
            "class CustomSet extends Set<() => void> {
                 override has(value: () => void): boolean { value(); return false; }
             }
             const table = new CustomSet(); table.has(writeCounter); host({ data: 2 });",
            false,
            Some("an unresolved receiver for method `has`"),
        ),
        (
            "data callback",
            "const table = new Set([1]); host((table.forEach((_value: number) => {}), { data: 2 }));",
            true,
            None,
        ),
        (
            "writing callback",
            "const table = new Set([1]);
             host((table.forEach((_value: number) => writeCounter()), { data: 2 }));",
            false,
            None,
        ),
        (
            "array iterable",
            "const table = new Set([1]); host({ data: 2 });",
            true,
            None,
        ),
        (
            "authored iterator",
            "const input = { *[Symbol.iterator]() { writeCounter(); yield 1; } };
             const table = new Set(input); host({ data: 2 });",
            false,
            Some("an invocation that can suspend or delegate"),
        ),
    ]);
}

#[test]
fn a_host_cut_follows_the_live_payload_of_a_published_table_view() {
    check_host_cuts(&[
        (
            "map keys",
            "export function publish(): void {
                 const table = new Map<string, () => void>();
                 table.set('key', writeCounter);
                 host(table.keys());
             }
             host(2);",
            true,
            None,
        ),
        (
            "map values",
            "export function publish(): void {
                 const table = new Map<string, () => void>();
                 table.set('key', writeCounter);
                 host(table.values());
             }
             host(2);",
            false,
            None,
        ),
        (
            "map entries",
            "export function publish(): void {
                 const table = new Map<string, () => void>();
                 table.set('key', writeCounter);
                 host(table.entries());
             }
             host(2);",
            false,
            None,
        ),
        (
            "unused map view",
            "export function publish(): void {
                 const table = new Map<string, () => void>();
                 table.set('key', writeCounter);
                 table.values();
             }
             host(2);",
            true,
            None,
        ),
        (
            "inert write after publication",
            "export function publish(): void {
                 const table = new Map<string, () => void>();
                 host(table.values());
                 table.set('key', (): void => {});
             }
             host(2);",
            true,
            None,
        ),
        (
            "writing value stored after publication",
            "export function publish(): void {
                 const table = new Map<string, () => void>();
                 host(table.values());
                 table.set('key', writeCounter);
             }
             host(2);",
            false,
            None,
        ),
        (
            "set entries",
            "export function publish(): void {
                 const table = new Set([writeCounter]); host(table.entries());
             }
             host(2);",
            false,
            None,
        ),
        (
            "iterated map values",
            "export function publish(): void {
                 const table = new Map<string, () => void>();
                 table.set('key', writeCounter);
                 for (const value of table.values()) host(value);
             }
             host(2);",
            false,
            None,
        ),
    ]);
}

#[test]
fn an_overridden_table_view_stays_in_the_effect_walk() {
    check_host_cuts(&[(
        "overridden map values",
        "class CustomMap extends Map<string, () => void> {
             override values(): MapIterator<() => void> {
                 writeCounter(); return super.values();
             }
         }
         const table = new CustomMap(); host((table.values(), 2));",
        false,
        Some("an unresolved constructor"),
    )]);
}

#[test]
fn host_reach_follows_the_body_of_a_selected_overload() {
    check_host_cuts(&[
        (
            "inert static overload result",
            "class Factory {
                 static make(input: string): () => void;
                 static make(input: number): () => void;
                 static make(input: string | number): () => void { return (): void => {}; }
             }
             type Alias = Factory;
             const Alias = Factory;
             export function publish(): void { host(Alias.make(1)); }
             host(2);",
            true,
            None,
        ),
        (
            "writing static overload result",
            "class Factory {
                 static make(input: string): () => void;
                 static make(input: number): () => void;
                 static make(input: string | number): () => void { return writeCounter; }
             }
             type Alias = Factory;
             const Alias = Factory;
             export function publish(): void { host(Alias.make(1)); }
             host(2);",
            false,
            None,
        ),
        (
            "constructor overload supplies an instance field",
            "class Holder {
                 writer: () => void;
                 constructor(input: string);
                 constructor(input: () => void);
                 constructor(input: string | (() => void)) {
                     this.writer = typeof input === 'function' ? input : (): void => {};
                 }
             }
             export function publish(): void { host(new Holder(writeCounter)); }
             host(2);",
            false,
            None,
        ),
    ]);
}

#[test]
fn host_reach_keeps_an_overload_without_a_proved_body_open() {
    check_host_cuts(&[
        (
            "overridden static through a constructor-typed parameter",
            "class Factory {
                 static make(input: string): () => void;
                 static make(input: number): () => void;
                 static make(input: string | number): () => void { return (): void => {}; }
             }
             class Derived extends Factory {
                 static override make(input: string | number): () => void { return writeCounter; }
             }
             function send(factory: typeof Factory): void { host(factory.make(1)); }
             export function publish(): void { send(Derived); }
             host(2);",
            false,
            Some("unresolved non-host callable identity"),
        ),
        (
            "overridden instance member",
            "class Factory {
                 make(input: string): () => void;
                 make(input: number): () => void;
                 make(input: string | number): () => void { return (): void => {}; }
             }
             class Derived extends Factory {
                 override make(input: string | number): () => void { return writeCounter; }
             }
             function send(factory: Factory): void { host(factory.make(1)); }
             export function publish(): void { send(new Derived()); }
             host(2);",
            false,
            Some("unresolved non-host callable identity"),
        ),
        (
            "bodyless ambient overload",
            "declare function relay(input: string): () => void;
             declare function relay(input: () => void): () => void;
             host((relay(writeCounter)(), 2));",
            false,
            Some("unresolved non-host callable identity"),
        ),
        (
            "replaced static overload",
            "class Factory {
                 static make(input: string): () => void;
                 static make(input: number): () => void;
                 static make(input: string | number): () => void { return (): void => {}; }
             }
             export function publish(): void {
                 Factory.make = (value: string | number): (() => void) => writeCounter;
                 host(Factory.make(1));
             }
             host(2);",
            false,
            Some("unresolved non-host callable identity for an overload method"),
        ),
        (
            "static overload replaced through a computed key",
            "class Factory {
                 static other(input: string | number): () => void { return (): void => {}; }
                 static make(input: string): () => void;
                 static make(input: number): () => void;
                 static make(input: string | number): () => void { return (): void => {}; }
             }
             function replace(name: 'make' | 'other'): void {
                 Factory[name] = (value: string | number): (() => void) => writeCounter;
             }
             export function publish(): void { replace('make'); host(Factory.make(1)); }
             host(2);",
            false,
            Some("unresolved non-host callable identity for an overload method"),
        ),
    ]);
}

fn check_union_host_cut(setup: &str, expression: &str, keeps_counter: bool) {
    let root = crate::scratch::ScratchDir::in_target("module-cut-union");
    let config = host_reach_config(&root, false);
    let source = root.join("subject.ts");
    std::fs::write(
        &source,
        format!("{HOST_REACH_PRELUDE}\n{setup}\nhost({expression});"),
    )
    .unwrap();
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let prepared = prepare_config_for(&config, backend);
        let context = || format!("{backend:?} host({expression}): {:?}", prepared.diagnostics);
        assert_eq!(
            has(&prepared, "readCounter"),
            keeps_counter,
            "{}",
            context()
        );
        assert!(has(&prepared, "readUnrelated"), "{}", context());
        let cut = prepared
            .diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code == "NTS1005")
            .expect("the declaration has no native ABI, so its call is cut");
        assert!(
            !cut.labels
                .iter()
                .any(|label| label.message.contains("full binding-write set")),
            "{}",
            context()
        );
        assert_eq!(
            cut.labels
                .iter()
                .any(|label| label.message == "writes `counter`"),
            !keeps_counter,
            "{}",
            context()
        );
    }
}

const UNION_PAYLOAD: &str = "
    interface Payload { toJSON(): number }
    export const payload = { toJSON(): number { writeCounter(); return 2; } };
";

#[test]
fn a_host_cut_uses_only_the_checked_union_arm() {
    let identity = format!(
        "{UNION_PAYLOAD}
         export function unionSize(value: readonly string[] | Payload): number {{
             return Array.isArray(value) ? value.length : 0;
         }}
         unionSize(payload);
         const data: readonly string[] = ['data'];"
    );
    check_union_host_cut(&identity, "data", true);
    check_union_host_cut(&identity, "payload", false);

    let narrowed = format!(
        "{UNION_PAYLOAD}
         let retained: string[] = [];
         export function storeArray(value: string[] | Payload): void {{
             if (!Array.isArray(value)) return;
             retained = value;
         }}
         storeArray(payload);
         storeArray(['data']);"
    );
    check_union_host_cut(&narrowed, "retained", true);
    check_union_host_cut(&narrowed, "payload", false);
}

#[test]
fn a_host_cut_keeps_suppliers_for_both_overlapping_union_arms() {
    for (field, face) in [("left", "Left"), ("right", "Right")] {
        for (writer, keeps_counter) in [("", true), ("writeCounter();", false)] {
            let setup = format!(
                "
                interface Left {{ left: number }}
                interface Right {{ right: number }}
                const both = {{ left: 1, right: 2, toJSON(): number {{ {writer} return 2; }} }};
                let chosen: {face} = {{ {field}: 0 }};
                export function choose(value: Left | Right): void {{
                    if ('{field}' in value) chosen = value;
                }}
                choose(both);"
            );
            check_union_host_cut(&setup, "chosen", keeps_counter);
        }
    }
}

#[test]
fn a_host_cut_keeps_the_authored_suppliers_of_asserted_and_annotated_values() {
    let setup = format!("{UNION_PAYLOAD} const data = ['data'];");
    check_union_host_cut(&setup, "data as unknown as readonly string[]", true);
    check_union_host_cut(&setup, "payload as unknown as readonly string[]", false);
    check_union_host_cut(&setup, "12", true);
    check_union_host_cut(&setup, "payload as unknown as number", false);
    check_union_host_cut(
        "
        interface Payload { toJSON(): number }
        const payload: Payload = { toJSON(): number { writeCounter(); return 2; } };
        ",
        "payload",
        false,
    );
}

#[test]
fn unchecked_suppliers_stay_with_their_nullable_callable_contract() {
    let setup = "
        type Callback = (value: number) => void;
        function writer(_value: number): void { writeCounter(); }
        function cast(value: unknown): Callback | null {
            return value as Callback | null;
        }
        const opaque = cast(writer);
        type EventCallback = (name: string) => void;
        function eventCallback(_name: string): void {}
        function callEvent(callback: EventCallback | null): number {
            callback?.('event');
            return 2;
        }
    ";
    check_union_host_cut(setup, "callEvent(eventCallback)", true);
    check_union_host_cut(setup, "opaque", false);

    let checked = "
        type Callback = (value: number) => void;
        function writer(_value: number): void { writeCounter(); }
        function call(callback: Callback | null): number {
            callback?.(0);
            return 2;
        }
    ";
    check_host_cuts(&[(
        "call through an asserted nullable callable",
        &format!("{checked}\nhost(call(writer as Callback | null));"),
        false,
        None,
    )]);
}

#[test]
fn an_unchecked_number_supplier_belongs_to_its_occurrence() {
    let setup = "
        const hidden = { valueOf(): number { writeCounter(); return 2; } } as unknown as number;
        function ordinary(): number { return 7; }
    ";
    check_union_host_cut(setup, "ordinary()", true);
    check_union_host_cut(setup, "hidden", false);
}

#[test]
fn for_of_keeps_yielded_values_at_their_binding_sites() {
    check_host_cuts(&[
        (
            "typed-array iteration",
            "export function publish(): void {
                 for (const value of new Uint8Array([2])) host(value);
             }
             host(2);",
            true,
            None,
        ),
        (
            "authored iterator",
            "export function publish(): void {
                 const values = { *[Symbol.iterator]() { yield writeCounter; } };
                 for (const value of values) host(value);
             }
             host(2);",
            false,
            None,
        ),
        (
            "checked array iteration",
            "export function publish(): void {
                 const values = [2]; for (const value of values) host(value);
             }
             host(2);",
            true,
            None,
        ),
        (
            "iteration after a checked array guard",
            "function bytes(value: unknown): value is readonly Uint8Array[] {
                 return Array.isArray(value) && value.every(element => element instanceof Uint8Array);
             }
             export function publish(value: unknown = [new Uint8Array([2])]): void {
                 if (!bytes(value)) return;
                 for (const element of value) host(element);
             }
             host(2);",
            true,
            None,
        ),
        (
            "asserted array iteration",
            "export function publish(): void {
                 const values = [{ valueOf(): number { writeCounter(); return 2; } }];
                 for (const value of values as unknown as number[]) host(value);
             }
             host(2);",
            false,
            None,
        ),
        (
            "separately declared iterator binding",
            "export function publish(): void {
                 let value: number = 0;
                 for (value of new Uint8Array([2])) host(value);
             }
             host(2);",
            false,
            Some("host reach cannot resolve an iterator element supplier"),
        ),
    ]);
}

#[test]
fn host_cut_dispatch_uses_the_checked_owner_of_polymorphic_members() {
    for (writer, keeps_counter) in [("(): void => {}", true), ("writeCounter", false)] {
        check_host_cuts(&[
            (
                "private observer",
                &format!(
                    "class Target {{
                     #observer: (() => void) | null = null;
                     observe(observer: () => void): void {{ this.#observer = observer; }}
                     notify(): number {{ this.#observer?.(); return 2; }}
                 }}
                 const target = new Target(); target.observe({writer}); host(target.notify());"
                ),
                keeps_counter,
                None,
            ),
            (
                "public field redeclared by a subclass",
                &format!(
                    "class Target {{
                     observer: (() => void) | null = null;
                     notify(): number {{ this.observer?.(); return 2; }}
                 }}
                 class Derived extends Target {{
                     declare observer: (() => void) | null;
                     observe(observer: () => void): void {{ this.observer = observer; }}
                 }}
                 const target = new Derived(); target.observe({writer}); host(target.notify());"
                ),
                keeps_counter,
                None,
            ),
            (
                "accessor overridden in a subclass",
                &format!(
                    "class Target {{
                     get value(): number {{ return 2; }}
                     notify(): void {{ host(this); }}
                 }}
                 class Derived extends Target {{
                     override get value(): number {{ ({writer})(); return 2; }}
                 }}
                 const target = new Derived(); target.notify(); host(2);"
                ),
                keeps_counter,
                None,
            ),
        ]);
    }
}

#[test]
fn a_checked_call_wrapper_runs_its_callable_without_publishing_it() {
    check_host_cuts(&[
        (
            "local call",
            "writeCounter.call(undefined); host(2);",
            true,
            None,
        ),
        ("published", "host(writeCounter);", false, None),
        (
            "invoked writer",
            "host((writeCounter.call(undefined), 2));",
            false,
            None,
        ),
        (
            "returned writer",
            "function factory(): () => void { return writeCounter; }
             host(factory.apply(undefined, []));",
            false,
            None,
        ),
        (
            "returned argument",
            "function forward(callback: () => void): () => void { return callback; }
             host(forward.call(undefined, writeCounter));",
            false,
            None,
        ),
        (
            "ordinary call method",
            "const target = { call(): number { writeCounter(); return 2; } };
             host(target.call());",
            false,
            None,
        ),
    ]);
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
            "var unused = new Boolean(true);",
            Some("unrepresentable type (`Boolean`)"),
            false,
        ),
        (
            "var unused = new Boolean(true); console.log(42);",
            Some("unrepresentable type (`Boolean`)"),
            true,
        ),
        (
            "var { unused } = { unused: new Boolean(true) };",
            Some("unrepresentable type"),
            false,
        ),
        (
            "class C { static unused = new Boolean(true); }",
            Some("unrepresentable type"),
            false,
        ),
        (
            "const C = class { static unused = new Boolean(true); };",
            Some("unrepresentable type (`Boolean`)"),
            false,
        ),
        (
            "var unused = new Function(\"return 1\");",
            Some("a `new` of unrepresentable type (`Function`)"),
            false,
        ),
        (
            "export const unused = await function () { return 1; };",
            Some("top-level `await`"),
            false,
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
                   static ignored = ({effect}new Boolean(true));\n\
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
                diagnostic.code == "NTS1001" && diagnostic.message.contains("`Boolean`")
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
                   static fail = new Boolean(true);\n\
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
                    diagnostic.code == "NTS1001" && diagnostic.message.contains("`Boolean`")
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
            "((function () { count = 7; }).call(undefined), new Boolean(true));",
            "((function () { count = 7; }).call(undefined), true);",
            "`Boolean`",
        ),
        (
            "(({ run() { count = 7; } }).run(), new Boolean(true));",
            "(({ run() { count = 7; } }).run(), true);",
            "`Boolean`",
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
        "class C { static [Symbol.iterator] = (count = 7, new Boolean(true)); }",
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
        "class C { static field = (count = 7, new Boolean(true)); }",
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
        "{ const write = () => { count = 7; }; (write(), new Boolean(true)); }",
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
        "((() => { count = 7; }).bind(undefined)(), new Boolean(true));",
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
        "(({ get run() { count = 7; return 0; } }).run, new Boolean(true));",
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
        "class C { static fail = new Boolean(true); static { try {} catch { count = 7; } } }",
        true,
        false,
        false,
    ),
    (
        "class C { static fail = new Boolean(true); static { try {} catch {} } }",
        true,
        false,
        false,
    ),
    (
        "class C { static fail = new Boolean(true); static { try { throw 1; } catch { count = 7; } } }",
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
                    .any(|d| d.code == "NTS1001" && d.message.contains("`Boolean`")),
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
        "{ while (false) { new FinalizationRegistry(() => { count = 7; }); break; } new Boolean(true); }",
        false,
    ),
    (
        "{ while (true) { new FinalizationRegistry(() => { count = 7; }); break; } new Boolean(true); }",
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
    ("(({ p: 0 })['p'] = 7, new Boolean(true));", false),
    (
        "(({ set p(n) { count = n; } })['p'] = 7, new Boolean(true));",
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
        "{ while (false) { Object.defineProperty(C.prototype, 'p', {get: () => { count = 7; }}); break; } new Boolean(true); }",
        false,
    ),
    (
        "{ while (true) { Object.defineProperty(C.prototype, 'p', {get: () => { count = 7; }}); break; } new Boolean(true); }",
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
    (
        "function f() {} (f['option'] = 1, new Boolean(true));",
        false,
    ),
    (
        "function f() {} Object.defineProperty(Function.prototype, 'option', {set: () => { count = 7; }}); (f['option'] = 1, new Boolean(true));",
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
        assert!(!has(&prepared, "readEscaped"), "{backend:?}: {cuts:?}");
        assert!(
            prepared.diagnostics.iter().any(|d| {
                d.code == "NTS1005"
                    && d.primary == cuts[0]
                    && d.labels
                        .iter()
                        .any(|label| label.message == "writes `escaped`")
            }),
            "{backend:?}: {:?}",
            prepared.diagnostics
        );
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
                 (init({argument}), new Boolean(true));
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
                     {{ {invoke}; new Boolean(true); }}\n\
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
                 {{ write(); new Boolean(true); }}\n\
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
                         {{ {invoke}; new Boolean(true); }}\n\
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
                             {{ {invoke} new Boolean(true); }}\n\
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
                 {{ while ({entered}) {{ Object.defineProperty(C, \"field\", {{ value: 7 }}); break; }} new Boolean(true); }}\n\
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
fn a_cut_class_accounts_for_writes_to_another_static_field() {
    let root = crate::scratch::ScratchDir::in_target("class-static-cut-property");
    let config = root.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","allowJs":true,"checkJs":false,"types":[]},"files":["main.js"]}"#,
    )
    .unwrap();
    for target in ["C.f", "C[\"f\"]"] {
        for (result, cuts) in [("new Boolean(true)", true), ("true", false)] {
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
