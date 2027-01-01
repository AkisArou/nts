//! A refusal inside the private body keeps the published source identity.
#![allow(clippy::unwrap_used, clippy::expect_used)]
use crate::runtime_objects::RuntimeObjects as _;

#[path = "../../common/test-support/published_consuming.rs"]
mod fixture;

#[test]
fn a_materialized_bodys_refusal_names_the_original_function() {
    let emitted = nts_codegen_c::emit(
        &fixture::refused_body(nts_core::hir::backend::Backend::C),
        nts_core::hir::native::NativeAbi::LP64,
    );
    fixture::assert_source_name(&emitted.diagnostics);
}

#[test]
fn an_internal_numeric_specialization_emits_no_borrowed_adapter() {
    use camino::Utf8Path;
    use nts_frontend_ts::Frontend;
    use std::process::Command;
    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize_utf8()
        .unwrap();
    let config = root.join(
        "tests/programs/a-published-method-specialization-has-no-borrowed-caller/tsconfig.json",
    );
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors());
    let prepared = nts_core::hir::prepare_with(
        &snapshot,
        &nts_core::hir::Options {
            provider: nts_core::hir::Memory::ReferenceCounting,
            ..nts_core::hir::Options::new(
                nts_core::hir::backend::Backend::C,
                nts_core::hir::EntryUnwind::Terminal,
            )
        },
    )
    .unwrap();
    assert!(
        prepared
            .program
            .funcs
            .iter()
            .any(|func| func.name == "Holder#put#whole")
    );
    assert!(
        !prepared
            .program
            .funcs
            .iter()
            .any(|func| func.name == "@consuming:Holder#put#whole")
    );
    let emitted = nts_codegen_c::emit(&prepared.program, nts_core::hir::native::NativeAbi::LP64);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    let dir = crate::scratch::ScratchDir::in_target("warnings");
    for file in emitted.support_files() {
        file.write(dir.as_std_path()).unwrap();
    }
    std::fs::write(dir.join("program.c"), emitted.writer.text()).unwrap();
    let checked = Command::new("clang")
        .current_dir(&dir)
        .args([
            "-std=c11",
            "-O2",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-DNTS_PROVIDER_RC",
            "-I.",
            "-c",
            "program.c",
            "-o",
            "program.o",
        ])
        .output()
        .unwrap();
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
}

#[test]
fn closed_towers_hands_over_every_push_at_the_memory_minimum() {
    towers_at_the_memory_minimum(true);
}

#[test]
fn open_towers_keeps_the_old_field_release_for_unknown_published_callers() {
    towers_at_the_memory_minimum(false);
}

fn towers_at_the_memory_minimum(closed: bool) {
    let Counted { output, prepared } = counted_program(
        "compiler/codegen/c/tests/programs/published-consuming-towers/tsconfig.json",
        closed,
    );
    let entry_decisions = &prepared.entry_decisions;
    let value = |key: &str| {
        output
            .split_whitespace()
            .find_map(|part| {
                part.strip_prefix(key)
                    .map(|number| number.parse::<i64>().unwrap())
            })
            .unwrap()
    };
    // Both prove disk.next null at all 8,205 internal calls, which take the
    // slot version. Open roots also publish pushDisk, and that entry runs the
    // generic consuming body, which keeps the old field's release because an
    // unknown external caller need not supply an empty disk.next.
    if closed {
        // #902's guard: the closed roots select pushDisk's consuming entry.
        assert!(
            entry_decisions.iter().any(|decision| {
                decision.function == "Towers#pushDisk"
                    && decision.kind == nts_core::hir::own::EntryDecisionKind::Selected
            }),
            "{entry_decisions:?}"
        );
    } else {
        assert_open_push_cleanup(&prepared);
    }
    // Open roots publish innerBenchmarkLoop, whose receiver may come from
    // outside. It is still a compiled Towers, so Benchmark#verifyResult's slot
    // is sealed from the program's rows and `work` keeps its Towers in its
    // frame, as under closed roots (#1768).
    // The fresh fill preserves the known empty entries when work starts.
    assert_eq!(value("retains="), 0, "{output}");
    assert_eq!(value("releases="), 16, "{output}");
    assert_eq!(value("null-releases="), 1, "{output}");
    assert_eq!(value("null-retains="), 0, "{output}");
    assert_eq!(value("effective-releases="), 15, "{output}");
    assert_eq!(value("allocated="), 15, "{output}");
    assert_eq!(value("leaked="), 0, "{output}");
    assert_eq!(value("answer="), 1, "{output}");
}

fn assert_open_push_cleanup(prepared: &nts_core::hir::Prepared) {
    use nts_core::hir::{Callee, OpKind};
    let find = |name: &str| {
        prepared
            .program
            .funcs
            .iter()
            .find(|func| func.name == name)
            .expect("the observed entry remains compiled")
    };
    let old_next =
        |func: &nts_core::hir::Func| {
            let Some(disk) = func
                .parameter_values()
                .expect("valid parameters")
                .get(1)
                .copied()
                .flatten()
            else {
                return 0;
            };
            func.blocks.iter().flat_map(|block| &block.ops).filter(|id| {
            let OpKind::Release(old) = func.value(**id).kind else { return false };
            matches!(func.value(old).kind, OpKind::FieldGet { object, .. } if object == disk)
        }).count()
        };
    // Follow actual call edges from the published entry. No private-name
    // spelling or consuming-prefix guess supplies this reachability witness.
    let mut reachable = std::collections::HashSet::new();
    let mut pending = vec!["Towers#pushDisk"];
    while let Some(name) = pending.pop() {
        if !reachable.insert(name) {
            continue;
        }
        let Some(func) = prepared.program.funcs.iter().find(|func| func.name == name) else {
            continue;
        };
        for &id in func.blocks.iter().flat_map(|block| &block.ops) {
            if let OpKind::Call {
                callee: Callee::Direct(target),
                ..
            } = &func.value(id).kind
            {
                pending.push(target.as_str());
            }
        }
    }
    let copies: Vec<_> = prepared
        .slot_versions
        .versions
        .iter()
        .filter(|version| {
            reachable.contains(version.original.as_str())
                && prepared
                    .program
                    .funcs
                    .iter()
                    .any(|func| func.name == version.entry)
                && old_next(find(&version.original)) > 0
        })
        .collect();
    assert!(
        !copies.is_empty(),
        "the writer must identify a real zero-slot push entry"
    );
    for copy in copies {
        assert_eq!(
            old_next(find(&copy.original)),
            1,
            "the generic body still releases an unknown published disk.next"
        );
        assert!(copy.removed > 0);
        assert_eq!(
            old_next(find(&copy.entry)),
            0,
            "only the proven zero-slot copy loses the old-slot cleanup"
        );
        assert!(
            !reachable.contains(copy.entry.as_str()),
            "unknown published callers must not reach the zero-slot copy"
        );
    }
}

#[test]
fn conditional_and_aliased_null_field_controls_do_not_leak_under_poison() {
    let output = counted_program(
        "tests/programs/a-field-cleared-before-a-call-keeps-no-old-reference/tsconfig.json",
        false,
    )
    .output;
    assert!(
        output.split_whitespace().any(|part| part == "leaked=0"),
        "{output}"
    );
}

#[test]
fn current_phi_identities_meet_their_minima_under_poison_and_collection() {
    let root = camino::Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize_utf8()
        .unwrap();
    for name in [
        "a-fresh-phi-alias-writes-the-original",
        "a-fresh-phi-alias-writes-the-original-control",
        "a-phi-swap-keeps-the-overwritten-release",
        "a-new-allocation-leaves-the-old-alias-occupied",
        "a-branch-allocation-meets-an-older-alias",
    ] {
        let expected =
            std::fs::read_to_string(root.join(format!("tests/memory/{name}/expected"))).unwrap();
        let floor = |key: &str| {
            expected.lines().find_map(|line| {
                line.strip_prefix(&format!("{key} "))
                    .map(|number| number.parse::<i64>().unwrap())
            })
        };
        let output = counted_program(&format!("tests/memory/{name}/tsconfig.json"), true).output;
        let observed = |key: &str| {
            output
                .split_whitespace()
                .find_map(|part| {
                    part.strip_prefix(key)
                        .map(|number| number.parse::<i64>().unwrap())
                })
                .unwrap_or_else(|| panic!("{name}: missing {key}: {output}"))
        };
        assert_eq!(
            observed("retains=") + observed("releases="),
            floor("ideal").unwrap(),
            "{name}: {output}"
        );
        assert_eq!(
            observed("allocated="),
            floor("allocated").unwrap(),
            "{name}: {output}"
        );
        if let Some(candidates) = floor("candidates") {
            assert_eq!(observed("candidates="), candidates, "{name}: {output}");
        }
        assert_eq!(observed("leaked="), 0, "{name}: {output}");
    }
}

/// What a counted run printed, and the entry decisions its preparation made.
struct Counted {
    output: String,
    prepared: nts_core::hir::Prepared,
}

fn counted_program(config: &str, closed: bool) -> Counted {
    use camino::Utf8Path;
    use nts_core::hir::{self, reachable::Roots};
    use nts_frontend_ts::Frontend;
    use std::process::Command;

    let root = Utf8Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize_utf8()
        .unwrap();
    let config = root.join(config);
    let snapshot = Frontend::new(env!("CARGO_MANIFEST_DIR"))
        .with_checkers(std::num::NonZeroU16::MIN)
        .snapshot(&config)
        .unwrap();
    assert!(!snapshot.has_errors(), "{:?}", snapshot.diagnostics);
    let entries = vec!["work".to_owned(), "module#init".to_owned()];
    let prepared = hir::prepare_with(
        &snapshot,
        &hir::Options {
            roots: if closed {
                Roots::Entry(&entries)
            } else {
                Roots::EveryExport
            },
            provider: hir::Memory::ReferenceCounting,
            callbacks_checkpoint: false,
            ..hir::Options::new(
                nts_core::hir::backend::Backend::C,
                nts_core::hir::EntryUnwind::Terminal,
            )
        },
    )
    .unwrap();
    assert!(prepared.rejected.is_empty(), "{:?}", prepared.rejected);
    let emitted = nts_codegen_c::emit(&prepared.program, hir::native::NativeAbi::LP64);
    assert!(emitted.is_complete(), "{:?}", emitted.diagnostics);
    let dir = crate::scratch::ScratchDir::in_target("minimum");
    std::fs::write(dir.join("program.c"), emitted.writer.text()).unwrap();
    let mut sources = vec![dir.join("program.c").into_std_path_buf()];
    let mut definition_counts = [0; 3];
    for file in emitted.support_files() {
        let path = file.write(dir.as_std_path()).unwrap();
        observe_effective_counts(&path, file.contents, &mut definition_counts);
        if file.compiled {
            sources.push(path);
        }
    }
    assert_eq!(definition_counts, [1; 3], "one definition per count hook");
    let harness = std::fs::read_to_string(root.join("tooling/memory/harness.c")).unwrap();
    let harness = harness.replace(
        "  nts_collect_cycles();\n  size_t after",
        "  printf(\"effective-releases=%llu null-retains=%llu null-releases=%llu\\n\", towers_effective_count(), towers_null_retain_count(), towers_null_release_count());\n  nts_collect_cycles();\n  size_t after",
    );
    let declarations = "unsigned long long towers_effective_count(void);\nunsigned long long towers_null_retain_count(void);\nunsigned long long towers_null_release_count(void);\n";
    std::fs::write(dir.join("harness.c"), format!("{declarations}{harness}")).unwrap();
    let built = Command::new("clang")
        .args([
            "-std=c11",
            "-O2",
            "-DNTS_PROVIDER_RC",
            "-DNTS_COUNT_OPERATIONS",
            "-DNTS_POISON",
            "-I",
        ])
        .arg(&dir)
        .args(&sources)
        .arg(dir.join("harness.c"))
        .args(["-lm", "-o"])
        .arg(dir.join("run"))
        .output_with_runtime_objects()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new(dir.join("run")).output().unwrap();
    assert!(
        ran.status.success(),
        "{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    Counted {
        output: String::from_utf8(ran.stdout).unwrap(),
        prepared,
    }
}

fn observe_effective_counts(
    path: &std::path::Path,
    source: &str,
    definition_counts: &mut [usize; 3],
) {
    use std::borrow::Cow;

    // Test-only observation of effective changes, distinct from the
    // runtime's attempted-operation counters. Production is untouched.
    let release = "void nts_release(NtsHeader *object) {";
    let retain = "void nts_retain(NtsHeader *object) {";
    let reset = "void nts_counting_reset(void) {";
    let mut runtime = Cow::Borrowed(source);
    for ((definition, instrumentation), count) in [
        (release, " if(!object) towers_null_releases++; else if(object->reserved!=NTS_IMMORTAL && !(object->flags & NTS_DYING)) towers_effective++;"),
        (retain, " if(!object) towers_null_retains++;"),
        (reset, " towers_effective=0; towers_null_retains=0; towers_null_releases=0;"),
    ]
    .into_iter()
    .zip(definition_counts)
    {
        let hits = source.matches(definition).count();
        *count += hits;
        if hits > 0 {
            runtime = Cow::Owned(runtime.replace(definition, &format!("{definition}{instrumentation}")));
        }
    }
    if path
        .file_name()
        .is_some_and(|name| name == nts_codegen_c::RUNTIME_SOURCE_NAME)
    {
        let counters = "static unsigned long long towers_effective, towers_null_retains, towers_null_releases;\nunsigned long long towers_effective_count(void){return towers_effective;}\nunsigned long long towers_null_retain_count(void){return towers_null_retains;}\nunsigned long long towers_null_release_count(void){return towers_null_releases;}\n";
        runtime = Cow::Owned(format!("{counters}{runtime}"));
    }
    if let Cow::Owned(patched) = runtime {
        std::fs::write(path, patched).unwrap();
    }
}
