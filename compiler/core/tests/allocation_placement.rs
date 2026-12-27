//! That frame placement **did something**.
//!
//! An object that outlives nothing can live in the caller's frame instead of the
//! heap. A compiler that stopped doing it emits a correct program that allocates
//! on every call, and every correctness test in this repository goes on passing
//! — the same shape that let the snapshot cache sit dead for six hours on
//! 2026-09-17 with its own test green beside it.
//!
//! failed**. `dce` was noticed by two tests that are about other things, and
//! `simplify` and `signatures` by one each; frame placement and
//! `dce::prune_parameters` were noticed by none.
//!
//! The second assertion is what makes the first mean anything. A pass that put
//! *everything* in the frame would be wrong — the object in `escapesToAGlobal`
//! outlives the call — and would satisfy an assertion that only looked at the
//! framed one.
//!
//! Uses the linked in-process TypeScript frontend with one checker.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::Utf8Path;
use nts_core::hir::{self, OpKind, memory::Reason};

fn prepared(name: &str) -> hir::Program {
    let tsconfig = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/programs")
        .join(name)
        .join("tsconfig.json")
        .canonicalize_utf8()
        .unwrap_or_else(|_| panic!("tests/programs/{name} is checked in"));
    prepare_config(&tsconfig, hir::EntryUnwind::Terminal).program
}

fn snapshot(tsconfig: &Utf8Path) -> nts_semantic_schema::SemanticSnapshot {
    nts_frontend_ts::Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(tsconfig)
        .expect("snapshot should succeed")
}

fn prepare_config(tsconfig: &Utf8Path, entry: hir::EntryUnwind) -> hir::Prepared {
    let snapshot = snapshot(tsconfig);
    // The options `nts hir --prepared` uses, which is the program a backend is
    // handed. `Options::new(nts_core::hir::backend::Backend::C, nts_core::hir::EntryUnwind::Terminal)` is a different pipeline and the placements
    // it produces are not the ones anything compiles.
    let options = hir::Options {
        provider: hir::Memory::NoGc,
        roots: hir::reachable::Roots::EveryExport,
        ..hir::Options::new(nts_core::hir::backend::Backend::C, entry)
    };
    hir::prepare_unverified(&snapshot, &options)
}

/// Where each `ObjectNew` a named function still emits was placed.
///
/// Through `block.ops` and not `func.values`: the second is the value arena,
/// which holds everything ever created including what later passes dropped, so
/// reading it reports allocations no backend is handed.
fn placements(program: &hir::Program, export: &str) -> Vec<bool> {
    let func = program
        .funcs
        .iter()
        .find(|func| func.name == export)
        .unwrap_or_else(|| panic!("`{export}` should be compiled"));
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter_map(|value| match func.values[value.0 as usize].kind {
            OpKind::ObjectNew { frame, .. } => Some(frame),
            _ => None,
        })
        .collect()
}

#[test]
fn an_object_that_outlives_nothing_is_placed_in_the_frame() {
    let program = prepared("an-allocation-that-does-not-escape");
    assert_eq!(
        placements(&program, "stays"),
        vec![true],
        "nothing outlives `stays`, so its `Point` belongs in the frame"
    );
}

/// The control: an allocation that *does* escape must not be framed, or the
/// assertion above is satisfied by a pass that frames everything.
#[test]
fn an_object_that_escapes_stays_on_the_heap() {
    let program = prepared("an-allocation-that-does-not-escape");
    assert_eq!(
        placements(&program, "escapesToAGlobal"),
        vec![false],
        "it is stored in a module-level slot, so it outlives the call"
    );
}

/// Both kinds in one function, which is the arm a per-function decision would
/// get wrong while passing the two above.
#[test]
fn two_allocations_in_one_function_are_placed_separately() {
    let program = prepared("an-allocation-that-does-not-escape");
    assert_eq!(
        placements(&program, "bothInOne"),
        vec![true, false],
        "the first stays and the second is kept, in that order"
    );
}

#[test]
fn a_returned_receiver_uses_its_callers_frame_until_published() {
    let source = r"
class Counter {
    count = 0;
    bump(by: number): this { return add(this, by); }
    read(): number { return this.count; }
}
function add<T extends Counter>(counter: T, by: number): T {
    counter.count += by;
    return counter;
}
let published = new Counter();
export function confined(by: number): number {
    const result = new Counter().bump(by);
    return result.read();
}
export function escapes(by: number): number {
    const result = new Counter().bump(by);
    published = result;
    return result.read();
}
export function readPublished(): number { return published.read(); }
";
    let program = inline_memory(source, hir::Memory::NoGc, hir::EntryUnwind::Terminal).program;
    assert_eq!(placements(&program, "confined"), vec![true]);
    assert_eq!(placements(&program, "escapes"), vec![false]);
}

#[test]
fn a_throw_uses_frame_storage_only_for_a_terminal_product() {
    let source = include_str!(
        "../../../tests/programs/an-outlined-terminal-throw-keeps-its-payload/src/main.ts"
    );
    for (entry, frame) in [
        (hir::EntryUnwind::Terminal, true),
        (hir::EntryUnwind::Resuming, false),
    ] {
        let prepared = inline_memory(source, hir::Memory::NoGc, entry);
        assert_eq!(placements(&prepared.program, "terminal"), vec![frame]);
    }
}

fn inline_memory(source: &str, provider: hir::Memory, entry: hir::EntryUnwind) -> hir::Prepared {
    let scratch = crate::scratch::ScratchDir::in_target("frame-proof");
    std::fs::write(scratch.join("main.ts"), source).unwrap();
    let config = scratch.join("tsconfig.json");
    std::fs::write(
        &config,
        r#"{"compilerOptions":{"target":"ESNext","strict":true,"types":[]},"files":["main.ts"]}"#,
    )
    .unwrap();
    let snapshot = snapshot(&config);
    assert!(!snapshot.has_errors());
    let options = hir::Options {
        provider,
        roots: hir::reachable::Roots::EveryExport,
        ..hir::Options::new(hir::backend::Backend::C, entry)
    };
    let prepared = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
        .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
    prepared.check().expect("fixture verifies");
    prepared
}

#[test]
fn nested_hole_reads_preserve_the_elements_descriptor() {
    let prepared = inline_memory(
        r"
export function optional(n: number): number {
    const values: (number[] | undefined)[] = [[n]];
    values.length = 2;
    const found = values[n & 1];
    return found === undefined ? -1 : found.length;
}

export function checked(n: number): number {
    const values: number[][] = [[n]];
    values.length = 2;
    return values[n & 1].length;
}
",
        hir::Memory::ReferenceCounting,
        hir::EntryUnwind::Terminal,
    );
    for (name, helper) in [
        ("optional", "nts_array_hole_read"),
        ("checked", "nts_array_hole_checked"),
    ] {
        let body = prepared
            .program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .expect("live hole-reading export");
        assert!(body.blocks.iter().flat_map(|block| &block.ops).any(|&id| {
            matches!(&body.value(id).kind, OpKind::Call { callee: hir::Callee::External(callee), .. }
                if callee == helper)
        }), "{name} must exercise {helper}");
    }
}

#[test]
fn a_loop_can_reuse_the_frame_until_it_carries_the_older_instance() {
    let source = r"
class Cell { constructor(public value: number) {} }
function read(cell: Cell, rounds: number): number {
    let total = 0;
    for (let i = 0; i < rounds; i++) total += cell.value;
    return total;
}
export function work(n: number, prior: Cell | null): number {
    let sum = 0;
    for (let i = 0; i < n; i++) {
        const made = new Cell(i);
        sum += read(made, n) + (prior === null ? 0 : prior.value);
        prior = null;
    }
    return sum;
}
";
    for (carry, source) in [
        (false, source.to_owned()),
        (true, source.replace("prior = null;", "prior = made;")),
    ] {
        let prepared = inline_memory(&source, hir::Memory::NoGc, hir::EntryUnwind::Terminal);
        assert_eq!(placements(&prepared.program, "work"), [!carry]);
        let memory = prepared.memory.unwrap();
        assert!(memory.sites.iter().any(|site| {
            site.id.function == "work"
                && site.obligations.contains(&Reason::RepeatedInstances) == carry
        }));
    }
}

#[test]
fn an_upcast_seals_every_override_or_keeps_the_receiver_on_the_heap() {
    let source = format!(
        "{}\nlet kept: Shape | null = null;\nexport function readKept(): boolean {{\n  return kept !== null;\n}}\n",
        include_str!("../../../tests/memory/upcast/src/main.ts"),
    );
    let publishes = source.replace(
        "return this.s + this.s;",
        "kept = this; return this.s + this.s;",
    );
    for (keeps, source) in [(false, source.as_str()), (true, publishes.as_str())] {
        let prepared = inline_memory(source, hir::Memory::NoGc, hir::EntryUnwind::Terminal);
        let frames = placements(&prepared.program, "work");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames.iter().all(|&frame| frame), !keeps, "{frames:?}");
    }
}

#[test]
fn bigint_arithmetic_has_an_outcome_only_at_its_explicit_raise() {
    let source = r"
class Cell { constructor(public value: number) {} }
export function work(n: bigint): bigint {
    const cell = new Cell(1);
    const result = 5n + n;
    return cell.value === 1 ? result : 2n;
}
";
    let divides = source.replace("5n + n", "5n / n");
    for (raises, source) in [(false, source), (true, divides.as_str())] {
        let prepared = inline_memory(source, hir::Memory::NoGc, hir::EntryUnwind::Resuming);
        let memory = prepared.memory.unwrap();
        assert_eq!(
            memory.outcomes.iter().any(|outcome| {
                outcome.function == "work" && outcome.reason.contains("nts_uncaught")
            }),
            raises,
            "{:?}",
            memory.outcomes,
        );
        assert!(memory.outcomes.iter().all(|outcome| {
            outcome.function != "work" || outcome.reason != "unsealed producer outcome"
        }));
    }
}
