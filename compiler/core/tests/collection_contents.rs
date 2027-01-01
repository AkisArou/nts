//! Preparation must consume the shared contents proof on the promised revision.
#![allow(clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{
    self, Callee, Memory, OpKind, backend::Backend, contents::CollectionSlot, memory::SolveRevision,
};
use nts_frontend_ts::Frontend;

use crate::scratch::ScratchDir;

/// The contents proof's solves. Frame placement's own solve precedes them on
/// every native preparation, so these tests count only what contents demand.
fn counting_solves(prepared: &hir::Prepared) -> Vec<&hir::memory::Solve> {
    prepared
        .memory_solves
        .iter()
        .filter(|solve| solve.revision == SolveRevision::BeforeCounting)
        .collect()
}

fn capture(source: &str) -> nts_semantic_schema::SemanticSnapshot {
    let scratch = ScratchDir::in_target("collection-contents");
    let manifest = Utf8Path::new(env!("CARGO_MANIFEST_DIR"));
    let config = scratch.join("tsconfig.json");
    let fixture_config = manifest
        .join("../../tsconfig.fixtures.json")
        .canonicalize_utf8()
        .expect("fixture config is checked in");
    std::fs::write(
        &config,
        format!(r#"{{"extends":"{fixture_config}","files":["main.ts"]}}"#),
    )
    .expect("write fixture config");
    std::fs::write(scratch.join("main.ts"), source).expect("write fixture");
    let snapshot = Frontend::new(manifest)
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .expect("capture fixture");
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    snapshot
}

#[test]
fn removing_elements_after_the_push_loop_keeps_the_absence_fact() {
    use hir::contents::{Tags, ValueFact};

    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        ..hir::Options::new(Backend::C, hir::EntryUnwind::Terminal)
    };
    for (mutation, expected) in [
        ("", Tags::STRING),
        ("words.pop();", Tags::STRING.union(Tags::UNDEFINED)),
        ("words.splice(4, 4);", Tags::STRING.union(Tags::UNDEFINED)),
    ] {
        let snapshot = capture(&format!(
            r"
            export function read(seed: number): number {{
                const words: string[] = [];
                for (let i = 0; i < 8; i++) words.push('word' + i);
                {mutation}
                const map = new Map<string, number>();
                map.set(words[seed & 7], seed);
                let total = 0;
                for (const [key, value] of [...map.entries()]) total += key.length + value;
                return total;
            }}
            "
        ));
        // Inspect the same revision that licenses claims, after loop and
        // index analysis have made the bounds available.
        let prepared = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
            .into_unverified_with_contents(&hir::PreparationOptions::from(&options));
        let map = prepared
            .contents
            .allocations
            .iter()
            .find(|row| {
                prepared.program.funcs[row.function].name == "read"
                    && !row.writers(CollectionSlot::Key).is_empty()
            })
            .expect("read writes keys to its Map");
        assert!(
            matches!(map.key, ValueFact::Known { tags, .. } if tags == expected),
            "{mutation}: {:?}",
            map.key
        );
    }
}

#[test]
fn preparation_names_each_memory_solve_revision() {
    let scalar = capture("export function scalar(n: number): number { return n + 1; }");
    let map = capture(
        r"
        export function map(n: number): number {
            const m = new Map<number, number>();
            m.set(1, n);
            return m.get(1) ?? 0;
        }
    ",
    );
    for provider in [Memory::NoGc, Memory::ReferenceCounting] {
        let options = hir::Options {
            provider,
            ..hir::Options::new(Backend::C, hir::EntryUnwind::Terminal)
        };
        let scalar = hir::prepare_with(&scalar, &options).expect("scalar prepares");
        assert_eq!(scalar.memory_solves.len(), 1);
        assert_eq!(
            scalar.memory_solves[0].revision,
            SolveRevision::BeforeFramePlacement
        );
        let ordinary = hir::prepare_with(&map, &options).expect("Map prepares");
        let solves = |prepared: &hir::Prepared| {
            prepared
                .memory_solves
                .iter()
                .map(|solve| {
                    assert!(solve.work > 0);
                    solve.revision
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            solves(&ordinary),
            [
                SolveRevision::BeforeFramePlacement,
                SolveRevision::BeforeCounting
            ]
        );
        let diagnostic = hir::RawProgram::lower(&map, options.entry_files, options.foreign)
            .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
        assert_eq!(
            solves(&diagnostic),
            [
                SolveRevision::BeforeFramePlacement,
                SolveRevision::BeforeCounting,
            ]
        );
        assert_eq!(
            format!("{:?}", diagnostic.program),
            format!("{:?}", ordinary.program)
        );
    }
}

#[test]
fn an_array_length_writer_keeps_the_raw_number_column() {
    let snapshot = capture(
        r#"
        export function index(names: readonly string[]): number {
            const at = new Map<string, number>();
            const kept: string[] = [];
            for (const name of names) {
                const prior = at.get(name);
                if (prior === undefined) {
                    at.set(name, kept.length);
                    kept.push(name);
                } else {
                    kept[prior] = name;
                }
            }
            return at.get("") ?? -1;
        }
    "#,
    );
    for backend in [Backend::C, Backend::Llvm] {
        for provider in [Memory::NoGc, Memory::ReferenceCounting] {
            let options = hir::Options {
                provider,
                ..hir::Options::new(backend, hir::EntryUnwind::Terminal)
            };
            let prepared = hir::prepare_with(&snapshot, &options).expect("index prepares");
            let index = prepared
                .program
                .funcs
                .iter()
                .find(|func| func.name == "index")
                .expect("index is a compiled entry");
            assert!(index.blocks.iter().flat_map(|block| &block.ops).any(|&id| {
                matches!(&index.value(id).kind,
                    OpKind::Call { callee: Callee::External(name), .. }
                    if name == "nts_map_new_f64")
            }));
        }
    }
}

#[test]
fn only_the_first_pass_over_fresh_array_slots_skips_the_old_release() {
    let snapshot = capture(
        r"
        type Entry = { score: number };
        export function replace(seed: number): number {
            const entries = new Array<Entry>(4);
            for (let i = 0; i < entries.length; i++) {
                if (i === seed) return -1;
                entries[i] = { score: seed + i };
            }
            for (let i = 0; i < entries.length; i++) {
                entries[i] = { score: seed - i };
            }
            return entries[3].score;
        }
        ",
    );
    for backend in [Backend::C, Backend::Llvm] {
        let options = hir::Options {
            provider: Memory::ReferenceCounting,
            ..hir::Options::new(backend, hir::EntryUnwind::Terminal)
        };
        let prepared = hir::prepare_with(&snapshot, &options).expect("replace prepares");
        let replace = prepared
            .program
            .funcs
            .iter()
            .find(|func| func.name == "replace")
            .expect("replace is a compiled entry");
        let stores: Vec<_> = replace.blocks.iter().flat_map(|block| {
            block.ops.iter().enumerate().filter_map(|(at, &id)| {
                let OpKind::ArraySet { array, index, .. } = replace.value(id).kind else { return None };
                let releases_overwritten = block.ops.get(at + 1).is_some_and(|&next| {
                    matches!(replace.value(next).kind, OpKind::Release(old)
                        if matches!(replace.value(old).kind, OpKind::ArrayGet { array: from, index: slot, .. }
                                    if from == array && slot == index))
                });
                Some(releases_overwritten)
            })
        }).collect();
        assert_eq!(stores, [false, true], "{backend:?}");
    }
}

#[test]
fn a_global_record_read_needs_only_an_explicit_census() {
    let snapshot = capture(
        r"
        const records: Record<string, { score: number }> = {};
        export function put(key: string, value: number): void {
            records[key] = { score: value };
        }
        export function lookup(key: string): number {
            const row = records[key];
            return row ? row.score : -1;
        }
        ",
    );
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        ..hir::Options::new(Backend::C, hir::EntryUnwind::Terminal)
    };
    let ordinary = hir::prepare_with(&snapshot, &options).expect("ordinary Record prepares");
    let lookup = ordinary
        .program
        .funcs
        .iter()
        .find(|func| func.name == "lookup")
        .expect("lookup is a compiled entry");
    assert!(lookup.values.iter().any(|op| {
        matches!(&op.kind, OpKind::Call { callee: Callee::External(name), args, .. }
            if name == "nts_map_get"
            && matches!(lookup.value(args[0]).kind, OpKind::GlobalGet(_)))
    }));
    assert_eq!(counting_solves(&ordinary).len(), 0);

    let observed = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
        .into_unverified_with_contents(&hir::PreparationOptions::from(&options));
    let [solve] = counting_solves(&observed)[..] else {
        panic!("the contents census requests exactly one solve");
    };
    assert_eq!(solve.revision, SolveRevision::BeforeCounting);
    assert!(solve.work > 0);
    assert!(!observed.contents.allocations.is_empty());
    assert_eq!(
        format!("{:?}", ordinary.program),
        format!("{:?}", observed.program)
    );
}

#[test]
fn a_local_numeric_record_read_demands_cleanup_proof() {
    let snapshot = capture(
        r"
        export function count(key: string, value: number): number {
            const counts: Record<string, number> = {};
            counts[key] = value;
            return counts[key] ?? 0;
        }
        ",
    );
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        ..hir::Options::new(Backend::C, hir::EntryUnwind::Terminal)
    };
    let prepared = hir::prepare_with(&snapshot, &options).expect("local Record prepares");
    assert_eq!(counting_solves(&prepared).len(), 1);
    assert!(
        prepared
            .contents
            .reads
            .iter()
            .any(|read| read.fact.is_inert())
    );
    assert!(prepared.contents.inserted_releases_removed > 0);
}

#[test]
fn a_record_read_demands_numeric_proof_only_when_it_feeds_the_accumulator() {
    let options = hir::Options {
        provider: Memory::NoGc,
        ..hir::Options::new(Backend::C, hir::EntryUnwind::Terminal)
    };
    for (addend, solves) in [("held", 1), ("(value | 0)", 0)] {
        let snapshot = capture(&format!(
            r"
            export function count(key: string, value: number): number {{
                const counts: Record<string, number> = {{}};
                counts[key] = value | 0;
                const held = counts[key] ?? 0;
                let total = value | 0;
                for (let i = 0; i < 8; i++) total = (total + {addend}) | 0;
                return total + held;
            }}
            "
        ));
        let prepared = hir::prepare_with(&snapshot, &options).expect("Record prepares");
        assert_eq!(counting_solves(&prepared).len(), solves, "{addend}");
    }
}

#[test]
fn cast_away_iterable_type_does_not_authorize_an_assumed_writer() {
    let snapshot = capture(
        r#"
        export function assertedEntries(): number {
            const stringPairs: [string, string][] = [["key", "value"]];
            const m = new Map<number, number>(stringPairs as any);
            return m.size;
        }
        export function numericEntries(): number {
            const numberPairs: [number, number][] = [[11, 42]];
            const m = new Map<number, number>(numberPairs);
            return m.get(11) ?? 0;
        }
    "#,
    );
    for backend in [Backend::C, Backend::Llvm, Backend::Jvm] {
        let options = hir::Options::new(backend, hir::EntryUnwind::Terminal);
        let prepared = hir::prepare_unverified(&snapshot, &options);
        assert!(
            prepared
                .diagnostics
                .iter()
                .any(|diagnostic| { format!("{diagnostic:?}").contains("a `for...of` over") })
        );
        assert!(
            prepared
                .program
                .funcs
                .iter()
                .any(|function| function.name == "numericEntries")
        );
        assert!(
            prepared
                .program
                .funcs
                .iter()
                .all(|function| function.name != "assertedEntries")
        );
    }
}

#[test]
fn only_lowered_collection_writers_can_enter_the_proof() {
    let snapshot = capture(
        r#"
        export function arraySet(n: number): boolean {
            const values = new Set<number>([n]);
            return values.has(n);
        }
        export function reflective(n: number): number {
            const map = new Map<number, unknown>();
            Map.prototype.set.call(map, 0, n < 0 ? "str" : n);
            return map.size;
        }
        export function bound(n: number): number {
            const map = new Map<number, unknown>();
            const store = map.set.bind(map);
            store(0, n < 0 ? "str" : n);
            return map.size;
        }
        class Derived extends Map<number, unknown> {
            override set(key: number, value: unknown): this {
                return super.set(key, typeof value === "number" ? "str" : value);
            }
        }
        export function subclass(n: number): number {
            const map = new Derived();
            map.set(0, n);
            return map.size;
        }
        export function cloned(n: number): number {
            const map = new Map<number, unknown>();
            map.set(0, n);
            const other = structuredClone(map);
            other.set(0, "str");
            return other.size;
        }
        export function grouped(n: number): number {
            return Map.groupBy([n, n + 1], x => x & 1).size;
        }
    "#,
    );
    let options = hir::Options {
        provider: Memory::ReferenceCounting,
        ..hir::Options::new(Backend::C, hir::EntryUnwind::Terminal)
    };
    let prepared = hir::prepare_unverified(&snapshot, &options);
    let diagnostics = format!("{:?}", prepared.diagnostics);
    for reason in [
        "prototype and descriptor reflection",
        "where a `Map` or a `Set` has only `size`",
        "a base `Map` of unrepresentable type",
        "dom:structuredClone",
        "Map.groupBy",
    ] {
        assert!(
            diagnostics.contains(reason),
            "missing {reason}: {diagnostics}"
        );
    }
    assert!(prepared.contents.allocations.iter().any(|row| {
        prepared.program.funcs[row.function].name == "arraySet"
            && row.key.numeric().is_some()
            && row.writers(CollectionSlot::Key).len() == 1
    }));
    for unavailable in ["reflective", "bound", "subclass", "cloned", "grouped"] {
        assert!(
            prepared
                .program
                .funcs
                .iter()
                .all(|func| func.name != unavailable)
        );
    }
}
