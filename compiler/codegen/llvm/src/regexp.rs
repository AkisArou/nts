//! Spell the literal continuation graph as LLVM control flow.

use super::runtime_call::{self, Operand, Site};
use super::{Platform, declaration};
use nts_codegen_common::regexp::{Automaton, Membership, Pool, State, Table, resume_points};
use nts_core::hir::regexp::{CharacterSet, Matcher, STICKY, Step, UNIT_END};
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

    fn find(self, from: &str, table: usize) -> Result<String, Diagnostic> {
        self.call(
            "nts_regexp_find",
            &[
                Operand::new("ptr", "%data"),
                Operand::new("i32", "%length"),
                Operand::new("i32", "%wide"),
                Operand::new("i32", from),
                Operand::new("ptr", format!("@__nts_regexp_set_{table}")),
            ],
        )
    }
}

pub(super) fn emit(
    out: &mut String,
    pool: &Pool<'_>,
    literals: &nts_codegen_common::literals::Pool,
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
    ]
    .into_iter()
    .chain(pool.capture_helpers())
    {
        let line = declaration(helper, platform, false)
            .ok_or_else(|| site.refuse(&format!("no runtime declaration for {helper}")))?;
        let _ = writeln!(out, "{line}");
    }
    for (id, table) in pool.tables() {
        emit_table(out, id, &table);
    }
    for table in pool.fold_tables() {
        let ty = "{ i32, i32, i32, i32 }";
        let entries = table
            .ranges
            .iter()
            .map(|range| {
                format!(
                    "{ty} {{ i32 {}, i32 {}, i32 {}, i32 {} }}",
                    range.first, range.last, range.delta, range.step
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            out,
            "@{} = private unnamed_addr constant [{} x {ty}] [{entries}], align 4",
            table.symbol,
            table.ranges.len()
        );
    }
    for (id, matcher) in pool.iter() {
        emit_matcher(out, pool, id, matcher, Runtime { site, platform })?;
        emit_constant(out, id, matcher, literals.string(&matcher.display_text()));
    }
    Ok(())
}

/// A set's bitmap, its supplementary ranges with their bisection, and, for
/// a prefilter, the runtime's `NtsRegExpSet` over them.
fn emit_table(out: &mut String, id: usize, table: &Table) {
    let name = format!("@__nts_regexp_set_{id}");
    let list = |values: Vec<String>| values.join(", ");
    let _ = writeln!(
        out,
        "{name}_pages = private unnamed_addr constant [256 x i8] [{}], align 1",
        list(
            table
                .pages
                .iter()
                .map(|page| format!("i8 {page}"))
                .collect()
        )
    );
    let _ = writeln!(
        out,
        "{name}_blocks = private unnamed_addr constant [{} x i64] [{}], align 8",
        table.blocks.len() * 4,
        list(
            table
                .blocks
                .iter()
                .flatten()
                .map(|word| format!("i64 {}", word.cast_signed()))
                .collect()
        )
    );
    if !table.supplementary.is_empty() {
        let _ = writeln!(
            out,
            "{name}_supplementary = private unnamed_addr constant [{} x i32] [{}], align 4",
            table.supplementary.len() * 2,
            list(
                table
                    .supplementary
                    .iter()
                    .flat_map(|&(start, end)| [start, end])
                    .map(|point| format!("i32 {point}"))
                    .collect()
            )
        );
        emit_supplementary_has(out, &name, table.supplementary.len());
    }
    if !table.prefilter {
        return;
    }
    let mut needles = table.needles.clone().unwrap_or_default();
    needles.resize(4, 0);
    let _ = writeln!(
        out,
        "{name} = private unnamed_addr constant {{ ptr, ptr, i8, [4 x i8] }} {{ ptr {name}_pages, ptr {name}_blocks, i8 {}, [4 x i8] [{}] }}, align 8",
        table.needles.as_ref().map_or(5, Vec::len),
        list(needles.iter().map(|byte| format!("i8 {byte}")).collect())
    );
}

/// `{name}_has(point)`: whether a code point at 0x10000 or above is in the
/// set's `count` supplementary pairs. It finds the last pair starting at or
/// before `point` by bisection, and is inlined into each test.
fn emit_supplementary_has(out: &mut String, name: &str, count: usize) {
    let _ = writeln!(
        out,
        "define internal i1 {name}_has(i32 %point) alwaysinline nounwind willreturn memory(none) {{\nentry:\n  br label %halve\nhalve:\n  %base = phi i32 [ 0, %entry ], [ %next_base, %narrow ]\n  %count = phi i32 [ {count}, %entry ], [ %next_count, %narrow ]\n  %more = icmp ugt i32 %count, 1\n  br i1 %more, label %narrow, label %found\nnarrow:\n  %half = lshr i32 %count, 1\n  %middle = add i32 %base, %half\n  %middle_slot = shl i32 %middle, 1\n  %middle_index = zext i32 %middle_slot to i64\n  %middle_ptr = getelementptr i32, ptr {name}_supplementary, i64 %middle_index\n  %middle_start = load i32, ptr %middle_ptr, align 4\n  %above = icmp uge i32 %point, %middle_start\n  %next_base = select i1 %above, i32 %middle, i32 %base\n  %next_count = sub i32 %count, %half\n  br label %halve\nfound:\n  %slot = shl i32 %base, 1\n  %slot_index = zext i32 %slot to i64\n  %start_ptr = getelementptr i32, ptr {name}_supplementary, i64 %slot_index\n  %start = load i32, ptr %start_ptr, align 4\n  %end_ptr = getelementptr i32, ptr %start_ptr, i64 1\n  %end = load i32, ptr %end_ptr, align 4\n  %from_start = icmp uge i32 %point, %start\n  %before_end = icmp ult i32 %point, %end\n  %member = and i1 %from_start, %before_end\n  ret i1 %member\n}}"
    );
}

/// Whether the units at `lead` and `trail` (i32 values, both in bounds of a
/// wide subject) are a lead and a trail surrogate; defines `%{tag}_pair`.
fn pair_at(out: &mut String, tag: &str, lead: &str, trail: &str) {
    for (part, index, bits) in [("lead", lead, 55296), ("trail", trail, 56320)] {
        let _ = writeln!(
            out,
            "  %{tag}_{part}_index = zext i32 {index} to i64\n  %{tag}_{part}_ptr = getelementptr i16, ptr %data, i64 %{tag}_{part}_index\n  %{tag}_{part}_raw = load i16, ptr %{tag}_{part}_ptr, align 2\n  %{tag}_{part}_unit = zext i16 %{tag}_{part}_raw to i32\n  %{tag}_{part}_bits = and i32 %{tag}_{part}_unit, 64512\n  %{tag}_{part}_is = icmp eq i32 %{tag}_{part}_bits, {bits}"
        );
    }
    let _ = writeln!(
        out,
        "  %{tag}_pair = and i1 %{tag}_lead_is, %{tag}_trail_is"
    );
}

fn emit_matcher(
    out: &mut String,
    pool: &Pool<'_>,
    id: usize,
    matcher: &Matcher,
    runtime: Runtime<'_>,
) -> Result<(), Diagnostic> {
    let unicode = matcher.unicode();
    let automaton = pool.automaton(id);
    let _ = writeln!(
        out,
        "define internal i64 @__nts_regexp_search_{id}(ptr %data, i32 %length, i32 %wide, i32 %from, ptr %scratch) {{"
    );
    if matcher.matches_nothing() {
        let _ = writeln!(out, "entry:\n  ret i64 -1\n}}");
        return Ok(());
    }
    // The search's two positions, variables the optimizer keeps in registers.
    let _ = writeln!(
        out,
        "entry:\n  {}\n  {}\n  %iswide = icmp ne i32 %wide, 0\n  store i32 %from, ptr %start, align 4",
        crate::frames::register("%start", "i32", 4),
        crate::frames::register("%at", "i32", 4),
    );
    if automaton.is_some_and(|automaton| automaton.remembers_end) {
        let _ = writeln!(
            out,
            "  {}\n  store i64 -1, ptr %saved_end, align 8",
            crate::frames::register("%saved_end", "i64", 8)
        );
    }
    if let Some(automaton) = automaton.filter(|automaton| automaton.shared_entry) {
        let _ = writeln!(
            out,
            "  {}",
            crate::frames::register("%dispatch_unit", "i32", 4)
        );
        if automaton.states[0].decodes {
            let _ = writeln!(
                out,
                "  {}",
                crate::frames::register("%dispatch_step", "i32", 4)
            );
        }
    }
    if unicode {
        // A search under `u` that starts inside a surrogate pair starts at
        // its lead, as node does.
        let _ = writeln!(
            out,
            "  %from_positive = icmp ugt i32 %from, 0\n  %from_inside = icmp ult i32 %from, %length\n  %from_units = and i1 %iswide, %from_positive\n  %from_guard = and i1 %from_units, %from_inside\n  br i1 %from_guard, label %from_read, label %started\nfrom_read:\n  %from_before = sub i32 %from, 1"
        );
        pair_at(out, "from", "%from_before", "%from");
        let _ = writeln!(
            out,
            "  br i1 %from_pair, label %from_back, label %started\nfrom_back:\n  store i32 %from_before, ptr %start, align 4\n  br label %started\nstarted:"
        );
    }
    let _ = writeln!(out, "  %origin = load i32, ptr %start, align 4");
    if let Some(automaton) = automaton {
        emit_automaton(out, pool, matcher, automaton, runtime)?;
        return Ok(());
    }
    emit_continuations(out, pool, (id, matcher), runtime)
}

fn emit_continuations(
    out: &mut String,
    pool: &Pool<'_>,
    (id, matcher): (usize, &Matcher),
    runtime: Runtime<'_>,
) -> Result<(), Diagnostic> {
    if let Some(set) = &matcher.required {
        let call = runtime.find("%origin", pool.table(set))?;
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
    emit_candidate(out, pool, matcher, runtime)?;
    let _ = writeln!(out, "  br label %rx{}", matcher.entry);
    let reachable = pool.pruned_reach(id);
    for (index, step) in matcher.steps.iter().enumerate() {
        if reachable.is_none_or(|walk| walk.steps.contains(&index)) {
            let _ = writeln!(out, "rx{index}:");
            emit_step(out, pool, matcher, index, step, runtime)?;
        }
    }
    let _ = writeln!(out, "backtrack:");
    let whole = reachable.is_none().then(|| resume_points(matcher));
    let resume = reachable
        .map(|walk| &walk.resumes)
        .or(whole.as_ref())
        .expect("resume targets");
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
    emit_advance(out, matcher.flags & STICKY != 0, matcher.unicode());
    let _ = writeln!(out, "no_match:\n  ret i64 -1\n}}");
    Ok(())
}

/// The runtime's `NtsRegExpMatcher` for search `id`.
fn emit_constant(out: &mut String, id: usize, matcher: &Matcher, text: usize) {
    let _ = writeln!(
        out,
        "@__nts_regexp_{id} = private constant {{ ptr, i32, i32, ptr }} {{ ptr @__nts_regexp_search_{id}, i32 {}, i32 {}, ptr @nts_str_{text} }}",
        matcher.state_slots, matcher.flags
    );
}

/// The search's next start: the first unit the `first` prefilter finds, or
/// the start itself.
fn emit_candidate(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    runtime: Runtime<'_>,
) -> Result<(), Diagnostic> {
    let sticky = matcher.flags & STICKY != 0;
    let unicode = matcher.unicode();
    if let Some(set) = &matcher.first {
        let call = runtime.find("%candidate_at", pool.table(set))?;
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
            "  br i1 {rejected}, label %no_match, label %begin\nbegin:"
        );
        if unicode {
            // The first unit found is a trail whose lead is not a start: no
            // match starts inside the pair.
            let _ = writeln!(
                out,
                "  %found_after = icmp ugt i32 %found, %candidate_at\n  %found_guard = and i1 %iswide, %found_after\n  br i1 %found_guard, label %found_read, label %found_start\nfound_read:\n  %found_before = sub i32 %found, 1"
            );
            pair_at(out, "found", "%found_before", "%found");
            let _ = writeln!(
                out,
                "  br i1 %found_pair, label %found_skip, label %found_start\nfound_skip:\n  %found_next = add i32 %found, 1\n  store i32 %found_next, ptr %start, align 4\n  br label %candidate\nfound_start:"
            );
        }
        let _ = writeln!(
            out,
            "  store i32 %found, ptr %start, align 4\n  store i32 %found, ptr %at, align 4"
        );
    } else {
        let _ = writeln!(out, "  store i32 %candidate_at, ptr %at, align 4");
    }
    Ok(())
}

/// After a failed start: the next one, past a whole code point under `u`.
fn emit_advance(out: &mut String, sticky: bool, unicode: bool) {
    if sticky {
        let _ = writeln!(out, "  br label %no_match");
    } else {
        let _ = writeln!(
            out,
            "  %previous = load i32, ptr %start, align 4\n  %more = icmp ult i32 %previous, %length\n  br i1 %more, label %next_candidate, label %no_match\nnext_candidate:\n  %next_at = add i32 %previous, 1"
        );
        if unicode {
            // AdvanceStringIndex: past a whole surrogate pair.
            let _ = writeln!(
                out,
                "  %next_inside = icmp ult i32 %next_at, %length\n  %next_guard = and i1 %iswide, %next_inside\n  br i1 %next_guard, label %next_read, label %next_one\nnext_read:"
            );
            pair_at(out, "next", "%previous", "%next_at");
            let _ = writeln!(
                out,
                "  br i1 %next_pair, label %next_two, label %next_one\nnext_two:\n  %after_pair = add i32 %previous, 2\n  store i32 %after_pair, ptr %start, align 4\n  br label %candidate\nnext_one:"
            );
        }
        let _ = writeln!(
            out,
            "  store i32 %next_at, ptr %start, align 4\n  br label %candidate"
        );
    }
}

fn emit_step(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    i: usize,
    step: &Step,
    runtime: Runtime<'_>,
) -> Result<(), Diagnostic> {
    match step {
        Step::Accept => {
            let _ = writeln!(
                out,
                "  %match_end = load i32, ptr %at, align 4\n  %end = zext i32 %match_end to i64\n  ret i64 %end"
            );
        }
        Step::Consume { set, next } => emit_consume(out, pool, matcher, i, set, *next),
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
        Step::Capture { .. } | Step::ClearCaptures { .. } | Step::Backreference { .. } => {
            emit_capture_step(out, pool, matcher, i, step, runtime)?;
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

fn emit_capture_step(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    i: usize,
    step: &Step,
    runtime: Runtime<'_>,
) -> Result<(), Diagnostic> {
    let scratch = Operand::new("ptr", "%scratch");
    match step {
        Step::Capture { slot, start, next } => {
            let call = runtime.call(
                "nts_regexp_capture",
                &[
                    scratch,
                    Operand::new("i32", slot.to_string()),
                    Operand::new("i32", format!("%pos{i}")),
                    Operand::new("i32", u8::from(*start).to_string()),
                ],
            )?;
            let _ = writeln!(
                out,
                "  %pos{i} = load i32, ptr %at, align 4\n  {call}\n  br label %rx{next}"
            );
        }
        Step::ClearCaptures { slots, next } => {
            let call = runtime.call(
                "nts_regexp_clear_captures",
                &[
                    scratch,
                    Operand::new("i32", slots.start.to_string()),
                    Operand::new("i32", slots.end.to_string()),
                ],
            )?;
            let _ = writeln!(out, "  {call}\n  br label %rx{next}");
        }
        Step::Backreference { slot, next } => {
            let mut args = vec![
                scratch,
                Operand::new("i32", slot.to_string()),
                Operand::new("ptr", "%data"),
                Operand::new("i32", "%length"),
                Operand::new("i32", "%wide"),
                Operand::new("i32", format!("%pos{i}")),
                Operand::new("i32", u8::from(matcher.unicode()).to_string()),
            ];
            let helper = if let Some(table) = pool.folding_for(matcher) {
                args.push(Operand::new("ptr", format!("@{}", table.symbol)));
                args.push(Operand::new("i32", table.ranges.len().to_string()));
                "nts_regexp_backreference_folded"
            } else {
                "nts_regexp_backreference"
            };
            let call = runtime.call(helper, &args)?;
            let _ = writeln!(
                out,
                "  %pos{i} = load i32, ptr %at, align 4\n  %end{i} = {call}\n  %failed{i} = icmp eq i64 %end{i}, -1\n  br i1 %failed{i}, label %backtrack, label %reference{i}\nreference{i}:\n  %after{i} = trunc i64 %end{i} to i32\n  store i32 %after{i}, ptr %at, align 4\n  br label %rx{next}"
            );
        }
        _ => unreachable!("a capture step"),
    }
    Ok(())
}

fn emit_consume(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    i: usize,
    set: &CharacterSet,
    next: usize,
) {
    if set.ranges().is_empty() {
        let _ = writeln!(out, "  br label %backtrack");
        return;
    }
    let decodes = matcher.decodes(set);
    let tag = i.to_string();
    emit_read(out, &tag, decodes, "backtrack");
    emit_member(
        out,
        pool,
        set,
        (&tag, &format!("%unit{i}"), decodes),
        (&format!("consume{i}"), "backtrack"),
    );
    let step = if decodes {
        format!("%step{i}")
    } else {
        "1".to_owned()
    };
    let _ = writeln!(
        out,
        "consume{i}:\n  %following{i} = add i32 %pos{i}, {step}\n  store i32 %following{i}, ptr %at, align 4\n  br label %rx{next}"
    );
}

fn emit_read(out: &mut String, i: &str, decodes: bool, miss: &str) {
    let _ = writeln!(
        out,
        "  %pos{i} = load i32, ptr %at, align 4\n  %in_bounds{i} = icmp ult i32 %pos{i}, %length\n  br i1 %in_bounds{i}, label %read{i}, label %{miss}\nread{i}:\n  %index{i} = zext i32 %pos{i} to i64\n  br i1 %iswide, label %wide{i}, label %narrow{i}"
    );
    for (label, ty, align) in [("wide", "i16", 2), ("narrow", "i8", 1)] {
        let _ = writeln!(
            out,
            "{label}{i}:\n  %{label}_ptr{i} = getelementptr {ty}, ptr %data, i64 %index{i}\n  %{label}_raw{i} = load {ty}, ptr %{label}_ptr{i}, align {align}\n  %{label}_unit{i} = zext {ty} %{label}_raw{i} to i32"
        );
        if decodes && label == "wide" {
            // Under `u`, a lead followed by a trail is one code point.
            let _ = writeln!(
                out,
                "  %lead_bits{i} = and i32 %wide_unit{i}, 64512\n  %is_lead{i} = icmp eq i32 %lead_bits{i}, 55296\n  %after{i} = add i32 %pos{i}, 1\n  %has_after{i} = icmp ult i32 %after{i}, %length\n  %maybe_pair{i} = and i1 %is_lead{i}, %has_after{i}\n  br i1 %maybe_pair{i}, label %trail{i}, label %class{i}\ntrail{i}:\n  %trail_index{i} = zext i32 %after{i} to i64\n  %trail_ptr{i} = getelementptr i16, ptr %data, i64 %trail_index{i}\n  %trail_raw{i} = load i16, ptr %trail_ptr{i}, align 2\n  %trail_unit{i} = zext i16 %trail_raw{i} to i32\n  %trail_bits{i} = and i32 %trail_unit{i}, 64512\n  %is_trail{i} = icmp eq i32 %trail_bits{i}, 56320\n  %high{i} = sub i32 %wide_unit{i}, 55296\n  %high_shifted{i} = shl i32 %high{i}, 10\n  %low{i} = sub i32 %trail_unit{i}, 56320\n  %offset{i} = add i32 %high_shifted{i}, %low{i}\n  %paired{i} = add i32 %offset{i}, 65536\n  %point{i} = select i1 %is_trail{i}, i32 %paired{i}, i32 %wide_unit{i}\n  %pair_step{i} = select i1 %is_trail{i}, i32 2, i32 1"
            );
        }
        let _ = writeln!(out, "  br label %class{i}");
    }
    let _ = writeln!(out, "class{i}:");
    if decodes {
        let _ = writeln!(
            out,
            "  %unit{i} = phi i32 [ %wide_unit{i}, %wide{i} ], [ %point{i}, %trail{i} ], [ %narrow_unit{i}, %narrow{i} ]\n  %step{i} = phi i32 [ 1, %wide{i} ], [ %pair_step{i}, %trail{i} ], [ 1, %narrow{i} ]"
        );
    } else {
        let _ = writeln!(
            out,
            "  %unit{i} = phi i32 [ %wide_unit{i}, %wide{i} ], [ %narrow_unit{i}, %narrow{i} ]"
        );
    }
}

fn emit_member(
    out: &mut String,
    pool: &Pool<'_>,
    set: &CharacterSet,
    (i, unit, decodes): (&str, &str, bool),
    (hit_label, miss_label): (&str, &str),
) {
    match pool.membership(set) {
        Membership::Ranges(ranges) => {
            let mut any = "false".to_owned();
            for (index, &(start, end)) in ranges.iter().enumerate() {
                let hit = format!("%hit{i}_{index}");
                if end == start + 1 {
                    let _ = writeln!(out, "  {hit} = icmp eq i32 {unit}, {start}");
                } else {
                    let _ = writeln!(
                        out,
                        "  %from{i}_{index} = sub i32 {unit}, {start}\n  {hit} = icmp ult i32 %from{i}_{index}, {}",
                        end - start
                    );
                }
                let either = format!("%any{i}_{index}");
                let _ = writeln!(out, "  {either} = or i1 {any}, {hit}");
                any = either;
            }
            let _ = writeln!(
                out,
                "  br i1 {any}, label %{hit_label}, label %{miss_label}"
            );
        }
        Membership::Table(table) => {
            let set_name = format!("@__nts_regexp_set_{table}");
            if decodes {
                // A supplementary point is outside the bitmap.
                let _ = writeln!(
                    out,
                    "  %bmp{i} = icmp ult i32 {unit}, 65536\n  br i1 %bmp{i}, label %bits{i}, label %beyond{i}\nbeyond{i}:"
                );
                if set.end() > UNIT_END {
                    let _ = writeln!(
                        out,
                        "  %supplementary{i} = call i1 @__nts_regexp_set_{table}_has(i32 {unit})\n  br i1 %supplementary{i}, label %{hit_label}, label %{miss_label}"
                    );
                } else {
                    let _ = writeln!(out, "  br label %{miss_label}");
                }
                let _ = writeln!(out, "bits{i}:");
            }
            let _ = writeln!(
                out,
                "  %page{i} = lshr i32 {unit}, 8\n  %page_index{i} = zext i32 %page{i} to i64\n  %page_ptr{i} = getelementptr i8, ptr {set_name}_pages, i64 %page_index{i}\n  %block{i} = load i8, ptr %page_ptr{i}, align 1\n  %block_wide{i} = zext i8 %block{i} to i32\n  %block_base{i} = shl i32 %block_wide{i}, 2\n  %quarter_raw{i} = lshr i32 {unit}, 6\n  %quarter{i} = and i32 %quarter_raw{i}, 3\n  %word_index{i} = or i32 %block_base{i}, %quarter{i}\n  %word_index_wide{i} = zext i32 %word_index{i} to i64\n  %word_ptr{i} = getelementptr i64, ptr {set_name}_blocks, i64 %word_index_wide{i}\n  %word{i} = load i64, ptr %word_ptr{i}, align 8\n  %bit{i} = and i32 {unit}, 63\n  %bit_wide{i} = zext i32 %bit{i} to i64\n  %shifted{i} = lshr i64 %word{i}, %bit_wide{i}\n  %member{i} = trunc i64 %shifted{i} to i1\n  br i1 %member{i}, label %{hit_label}, label %{miss_label}"
            );
        }
    }
}

fn emit_automaton(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    automaton: &Automaton,
    runtime: Runtime<'_>,
) -> Result<(), Diagnostic> {
    if let Some(set) = &matcher.required {
        let call = runtime.find("%origin", pool.table(set))?;
        let _ = writeln!(
            out,
            "  %required = {call}\n  %missing = icmp eq i32 %required, %length\n  br i1 %missing, label %no_match, label %scan_start\nscan_start:"
        );
    }
    let _ = writeln!(
        out,
        "  store i32 %origin, ptr %at, align 4\n  br label %rx0"
    );
    for (index, state) in automaton.states.iter().enumerate() {
        let _ = writeln!(out, "rx{index}:");
        if index == 0
            && state.searches()
            && let Some(set) = &matcher.first
        {
            let call = runtime.find("%scan_at", pool.table(set))?;
            let _ = writeln!(
                out,
                "  br i1 %iswide, label %scan_read, label %scan_byte\nscan_byte:\n  %scan_at = load i32, ptr %at, align 4\n  %scan_found = {call}\n  store i32 %scan_found, ptr %at, align 4\n  br label %scan_read\nscan_read:"
            );
        }
        emit_state(out, pool, matcher, (index, state), automaton);
    }
    if automaton.remembers_end {
        let _ = writeln!(
            out,
            "saved_match:\n  %saved = load i64, ptr %saved_end, align 8\n  ret i64 %saved"
        );
    }
    let _ = writeln!(out, "no_match:\n  ret i64 -1\n}}");
    Ok(())
}

fn emit_state(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    (index, state): (usize, &State),
    automaton: &Automaton,
) {
    let end = if state.accepts() {
        format!("accept{index}")
    } else if automaton.remembers_end && !state.searches() {
        "saved_match".into()
    } else {
        "no_match".into()
    };
    if state.edges.is_empty() {
        let target = if state.restarts() { "rx0" } else { &end };
        let _ = writeln!(out, "  br label %{target}");
    } else {
        emit_state_read(
            out,
            pool,
            matcher,
            (index, state),
            &end,
            index == 0 && automaton.shared_entry,
        );
    }
    if state.accepts() {
        let _ = writeln!(
            out,
            "accept{index}:\n  %end{index} = load i32, ptr %at, align 4\n  %result{index} = zext i32 %end{index} to i64\n  ret i64 %result{index}"
        );
    }
}

fn emit_state_read(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    (index, state): (usize, &State),
    end: &str,
    entry_dispatch: bool,
) {
    let index = index.to_string();
    emit_read(out, &index, state.decodes, end);
    if entry_dispatch {
        emit_jump_to_entry(out, &index, state.decodes);
        let _ = writeln!(
            out,
            "entry_dispatch:\n  %pose = load i32, ptr %at, align 4\n  %unite = load i32, ptr %dispatch_unit, align 4"
        );
        if state.decodes {
            let _ = writeln!(out, "  %stepe = load i32, ptr %dispatch_step, align 4");
        }
        emit_state_edges(out, pool, matcher, ("e", state), end);
    } else {
        emit_state_edges(out, pool, matcher, (&index, state), end);
    }
}

fn emit_jump_to_entry(out: &mut String, tag: &str, decodes: bool) {
    let _ = writeln!(out, "  store i32 %unit{tag}, ptr %dispatch_unit, align 4");
    if decodes {
        let _ = writeln!(out, "  store i32 %step{tag}, ptr %dispatch_step, align 4");
    }
    let _ = writeln!(out, "  br label %entry_dispatch");
}

fn emit_state_edges(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    (i, state): (&str, &State),
    end: &str,
) {
    let decodes = state.decodes;
    if state.remembers_end() {
        let _ = writeln!(
            out,
            "  %mark{i} = zext i32 %pos{i} to i64\n  store i64 %mark{i}, ptr %saved_end, align 8"
        );
    }
    let stride = if decodes {
        format!("%step{i}")
    } else {
        "1".into()
    };
    let _ = writeln!(out, "  %after_unit{i} = add i32 %pos{i}, {stride}");
    let scan = format!("resume_scan{i}");
    let miss = if state.searches() { &scan } else { end };
    for (j, edge) in state.edges.iter().enumerate() {
        let tag = format!("{i}_{j}");
        let target = format!("take{tag}");
        let otherwise = format!("test{i}_{}", j + 1);
        let last = j + 1 == state.edges.len();
        emit_member(
            out,
            pool,
            &edge.set,
            (&tag, &format!("%unit{i}"), decodes),
            (&target, if last { miss } else { &otherwise }),
        );
        let _ = writeln!(
            out,
            "{target}:\n  store i32 %after_unit{i}, ptr %at, align 4\n  br label %rx{}",
            edge.target
        );
        if !last {
            let _ = writeln!(out, "{otherwise}:");
        }
    }
    if state.searches() {
        let _ = writeln!(out, "resume_scan{i}:");
        if state.restarts() {
            emit_jump_to_entry(out, i, decodes);
        } else {
            emit_scan_miss(out, i, matcher.unicode() && !decodes);
        }
    }
}

fn emit_scan_miss(out: &mut String, i: &str, unresolved_pair: bool) {
    if unresolved_pair {
        let _ = writeln!(
            out,
            "  %lead_mask{i} = and i32 %unit{i}, 64512\n  %lead_unit{i} = icmp eq i32 %lead_mask{i}, 55296\n  %next_in_bounds{i} = icmp ult i32 %after_unit{i}, %length\n  %pair_in_bounds{i} = and i1 %lead_unit{i}, %next_in_bounds{i}\n  br i1 %pair_in_bounds{i}, label %check_pair{i}, label %skip_one{i}\ncheck_pair{i}:"
        );
        // A unit in the lead range already proves the subject is wide.
        let _ = writeln!(
            out,
            "  %after_index{i} = zext i32 %after_unit{i} to i64\n  %after_ptr{i} = getelementptr i16, ptr %data, i64 %after_index{i}\n  %after_raw{i} = load i16, ptr %after_ptr{i}, align 2\n  %after_mask{i} = and i16 %after_raw{i}, -1024\n  %after_is_trail{i} = icmp eq i16 %after_mask{i}, -9216\n  %skip_trail{i} = zext i1 %after_is_trail{i} to i32\n  %after_char{i} = add i32 %after_unit{i}, %skip_trail{i}\n  store i32 %after_char{i}, ptr %at, align 4\n  br label %rx0\nskip_one{i}:"
        );
    }
    let _ = writeln!(
        out,
        "  store i32 %after_unit{i}, ptr %at, align 4\n  br label %rx0"
    );
}
