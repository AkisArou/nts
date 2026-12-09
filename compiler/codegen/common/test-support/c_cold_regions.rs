//! Where code runs in emitted C once preparation has moved a function's
//! throw-only blocks into a cold, never-inlined function of their own
//! (`hir::cold_regions`): at the call into that function, in its caller.

/// One function definition: where it starts, where its body starts and ends.
struct Definition<'a> {
    symbol: &'a str,
    cold: bool,
    body: std::ops::Range<usize>,
}

fn definitions(text: &str) -> Vec<Definition<'_>> {
    let mut found = Vec::new();
    let mut open: Option<(&str, bool, usize)> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches('\n');
        if open.is_none() {
            if let Some(symbol) = super::c_symbols::defined_symbol(bare) {
                let cold = bare.starts_with("__attribute__((cold, noinline))");
                open = Some((symbol, cold, offset + line.len()));
            }
        } else if bare == "}"
            && let Some((symbol, cold, start)) = open.take()
        {
            found.push(Definition {
                symbol,
                cold,
                body: start..offset,
            });
        }
        offset += line.len();
    }
    found
}

/// Where `needle` first runs in `text`: the earliest of its occurrences, each
/// at its own position or, inside a cold function, where hot code calls the
/// cold function that reaches it.
pub(crate) fn reached(text: &str, needle: &str) -> Option<usize> {
    let definitions = definitions(text);
    text.match_indices(needle)
        .filter_map(|(at, _)| from_hot_code(text, &definitions, at))
        .min()
}

fn from_hot_code(text: &str, definitions: &[Definition<'_>], mut at: usize) -> Option<usize> {
    for _ in 0..=definitions.len() {
        let Some(cold) = definitions
            .iter()
            .find(|definition| definition.cold && definition.body.contains(&at))
        else {
            return Some(at);
        };
        let call = format!("{}(", cold.symbol);
        at = text.match_indices(&call).map(|(at, _)| at).find(|at| {
            definitions
                .iter()
                .any(|definition| definition.body.contains(at))
        })?;
    }
    None
}
