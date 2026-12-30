//! Spell the literal continuation graph as C control flow.

use nts_codegen_common::regexp::{Automaton, Membership, Pool, State, Table};
use nts_core::hir::regexp::{Matcher, STICKY, Step};
use std::fmt::Write as _;

pub(super) fn emit(pool: &Pool<'_>, literals: &nts_codegen_common::literals::Pool) -> String {
    let mut out = String::new();
    for (id, table) in pool.tables() {
        emit_table(&mut out, id, &table);
    }
    for table in pool.fold_tables() {
        let _ = writeln!(
            out,
            "static const NtsRegExpFoldRange {}[] = {{",
            table.symbol
        );
        for range in &table.ranges {
            let _ = writeln!(
                out,
                "  {{{},{},{},{}}},",
                range.first, range.last, range.delta, range.step
            );
        }
        let _ = writeln!(out, "}};");
    }
    for (id, matcher) in pool.iter() {
        let text = super::literals::literal_name(literals, &matcher.display_text());
        emit_matcher(&mut out, pool, id, matcher, &text);
    }
    out
}

fn emit_table(out: &mut String, id: usize, table: &Table) {
    let name = format!("__nts_regexp_set_{id}");
    let _ = write!(out, "static const uint8_t {name}_pages[256] = {{");
    for page in table.pages {
        let _ = write!(out, "{page},");
    }
    let _ = writeln!(out, "}};");
    let _ = write!(out, "static const uint64_t {name}_blocks[] = {{");
    for word in table.blocks.iter().flatten() {
        let _ = write!(out, "UINT64_C({word}),");
    }
    let _ = writeln!(out, "}};");
    if !table.supplementary.is_empty() {
        let _ = write!(out, "static const uint32_t {name}_supplementary[] = {{");
        for &(start, end) in &table.supplementary {
            let _ = write!(out, "{start},{end},");
        }
        let _ = writeln!(out, "}};");
        // The last pair starting at or before `point`, by bisection over a
        // count the program knows.
        let _ = writeln!(
            out,
            "static inline bool {name}_has(uint32_t point) {{\n  const uint32_t *range = {name}_supplementary;\n  uint32_t count = {}u;\n  while (count > 1) {{\n    const uint32_t half = count >> 1;\n    range += point >= range[2 * half] ? 2 * half : 0;\n    count -= half;\n  }}\n  return point >= range[0] && point < range[1];\n}}",
            table.supplementary.len()
        );
    }
    if !table.prefilter {
        return;
    }
    // C11 has no empty initializer: a set without needles spells a zero.
    let needles = match table.needles.as_deref() {
        Some(bytes) if !bytes.is_empty() => bytes
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(","),
        _ => "0".to_owned(),
    };
    let _ = writeln!(
        out,
        "static const NtsRegExpSet {name} = {{{name}_pages, {name}_blocks, {}, {{{needles}}}}};",
        table.needles.as_ref().map_or(5, Vec::len)
    );
}

/// A test of `unit`, a code point, against a set.
fn member(membership: Membership<'_>, decodes: bool, has_supplementary: bool) -> String {
    match membership {
        Membership::Ranges(ranges) => ranges
            .iter()
            .map(|&(start, end)| {
                if end == start + 1 {
                    format!("unit == {start}u")
                } else {
                    format!("(unit - {start}u) < {}u", end - start)
                }
            })
            .collect::<Vec<_>>()
            .join(" || "),
        Membership::Table(id) => {
            let set = format!("__nts_regexp_set_{id}");
            let bit = format!(
                "({set}_blocks[(uint32_t){set}_pages[unit >> 8] << 2 | (unit >> 6 & 3)] >> (unit & 63) & 1)"
            );
            match (decodes, has_supplementary) {
                (false, _) => bit,
                (true, false) => format!("(unit < 0x10000u && {bit})"),
                (true, true) => {
                    format!("(unit < 0x10000u ? {bit} : {set}_has(unit))")
                }
            }
        }
    }
}

/// Whether the units at `at - 1` and `at` are a lead and a trail surrogate.
fn splits_pair(at: &str) -> String {
    format!(
        "wide && {at} > 0 && {at} < length && (units[{at}] & 0xFC00u) == 0xDC00u && (units[{at} - 1] & 0xFC00u) == 0xD800u"
    )
}

fn emit_matcher(out: &mut String, pool: &Pool<'_>, id: usize, matcher: &Matcher, text: &str) {
    emit_search(out, pool, id, matcher);
    let _ = writeln!(
        out,
        "static const NtsRegExpMatcher __nts_regexp_{id} = {{__nts_regexp_search_{id}, {}, {}, (NtsString *)(void *)&{text}}};",
        matcher.state_slots, matcher.flags
    );
}

fn emit_search(out: &mut String, pool: &Pool<'_>, id: usize, matcher: &Matcher) {
    let sticky = matcher.flags & STICKY != 0;
    let unicode = matcher.unicode();
    let nothing = matcher.matches_nothing();
    // Each label is written exactly when a jump to it is, decided by the same
    // flag, so the two cannot drift: C rejects a jump to a missing label, and
    // a strict build rejects a label no jump names.
    //
    // Only the continuations the search reaches are written: each is the
    // target of the entry's jump, a reached step's jump or the resume switch.
    // `backtrack` is reached only from a step that can fail, and the switch
    // only through it. A sticky search never retries: it tries the one start
    // it was given. Its unicode skip, which retries past a pair's trail,
    // would be dead after the sticky `at != start` return, so it is written
    // only for a search that slides.
    let automaton = pool.automaton(id);
    let reach = pool.reach(id);
    let fails = reach.fails;
    let retries_skip = !sticky && unicode && matcher.first.is_some();
    let retries_fail = !sticky && fails;
    let reads_length = !nothing
        && (unicode
            || matcher.required.is_some()
            || matcher.first.is_some()
            || retries_fail
            || reach
                .steps
                .iter()
                .any(|&index| step_reads_length(&matcher.steps[index])));
    let _ = writeln!(
        out,
        "static uint64_t __nts_regexp_search_{id}(const void *data, uint32_t length, uint32_t wide, uint32_t from, NtsRegExpScratch *scratch) {{"
    );
    let _ = writeln!(out, "  uint32_t start = from, at, unit, step;");
    let _ = writeln!(out, "  const uint16_t *units = (const uint16_t *)data;");
    let _ = writeln!(
        out,
        "  (void)data; (void)wide; (void)unit; (void)step; (void)units; (void)scratch;{}",
        if reads_length { "" } else { " (void)length;" }
    );
    if nothing {
        let _ = writeln!(out, "  (void)start; (void)at;\n  return UINT64_MAX;\n}}");
        return;
    }
    if unicode {
        // A search under `u` that starts inside a surrogate pair starts at
        // its lead, as node does.
        let _ = writeln!(out, "  if ({}) --start;", splits_pair("start"));
    }
    if let Some(set) = &matcher.required {
        let _ = writeln!(
            out,
            "  if (nts_regexp_find(data, length, wide, start, &__nts_regexp_set_{}) == length) return UINT64_MAX;",
            pool.table(set)
        );
    }
    if let Some(automaton) = automaton {
        emit_automaton(out, pool, matcher, automaton);
        return;
    }
    if retries_skip || retries_fail {
        let _ = writeln!(out, "candidate:");
    }
    if let Some(set) = &matcher.first {
        let _ = writeln!(
            out,
            "  at = nts_regexp_find(data, length, wide, start, &__nts_regexp_set_{});",
            pool.table(set)
        );
        let _ = writeln!(
            out,
            "  if (at == length{}) return UINT64_MAX;",
            if sticky { " || at != start" } else { "" }
        );
        if retries_skip {
            // The first unit found is a trail whose lead is not a start:
            // no match starts inside the pair.
            let _ = writeln!(
                out,
                "  if (at != start && {}) {{ start = at + 1; goto candidate; }}",
                splits_pair("at")
            );
        }
        let _ = writeln!(out, "  start = at;");
    } else {
        let _ = writeln!(out, "  at = start;");
    }
    emit_continuations(out, pool, matcher, reach, retries_fail);
}

fn emit_continuations(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    reach: &nts_core::hir::regexp::Reach,
    retries_fail: bool,
) {
    let unicode = matcher.unicode();
    let _ = writeln!(out, "  goto rx{};", matcher.entry);
    for &index in &reach.steps {
        let _ = writeln!(out, "rx{index}:");
        emit_step(out, pool, matcher, &matcher.steps[index]);
    }
    // Every step ends in a jump or a return, so a matcher none of whose
    // reachable steps can fail ends here: nothing reaches a backtrack, and no
    // saved choice is ever resumed.
    if reach.fails {
        let _ = writeln!(out, "backtrack:");
        let resume = &reach.resumes;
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
        if retries_fail {
            if unicode {
                // AdvanceStringIndex: past a whole surrogate pair.
                let _ = writeln!(
                    out,
                    "  if (start < length) {{ start += 1 + (wide && start + 1 < length && (units[start] & 0xFC00u) == 0xD800u && (units[start + 1] & 0xFC00u) == 0xDC00u); goto candidate; }}"
                );
            } else {
                let _ = writeln!(out, "  if (start < length) {{ ++start; goto candidate; }}");
            }
        }
        let _ = writeln!(out, "  return UINT64_MAX;");
    }
    let _ = writeln!(out, "}}");
}

/// Whether `emit_step` spells `step` with a read of the subject's length.
fn step_reads_length(step: &Step) -> bool {
    match step {
        Step::Consume { set, .. } => !set.ranges().is_empty(),
        Step::Assert { end, .. } => *end,
        Step::Backreference { .. } => true,
        Step::Accept
        | Step::Capture { .. }
        | Step::ClearCaptures { .. }
        | Step::Choice { .. }
        | Step::BeginRepeat { .. }
        | Step::Repeat { .. }
        | Step::AdvanceRepeat { .. } => false,
    }
}

fn emit_step(out: &mut String, pool: &Pool<'_>, matcher: &Matcher, step: &Step) {
    match step {
        Step::Accept => {
            let _ = writeln!(out, "  return at;");
        }
        Step::Consume { set, next } => {
            if set.ranges().is_empty() {
                let _ = writeln!(out, "  goto backtrack;");
                return;
            }
            let _ = writeln!(out, "  if (at >= length) goto backtrack;");
            let decodes = matcher.decodes(set);
            emit_read(out, decodes);
            let test = member(
                pool.membership(set),
                decodes,
                set.end() > nts_core::hir::regexp::UNIT_END,
            );
            let _ = writeln!(out, "  if (!({test})) goto backtrack;");
            let advance = if decodes { "at += step" } else { "++at" };
            let _ = writeln!(out, "  {advance}; goto rx{next};");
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
        Step::Capture { .. } | Step::ClearCaptures { .. } | Step::Backreference { .. } => {
            emit_capture_step(out, pool, matcher, step);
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

fn emit_read(out: &mut String, decodes: bool) {
    let _ = writeln!(
        out,
        "  unit = wide ? units[at] : ((const uint8_t *)data)[at];"
    );
    if decodes {
        let _ = writeln!(
            out,
            "  step = 1;\n  if (wide && (unit & 0xFC00u) == 0xD800u && at + 1 < length && (units[at + 1] & 0xFC00u) == 0xDC00u) {{ unit = 0x10000u + ((unit - 0xD800u) << 10) + (units[at + 1] - 0xDC00u); step = 2; }}"
        );
    }
}

fn emit_automaton(out: &mut String, pool: &Pool<'_>, matcher: &Matcher, automaton: &Automaton) {
    let saved = if automaton.remembers_end {
        let _ = writeln!(out, "  uint64_t saved = UINT64_MAX;");
        "saved"
    } else {
        "UINT64_MAX"
    };
    let _ = writeln!(out, "  at = start; goto rx0;");
    for (index, state) in automaton.states.iter().enumerate() {
        let _ = writeln!(out, "rx{index}:");
        emit_state(
            out,
            pool,
            matcher,
            (index, state),
            saved,
            index == 0 && automaton.shared_entry,
        );
    }
    let _ = writeln!(out, "}}");
}

fn emit_state(
    out: &mut String,
    pool: &Pool<'_>,
    matcher: &Matcher,
    (index, state): (usize, &State),
    saved: &str,
    entry_dispatch: bool,
) {
    let end = if state.accepts() { "at" } else { saved };
    if state.edges.is_empty() {
        if state.restarts() {
            let _ = writeln!(out, "  goto rx0;");
        } else {
            let _ = writeln!(out, "  return {end};");
        }
        return;
    }
    if index == 0
        && state.searches()
        && let Some(set) = &matcher.first
    {
        let _ = writeln!(
            out,
            "  if (!wide) at = nts_regexp_find(data, length, 0, at, &__nts_regexp_set_{});",
            pool.table(set)
        );
    }
    let _ = writeln!(out, "  if (at >= length) return {end};");
    let decodes = state.decodes;
    emit_read(out, decodes);
    if entry_dispatch {
        let _ = writeln!(out, "entry_dispatch:");
    }
    let advance = if decodes { "at += step" } else { "++at" };
    if state.remembers_end() {
        let _ = writeln!(out, "  saved = at;");
    }
    for edge in &state.edges {
        let test = member(
            pool.membership(&edge.set),
            decodes,
            edge.set.end() > nts_core::hir::regexp::UNIT_END,
        );
        let _ = writeln!(
            out,
            "  if ({test}) {{ {advance}; goto rx{}; }}",
            edge.target
        );
    }
    if state.restarts() {
        let _ = writeln!(out, "  goto entry_dispatch;");
    } else if state.searches() {
        if matcher.unicode() && !decodes {
            // Successful edges are below the surrogates. On a scan miss,
            // advancing the search must still skip both units of a pair.
            let _ = writeln!(
                out,
                "  at += 1 + (wide && (unit & 0xFC00u) == 0xD800u && at + 1 < length && (units[at + 1] & 0xFC00u) == 0xDC00u); goto rx0;"
            );
        } else {
            let _ = writeln!(out, "  {advance}; goto rx0;");
        }
    } else {
        let _ = writeln!(out, "  return {end};");
    }
}

fn emit_capture_step(out: &mut String, pool: &Pool<'_>, matcher: &Matcher, step: &Step) {
    match step {
        Step::Capture { slot, start, next } => {
            let opening = u8::from(*start);
            let _ = writeln!(
                out,
                "  nts_regexp_capture(scratch, {slot}, at, {opening}); goto rx{next};"
            );
        }
        Step::ClearCaptures { slots, next } => {
            let _ = writeln!(
                out,
                "  nts_regexp_clear_captures(scratch, {}, {}); goto rx{next};",
                slots.start, slots.end
            );
        }
        Step::Backreference { slot, next } => {
            let unicode = u8::from(matcher.unicode());
            let mut args = format!("scratch, {slot}, data, length, wide, at, {unicode}");
            let helper = if let Some(table) = pool.folding_for(matcher) {
                let _ = write!(args, ", {}, {}", table.symbol, table.ranges.len());
                "nts_regexp_backreference_folded"
            } else {
                "nts_regexp_backreference"
            };
            let _ = writeln!(
                out,
                "  {{ uint64_t end = {helper}({args}); if (end == UINT64_MAX) goto backtrack; at = (uint32_t)end; }} goto rx{next};"
            );
        }
        _ => unreachable!("a capture step"),
    }
}
