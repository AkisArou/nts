//! Scope metadata identifies checked bindings, not a builtin implementation.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use nts_frontend_ts::Frontend;
use nts_semantic_schema::{
    PropertyKey, SCHEMA_VERSION, SemanticSnapshot, SymbolFlags, SymbolRecord,
};
use std::num::NonZeroU16;

struct Project(crate::scratch::ScratchDir);
impl Project {
    fn new(name: &str, main: &str) -> Self {
        let root =
            crate::scratch::ScratchDir::path_in_target(&format!("nts-global-bindings-{name}"));
        std::fs::create_dir_all(&root).unwrap();
        let project = Self(root.map(|p| p.canonicalize_utf8().unwrap()));
        project.write("main.ts", main);
        project.write("tsconfig.json", r#"{"compilerOptions":{"strict":true,"target":"es2022","module":"commonjs","types":[],"noEmit":true},"include":["*.ts"]}"#);
        project
    }
    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).unwrap();
    }
    fn capture(&self) -> SemanticSnapshot {
        let snapshot = Frontend::new(&self.0)
            .with_checkers(NonZeroU16::MIN)
            .snapshot(&self.0.join("tsconfig.json"))
            .unwrap();
        assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
        snapshot
    }
}
fn symbols<'s>(snapshot: &'s SemanticSnapshot, name: &str) -> Vec<&'s SymbolRecord> {
    snapshot
        .symbols
        .iter()
        .filter(|symbol| symbol.name == PropertyKey::Name(name.into()))
        .collect()
}
fn only<'s>(snapshot: &'s SemanticSnapshot, name: &str) -> &'s SymbolRecord {
    let values = symbols(snapshot, name);
    assert_eq!(values.len(), 1, "{name}");
    values[0]
}
fn scope(symbol: &SymbolRecord) -> (bool, bool) {
    (
        symbol.flags.contains(SymbolFlags::GLOBAL_VALUE),
        symbol.flags.contains(SymbolFlags::GLOBAL_TYPE),
    )
}

#[test]
fn global_value_and_type_meanings_survive_the_snapshot_codec() {
    let project = Project::new(
        "meanings",
        "declare const valueOnly: number;\ninterface TypeOnly { value: number; }\ndeclare class Both { value: number; }\nfunction ordinary(valueOnly: number): number { return valueOnly; }\n",
    );
    let snapshot = project.capture();
    assert_eq!(scope(only(&snapshot, "TypeOnly")), (false, true));
    assert_eq!(scope(only(&snapshot, "Both")), (true, true));
    let values = symbols(&snapshot, "valueOnly");
    assert_eq!(values.len(), 2);
    assert_eq!(
        values
            .iter()
            .filter(|symbol| scope(symbol) == (true, false))
            .count(),
        1
    );
    assert_eq!(scope(only(&snapshot, "ordinary")), (true, false));
    assert!(only(&snapshot, "ordinary").library.is_none());
    assert!(
        !only(&snapshot, "ordinary").declarations.is_empty(),
        "global scope never erases its source body"
    );
    assert_eq!(snapshot.schema_version, SCHEMA_VERSION);
    let bytes = postcard::to_stdvec(&snapshot).unwrap();
    let decoded: SemanticSnapshot = postcard::from_bytes(&bytes).unwrap();
    decoded.validate().unwrap();
    assert_eq!(snapshot.digest().unwrap(), decoded.digest().unwrap());
}

#[test]
fn module_locals_named_like_library_roots_remain_local() {
    let project = Project::new(
        "shadow",
        "export class Array { constructor(readonly value: number) {} }\nexport interface Date { value: number; }\nexport const JSON = { parse(value: number): number { return value; } };\nexport function probe(): number { return new Array(JSON.parse(7)).value; }\n",
    );
    let snapshot = project.capture();
    for name in ["Array", "Date", "JSON"] {
        let declared: Vec<_> = symbols(&snapshot, name)
            .into_iter()
            .filter(|symbol| !symbol.declarations.is_empty())
            .collect();
        assert_eq!(declared.len(), 1, "{name}");
        assert_eq!(scope(declared[0]), (false, false), "{name}");
    }
}

#[test]
fn aliases_carry_their_scope_and_denote_the_actual_supplier() {
    let project = Project::new(
        "aliases",
        "import GlobalMath = require('./global');\nimport Math = require('./supplied');\nexport const result = GlobalMath.abs(-1) + Math.abs(-1);\n",
    );
    project.write("global.ts", "export = Math;\n");
    project.write(
        "supplied.ts",
        "const supplied = { abs(value: number): number { return value; } }; export = supplied;\n",
    );
    let snapshot = project.capture();
    let global = only(&snapshot, "GlobalMath");
    assert_eq!(scope(global), (false, false));
    let target = &snapshot.symbols[global.aliased.expect("actual supplier").0 as usize];
    assert!(scope(target).0);
    assert_eq!(target.library, Some(nts_semantic_schema::Library::Es));
    let local = symbols(&snapshot, "Math")
        .into_iter()
        .find(|symbol| symbol.aliased.is_some())
        .expect("the local alias, independently of the ambient supplier's same name");
    assert_eq!(scope(local), (false, false));
    assert_eq!(
        scope(&snapshot.symbols[local.aliased.unwrap().0 as usize]),
        (false, false)
    );
}

#[test]
fn merged_ambient_declarations_keep_every_site_and_only_their_real_meaning() {
    let project = Project::new(
        "merged",
        "interface Shared { second: string; }\nfunction read(value: Shared): number { return value.first + value.second.length; }\n",
    );
    project.write("ambient.d.ts", "interface Shared { first: number; }\n");
    let snapshot = project.capture();
    let merged = only(&snapshot, "Shared");
    assert_eq!(scope(merged), (false, true));
    assert_eq!(merged.declarations.len(), 2);
    assert_eq!(merged.declaration_sites.len(), 2);
    assert!(
        merged.library.is_none(),
        "merged scope facts do not invent an ambient-only implementation"
    );
}

#[test]
fn commonjs_namespace_imports_keep_their_lexical_binding() {
    use nts_semantic_schema::AmbientAccess;

    let project = Project::new(
        "commonjs-ambient-import",
        r#"
import * as supplier from "./supplier.js";
import { value as NaN } from "./supplier.js";
type Supplier = typeof supplier;
namespace Subject {
    declare const supplier: Supplier;
    declare const NaN: number;
    export function read(): number { return supplier.value; }
    export function builtin(): boolean { return Number.isNaN(NaN); }
}
export function control(): number { return supplier.value + NaN; }
export function readSource(): number { return Subject.read(); }
export function readGlobal(): boolean { return Subject.builtin(); }
"#,
    );
    project.write("package.json", r#"{"type":"commonjs"}"#);
    project.write("supplier.ts", "export const value = 71;");
    project.write("tsconfig.json", r#"{"compilerOptions":{"strict":true,"target":"esnext","module":"nodenext","moduleResolution":"nodenext","types":[],"noEmit":true},"include":["*.ts"]}"#);

    let snapshot = project.capture();
    assert_eq!(snapshot.ambient_values.len(), 2);
    for (node, value) in &snapshot.ambient_values {
        let AmbientAccess::Read(supplier) = value.access else {
            panic!("expected an emitting supplier: {value:?}");
        };
        assert_eq!(snapshot.nodes[node.0 as usize].symbol, Some(supplier));
        let supplier = &snapshot.symbols[supplier.0 as usize];
        match supplier.name {
            PropertyKey::Name(ref name) if name == "supplier" => {
                let module = supplier
                    .aliased
                    .expect("the emitted import is a module alias");
                assert!(
                    snapshot.symbols[module.0 as usize]
                        .flags
                        .contains(SymbolFlags::MODULE)
                );
            }
            PropertyKey::Name(ref name) if name == "NaN" => {
                assert!(scope(supplier).0);
                assert!(supplier.aliased.is_none());
            }
            ref name => panic!("unexpected supplier {name:?}"),
        }
    }
}

const WHOLE: &str = "export function whole(n: number): boolean { return Number.isInteger(n); }\n";

/// `Number.isInteger` reaches `NumberConstructor`, whose checked constructor
/// value is the library's `Number`. Paired across libraries, that relation is
/// what the schema rejects, and its error names both globals, their libraries
/// and the files declaring them, so a failed corpus capture says where.
#[test]
fn a_constructor_value_across_libraries_is_rejected_by_name() {
    let project = Project::new("constructor-value-crossed", WHOLE);
    let snapshot = project.capture();
    let owner = only(&snapshot, "NumberConstructor");
    let value = owner
        .constructor_value
        .expect("the library's own constructor relation is recorded");
    assert_eq!(
        snapshot.symbols[value.0 as usize].name,
        PropertyKey::Name("Number".into())
    );
    let mut crossed = snapshot.clone();
    let owner = crossed
        .symbols
        .iter_mut()
        .find(|symbol| symbol.name.is_name("NumberConstructor"))
        .unwrap();
    owner.library = Some(nts_semantic_schema::Library::Node);
    let error = crossed.validate().unwrap_err().to_string();
    assert!(
        error.contains("`NumberConstructor` (a global type, library @types/node, declared in "),
        "{error}"
    );
    assert!(
        error.contains("`Number` (a global type and value, library es, declared in "),
        "{error}"
    );
}

/// An instance-interface augmentation owns type declarations but emits no
/// constructor value. The runtime constructor remains the library's.
#[test]
fn a_constructor_value_is_recorded_only_within_one_library() {
    let project = Project::new(
        "constructor-value-augmented",
        &format!("declare global {{ interface Number {{ readonly tag?: undefined; }} }}\n{WHOLE}"),
    );
    let snapshot = project.capture();
    let owner = only(&snapshot, "NumberConstructor");
    assert_eq!(owner.library, Some(nts_semantic_schema::Library::Es));
    let value = owner
        .constructor_value
        .expect("the value remains the library's constructor");
    assert_eq!(
        snapshot.symbols[value.0 as usize].value_library(),
        Some(&nts_semantic_schema::Library::Es)
    );
    assert_eq!(
        only(&snapshot, "Number").library,
        None,
        "the augmentation is a declaration of the program's"
    );
}

#[test]
fn an_exported_ambient_value_retains_its_module_supplier() {
    let project = Project::new(
        "ambient-export",
        "import { Math } from './provided';\nexport function floor(n: number): number { return Math.floor(n); }\n",
    );
    project.write(
        "provided.ts",
        "export declare const Math: typeof globalThis.Math;\n",
    );
    let snapshot = project.capture();
    let alias = symbols(&snapshot, "Math")
        .into_iter()
        .find(|symbol| symbol.aliased.is_some())
        .unwrap();
    let supplier = &snapshot.symbols[alias.aliased.unwrap().0 as usize];
    assert!(supplier.owner.is_some());
    assert!(
        supplier.value_provenance.is_none(),
        "an ambient module export does not become a free global"
    );
}

#[test]
fn namespace_ambient_reads_record_their_lexical_suppliers() {
    let project = Project::new(
        "namespace-ambient",
        r"const Math = { floor: (n: number): number => n + 100 };
const NaN = 5;
namespace Inner {
    declare const Math: { floor: (n: number) => number };
    declare const NaN: number;
    export function floor(n: number): number { return Math.floor(n); }
    export function constant(): number { return NaN; }
}
export function control(n: number): number { return Math.floor(n) + NaN; }
export function shadowed(n: number): number { return Inner.floor(n) + Inner.constant(); }",
    );
    let snapshot = project.capture();
    assert_eq!(snapshot.ambient_values.len(), 2);
    for value in snapshot.ambient_values.values() {
        let nts_semantic_schema::AmbientAccess::Read(supplier) = value.access else {
            panic!("expected a checked read, got {value:?}");
        };
        let ambient = &snapshot.symbols[value.declaration.0 as usize];
        let supplier = &snapshot.symbols[supplier.0 as usize];
        assert_eq!(supplier.name, ambient.name);
        assert!(supplier.builtin.is_none());
        assert_ne!(supplier.declarations, ambient.declarations);
    }
    for name in ["Math", "NaN"] {
        let local: Vec<_> = symbols(&snapshot, name)
            .into_iter()
            .filter(|symbol| !symbol.declarations.is_empty())
            .collect();
        assert_eq!(local.len(), 2, "the source binding and its erased namesake");
        for binding in local {
            assert_eq!(scope(binding), (false, false));
            assert!(binding.value_provenance.is_none());
            assert!(
                binding.builtin.is_none(),
                "{name} has no proved global supplier"
            );
        }
    }
}

#[test]
fn a_namespace_exported_variable_does_not_supply_the_erased_bare_read() {
    let source = r"const value = 29;
namespace Outer {
    export const value = 31;
    export namespace Inner {
        declare const value: number;
        export function read(): number { return value; }
    }
}
export function probe(): number { return Outer.Inner.read(); }";
    let project = Project::new("namespace-exported-property", source);
    let snapshot = project.capture();
    assert_eq!(snapshot.ambient_values.len(), 1);
    let value = snapshot.ambient_values.values().next().unwrap();
    let nts_semantic_schema::AmbientAccess::Read(supplier) = value.access else {
        panic!("expected the enclosing value, got {value:?}");
    };
    let [declaration] = snapshot.symbols[supplier.0 as usize]
        .declarations
        .as_slice()
    else {
        panic!("expected one supplier declaration");
    };
    let span = snapshot.nodes[declaration.0 as usize].origin.location.span;
    assert_eq!(
        &source[span.start as usize..span.end as usize],
        "value = 29"
    );
}

#[test]
fn emitting_script_bindings_are_not_library_constants_or_namespaces() {
    let project = Project::new(
        "script-values",
        "var NaN: number = 7;\nvar Math = { floor(n: number): number { return n + 1; } } as Math;\nfunction floor(n: number): number { return Math.floor(n) + NaN; }\n",
    );
    let snapshot = project.capture();
    for name in ["NaN", "Math"] {
        let symbol = only(&snapshot, name);
        assert!(scope(symbol).0);
        assert!(symbol.value_library().is_none());
        assert!(
            symbol
                .value_provenance
                .as_ref()
                .unwrap()
                .declarations
                .iter()
                .any(|declaration| declaration.emits && declaration.library.is_none())
        );
        assert!(
            symbol.builtin.is_none(),
            "{name} creates a source runtime binding"
        );
    }
}
