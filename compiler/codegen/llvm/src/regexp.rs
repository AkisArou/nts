//! Spell the literal continuation graph as LLVM control flow.

use super::runtime_call::{self, Operand, Site};
use super::{Platform, declaration};
use nts_codegen_common::regexp::{Pool, resume_points};
use nts_core::hir::regexp::{CharacterSet, Matcher, STICKY, Step};
use nts_diagnostics::Diagnostic;
use std::fmt::Write as _;

#[derive(Clone, Copy)]
struct Runtime<'a> {
    site: Site<'a>,
    platform: Platform,
}

impl Runtime<'_> {
    fn call(self, name: &str, operands: &[Operand<'_>]) -> Result<String, Diagnostic> {
        runtime_call::call(self.site, self.platform, name, operands)
    }

    fn find(self, from: &str, ranges: &str, count: usize) -> Result<String, Diagnostic> {
        self.call(
            "nts_regexp_find",
            &[
                Operand::new("ptr", "%data"),
                Operand::new("i32", "%length"),
                Operand::new("i32", "%wide"),
                Operand::new("i32", from),
                Operand::new("ptr", ranges),
                Operand::new("i32", count.to_string()),
            ],
        )
    }
}

pub(super) fn emit(
    out: &mut String,
    pool: &Pool<'_>,
    platform: Platform,
    site: Site<'_>,
) -> Result<(), Diagnostic> {
    if pool.iter().next().is_none() {
        return Ok(());
    }
    for helper in [
        "nts_regexp_advance_repeat",
        "nts_regexp_backtrack",
        "nts_regexp_begin_repeat",
        "nts_regexp_choice",
        "nts_regexp_find",
        "nts_regexp_repeat",
    ] {
        let line = declaration(helper, platform, false)
            .ok_or_else(|| site.refuse(&format!("no runtime declaration for {helper}")))?;
        let _ = writeln!(out, "{line}");
    }
    for (id, matcher) in pool.iter() {
        emit_matcher(out, id, matcher, Runtime { site, platform })?;
    }
    Ok(())
}

fn ranges(out: &mut String, id: usize, name: &str, set: &CharacterSet) -> String {
    if set.ranges().is_empty() {
        return "null".into();
    }
    let label = format!("@__nts_regexp_{id}_{name}");
    let data = set
        .ranges()
        .iter()
        .flat_map(|&(start, end)| [start, end])
        .map(|unit| format!("i32 {unit}"))
        .collect::<Vec<_>>()
        .join(", ");
    let _ = writeln!(
        out,
        "{label} = private unnamed_addr constant [{} x i32] [{data}], align 4",
        set.ranges().len() * 2
    );
    label
}

fn emit_matcher(
    out: &mut String,
    id: usize,
    matcher: &Matcher,
    runtime: Runtime<'_>,
) -> Result<(), Diagnostic> {
    let first = matcher
        .first
        .as_ref()
        .map(|set| (ranges(out, id, "first", set), set.ranges().len()));
    let required = matcher
        .required
        .as_ref()
        .map(|set| (ranges(out, id, "required", set), set.ranges().len()));
    let sticky = matcher.flags & STICKY != 0;
    let _ = writeln!(
        out,
        "define internal i64 @__nts_regexp_search_{id}(ptr %data, i32 %length, i32 %wide, i32 %from, ptr %scratch) {{"
    );
    let _ = writeln!(
        out,
        "entry:\n  %start = alloca i32, align 4\n  %at = alloca i32, align 4\n  %iswide = icmp ne i32 %wide, 0\n  store i32 %from, ptr %start, align 4"
    );
    if let Some((ranges, count)) = required {
        let call = runtime.find("%from", &ranges, count)?;
        let _ = writeln!(out, "  %required = {call}");
        let _ = writeln!(
            out,
            "  %missing = icmp eq i32 %required, %length\n  br i1 %missing, label %no_match, label %candidate"
        );
    } else {
        let _ = writeln!(out, "  br label %candidate");
    }
    let _ = writeln!(
        out,
        "candidate:\n  %candidate_at = load i32, ptr %start, align 4"
    );
    if let Some((ranges, count)) = first {
        let call = runtime.find("%candidate_at", &ranges, count)?;
        let _ = writeln!(out, "  %found = {call}");
        let _ = writeln!(out, "  %exhausted = icmp eq i32 %found, %length");
        let rejected = if sticky {
            let _ = writeln!(
                out,
                "  %skipped = icmp ne i32 %found, %candidate_at\n  %unusable = or i1 %exhausted, %skipped"
            );
            "%unusable"
        } else {
            "%exhausted"
        };
        let _ = writeln!(
            out,
            "  br i1 {rejected}, label %no_match, label %begin\nbegin:\n  store i32 %found, ptr %start, align 4\n  store i32 %found, ptr %at, align 4"
        );
    } else {
        let _ = writeln!(out, "  store i32 %candidate_at, ptr %at, align 4");
    }
    let _ = writeln!(out, "  br label %rx{}", matcher.entry);
    for (index, step) in matcher.steps.iter().enumerate() {
        let _ = writeln!(out, "rx{index}:");
        emit_step(out, index, step, runtime)?;
    }
    let _ = writeln!(out, "backtrack:");
    let resume = resume_points(matcher);
    if resume.is_empty() {
        let _ = writeln!(out, "  br label %advance");
    } else {
        let call = runtime.call("nts_regexp_backtrack", &[Operand::new("ptr", "%scratch")])?;
        let _ = writeln!(
            out,
            "  %choice = {call}\n  %restored = trunc i64 %choice to i32\n  store i32 %restored, ptr %at, align 4\n  %code = lshr i64 %choice, 32\n  %target = trunc i64 %code to i32\n  switch i32 %target, label %advance ["
        );
        for target in resume {
            let _ = writeln!(out, "    i32 {target}, label %rx{target}");
        }
        let _ = writeln!(out, "  ]");
    }
    let _ = writeln!(out, "advance:");
    if sticky {
        let _ = writeln!(out, "  br label %no_match");
    } else {
        let _ = writeln!(
            out,
            "  %previous = load i32, ptr %start, align 4\n  %more = icmp ult i32 %previous, %length\n  br i1 %more, label %next_candidate, label %no_match\nnext_candidate:\n  %next_at = add i32 %previous, 1\n  store i32 %next_at, ptr %start, align 4\n  br label %candidate"
        );
    }
    let _ = writeln!(out, "no_match:\n  ret i64 -1\n}}");
    let _ = writeln!(
        out,
        "@__nts_regexp_{id} = private constant {{ ptr, i32, i32 }} {{ ptr @__nts_regexp_search_{id}, i32 {}, i32 {} }}",
        matcher.repeat_slots, matcher.flags
    );
    Ok(())
}

fn emit_step(
    out: &mut String,
    i: usize,
    step: &Step,
    runtime: Runtime<'_>,
) -> Result<(), Diagnostic> {
    match step {
        Step::Accept => {
            let _ = writeln!(
                out,
                "  %match_start = load i32, ptr %start, align 4\n  %match_end = load i32, ptr %at, align 4\n  %start_wide = zext i32 %match_start to i64\n  %high = shl i64 %start_wide, 32\n  %low = zext i32 %match_end to i64\n  %span = or i64 %high, %low\n  ret i64 %span"
            );
        }
        Step::Consume { set, next } => emit_consume(out, i, set, *next),
        Step::Assert { end, next } => {
            let limit = if *end { "%length" } else { "0" };
            let _ = writeln!(
                out,
                "  %pos{i} = load i32, ptr %at, align 4\n  %assert{i} = icmp eq i32 %pos{i}, {limit}\n  br i1 %assert{i}, label %rx{next}, label %backtrack"
            );
        }
        Step::Choice { first, second } => {
            let call = runtime.call(
                "nts_regexp_choice",
                &[
                    Operand::new("ptr", "%scratch"),
                    Operand::new("i32", second.to_string()),
                    Operand::new("i32", format!("%pos{i}")),
                ],
            )?;
            let _ = writeln!(
                out,
                "  %pos{i} = load i32, ptr %at, align 4\n  {call}\n  br label %rx{first}"
            );
        }
        Step::BeginRepeat { slot, next } => {
            let call = runtime.call(
                "nts_regexp_begin_repeat",
                &[
                    Operand::new("ptr", "%scratch"),
                    Operand::new("i32", slot.to_string()),
                ],
            )?;
            let _ = writeln!(out, "  {call}\n  br label %rx{next}");
        }
        Step::Repeat {
            slot,
            min,
            max,
            greedy,
            body,
            next,
        } => {
            let max = max.map_or_else(|| "-1".into(), |value| value.to_string());
            let greedy = u8::from(*greedy);
            let call = runtime.call(
                "nts_regexp_repeat",
                &[
                    Operand::new("ptr", "%scratch"),
                    Operand::new("i32", slot.to_string()),
                    Operand::new("i32", format!("%pos{i}")),
                    Operand::new("i32", min.to_string()),
                    Operand::new("i64", max),
                    Operand::new("i32", body.to_string()),
                    Operand::new("i32", next.to_string()),
                    Operand::new("i32", greedy.to_string()),
                ],
            )?;
            let _ = writeln!(
                out,
                "  %pos{i} = load i32, ptr %at, align 4\n  %path{i} = {call}\n  %repeat{i} = icmp eq i32 %path{i}, {body}\n  br i1 %repeat{i}, label %rx{body}, label %rx{next}"
            );
        }
        Step::AdvanceRepeat { slot, min, next } => {
            let call = runtime.call(
                "nts_regexp_advance_repeat",
                &[
                    Operand::new("ptr", "%scratch"),
                    Operand::new("i32", slot.to_string()),
                    Operand::new("i32", format!("%pos{i}")),
                    Operand::new("i32", min.to_string()),
                ],
            )?;
            let _ = writeln!(
                out,
                "  %pos{i} = load i32, ptr %at, align 4\n  %progress{i} = {call}\n  %continue{i} = icmp ne i32 %progress{i}, 0\n  br i1 %continue{i}, label %rx{next}, label %backtrack"
            );
        }
    }
    Ok(())
}

fn emit_consume(out: &mut String, i: usize, set: &CharacterSet, next: usize) {
    if set.ranges().is_empty() {
        let _ = writeln!(out, "  br label %backtrack");
        return;
    }
    let _ = writeln!(
        out,
        "  %pos{i} = load i32, ptr %at, align 4\n  %in_bounds{i} = icmp ult i32 %pos{i}, %length\n  br i1 %in_bounds{i}, label %read{i}, label %backtrack\nread{i}:\n  %index{i} = zext i32 %pos{i} to i64\n  br i1 %iswide, label %wide{i}, label %narrow{i}"
    );
    for (label, ty, align) in [("wide", "i16", 2), ("narrow", "i8", 1)] {
        let _ = writeln!(
            out,
            "{label}{i}:\n  %{label}_ptr{i} = getelementptr {ty}, ptr %data, i64 %index{i}\n  %{label}_raw{i} = load {ty}, ptr %{label}_ptr{i}, align {align}\n  %{label}_unit{i} = zext {ty} %{label}_raw{i} to i32\n  br label %class{i}"
        );
    }
    let _ = writeln!(
        out,
        "class{i}:\n  %unit{i} = phi i32 [ %wide_unit{i}, %wide{i} ], [ %narrow_unit{i}, %narrow{i} ]"
    );
    let mut matched = "false".to_owned();
    for (range, &(start, end)) in set.ranges().iter().enumerate() {
        let hit = format!("%hit{i}_{range}");
        if end == start + 1 {
            let _ = writeln!(out, "  {hit} = icmp eq i32 %unit{i}, {start}");
        } else {
            let _ = writeln!(
                out,
                "  %from{i}_{range} = sub i32 %unit{i}, {start}\n  {hit} = icmp ult i32 %from{i}_{range}, {}",
                end - start
            );
        }
        let either = format!("%any{i}_{range}");
        let _ = writeln!(out, "  {either} = or i1 {matched}, {hit}");
        matched = either;
    }
    let _ = writeln!(
        out,
        "  br i1 {matched}, label %consume{i}, label %backtrack\nconsume{i}:\n  %following{i} = add i32 %pos{i}, 1\n  store i32 %following{i}, ptr %at, align 4\n  br label %rx{next}"
    );
}
