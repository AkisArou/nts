//! Execute inert-cleanup elision and its disabled/unsound controls through both
//! native emitters. Source annotations alone must never remove managed cleanup.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::runtime_objects::RuntimeObjects as _;
use std::process::Command;

use camino::Utf8Path;
use nts_core::hir::{self, Callee, OpKind};
use nts_frontend_ts::Frontend;

use crate::scratch;
use scratch::ScratchDir;

const SOURCE: &str = include_str!("../../../../tests/programs/container-content-facts/src/main.ts");
// One difference in the scalar pair: an intrinsic size read versus its known
// value. The read used to open the writer set and block cleanup and arithmetic.
const SIZE_SOURCE: &str = r#"
export function sizeScalar(n: number): number {
  const values = new Map<string, number>();
  values.set("key", n | 0);
  const size = values.size;
  let total = 0;
  for (let i = 0; i < 8; i++) total = (total + (values.get("key") ?? 0)) | 0;
  values.clear();
  return size === 1 ? total : 0;
}
export function sizeScalarControl(n: number): number {
  const values = new Map<string, number>();
  values.set("key", n | 0);
  const size = 1;
  let total = 0;
  for (let i = 0; i < 8; i++) total = (total + (values.get("key") ?? 0)) | 0;
  values.clear();
  return size === 1 ? total : 0;
}
export function sizeManaged(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", "sized:" + String(n));
  const size = narrow.size;
  const held = wide.get("key");
  wide.clear();
  return size === 1 ? String(held) : "bad size";
}
export function sizeUnknownWriter(n: number): string {
  const values = new Map<string, unknown>();
  values.set("key", n);
  callWriter(values, n);
  const size = values.size;
  const held = values.get("key");
  values.clear();
  return size === 1 ? String(held) : "bad size";
}
"#;

const GROWTH_SOURCE: &str = r"
function collectedNumbers(n: number): Map<number, unknown> {
  const source = new Map<number, unknown>();
  for (let i = 1; i < 40; i++) source.set(i, n + i);
  return source;
}
";

fn growth_arm(name: &str, writer: &str) -> String {
    format!(
        r#"
export function {name}(n: number, step: number): number {{
  const values = new Map<number, number>();
  values.set(-0, -0);
  for (const [key, value] of collectedNumbers(n)) values.set(key, value as any);
  if (step >= 1) values.set(1, n);
  if (step >= 2) values.delete(1);
  if (step >= 3) values.set(1, n + 4);
  {writer}
  let answer = values.has(-0) && values.has(+0) ? 1 : 0;
  for (const [key, value] of values) {{
    if (key === 0) {{
      if (Object.is(key, +0)) answer += 2;
      if (Object.is(value, -0)) answer += 4;
    }}
  }}
  const found = values.get(+0);
  if (Object.is(found, -0)) answer += 16;
  if (typeof (values.get(2) as unknown) === "string") answer += 8;
  if (values.has(1)) answer += 32;
  return answer + 64 * values.size;
}}
"#
    )
}

const DRIVER: &str = r#"
#include "nts_runtime.h"
#include <stdio.h>
#include <stdlib.h>
extern double closedNumber(double);
extern NtsString *scalarThroughWide(double), *managedThroughWide(double), *absent(double);
extern NtsString *mergedScalar(double), *mergedManaged(double), *returned(double);
extern NtsString *otherWriter(double), *closureWriter(double), *mergedIdentity(double);
extern NtsString *arrayControl(double), *exceptionControl(double), *numericEdges(double);
extern double sizeScalar(double), sizeScalarControl(double);
extern NtsString *sizeManaged(double), *sizeUnknownWriter(double);
extern double rawGrowth(double, double), taggedGrowth(double, double);
static size_t caller_releases;
void nts_test_value_release(NtsValue value) {
  caller_releases++;
  nts_value_release(value);
}
static void number(double value) {
  if (isnan(value)) puts("nan");
  else { uint64_t bits; memcpy(&bits,&value,sizeof bits); printf("%016llx\n",(unsigned long long)bits); }
}
static void string(NtsString *value) {
  for (uint32_t i=0; i<value->length; i++) putchar((int)nts_str_char_code_at_int(value,i));
  putchar('\n'); nts_release((NtsHeader *)value);
}
static void check_live(void) {
  nts_collect_cycles();
#ifdef NTS_PROVIDER_RC
  /* Keep this failure distinct from LeakSanitizer's exit-time override in
   * the intentionally leaking control. Successful runs still run LSan. */
  if (nts_live_count()!=0 || nts_live_bytes()!=0) _Exit(4);
#endif
}
int main(int argc, char **argv) {
  const double inputs[]={-3,0,1,2,7,NAN,-0.};
  for (int repeat=0;repeat<8;repeat++) for (size_t i=0;i<sizeof inputs/sizeof inputs[0];i++) {
    double n=inputs[i];
    number(closedNumber(n));
    string(scalarThroughWide(n)); string(managedThroughWide(n)); string(absent(n));
    string(mergedScalar(n)); string(mergedManaged(n)); string(returned(n));
    string(otherWriter(n)); string(closureWriter(n)); string(mergedIdentity(n));
    string(arrayControl(n)); string(exceptionControl(n)); string(numericEdges(n));
    number(sizeScalar(n)); number(sizeScalarControl(n));
    string(sizeManaged(n)); string(sizeUnknownWriter(n));
    check_live();
    for (double step=0; step<4; step++) {
      number(rawGrowth(n, step)); check_live();
      number(taggedGrowth(n, step)); check_live();
    }
  }
  printf("caller-release-count %zu\n",caller_releases);
  return argc==2 && caller_releases>strtoull(argv[1],NULL,10) ? 3 : 0;
}
"#;
const ORACLE: &str = r"
import * as m from './main.ts';
function number(v){if(Number.isNaN(v)){process.stdout.write('nan\n');return;}const b=Buffer.alloc(8);b.writeDoubleBE(v);process.stdout.write(b.toString('hex')+'\n');}
for(let repeat=0;repeat<8;repeat++)for(const n of [-3,0,1,2,7,NaN,-0]){
  number(m.closedNumber(n));
  for(const name of ['scalarThroughWide','managedThroughWide','absent','mergedScalar','mergedManaged','returned','otherWriter','closureWriter','mergedIdentity','arrayControl','exceptionControl','numericEdges'])process.stdout.write(m[name](n)+'\n');
  number(m.sizeScalar(n)); number(m.sizeScalarControl(n));
  process.stdout.write(m.sizeManaged(n)+'\n'); process.stdout.write(m.sizeUnknownWriter(n)+'\n');
  for(let step=0;step<4;step++) {number(m.rawGrowth(n,step)); number(m.taggedGrowth(n,step));}
}
";

fn checked(command: &mut Command) -> Vec<u8> {
    let output = command
        .output_with_runtime_objects()
        .expect("run toolchain");
    assert!(
        output.status.success(),
        "{command:?}: {:?}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty(), "{command:?}: {:?}", output.stderr);
    output.stdout
}

fn restore_cleanup(program: &mut hir::Program, report: &hir::contents::Report) {
    // A saved next operation can itself have been elided. Reverse order puts
    // that anchor back before restoring the operation that preceded it.
    for removed in report.elisions.iter().rev() {
        let function = program
            .funcs
            .iter_mut()
            .find(|f| f.name == removed.function)
            .unwrap();
        let block = &mut function.blocks[removed.block.0 as usize];
        assert!(!block.ops.contains(&removed.operation));
        let at = removed.before.map_or(block.ops.len(), |next| {
            block
                .ops
                .iter()
                .position(|id| *id == next)
                .expect("restored anchor")
        });
        block.ops.insert(at, removed.operation);
    }
    hir::verify::verify(program).expect("restored cleanup is valid");
}

fn remove_managed_cleanup(program: &mut hir::Program) {
    let mut removed = 0;
    for function in &mut program.funcs {
        if !function.name.starts_with("managedThroughWide") {
            continue;
        }
        let reads: Vec<_> = function.blocks.iter().flat_map(|b| &b.ops).copied().filter(|id| matches!(&function.value(*id).kind, OpKind::Call {callee: Callee::External(name), ..} if name=="nts_map_get")).collect();
        let values = &function.values;
        for block in &mut function.blocks {
            block.ops.retain(|id| {
                let drop = matches!(values[id.0 as usize].kind, OpKind::Release(value) if reads.contains(&value));
                removed += usize::from(drop);
                !drop
            });
        }
    }
    assert!(
        removed > 0,
        "unsafe control must delete actual managed-read cleanup"
    );
}

fn compile(
    dir: &Utf8Path,
    program: &hir::Program,
    llvm: bool,
    label: &str,
    wrapped: &[&str],
) -> camino::Utf8PathBuf {
    let c = nts_codegen_c::emit(program, hir::native::NativeAbi::LP64);
    assert!(c.is_complete(), "{:?}", c.diagnostics);
    let mut runtime = Vec::new();
    for support in c.support_files() {
        let path = support.write(dir.as_std_path()).unwrap();
        if support.compiled {
            runtime.push(path);
        }
    }
    let input = dir.join(if llvm { "program.ll" } else { "program.c" });
    let text = if llvm {
        let module = nts_codegen_llvm::emit(program, nts_codegen_llvm::Platform::SYSV_X86_64);
        assert!(module.diagnostics.is_empty(), "{:?}", module.diagnostics);
        module
            .text
            .replace("@nts_value_release", "@nts_test_value_release")
    } else {
        format!(
            "#include \"nts_runtime.h\"\nvoid nts_test_value_release(NtsValue);\n{}",
            c.writer
                .text()
                .replace("nts_value_release(", "nts_test_value_release(")
        )
    };
    std::fs::write(&input, text).unwrap();
    let binary = dir.join(format!("{label}-{}", if llvm { "llvm" } else { "c" }));
    let mut cc = Command::new("clang");
    cc.current_dir(dir).args([
        "-std=c11",
        "-O1",
        "-ffp-contract=off",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-Wno-override-module",
        "-I.",
    ]);
    if program.provider == hir::Memory::ReferenceCounting {
        cc.args([
            "-DNTS_PROVIDER_RC",
            "-DNTS_POISON=1",
            "-fsanitize=address,undefined",
            "-fno-sanitize-recover=all",
        ]);
    }
    checked(
        cc.arg(&input)
            .arg("drive.c")
            .args(runtime)
            .args(wrapped.iter().map(|symbol| format!("-Wl,--wrap={symbol}")))
            .args(["-lm", "-o"])
            .arg(&binary),
    );
    binary
}

fn execute(binary: &Utf8Path, maximum: Option<usize>, expected: &[u8], status: i32) -> usize {
    let mut run = crate::bounded_run::command(binary, 120);
    if let Some(maximum) = maximum {
        run.arg(maximum.to_string());
    }
    let run = run.run();
    assert!(
        run.code() == Some(status) && run.output.stderr.is_empty(),
        "{binary}: expected status {status}: {}",
        run.report()
    );
    let output = run.output;
    if status == 4 {
        return 0;
    }
    let text = String::from_utf8(output.stdout).unwrap();
    let (answers, count) = text
        .rsplit_once("caller-release-count ")
        .expect("execution counter");
    assert_eq!(answers.as_bytes(), expected, "{binary}");
    count.trim().parse().unwrap()
}

fn assert_size_facts(prepared: &hir::Prepared) {
    for name in ["sizeScalar", "sizeScalarControl"] {
        assert!(
            prepared
                .contents
                .reads
                .iter()
                .any(|r| r.function == name && r.fact.is_inert()),
            "size reads must preserve the scalar content proof in {name}"
        );
        assert!(
            prepared
                .accumulators
                .sites
                .iter()
                .any(|r| r.function == name && r.decision == hir::accumulators::Decision::Wrapping),
            "the same int32 proof must reach arithmetic in {name}"
        );
    }
    for name in ["sizeManaged", "sizeUnknownWriter"] {
        assert!(
            prepared
                .contents
                .reads
                .iter()
                .any(|r| r.function == name && !r.fact.is_inert()),
            "size reads must not license managed or open-writer cleanup in {name}"
        );
    }
}

fn assert_growth_layouts(prepared: &hir::Prepared) {
    for (entry, expected) in [
        ("rawGrowth", "nts_map_new_f64"),
        ("taggedGrowth", "nts_map_new"),
    ] {
        let body = prepared
            .program
            .funcs
            .iter()
            .find(|f| f.name == entry)
            .expect("growth fixture");
        let constructors: Vec<_> = body
            .blocks
            .iter()
            .flat_map(|b| &b.ops)
            .filter_map(|id| match &body.value(*id).kind {
                OpKind::Call {
                    callee: Callee::External(name),
                    ..
                } if matches!(name.as_str(), "nts_map_new" | "nts_map_new_f64") => {
                    Some(name.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            constructors,
            [expected],
            "{entry} must exercise its selected layout"
        );
    }
}

#[test]
fn actual_writers_and_executed_cleanup_agree_on_both_native_emitters() {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize_utf8()
        .unwrap();
    let dir = ScratchDir::in_target("native");
    let raw = growth_arm("rawGrowth", "");
    let tagged = growth_arm(
        "taggedGrowth",
        // The string stands where the narrow loop never takes a number: a
        // narrow use of it would stop by name (`hir::claims`).
        "const wider: Map<number, unknown> = values; wider.set(2, 'not a number');",
    );
    std::fs::write(
        dir.join("main.ts"),
        format!("{SOURCE}\n{SIZE_SOURCE}\n{GROWTH_SOURCE}\n{raw}\n{tagged}"),
    )
    .unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .unwrap();
    std::fs::write(dir.join("drive.c"), DRIVER).unwrap();
    std::fs::write(dir.join("oracle.mjs"), ORACLE).unwrap();
    let expected = checked(Command::new("node").arg(dir.join("oracle.mjs")));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    for provider in [hir::Memory::NoGc, hir::Memory::ReferenceCounting] {
        let prepared = hir::prepare_with(
            &snapshot,
            &hir::Options {
                provider,
                ..hir::Options::new(
                    hir::backend::Backend::Llvm,
                    nts_core::hir::EntryUnwind::Terminal,
                )
            },
        )
        .expect("prepared");
        assert!(
            prepared.diagnostics.is_empty(),
            "{:?}",
            prepared.diagnostics
        );
        assert_growth_layouts(&prepared);
        if provider == hir::Memory::NoGc {
            assert!(prepared.contents.elisions.is_empty());
            for llvm in [false, true] {
                execute(
                    &compile(&dir, &prepared.program, llvm, "nogc", &[]),
                    None,
                    &expected,
                    0,
                );
            }
            continue;
        }
        assert!(
            !prepared.contents.elisions.is_empty(),
            "consumer must remove real cleanup"
        );
        assert!(
            prepared
                .contents
                .reads
                .iter()
                .any(|r| r.function.starts_with("scalarThroughWide") && r.fact.is_inert())
        );
        assert!(
            prepared
                .contents
                .reads
                .iter()
                .any(|r| r.function.starts_with("managedThroughWide") && !r.fact.is_inert())
        );
        assert_size_facts(&prepared);
        let mut disabled = prepared.program.clone();
        restore_cleanup(&mut disabled, &prepared.contents);
        let mut unsafe_program = prepared.program.clone();
        remove_managed_cleanup(&mut unsafe_program);
        for llvm in [false, true] {
            let enabled = compile(&dir, &prepared.program, llvm, "enabled", &[]);
            let count = execute(&enabled, None, &expected, 0);
            let disabled = compile(&dir, &disabled, llvm, "disabled", &[]);
            let restored = execute(&disabled, Some(count), &expected, 3);
            assert!(
                restored > count,
                "disabled consumer must fail the executed operation guard"
            );
            // A type-only cleanup rule leaks the freshly built string read
            // through the wider alias; the live-storage guard must catch it.
            execute(
                &compile(&dir, &unsafe_program, llvm, "unsafe", &[]),
                None,
                &expected,
                4,
            );
        }
    }
}

const WIDE_ENTRIES_SOURCE: &str =
    include_str!("../../../../tests/programs/map-f64-values/src/main.ts");
const WIDE_ENTRIES_DRIVER: &str = r#"
#include "nts_runtime.h"
#include <stdio.h>
#include <stdlib.h>
extern NtsString *fromWideEntries(double);
extern NtsString *numericThroughUnknown(double);
static size_t releases;
static size_t tagged_allocations, raw_allocations;
void nts_test_value_release(NtsValue value) {
  releases++;
  nts_value_release(value);
}
NtsMap *__real_nts_map_new(double);
NtsMap *__real_nts_map_new_f64(double);
NtsMap *__wrap_nts_map_new(double kind) {
  NtsMap *map = __real_nts_map_new(kind);
  if (!map->header.descriptor->cyclic) _Exit(5);
  tagged_allocations++;
  return map;
}
NtsMap *__wrap_nts_map_new_f64(double kind) {
  NtsMap *map = __real_nts_map_new_f64(kind);
  if (!map->header.descriptor->cyclic) _Exit(5);
  raw_allocations++;
  return map;
}
static void check_key_cycles(void) {
  NtsMap *raw = __real_nts_map_new_f64(NTS_KEY_ERASED);
  NtsMap *tagged = __real_nts_map_new(NTS_KEY_ERASED);
  NtsValue raw_key = nts_value_of_reference(&raw->header, NTS_TAG_OBJECT);
  NtsValue tagged_key = nts_value_of_reference(&tagged->header, NTS_TAG_OBJECT);
  nts_map_set_f64(raw, raw_key, 2.5, NTS_KEY_ERASED);
  nts_map_set(tagged, tagged_key, nts_value_of_number(2.5), NTS_KEY_ERASED);
  nts_release(&raw->header);
  nts_release(&tagged->header);
  nts_collect_cycles();
  if (nts_live_count() != 0 || nts_live_bytes() != 0) _Exit(6);
  NtsMap *cycle = __real_nts_map_new(NTS_KEY_NUMBER);
  nts_map_set(cycle, nts_value_of_number(1),
              nts_value_of_reference(&cycle->header, NTS_TAG_OBJECT), NTS_KEY_NUMBER);
  nts_release(&cycle->header);
  nts_collect_cycles();
  if (nts_live_count() != 0 || nts_live_bytes() != 0) _Exit(7);
}
int main(void) {
  check_key_cycles();
  const double inputs[] = {-3, 0, 1, 2.5, NAN, -0.};
  for (int repeat = 0; repeat < 8; repeat++) {
    for (size_t i = 0; i < sizeof inputs / sizeof inputs[0]; i++) {
      NtsString *value = fromWideEntries(inputs[i]);
      for (uint32_t j = 0; j < value->length; j++) {
        putchar((int)nts_str_char_code_at_int(value, j));
      }
      putchar('\n');
      nts_release(value);
      nts_collect_cycles();
      if (nts_live_count() != 0 || nts_live_bytes() != 0) _Exit(4);
    }
  }
  NtsString *raw_answer = numericThroughUnknown(1);
  nts_release(raw_answer);
  nts_collect_cycles();
  if (!tagged_allocations || !raw_allocations || nts_live_count() != 0 || nts_live_bytes() != 0) _Exit(5);
  printf("caller-release-count %zu\n", releases);
  return 0;
}
"#;
const WIDE_ENTRIES_ORACLE: &str = r"
import {fromWideEntries} from './reference.ts';
for (let repeat = 0; repeat < 8; repeat++) {
  for (const n of [-3, 0, 1, 2.5, NaN, -0]) {
    process.stdout.write(fromWideEntries(n) + '\n');
  }
}
";

fn assert_collection_descriptors(program: &hir::Program, report: &hir::memory::Report) {
    let cycles = program.cycles();
    let mut allocations = 0;
    for func in &program.funcs {
        for id in func.blocks.iter().flat_map(|block| &block.ops) {
            let op = func.value(*id);
            let OpKind::Call {
                callee: Callee::External(name),
                ..
            } = &op.kind
            else {
                continue;
            };
            if !matches!(
                name.as_str(),
                "nts_map_new"
                    | "nts_map_new_f64"
                    | "nts_map_copy"
                    | "nts_set_new"
                    | "nts_table_new"
            ) {
                continue;
            }
            let roots: Vec<_> = report
                .sites
                .iter()
                .filter(|site| {
                    site.id.function == func.name
                        && site.id.storage == hir::memory::Storage::CallResult
                        && site.origin == op.origin
                })
                .collect();
            assert!(
                !roots.is_empty(),
                "{} %{id:?} has no placement witness",
                func.name
            );
            for site in roots {
                assert_eq!(
                    site.collector_root
                        .as_deref()
                        .is_some_and(|root| root.starts_with("root")),
                    cycles.buffers(&op.ty),
                    "{site:?}",
                );
            }
            allocations += 1;
        }
    }
    assert!(allocations > 1);
}

#[test]
fn the_iterable_constructor_copies_components_before_the_tuple_frame_exits() {
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize_utf8()
        .unwrap();
    let dir = ScratchDir::in_target("wide-entries");
    std::fs::write(dir.join("main.ts"), WIDE_ENTRIES_SOURCE).unwrap();
    std::fs::write(
        dir.join("tsconfig.json"),
        format!(r#"{{"extends":"{root}/tsconfig.fixtures.json","files":["main.ts"]}}"#),
    )
    .unwrap();
    std::fs::write(dir.join("drive.c"), WIDE_ENTRIES_DRIVER).unwrap();
    // The exported function is self-contained. Node's strip-only loader can
    // run it directly without the other fixture functions' parameter properties.
    let (_, entries) = WIDE_ENTRIES_SOURCE
        .split_once("export function fromWideEntries(")
        .expect("fixture contains fromWideEntries");
    let (entries, _) = entries.split_once("\n}\n").expect("end of fromWideEntries");
    std::fs::write(
        dir.join("reference.ts"),
        format!("export function fromWideEntries({entries}\n}}\n"),
    )
    .unwrap();
    std::fs::write(dir.join("oracle.mjs"), WIDE_ENTRIES_ORACLE).unwrap();
    let expected = checked(Command::new("node").arg(dir.join("oracle.mjs")));
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&dir.join("tsconfig.json"))
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    for backend in [hir::backend::Backend::C, hir::backend::Backend::Llvm] {
        let options = hir::Options {
            provider: hir::Memory::ReferenceCounting,
            ..hir::Options::new(backend, hir::EntryUnwind::Terminal)
        };
        let prepared = hir::RawProgram::lower(&snapshot, options.entry_files, options.foreign)
            .into_unverified_with_memory(&hir::PreparationOptions::from(&options));
        let report = prepared.memory.as_ref().expect("pre-placement report");
        for function in ["fromWideEntries", "fromWideEntries#whole"] {
            let sites: Vec<_> = report
                .sites
                .iter()
                .filter(|site| {
                    site.id.function == function && site.id.storage == hir::memory::Storage::Object
                })
                .collect();
            assert_eq!(sites.len(), 2, "{function} has two entry tuples");
            assert!(
                sites.iter().all(|site| {
                    site.home == hir::memory::Home::Frame
                        && site.legacy == ["frame"]
                        && site.holders.len() == 1
                        && site.holders[0].slot == "Elements"
                        && site.collector_root.is_none()
                }),
                "{sites:?}"
            );
        }
        assert_collection_descriptors(&prepared.program, report);
        execute(
            &compile(
                &dir,
                &prepared.program,
                backend == hir::backend::Backend::Llvm,
                "wide-entries",
                &["nts_map_new", "nts_map_new_f64"],
            ),
            None,
            &expected,
            0,
        );
    }
}
