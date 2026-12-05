//! Normalization (`String.prototype.normalize`): the shipped tables and a
//! reference algorithm over them.
//!
//! [`tables`] is exactly what emitters print; `build.rs` derives it from the
//! UCD and documents its encoding (`build/normalization.rs`). [`normalize`]
//! and [`is_normalized`] read only those tables, so a test of them is a test
//! of the data every program carries, and the run-time algorithm in
//! `runtime/c/nts_normalize.c` mirrors them step for step: a quick check to
//! the first code point that may change, then decomposition, canonical
//! ordering and (for the C forms) composition, one segment at a time.

/// The generated tables, as emitters print them.
#[allow(unreachable_pub, clippy::unreadable_literal)]
pub mod tables {
    include!(concat!(env!("OUT_DIR"), "/normalization_tables.rs"));
}

pub mod agreement;

use tables::{
    BLOCK_SHIFT, CANONICAL_DATA, CANONICAL_MID, CANONICAL_POOL, CANONICAL_TOP, COMPATIBILITY_DATA,
    COMPATIBILITY_MID, COMPATIBILITY_POOL, COMPATIBILITY_TOP, HAS_COMPOSITIONS, LENGTH_MASK, MARK,
    MARK_COMBINES_BACK, MIN_DECOMPOSITION, MIN_MAYBE, MIN_NFC, MIN_NFC_NO, MIN_NFC_YES, MIN_NFD,
    MIN_NFKC, MIN_NFKD, TOP_SHIFT, TRIE_LIMIT,
};

/// The four normalization forms, in the order `normalize` names them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Form {
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}

impl Form {
    pub const ALL: [Self; 4] = [Self::Nfc, Self::Nfd, Self::Nfkc, Self::Nfkd];

    /// The name `normalize` takes: `"NFC"`, `"NFD"`, `"NFKC"`, `"NFKD"`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "NFC" => Some(Self::Nfc),
            "NFD" => Some(Self::Nfd),
            "NFKC" => Some(Self::Nfkc),
            "NFKD" => Some(Self::Nfkd),
            _ => None,
        }
    }

    #[must_use]
    pub const fn composes(self) -> bool {
        matches!(self, Self::Nfc | Self::Nfkc)
    }

    #[must_use]
    pub const fn compatibility(self) -> bool {
        matches!(self, Self::Nfkc | Self::Nfkd)
    }

    /// Below this code point every unit is a starter the form leaves alone.
    #[must_use]
    pub const fn min_code_point(self) -> u32 {
        match self {
            Self::Nfc => MIN_NFC,
            Self::Nfd => MIN_NFD,
            Self::Nfkc => MIN_NFKC,
            Self::Nfkd => MIN_NFKD,
        }
    }
}

const HANGUL_S: u32 = 0xAC00;
const HANGUL_L: u32 = 0x1100;
const HANGUL_V: u32 = 0x1161;
const HANGUL_T: u32 = 0x11A7;
const HANGUL_L_COUNT: u32 = 19;
const HANGUL_V_COUNT: u32 = 21;
const HANGUL_T_COUNT: u32 = 28;
const HANGUL_N_COUNT: u32 = HANGUL_V_COUNT * HANGUL_T_COUNT;
const HANGUL_COUNT: u32 = HANGUL_L_COUNT * HANGUL_N_COUNT;

fn lookup(top: &[u8], mid: &[u16], data: &[u16], cp: u32) -> u16 {
    if cp >= TRIE_LIMIT {
        return 0;
    }
    let row = usize::from(top[(cp >> TOP_SHIFT) as usize]) << (TOP_SHIFT - BLOCK_SHIFT);
    let block = usize::from(
        mid[row + ((cp >> BLOCK_SHIFT) as usize & ((1 << (TOP_SHIFT - BLOCK_SHIFT)) - 1))],
    );
    data[block + (cp as usize & ((1 << BLOCK_SHIFT) - 1))]
}

/// The canonical trie's value for a code point (see `build.rs`).
#[must_use]
pub fn canonical_value(cp: u32) -> u16 {
    lookup(&CANONICAL_TOP, &CANONICAL_MID, &CANONICAL_DATA, cp)
}

/// The compatibility trie's value: a pool offset, or `0`.
#[must_use]
pub fn compatibility_value(cp: u32) -> u16 {
    lookup(
        &COMPATIBILITY_TOP,
        &COMPATIBILITY_MID,
        &COMPATIBILITY_DATA,
        cp,
    )
}

/// The canonical combining class of a code point that has no canonical
/// decomposition (every code point of decomposed text).
#[must_use]
pub fn ccc(cp: u32) -> u8 {
    let v = canonical_value(cp);
    if v >= MARK { (v & 0xFF) as u8 } else { 0 }
}

/// Whether a code point starts a segment: a starter that no earlier code
/// point can compose with or reorder across. Pool entries past the
/// compose-only region answer no, conservatively.
fn is_boundary(v: u16) -> bool {
    v < MIN_MAYBE
}

fn is_hangul_syllable(cp: u32) -> bool {
    (HANGUL_S..HANGUL_S + HANGUL_COUNT).contains(&cp)
}

fn decode(units: &[u16], at: usize) -> (u32, usize) {
    let u = u32::from(units[at]);
    if (0xD800..0xDC00).contains(&u)
        && let Some(&low) = units.get(at + 1)
        && (0xDC00..0xE000).contains(&low)
    {
        return (
            0x1_0000 + ((u - 0xD800) << 10) + (u32::from(low) - 0xDC00),
            2,
        );
    }
    (u, 1)
}

fn pool_code_points(pool: &[u16], start: usize, units: usize, out: &mut Vec<u32>) {
    let slice = &pool[start..start + units];
    let mut at = 0;
    while at < slice.len() {
        let (cp, width) = decode(slice, at);
        out.push(cp);
        at += width;
    }
}

/// Append the full decomposition of `cp` for `form` to `out`.
fn decompose(form: Form, cp: u32, out: &mut Vec<u32>) {
    if is_hangul_syllable(cp) {
        let index = cp - HANGUL_S;
        out.push(HANGUL_L + index / HANGUL_N_COUNT);
        out.push(HANGUL_V + (index % HANGUL_N_COUNT) / HANGUL_T_COUNT);
        let t = index % HANGUL_T_COUNT;
        if t != 0 {
            out.push(HANGUL_T + t);
        }
        return;
    }
    if form.compatibility() {
        let k = usize::from(compatibility_value(cp));
        if k != 0 {
            pool_code_points(
                &COMPATIBILITY_POOL,
                k + 1,
                usize::from(COMPATIBILITY_POOL[k]),
                out,
            );
            return;
        }
    }
    let v = canonical_value(cp);
    if (MIN_DECOMPOSITION..MARK).contains(&v) {
        let at = usize::from(v);
        pool_code_points(
            &CANONICAL_POOL,
            at + 1,
            usize::from(CANONICAL_POOL[at] & LENGTH_MASK),
            out,
        );
    } else {
        out.push(cp);
    }
}

/// The composite of `first` and `second`, if they form a primary one.
fn compose_pair(first: u32, second: u32) -> Option<u32> {
    if (HANGUL_L..HANGUL_L + HANGUL_L_COUNT).contains(&first)
        && (HANGUL_V..HANGUL_V + HANGUL_V_COUNT).contains(&second)
    {
        return Some(
            HANGUL_S + ((first - HANGUL_L) * HANGUL_V_COUNT + (second - HANGUL_V)) * HANGUL_T_COUNT,
        );
    }
    if is_hangul_syllable(first)
        && (first - HANGUL_S).is_multiple_of(HANGUL_T_COUNT)
        && (HANGUL_T + 1..HANGUL_T + HANGUL_T_COUNT).contains(&second)
    {
        return Some(first + (second - HANGUL_T));
    }
    let v = canonical_value(first);
    if v == 0 || v >= MARK {
        return None;
    }
    let at = usize::from(v);
    let header = CANONICAL_POOL[at];
    if header & HAS_COMPOSITIONS == 0 {
        return None;
    }
    let list = at + 1 + usize::from(header & LENGTH_MASK);
    let count = usize::from(CANONICAL_POOL[list]);
    for entry in CANONICAL_POOL[list + 1..list + 1 + 3 * count]
        .as_chunks::<3>()
        .0
    {
        let planes = u32::from(entry[2]);
        let s = u32::from(entry[0]) | ((planes & 0xFF) << 16);
        if s == second {
            return Some(u32::from(entry[1]) | ((planes >> 8) << 16));
        }
    }
    None
}

fn combines_back(cp: u32) -> bool {
    let v = canonical_value(cp);
    if v >= MARK {
        v & MARK_COMBINES_BACK != 0
    } else {
        (MIN_MAYBE..MIN_DECOMPOSITION).contains(&v)
    }
}

/// Reorder, compose if the form does, and append one segment as UTF-16.
fn flush(form: Form, segment: &mut Vec<u32>, out: &mut Vec<u16>) {
    // Canonical ordering: a stable insertion sort of non-starter runs.
    for i in 1..segment.len() {
        let c = ccc(segment[i]);
        let mut j = i;
        while j > 0 && c != 0 && ccc(segment[j - 1]) > c {
            segment.swap(j, j - 1);
            j -= 1;
        }
    }
    if form.composes() && !segment.is_empty() {
        let mut starter: Option<usize> = (ccc(segment[0]) == 0).then_some(0);
        // 256 means "blocked" for a segment that opens with a non-starter.
        let mut last_class: u16 = if starter.is_some() { 0 } else { 256 };
        let mut kept = 1;
        for i in 1..segment.len() {
            let cp = segment[i];
            let class = u16::from(ccc(cp));
            let composite = starter
                .filter(|_| last_class < class || last_class == 0)
                .and_then(|s| compose_pair(segment[s], cp));
            if let (Some(s), Some(composite)) = (starter, composite) {
                segment[s] = composite;
                continue;
            }
            if class == 0 {
                starter = Some(kept);
            }
            last_class = class;
            segment[kept] = cp;
            kept += 1;
        }
        segment.truncate(kept);
    }
    for &cp in segment.iter() {
        encode(out, cp);
    }
    segment.clear();
}

fn encode(out: &mut Vec<u16>, cp: u32) {
    if cp < 0x1_0000 {
        out.push(u16::try_from(cp).expect("a BMP code point"));
    } else {
        let v = cp - 0x1_0000;
        out.push(u16::try_from(0xD800 + (v >> 10)).expect("a high surrogate"));
        out.push(u16::try_from(0xDC00 + (v & 0x3FF)).expect("a low surrogate"));
    }
}

/// Where the quick check stops: the index of the first unit that may
/// change under `form`, or `units.len()` when the text is already in it.
#[must_use]
pub fn quick_check_span(form: Form, units: &[u16]) -> usize {
    let floor = form.min_code_point();
    let mut previous: u8 = 0;
    let mut at = 0;
    while at < units.len() {
        if u32::from(units[at]) < floor {
            previous = 0;
            at += 1;
            continue;
        }
        let (cp, width) = decode(units, at);
        let class;
        if is_hangul_syllable(cp) {
            if !form.composes() {
                return at;
            }
            class = 0;
        } else {
            if form.compatibility() && compatibility_value(cp) != 0 {
                return at;
            }
            let v = canonical_value(cp);
            if v >= MARK {
                if v & MARK_COMBINES_BACK != 0 && form.composes() {
                    return at;
                }
                class = (v & 0xFF) as u8;
            } else if v < MIN_MAYBE {
                class = 0;
            } else if v < MIN_DECOMPOSITION {
                if form.composes() {
                    return at;
                }
                class = 0;
            } else if v < MIN_NFC_YES {
                // A composite opening with a code point that combines back.
                return at;
            } else if v < MIN_NFC_NO && form.composes() {
                class = 0;
            } else {
                return at;
            }
        }
        if class != 0 && class < previous {
            return at;
        }
        previous = class;
        at += width;
    }
    units.len()
}

/// Whether `units` is already in `form`, by the quick check alone (which
/// answers "maybe" as "no", so this is a sufficient test, not a complete
/// one: [`normalize`] is the answer).
#[must_use]
pub fn is_normalized(form: Form, units: &[u16]) -> bool {
    quick_check_span(form, units) == units.len()
}

/// The reference normalization over UTF-16 units: `String.prototype.normalize`.
/// Lone surrogates pass through as inert starters.
#[must_use]
pub fn normalize(form: Form, units: &[u16]) -> Vec<u16> {
    let span = quick_check_span(form, units);
    if span == units.len() {
        return units.to_vec();
    }
    // Back up to the last boundary before the first unit that may change:
    // nothing before it can compose with or reorder across what follows.
    let mut start = span;
    while start > 0 {
        let mut before = start - 1;
        if (0xDC00..0xE000).contains(&units[before])
            && before > 0
            && (0xD800..0xDC00).contains(&units[before - 1])
        {
            before -= 1;
        }
        start = before;
        let (cp, _) = decode(units, start);
        if is_hangul_syllable(cp) || is_boundary(canonical_value(cp)) {
            break;
        }
    }
    let mut out: Vec<u16> = units[..start].to_vec();
    let mut segment: Vec<u32> = Vec::new();
    let mut decomposed: Vec<u32> = Vec::new();
    let mut at = start;
    while at < units.len() {
        let (cp, width) = decode(units, at);
        at += width;
        decomposed.clear();
        decompose(form, cp, &mut decomposed);
        for &d in &decomposed {
            if !segment.is_empty() && ccc(d) == 0 && !combines_back(d) {
                flush(form, &mut segment, &mut out);
            }
            segment.push(d);
        }
    }
    flush(form, &mut segment, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::{Form, is_normalized, normalize};

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn norm(form: Form, s: &str) -> String {
        String::from_utf16(&normalize(form, &units(s))).expect("valid UTF-16")
    }

    fn cps(field: &str) -> Vec<u16> {
        let mut out = Vec::new();
        for hex in field.split_whitespace() {
            let cp = u32::from_str_radix(hex, 16).expect("hex");
            super::encode(&mut out, cp);
        }
        out
    }

    /// Unicode's own conformance file, in full: for each line
    /// `c1;c2;c3;c4;c5`, NFC(c1..c3) = c2, NFC(c4,c5) = c4, NFD(c1..c3) = c3,
    /// NFD(c4,c5) = c5, NFKC(any) = c4, NFKD(any) = c5; and every code point
    /// not listed in part 1 normalizes to itself in every form.
    #[test]
    fn normalization_test_passes_in_full() {
        let text = include_str!("../data/ucd-17.0.0/NormalizationTest.txt");
        assert!(text.starts_with("# NormalizationTest-17.0.0.txt"));
        let mut part = String::new();
        let mut listed = std::collections::BTreeSet::new();
        let mut lines = 0;
        for raw in text.lines() {
            let line = raw.split('#').next().expect("split").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(name) = line.strip_prefix('@') {
                part = name.trim().to_owned();
                continue;
            }
            let columns: Vec<Vec<u16>> = line.split(';').take(5).map(cps).collect();
            assert_eq!(columns.len(), 5, "{raw}");
            let [c1, c2, c3, c4, c5] = [
                &columns[0],
                &columns[1],
                &columns[2],
                &columns[3],
                &columns[4],
            ];
            for source in [c1, c2, c3] {
                assert_eq!(&normalize(Form::Nfc, source), c2, "NFC {raw}");
                assert_eq!(&normalize(Form::Nfd, source), c3, "NFD {raw}");
            }
            for source in [c4, c5] {
                assert_eq!(&normalize(Form::Nfc, source), c4, "NFC {raw}");
                assert_eq!(&normalize(Form::Nfd, source), c5, "NFD {raw}");
            }
            for source in [c1, c2, c3, c4, c5] {
                assert_eq!(&normalize(Form::Nfkc, source), c4, "NFKC {raw}");
                assert_eq!(&normalize(Form::Nfkd, source), c5, "NFKD {raw}");
            }
            // The quick check never claims a string is normalized when it
            // is not (it may say "maybe", reported as false).
            for source in [c1, c2, c3, c4, c5] {
                for form in Form::ALL {
                    if is_normalized(form, source) {
                        assert_eq!(
                            &normalize(form, source),
                            source,
                            "{form:?} quick check {raw}"
                        );
                    }
                }
            }
            if part == "Part1" {
                let (cp, _) = super::decode(c1, 0);
                listed.insert(cp);
            }
            lines += 1;
        }
        assert!(lines > 19_000, "only {lines} conformance lines read");
        for cp in 0..=0x10_FFFFu32 {
            if (0xD800..0xE000).contains(&cp) || listed.contains(&cp) {
                continue;
            }
            let mut source = Vec::new();
            super::encode(&mut source, cp);
            for form in Form::ALL {
                assert_eq!(
                    normalize(form, &source),
                    source,
                    "{form:?} U+{cp:04X} is not listed"
                );
            }
        }
    }

    #[test]
    fn lone_surrogates_are_inert() {
        for form in Form::ALL {
            let lone = vec![0x0065, 0xD800, 0x0301];
            assert_eq!(normalize(form, &lone), lone, "{form:?}");
            let lone = vec![0xDC00, 0x0301, 0x0065];
            assert_eq!(normalize(form, &lone), lone, "{form:?}");
        }
    }

    #[test]
    fn the_test262_strings() {
        assert_eq!(norm(Form::Nfc, "\u{1E9B}\u{0323}"), "\u{1E9B}\u{0323}");
        assert_eq!(
            norm(Form::Nfd, "\u{1E9B}\u{0323}"),
            "\u{017F}\u{0323}\u{0307}"
        );
        assert_eq!(norm(Form::Nfkc, "\u{1E9B}\u{0323}"), "\u{1E69}");
        assert_eq!(norm(Form::Nfkd, "\u{1E9B}\u{0323}"), "s\u{0323}\u{0307}");
        let s = "\u{00C5}\u{2ADC}\u{0958}\u{2126}\u{0344}";
        assert_eq!(
            norm(Form::Nfc, s),
            "\u{C5}\u{2ADD}\u{0338}\u{0915}\u{093C}\u{03A9}\u{0308}\u{0301}"
        );
        assert_eq!(
            norm(Form::Nfd, s),
            "A\u{030A}\u{2ADD}\u{0338}\u{0915}\u{093C}\u{03A9}\u{0308}\u{0301}"
        );
    }

    #[test]
    fn fast_path_facts() {
        // Every Latin-1 string is NFC; ASCII is inert in every form.
        let latin1: Vec<u16> = (0..=0xFFu16).collect();
        assert!(is_normalized(Form::Nfc, &latin1));
        let ascii: Vec<u16> = (0..0x80u16).collect();
        for form in Form::ALL {
            assert!(is_normalized(form, &ascii), "{form:?}");
        }
        assert_eq!(norm(Form::Nfd, "é"), "e\u{0301}");
        assert_eq!(norm(Form::Nfkc, "\u{00A0}¼"), " 1\u{2044}4");
        assert_eq!(norm(Form::Nfc, "\u{1100}\u{1161}\u{11A8}"), "\u{AC01}");
        assert_eq!(norm(Form::Nfd, "\u{AC01}"), "\u{1100}\u{1161}\u{11A8}");
    }
}
