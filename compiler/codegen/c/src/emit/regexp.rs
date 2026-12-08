//! Spell the literal continuation graph as C control flow.

use nts_codegen_common::regexp::{Pool, resume_points};
use nts_core::hir::regexp::{CharacterSet, Matcher, STICKY, Step};
use std::fmt::Write as _;

pub(super) fn emit(pool: &Pool<'_>) -> String {
    let mut out = String::new();
    for (id, matcher) in pool.iter() {
        emit_matcher(&mut out, id, matcher);
    }
    out
}

fn ranges(out: &mut String, id: usize, name: &str, set: &CharacterSet) -> String {
    if set.ranges().is_empty() {
        return "NULL".into();
    }
    let label = format!("__nts_regexp_{id}_{name}");
    let _ = write!(out, "static const uint32_t {label}[] = {{");
    for &(start, end) in set.ranges() {
        let _ = write!(out, "{start}, {end},");
    }
    let _ = writeln!(out, "}};");
    label
}

fn emit_matcher(out: &mut String, id: usize, matcher: &Matcher) {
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
        "static uint64_t __nts_regexp_search_{id}(const void *data, uint32_t length, uint32_t wide, uint32_t from, NtsRegExpScratch *scratch) {{"
    );
    let _ = writeln!(out, "  uint32_t start = from, at, unit;");
    let _ = writeln!(out, "  (void)data; (void)wide; (void)unit; (void)scratch;");
    if let Some((ranges, count)) = required {
        let _ = writeln!(
            out,
            "  if (nts_regexp_find(data, length, wide, from, {ranges}, {count}) == length) return UINT64_MAX;"
        );
    }
    let _ = writeln!(out, "candidate:");
    if let Some((ranges, count)) = first {
        let _ = writeln!(
            out,
            "  at = nts_regexp_find(data, length, wide, start, {ranges}, {count});"
        );
        let _ = writeln!(
            out,
            "  if (at == length{}) return UINT64_MAX;",
            if sticky { " || at != start" } else { "" }
        );
        let _ = writeln!(out, "  start = at;");
    } else {
        let _ = writeln!(out, "  at = start;");
    }
    let _ = writeln!(out, "  goto rx{};", matcher.entry);
    for (index, step) in matcher.steps.iter().enumerate() {
        let _ = writeln!(out, "rx{index}:");
        emit_step(out, step);
    }
    let _ = writeln!(out, "backtrack:");
    let resume = resume_points(matcher);
    if !resume.is_empty() {
        let _ = writeln!(out, "  {{ uint64_t pos = nts_regexp_backtrack(scratch);");
        let _ = writeln!(out, "    at = (uint32_t)pos;");
        let _ = writeln!(out, "    switch ((uint32_t)(pos >> 32)) {{");
        for target in resume {
            let _ = writeln!(out, "    case {target}: goto rx{target};");
        }
        let _ = writeln!(out, "    default: break;");
        let _ = writeln!(out, "    }}");
        let _ = writeln!(out, "  }}");
    }
    if !sticky {
        let _ = writeln!(out, "  if (start < length) {{ ++start; goto candidate; }}");
    }
    let _ = writeln!(out, "  return UINT64_MAX;");
    let _ = writeln!(out, "}}");
    let _ = writeln!(
        out,
        "static const NtsRegExpMatcher __nts_regexp_{id} = {{__nts_regexp_search_{id}, {}, {}}};",
        matcher.repeat_slots, matcher.flags
    );
}

fn emit_step(out: &mut String, step: &Step) {
    match step {
        Step::Accept => {
            let _ = writeln!(out, "  return (uint64_t)start << 32 | at;");
        }
        Step::Consume { set, next } => {
            let _ = writeln!(out, "  if (at >= length) goto backtrack;");
            let _ = writeln!(
                out,
                "  unit = wide ? ((const uint16_t *)data)[at] : ((const uint8_t *)data)[at];"
            );
            let mut tests = set
                .ranges()
                .iter()
                .map(|&(start, end)| {
                    if end == start + 1 {
                        format!("unit == {start}")
                    } else {
                        format!("(unit - {start}u) < {}u", end - start)
                    }
                })
                .peekable();
            if tests.peek().is_none() {
                let _ = writeln!(out, "  goto backtrack;");
            } else {
                let _ = writeln!(
                    out,
                    "  if (!({})) goto backtrack;",
                    tests.collect::<Vec<_>>().join(" || ")
                );
                let _ = writeln!(out, "  ++at; goto rx{next};");
            }
        }
        Step::Assert { end, next } => {
            let bound = if *end { "length" } else { "0" };
            let _ = writeln!(out, "  if (at != {bound}) goto backtrack;");
            let _ = writeln!(out, "  goto rx{next};");
        }
        Step::Choice { first, second } => {
            let _ = writeln!(out, "  nts_regexp_choice(scratch, {second}, at);");
            let _ = writeln!(out, "  goto rx{first};");
        }
        Step::BeginRepeat { slot, next } => {
            let _ = writeln!(out, "  nts_regexp_begin_repeat(scratch, {slot});");
            let _ = writeln!(out, "  goto rx{next};");
        }
        Step::Repeat {
            slot,
            min,
            max,
            greedy,
            body,
            next,
        } => {
            let max = max.map_or(u64::MAX, u64::from);
            let greedy = u8::from(*greedy);
            let _ = writeln!(
                out,
                "  if (nts_regexp_repeat(scratch, {slot}, at, {min}, UINT64_C({max}), {body}, {next}, {greedy}) == {body}) goto rx{body};"
            );
            let _ = writeln!(out, "  goto rx{next};");
        }
        Step::AdvanceRepeat { slot, min, next } => {
            let _ = writeln!(
                out,
                "  if (!nts_regexp_advance_repeat(scratch, {slot}, at, {min})) goto backtrack;"
            );
            let _ = writeln!(out, "  goto rx{next};");
        }
    }
}
