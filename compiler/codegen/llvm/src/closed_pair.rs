use std::fmt::Write as _;

use nts_codegen_common::release::CLOSED_PAIR_PROBE_PREFIX;
use nts_core::hir::{closed_pairs::Test, layout};

use super::{Emission, descriptor_name};

pub(super) fn write(out: &mut String, program: &Emission<'_>, index: usize) -> Option<String> {
    if !program
        .cycle_graph
        .cyclic
        .get(index)
        .copied()
        .unwrap_or(true)
    {
        return None;
    }
    let fields = &program.layouts[index].fields;
    let tests: Vec<_> = program
        .source
        .closed_pairs
        .for_layout(index)
        .iter()
        .copied()
        .filter(|test| match *test {
            Test::SelfEdge(_) => true,
            Test::Pair { peer, .. } => {
                let peer = &program.layouts[peer];
                program.identities.at(peer).distinct().is_empty()
                    && layout::place(&peer.fields).is_some()
            }
        })
        .collect();
    if tests.is_empty() {
        return None;
    }
    let end = tests.len();
    let offsets = layout::place(fields)?.offsets;
    let probe = format!(
        "{CLOSED_PAIR_PROBE_PREFIX}{}",
        descriptor_name(&program.layouts[index])
    );
    let _ = writeln!(out, "define internal ptr @{probe}(ptr %object) nounwind {{");
    let _ = writeln!(out, "entry:\n  br label %test0");
    for (at, test) in tests.into_iter().enumerate() {
        let next = at + 1;
        let field = match test {
            Test::SelfEdge(field) | Test::Pair { field, .. } => offsets[field],
        };
        let _ = writeln!(
            out,
            "test{at}:\n  %slot{at} = getelementptr i8, ptr %object, i64 {field}\n  %peer{at} = load ptr, ptr %slot{at}, align 8"
        );
        match test {
            Test::SelfEdge(_) => {
                let _ = writeln!(
                    out,
                    "  %self{at} = icmp eq ptr %peer{at}, %object\n  br i1 %self{at}, label %free{at}, label %test{next}\nfree{at}:\n  store ptr null, ptr %slot{at}, align 8\n  ret ptr %object"
                );
            }
            Test::Pair { peer, back, .. } => {
                let peer = &program.layouts[peer];
                let back = layout::place(&peer.fields)?.offsets[back];
                distinct(out, at, next, &descriptor_name(peer), back);
            }
        }
    }
    // The failed test branches to the fallthrough named by its index.
    let _ = writeln!(out, "test{end}:\n  ret ptr null\n}}");
    Some(probe)
}

fn distinct(out: &mut String, at: usize, next: usize, peer: &str, back: u32) {
    let pointer = layout::POINTER;
    let flags = layout::FLAGS_OFFSET;
    let dying = layout::DYING;
    let _ = writeln!(
        out,
        "  %nonnull{at} = icmp ne ptr %peer{at}, null
  %distinct{at} = icmp ne ptr %peer{at}, %object
  %candidate{at} = and i1 %nonnull{at}, %distinct{at}
  br i1 %candidate{at}, label %header{at}, label %test{next}
header{at}:
  %descriptor{at} = load ptr, ptr %peer{at}, align 8
  %layout{at} = icmp eq ptr %descriptor{at}, @nts_desc_{peer}
  %count_at{at} = getelementptr i8, ptr %peer{at}, i64 {pointer}
  %count{at} = load i64, ptr %count_at{at}, align 8
  %one{at} = icmp eq i64 %count{at}, 1
  %flags_at{at} = getelementptr i8, ptr %peer{at}, i64 {flags}
  %flags{at} = load i32, ptr %flags_at{at}, align 4
  %dying{at} = and i32 %flags{at}, {dying}
  %live{at} = icmp eq i32 %dying{at}, 0
  %counted{at} = and i1 %one{at}, %live{at}
  %eligible{at} = and i1 %layout{at}, %counted{at}
  br i1 %eligible{at}, label %back{at}, label %test{next}
back{at}:
  %back_at{at} = getelementptr i8, ptr %peer{at}, i64 {back}
  %owner{at} = load ptr, ptr %back_at{at}, align 8
  %reciprocal{at} = icmp eq ptr %owner{at}, %object
  br i1 %reciprocal{at}, label %free{at}, label %test{next}
free{at}:
  store ptr null, ptr %slot{at}, align 8
  store ptr null, ptr %back_at{at}, align 8
  ret ptr %peer{at}"
    );
}
