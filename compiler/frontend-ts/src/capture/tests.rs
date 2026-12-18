//! The native builder owns exactly the requested program's source graph.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::num::NonZeroU16;

use camino::{Utf8Path, Utf8PathBuf};
use nts_frontend_tsrs::{self as native, ProjectSpec, SessionOptions};

use super::*;

fn root() -> &'static Utf8Path {
    Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
}

fn capture_project(config: Utf8PathBuf, count: u16) -> SemanticSnapshot {
    capture_project_and_diagnostics(config, count, 1).0
}

fn capture_project_and_diagnostics(
    config: Utf8PathBuf,
    count: u16,
    roots: usize,
) -> (SemanticSnapshot, Vec<native::Diagnostic>) {
    let mut options = SessionOptions::new(root());
    options.checker_count = NonZeroU16::new(count);
    native::run(options, move |session| {
        let checked = session
            .open(ProjectSpec::new(config))
            .expect("requested config");
        assert_eq!(
            checked.projects().len(),
            1,
            "referenced programs are not merged"
        );
        let paths: Vec<_> = checked
            .projects()
            .next()
            .unwrap()
            .files()
            .filter(|file| !file.is_default_library() && !file.is_external_library())
            .map(|file| file.path().to_owned())
            .collect();
        let checked = checked.start_diagnostics(native::DiagnosticScope::Files(&paths));
        let project = checked.projects().next().unwrap();
        assert_eq!(project.root_paths().len(), roots);
        let files = project
            .files()
            .filter(|file| !file.is_default_library() && !file.is_external_library());
        let project_root = project
            .config_path()
            .parent()
            .unwrap()
            .canonicalize_utf8()
            .unwrap();
        let mut snapshot = Capture::syntax(&project_root, files, project.semantics())
            .unwrap()
            .finish()
            .unwrap();
        let finished = checked.finish();
        append_diagnostics(
            &mut snapshot,
            &project_root,
            finished.projects().next().unwrap(),
            finished.diagnostics(),
        )
        .unwrap();
        (snapshot, finished.diagnostics())
    })
}

fn tuple_metadata_snapshot(count: u16) -> SemanticSnapshot {
    let mut options = SessionOptions::new(root());
    options.checker_count = NonZeroU16::new(count);
    native::run(options, |session| {
        let mut spec = ProjectSpec::new(root().join("tuple-metadata.json"));
        spec.overlays.insert(root().join("tuple-metadata.json"),
            r#"{"compilerOptions":{"strict":true,"target":"ESNext"},"files":["tuple-metadata.ts"]}"#.into());
        spec.overlays.insert(
            root().join("tuple-metadata.ts"),
            "export type Fixed = [string, number[]];\n\
             export type Optional = readonly [number, string?];\n\
             export type Rest = [string, ...number[]];\n\
             export type Variadic<T extends unknown[]> = [number, ...T, boolean];\n\
             export type Bound = Variadic<[string, number]>;\n\
             export type RestSuffix = [...number[], string];\n\
             export type OptionalRest = [number?, ...string[]];\n\
             export type OnlyVariadic<T extends unknown[]> = [...T];\n\
             export type Mapped = Readonly<[number, string?]>;\n\
             export type Empty = readonly [];\n"
                .into(),
        );
        let checked = session.open(spec).unwrap();
        let paths: Vec<_> = checked
            .projects()
            .flat_map(native::Project::files)
            .filter(|file| !file.is_default_library() && !file.is_external_library())
            .map(|file| file.path().to_owned())
            .collect();
        let checked = checked.start_diagnostics(native::DiagnosticScope::Files(&paths));
        let project = checked.projects().next().unwrap();
        let snapshot = Capture::syntax(
            root(),
            project
                .files()
                .filter(|file| paths.contains(&file.path().to_owned())),
            project.semantics(),
        )
        .unwrap()
        .finish()
        .unwrap();
        assert_eq!(checked.finish().diagnostics(), []);
        snapshot
    })
}

#[test]
fn tuple_shapes_keep_the_native_flags_prefix_and_readonly_view() {
    use nts_semantic_schema::{TupleElementKind::*, TupleType, TypeKind};
    let mut previous_digest = None;
    for count in [1, 4] {
        let snapshot = tuple_metadata_snapshot(count);
        snapshot.validate().unwrap();
        let digest = snapshot.digest().unwrap();
        if let Some(previous) = previous_digest.replace(digest) {
            assert_eq!(
                digest, previous,
                "tuple capture must not depend on checker count"
            );
        }
        assert!(!snapshot.diagnostics.iter().any(|d| d.code == "NTS0003"));
        let tuples: Vec<&TupleType> = snapshot
            .types
            .iter()
            .filter_map(|record| {
                if let TypeKind::Tuple(tuple) = &record.kind {
                    Some(tuple)
                } else {
                    None
                }
            })
            .collect();
        for (flags, fixed_length, readonly) in [
            (vec![Required, Required], 2, false),
            (vec![Required, Optional], 2, true),
            (vec![Required, Rest], 1, false),
            (vec![Required, Variadic, Required], 1, false),
            (vec![Required; 4], 4, false),
            (vec![Rest, Required], 0, false),
            (vec![Optional, Rest], 1, false),
            (vec![Variadic], 0, false),
            (vec![], 0, true),
        ] {
            assert!(
                tuples.iter().any(|tuple| tuple.element_flags == flags
                    && tuple.fixed_length == fixed_length
                    && tuple.readonly == readonly),
                "missing {flags:?}/{fixed_length}/{readonly}: {tuples:?}"
            );
        }
        let fixed = tuples
            .iter()
            .find(|tuple| tuple.element_flags == [Required, Required])
            .unwrap();
        let rest = tuples
            .iter()
            .find(|tuple| tuple.element_flags == [Required, Rest])
            .unwrap();
        assert!(
            matches!(
                snapshot.types[fixed.elements[1].0 as usize].kind,
                TypeKind::Array(_)
            ),
            "[string, number[]] keeps the array in its second position"
        );
        assert_eq!(
            snapshot.types[rest.elements[1].0 as usize].kind,
            TypeKind::Number,
            "[string, ...number[]] records the spread's element type"
        );
        let bytes = postcard::to_allocvec(&snapshot).unwrap();
        let loaded: SemanticSnapshot = postcard::from_bytes(&bytes).unwrap();
        loaded.validate().unwrap();
        assert_eq!(loaded.types, snapshot.types);
        assert_eq!(loaded.digest().unwrap(), snapshot.digest().unwrap());
    }
}

#[test]
fn phase_import_queries_preserve_the_call_and_pristine_diagnostics() {
    let config = root().join("tests/workspace/phase-import-capture/tsconfig.json");
    for count in [1, 4] {
        let (snapshot, diagnostics) = capture_project_and_diagnostics(config.clone(), count, 1);
        let mut options = SessionOptions::new(root());
        options.checker_count = NonZeroU16::new(count);
        let pristine = native::run(options, |session| {
            let checked = session.open(ProjectSpec::new(config.clone())).unwrap();
            let paths: Vec<_> = checked
                .projects()
                .flat_map(native::Project::files)
                .filter(|file| !file.is_default_library() && !file.is_external_library())
                .map(|file| file.path().to_owned())
                .collect();
            checked
                .start_diagnostics(native::DiagnosticScope::Files(&paths))
                .finish()
                .diagnostics()
        });
        assert_eq!(diagnostics, pristine);
        let mut forms = Vec::new();
        for (index, node) in snapshot.nodes.iter().enumerate() {
            if node.kind
                != nts_semantic_schema::NodeKind::Syntax(nts_semantic_schema::syntax::META_PROPERTY)
            {
                continue;
            }
            let (nts_semantic_schema::NodeData::Flags { small }
            | nts_semantic_schema::NodeData::Children { small, .. }) = node.data
            else {
                panic!("typed meta-property payload");
            };
            forms.push(small);
            let id = NodeId(u32::try_from(index).unwrap());
            if small >= 2 {
                assert!(node.symbol.is_none());
                assert!(!snapshot.node_types.contains_key(&id));
                let call = node.parent.unwrap();
                assert!(
                    snapshot.node_types.contains_key(&call),
                    "phase call result is still captured"
                );
            } else {
                assert!(
                    snapshot.node_types.contains_key(&id),
                    "ordinary import.meta/new.target control"
                );
            }
        }
        assert_eq!(forms, [2, 3, 0, 1]);
    }
}

#[test]
fn the_raw_checker_audit_matches_capture_with_includes_and_a_real_error() {
    for (config_name, error_count) in [("tsconfig.json", 1), ("control.json", 0)] {
        let config = root()
            .join("tests/workspace/diagnostic-audit-inputs")
            .join(config_name);
        for count in [1, 4] {
            let (snapshot, captured) = capture_project_and_diagnostics(config.clone(), count, 3);
            assert!(
                !snapshot.semantics.no_implicit_any,
                "audit input remains non-strict"
            );
            assert!(
                snapshot
                    .semantics
                    .disabled_strict_sources
                    .iter()
                    .any(|source| source.name == "noImplicitAny"
                        && source.configuration.ends_with(config_name)),
                "strict provenance is observable without changing native diagnostics"
            );
            let mut options = SessionOptions::new(root());
            options.checker_count = NonZeroU16::new(count);
            let pristine = native::run(options, |session| {
                let checked = session.open(ProjectSpec::new(config.clone())).unwrap();
                let paths: Vec<_> = checked
                    .projects()
                    .flat_map(native::Project::files)
                    .filter(|file| !file.is_default_library())
                    .map(|file| file.path().to_owned())
                    .collect();
                checked
                    .start_diagnostics(native::DiagnosticScope::Files(&paths))
                    .finish()
                    .diagnostics()
            });
            assert_eq!(captured, pristine, "full owned diagnostic vector");
            assert_eq!(
                pristine
                    .iter()
                    .filter(|diagnostic| diagnostic.code == 2322)
                    .count(),
                error_count
            );
        }
    }
}

#[test]
fn the_workspace_snapshot_retains_referenced_sources_in_the_requested_program() {
    let config = root().join("tests/workspace/apps/node/tsconfig.json");
    let snapshot = capture_project(config, 1);
    let mut paths: Vec<_> = snapshot
        .sources
        .iter()
        .map(|source| source.display_path.strip_prefix(root()).unwrap().as_str())
        .collect();
    paths.sort_unstable();
    assert_eq!(
        paths,
        [
            "tests/workspace/apps/node/src/main.ts",
            "tests/workspace/packages/crypto-core/src/index.ts",
            "tests/workspace/packages/storage/src/index.ts",
        ]
    );
    assert_eq!(snapshot.modules.len(), 3);
    let application = snapshot
        .modules
        .iter()
        .find(|module| {
            snapshot.sources[module.file.0 as usize]
                .display_path
                .ends_with("apps/node/src/main.ts")
        })
        .unwrap();
    let mut imported: Vec<_> = application
        .imports
        .iter()
        .map(|id| {
            let target = &snapshot.modules[id.0 as usize];
            snapshot.sources[target.file.0 as usize]
                .display_path
                .strip_prefix(root())
                .unwrap()
                .as_str()
        })
        .collect();
    imported.sort_unstable();
    assert_eq!(
        imported,
        [
            "tests/workspace/packages/crypto-core/src/index.ts",
            "tests/workspace/packages/storage/src/index.ts",
        ],
        "module edges follow the checker's resolved specifier symbols"
    );
    snapshot
        .validate()
        .expect("all captured declaration and arena IDs belong to this program");
}

#[test]
fn written_member_names_keep_program_underscores_without_checker_escapes() {
    use nts_semantic_schema::TypeKind;

    let config =
        root().join("tests/programs/a-field-whose-name-starts-with-two-underscores/tsconfig.json");
    let one = capture_project(config.clone(), 1);
    let four = capture_project(config, 4);
    assert_eq!(one.digest().unwrap(), four.digest().unwrap());
    let names: std::collections::BTreeSet<_> = one
        .types
        .iter()
        .flat_map(|record| match &record.kind {
            TypeKind::Object { properties } => properties
                .iter()
                .filter_map(|property| property.name.public_name())
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    for name in [
        "__snapshot",
        "_snapshot",
        "snapshot",
        "__reactInternalSnapshotBeforeUpdate",
        "___three",
        "__bump",
        "__tag",
    ] {
        assert!(
            names.contains(name),
            "the snapshot must keep written member {name}"
        );
    }
    assert!(
        !names.contains("___snapshot"),
        "the checker's escape must not leak into layouts"
    );
    assert!(!names.contains("____three"));
    let parameters: Vec<_> = one
        .signatures
        .iter()
        .flat_map(|signature| &signature.parameters)
        .collect();
    assert!(
        parameters
            .iter()
            .any(|parameter| parameter.name == "__given")
    );
    assert!(
        !parameters
            .iter()
            .any(|parameter| parameter.name == "___given")
    );
}

#[test]
fn checked_table_views_require_the_standard_declaration() {
    let dir = crate::scratch::ScratchDir::in_target("capture-table-view");
    let config = dir.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"strict":true,"target":"ESNext"},"files":["subject.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("subject.ts"),
        "
        class CustomMap extends Map<string, number> {
            override keys(): MapIterator<string> { return super.keys(); }
        }
        export function ordinary(table: Map<string, number>) { return table.keys(); }
        export function overridden(custom: CustomMap) { return custom.keys(); }
        ",
    )
    .unwrap();
    let snapshot = capture_project(config, 1);
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let view = |receiver| {
        snapshot.call_targets.keys().copied().find_map(|call| {
            let member = nts_semantic_schema::walk::child(&snapshot, call, "expression")?;
            let object = nts_semantic_schema::walk::child(&snapshot, member, "expression")?;
            (nts_semantic_schema::walk::text_of(&snapshot, object) == Some(receiver))
                .then(|| nts_semantic_schema::value_transfers::checked_table_view(&snapshot, call))
        })
    };
    assert_eq!(
        view("table"),
        Some(Some(nts_semantic_schema::value_transfers::TableView::Keys))
    );
    assert_eq!(view("custom"), Some(None));
}

#[test]
fn checked_union_transfers_have_stable_snapshots_across_captures() {
    let dir = crate::scratch::ScratchDir::in_target("capture-union-transfers");
    let config = dir.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"strict":true,"target":"ESNext"},"files":["subject.ts"]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("subject.ts"),
        "
        interface First { first: number }
        interface Second { second: number }
        export function select(value: First | Second): First | Second { return value; }
        const both = { first: 1, second: 2, bothOrigin: true };
        const first = { first: 3, firstOrigin: true };
        export const firstSelection = select(both);
        export const secondSelection = select(first);
        ",
    )
    .unwrap();
    let one = capture_project(config.clone(), 1);
    let four = capture_project(config, 4);
    assert!(!one.has_errors());
    assert!(!four.has_errors());
    assert_eq!(one.digest().unwrap(), four.digest().unwrap());
    assert_eq!(
        postcard::to_allocvec(&one.value_transfers).unwrap(),
        postcard::to_allocvec(&four.value_transfers).unwrap(),
    );

    let transfers = one.value_transfers.as_ref().unwrap();
    assert_eq!(
        serde_json::from_slice::<nts_semantic_schema::value_transfers::ValueTransfers>(
            &serde_json::to_vec(transfers).unwrap()
        )
        .unwrap(),
        *transfers,
    );
    transfers.validate(&one).unwrap();
    let mut invalid = transfers.clone();
    invalid.into.insert(
        nts_semantic_schema::value_transfers::Carrier {
            place: nts_semantic_schema::value_transfers::Place::Binding(
                nts_semantic_schema::NodeId(u32::MAX),
            ),
            ty: nts_semantic_schema::TypeId(0),
        },
        Vec::new(),
    );
    assert!(invalid.validate(&one).is_err());
    let supplying_field = |face, field| {
        transfers.into.iter().any(|(target, sources)| {
            let record = &one.types[target.ty.0 as usize];
            record
                .symbol
                .is_some_and(|symbol| one.symbols[symbol.0 as usize].name.is_name(face))
                && sources
                    .iter()
                    .filter_map(|source| source.from.map(|value| value.ty))
                    .any(|ty| {
                        let nts_semantic_schema::TypeKind::Object { properties } =
                            &one.types[ty.0 as usize].kind
                        else {
                            return false;
                        };
                        properties
                            .iter()
                            .any(|property| property.name.is_name(field))
                    })
        })
    };
    assert!(supplying_field("First", "firstOrigin"));
    assert!(supplying_field("First", "bothOrigin"));
    assert!(supplying_field("Second", "bothOrigin"));
    assert!(!supplying_field("Second", "firstOrigin"));
}

#[test]
fn checked_members_keep_their_namespace_and_inferred_declaration_owners() {
    use nts_semantic_schema::{syntax, value_transfers::Place, walk};

    let dir = crate::scratch::ScratchDir::in_target("capture-namespace-transfers");
    let config = dir.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"allowJs":true,"strict":true,"target":"ESNext","module":"ESNext","moduleResolution":"bundler"},"files":["subject.ts","assigned.js"]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("provider.ts"),
        "const value = 42; export default value;",
    )
    .unwrap();
    std::fs::write(
        dir.join("assigned.js"),
        r#"
        var inferred = {};
        inferred.named = 2;
        inferred["indexed"] = 3;
        inferred.named + inferred["indexed"];
        "#,
    )
    .unwrap();
    std::fs::write(
        dir.join("subject.ts"),
        "
        namespace Library {
            export const count = 3;
        }
        namespace Source {
            export enum Signal { Ready, Running }
            export const enum Reply { Ok = 200 }
            export import Alias = Library;
        }
        export const signal = Source.Signal.Ready;
        export const reply = Source.Reply.Ok;
        export const count = Source.Alias.count;
        export async function readDefault() {
            const provider = await import('./provider');
            return provider.default;
        }
        ",
    )
    .unwrap();

    let (snapshot, _) = capture_project_and_diagnostics(config, 1, 2);
    assert!(!snapshot.has_errors());
    let transfers = snapshot.value_transfers.as_ref().unwrap();
    transfers.validate(&snapshot).unwrap();
    let declarations: std::collections::BTreeSet<_> = transfers
        .into
        .values()
        .flatten()
        .filter_map(|source| match source.from?.place {
            Place::Binding(declaration) => Some(declaration),
            _ => None,
        })
        .collect();
    let sources_of_kind = |kind| {
        declarations
            .iter()
            .filter(|&&at| walk::kind_of(&snapshot, at) == Some(kind))
            .count()
    };
    assert_eq!(sources_of_kind(syntax::ENUM_DECLARATION), 2);
    assert_eq!(sources_of_kind(syntax::IMPORT_EQUALS_DECLARATION), 1);
    assert_eq!(sources_of_kind(syntax::EXPORT_ASSIGNMENT), 1);
    let inferred: std::collections::BTreeSet<_> = transfers
        .into
        .keys()
        .filter_map(|target| match target.place {
            Place::Binding(at)
                if walk::kind_of(&snapshot, at) == Some(syntax::BINARY_EXPRESSION) =>
            {
                Some(at)
            }
            _ => None,
        })
        .collect();
    assert_eq!(inferred.len(), 2);
}

#[test]
fn private_members_keep_their_written_name_and_declaration_identity_at_one_and_four_checkers() {
    use nts_semantic_schema::TypeKind;

    let config = root().join("tests/programs/two-private-names-that-collide/tsconfig.json");
    let one = capture_project(config.clone(), 1);
    let four = capture_project(config, 4);
    if let Ok(directory) = std::env::var("NTS_NATIVE_CHECKER_DUMP") {
        let directory = std::path::Path::new(&directory);
        std::fs::create_dir_all(directory).unwrap();
        std::fs::write(
            directory.join("private-one.json"),
            serde_json::to_vec_pretty(&one).unwrap(),
        )
        .unwrap();
        std::fs::write(
            directory.join("private-four.json"),
            serde_json::to_vec_pretty(&four).unwrap(),
        )
        .unwrap();
    }
    assert_eq!(one.digest().unwrap(), four.digest().unwrap());
    let mut declarations = std::collections::BTreeSet::new();
    for name in ["Base", "Derived", "Deeper"] {
        let own_private: Vec<_> = one
            .types
            .iter()
            .filter(|record| {
                record
                    .symbol
                    .is_some_and(|id| one.symbols[id.0 as usize].name.is_name(name))
            })
            .filter_map(|record| match &record.kind {
                TypeKind::Object { properties } => Some(properties),
                _ => None,
            })
            .flatten()
            .filter(|property| matches!(&property.name, nts_semantic_schema::PropertyKey::Private(name) if name == "#count") && property.own)
            .collect();
        assert!(
            !own_private.is_empty(),
            "{name} owns its own written #count member"
        );
        for property in own_private {
            declarations.insert(property.declaration.expect("a source declaration"));
        }
    }
    assert_eq!(
        declarations.len(),
        3,
        "three written #count members belong to three declarations"
    );
}

#[test]
fn native_semantic_capture_is_independent_of_the_checker_pool_size() {
    let config = root().join("tests/programs/hello/tsconfig.json");
    let one = capture_project(config.clone(), 1);
    let four = capture_project(config, 4);
    assert_eq!(one.digest().unwrap(), four.digest().unwrap());
    assert_eq!(one.diagnostics, four.diagnostics);
    assert!(!one.has_errors());
}

#[test]
fn provided_views_keep_their_runtime_storage_without_expanding_the_library() {
    use nts_semantic_schema::TypeKind;

    let snapshot = capture_project(
        root().join("tests/programs/open-typed-values/tsconfig.json"),
        1,
    );
    assert!(
        !snapshot
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "NTS0003")
    );
    let views: Vec<_> = snapshot
        .types
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            snapshot.provided_name(TypeId(u32::try_from(*index).unwrap())) == Some("Uint16Array")
        })
        .collect();
    assert!(
        !views.is_empty(),
        "the narrowed view must have a captured type"
    );
    assert!(
        views
            .iter()
            .all(|(_, record)| matches!(record.kind, TypeKind::Structured)),
        "a view's storage is supplied by nts, not lib.d.ts's member list"
    );
    let library_types = snapshot
        .types
        .iter()
        .filter(|record| {
            record
                .symbol
                .is_some_and(|id| snapshot.symbols[id.0 as usize].library.is_some())
        })
        .count();
    println!(
        "open-typed-values: {} types, {library_types} library types",
        snapshot.types.len()
    );
}

#[test]
fn native_diagnostics_are_real_errors_and_deterministic_at_one_and_four_checkers() {
    let config = root().join("tests/programs/invalid/tsconfig.json");
    let one = capture_project(config.clone(), 1);
    let four = capture_project(config, 4);
    assert!(
        one.has_errors(),
        "the builder must retain the checker's diagnostics"
    );
    assert!(
        one.diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "TS2322")
    );
    assert_eq!(one.diagnostics, four.diagnostics);
    for diagnostic in &one.diagnostics {
        assert!(
            one.sources
                .get(diagnostic.primary.file.0 as usize)
                .is_some()
        );
    }
}

#[test]
fn large_native_modules_have_complete_bounded_type_graphs() {
    // This is the same runtime set as integrity --runtime, plus the largest
    // React project. The program corpus alone never captures these modules.
    let mut configs: Vec<_> = std::fs::read_dir(root().join("runtime/node"))
        .unwrap()
        .map(Result::unwrap)
        .map(|entry| {
            Utf8PathBuf::from_path_buf(entry.path())
                .unwrap()
                .join("tsconfig.json")
        })
        .filter(|config| config.is_file())
        .collect();
    configs.extend([
        root().join("runtime/web-platform/tsconfig.json"),
        root().join("runtime/react/packages/react-reconciler/tsconfig.json"),
    ]);
    configs.sort();
    assert!(
        configs.len() >= 27,
        "the runtime capture guard must have inputs"
    );
    let mut problems = Vec::new();
    for config in configs {
        let mut frontend = crate::Frontend::new(root()).with_checkers(NonZeroU16::MIN);
        let snapshot = frontend.snapshot(&config).unwrap();
        let reached = nts_semantic_schema::reachability::for_frontend(&snapshot);
        eprintln!(
            "{config}: recorded={}, reachable seeds={}, errors={}",
            snapshot.types.len(),
            reached.types.len(),
            frontend.stats().errors
        );
        if snapshot
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "NTS0003")
        {
            problems.push(format!("{config}: a partial type graph"));
        }
        // A bounded amount of declared structure may sit outside the reached
        // contracts. Eager recursive instantiation used to make fs exceed 16x.
        if snapshot.types.len() > reached.types.len().max(1) * 4 {
            problems.push(format!(
                "{config}: {} recorded / {} reached types exceeds 4x",
                snapshot.types.len(),
                reached.types.len()
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn recursive_generic_library_and_user_returns_capture_without_forcing_a_closure() {
    for config in [
        "compiler/frontend-ts/tests/programs/recursive-array-flat/tsconfig.json",
        "tests/programs/a-generic-recursive-return-is-only-expanded-when-called/tsconfig.json",
    ] {
        let mut frontend = crate::Frontend::new(root()).with_checkers(NonZeroU16::MIN);
        let snapshot = frontend.snapshot(&root().join(config)).unwrap();
        eprintln!("{config}: recorded={}", snapshot.types.len());
        assert!(
            !snapshot.has_errors(),
            "{config}: {:?}",
            snapshot.diagnostics
        );
        assert!(
            !snapshot
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "NTS0003"),
            "{config}: {:?}",
            snapshot.diagnostics
        );
        assert!(
            snapshot.types.len() < 1024,
            "{config}: {} types",
            snapshot.types.len()
        );
    }
}

#[test]
fn repeated_module_paths_resolve_once_per_capture() {
    let root = root().canonicalize_utf8().unwrap();
    native::run(SessionOptions::new(&root), |session| {
        let checked = session
            .open(ProjectSpec::new(
                root.join("tests/workspace/phase-import-capture/tsconfig.json"),
            ))
            .unwrap();
        let project = checked.projects().next().unwrap();
        let path = project
            .files()
            .find(|file| !file.is_default_library())
            .unwrap()
            .path()
            .to_owned();
        let mut capture = Capture::syntax(&root, [], project.semantics()).unwrap();
        let expected = capture.workspace_uri(&path, PathRole::File).unwrap();
        for _ in 0..8 {
            assert_eq!(
                capture.workspace_uri(&path, PathRole::File).unwrap(),
                expected
            );
        }
        assert_eq!(capture.workspace_uri_resolutions, 1);
        // Evicting the cached identity forces a fresh filesystem resolution.
        capture.workspace_uris[PathRole::File as usize].clear();
        assert_eq!(
            capture.workspace_uri(&path, PathRole::File).unwrap(),
            expected
        );
        assert_eq!(capture.workspace_uri_resolutions, 2);
    });
}

/// A module whose extensionless name exists on disk as a symlink to an
/// unrelated directory, and a symlinked directory with no generated file in it.
fn module_name_project() -> crate::scratch::ScratchDir {
    let dir = crate::scratch::ScratchDir::in_target("capture-module-name");
    let root = dir.canonicalize_utf8().unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    std::fs::create_dir_all(root.join("real")).unwrap();
    std::fs::write(
        root.join("tsconfig.json"),
        r#"{"compilerOptions":{"strict":true,"target":"ESNext"},"files":["src/main.ts"]}"#,
    )
    .unwrap();
    std::fs::write(root.join("src/main.ts"), "export const answer = 42;\n").unwrap();
    std::os::unix::fs::symlink("../elsewhere", root.join("src/main")).unwrap();
    std::os::unix::fs::symlink("real", root.join("link")).unwrap();
    dir
}

#[test]
fn a_module_name_resolves_from_its_files_directory_and_is_never_looked_up() {
    let project = module_name_project();
    let root = project.canonicalize_utf8().unwrap();
    let snapshot = capture_project(root.join("tsconfig.json"), 1);
    let modules: Vec<_> = snapshot
        .symbols
        .iter()
        .filter(|symbol| {
            symbol
                .flags
                .contains(nts_semantic_schema::SymbolFlags::MODULE)
        })
        .filter_map(|symbol| match &symbol.name {
            nts_semantic_schema::PropertyKey::Name(name)
                if name.starts_with("nts-workspace:///") =>
            {
                Some(name.as_str())
            }
            _ => None,
        })
        .collect();
    // Resolving `src/main` itself would follow the symlink to `elsewhere`.
    assert_eq!(modules, ["nts-workspace:///src/main"]);
}

#[test]
fn a_source_path_still_resolves_through_itself_and_its_nearest_real_ancestor() {
    let project = module_name_project();
    let root = project.canonicalize_utf8().unwrap();
    native::run(SessionOptions::new(&root), |session| {
        let checked = session
            .open(ProjectSpec::new(root.join("tsconfig.json")))
            .unwrap();
        let project = checked.projects().next().unwrap();
        let mut capture = Capture::syntax(&root, [], project.semantics()).unwrap();
        // The same path as a source, such as a generated file placed there,
        // is looked up and follows its symlink.
        assert_eq!(
            capture
                .workspace_uri(&root.join("src/main"), PathRole::File)
                .unwrap(),
            "nts-workspace:///elsewhere"
        );
        // A generated source with no file resolves its nearest real ancestor.
        assert_eq!(
            capture
                .workspace_uri(&root.join("link/generated.ts"), PathRole::File)
                .unwrap(),
            "nts-workspace:///real/generated.ts"
        );
        // A module name keeps resolving symlinks in its directory.
        assert_eq!(
            capture
                .workspace_uri(&root.join("link/generated"), PathRole::ModuleName)
                .unwrap(),
            "nts-workspace:///real/generated"
        );
    });
}
