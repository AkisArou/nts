//! The UCD's text fields, parsed the one way every model reads them: by the
//! build script, and by the crate's tests of the models it builds
//! (`src/build_guards.rs`).

const MAX_CP: u32 = 0x10_FFFF;

pub(crate) fn parse_u32(s: &str, radix: u32, ctx: &str) -> u32 {
    u32::from_str_radix(s.trim(), radix)
        .unwrap_or_else(|e| panic!("{ctx}: {s:?} is not a number: {e}"))
}

pub(crate) fn parse_cp(s: &str, ctx: &str) -> u32 {
    let cp = parse_u32(s, 16, ctx);
    assert!(cp <= MAX_CP, "{ctx}: U+{cp:X} is out of range");
    cp
}

/// A mapping field: empty (no mapping), or space-separated hex code points.
pub(crate) fn parse_mapping(s: &str, ctx: &str) -> Vec<u32> {
    s.split_whitespace().map(|p| parse_cp(p, ctx)).collect()
}
