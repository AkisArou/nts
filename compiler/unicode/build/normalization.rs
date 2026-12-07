//! The normalization model (`String.prototype.normalize`), built from the
//! vendored UCD and shaped for emission.
//!
//! # What a code point carries
//!
//! Two tries, each a three-stage lookup over `0..TRIE_LIMIT` (nothing above
//! has normalization data, which [`build`] asserts):
//!
//! - The **canonical** trie answers NFC and NFD, and supplies ccc and
//!   composition to the compatibility forms too. Its 16-bit value is `0` for
//!   an inert code point (ccc 0, no decomposition, composes with nothing),
//!   `MARK | ccc` (with `MARK_COMBINES_BACK` when it can be the second of a
//!   primary composite) for one with no decomposition, and otherwise an
//!   offset into the canonical pool. The pool is ordered by what the quick
//!   check needs to know without reading it: starters that only compose
//!   forward, then those that also combine back (NFC "maybe"), then
//!   decomposable primary composites whose decomposition opens with a code
//!   point that combines back (NFC "maybe", NFD "no"), then the other
//!   primary composites (NFC "yes", NFD "no"), then the decomposable code
//!   points NFC never contains. Thresholds between the
//!   regions are emitted with the data.
//! - The **compatibility** trie holds an offset into the compatibility pool
//!   for each code point whose full compatibility decomposition differs from
//!   its full canonical one, and `0` everywhere else.
//!
//! A canonical pool entry is a header unit (decomposition length in UTF-16
//! units in bits 0..5, `HAS_COMPOSITIONS` at bit 5), the full canonical
//! decomposition, then, if flagged, a count and that many triples
//! `(second & 0xFFFF, composite & 0xFFFF, second >> 16 | composite >> 16 << 8)`
//! sorted by second. A compatibility entry is a length unit and the full
//! compatibility decomposition.
//!
//! Hangul syllables, and the jamo they compose from, are arithmetic and
//! carry no pool entry; the V and T jamo are marked as combining back.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Exclusive upper bound of the tries: the generator asserts that no code
/// point at or above it has a decomposition, a nonzero ccc or a composition.
pub(crate) const TRIE_LIMIT: u32 = 0x3_0000;
/// Code points per top-level entry, and per data block.
const TOP_SHIFT: u32 = 10;
const BLOCK_SHIFT: u32 = 4;
const MID_PER_TOP: u32 = 1 << (TOP_SHIFT - BLOCK_SHIFT);
const BLOCK_LEN: u32 = 1 << BLOCK_SHIFT;

pub(crate) const MARK: u16 = 0xC000;
pub(crate) const MARK_COMBINES_BACK: u16 = 0x0100;
pub(crate) const HAS_COMPOSITIONS: u16 = 0x0020;
const LENGTH_MASK: u16 = 0x001F;

const HANGUL_S: u32 = 0xAC00;
const HANGUL_V: u32 = 0x1161;
const HANGUL_T: u32 = 0x11A7;
const HANGUL_V_COUNT: u32 = 21;
const HANGUL_T_COUNT: u32 = 28;
const HANGUL_COUNT: u32 = 19 * HANGUL_V_COUNT * HANGUL_T_COUNT;

/// The parsed UCD facts normalization reads.
pub(crate) struct Ucd {
    pub(crate) ccc: BTreeMap<u32, u8>,
    pub(crate) canonical: BTreeMap<u32, Vec<u32>>,
    pub(crate) compatibility: BTreeMap<u32, Vec<u32>>,
}

impl Ucd {
    /// UnicodeData.txt field 3 (ccc) and field 5 (decomposition, with a
    /// `<tag>` for a compatibility one).
    pub(crate) fn parse(text: &str) -> Self {
        let mut ucd = Self {
            ccc: BTreeMap::new(),
            canonical: BTreeMap::new(),
            compatibility: BTreeMap::new(),
        };
        for line in text.lines().filter(|line| !line.is_empty()) {
            let fields: Vec<&str> = line.split(';').collect();
            assert_eq!(fields.len(), 15, "UnicodeData: malformed line {line:?}");
            let cp = super::parse_cp(fields[0], "UnicodeData");
            let range = fields[1].ends_with(", First>") || fields[1].ends_with(", Last>");
            let ccc: u8 = fields[3]
                .parse()
                .unwrap_or_else(|e| panic!("UnicodeData: ccc of U+{cp:X}: {e}"));
            if range {
                assert!(
                    ccc == 0 && fields[5].is_empty(),
                    "UnicodeData: range at U+{cp:X} carries normalization data"
                );
                continue;
            }
            if ccc != 0 {
                ucd.ccc.insert(cp, ccc);
            }
            let decomposition = fields[5].trim();
            if decomposition.is_empty() {
                continue;
            }
            if let Some(rest) = decomposition.strip_prefix('<') {
                let (_, mapping) = rest
                    .split_once('>')
                    .unwrap_or_else(|| panic!("UnicodeData: bad tag at U+{cp:X}"));
                let mapped = super::parse_mapping(mapping, "UnicodeData decomposition");
                assert!(
                    !mapped.is_empty(),
                    "UnicodeData: empty decomposition at U+{cp:X}"
                );
                ucd.compatibility.insert(cp, mapped);
            } else {
                let mapped = super::parse_mapping(decomposition, "UnicodeData decomposition");
                assert!(
                    (1..=2).contains(&mapped.len()),
                    "UnicodeData: canonical decomposition of U+{cp:X} is not one or two code points"
                );
                ucd.canonical.insert(cp, mapped);
            }
        }
        ucd
    }

    fn ccc(&self, cp: u32) -> u8 {
        self.ccc.get(&cp).copied().unwrap_or(0)
    }

    fn full(&self, cp: u32, compatibility: bool, out: &mut Vec<u32>) {
        if let Some(mapped) = self.canonical.get(&cp) {
            for &m in mapped {
                self.full(m, compatibility, out);
            }
        } else if let Some(mapped) = self.compatibility.get(&cp).filter(|_| compatibility) {
            for &m in mapped {
                self.full(m, compatibility, out);
            }
        } else {
            out.push(cp);
        }
    }

    /// The full (recursive) decomposition, canonically ordered: a
    /// decomposition may put marks out of ccc order once expanded.
    fn decomposed(&self, cp: u32, compatibility: bool) -> Vec<u32> {
        let mut out = Vec::new();
        self.full(cp, compatibility, &mut out);
        // Stable insertion sort of each run of non-starters by ccc.
        for i in 1..out.len() {
            let mut j = i;
            let c = self.ccc(out[j]);
            while j > 0 && c != 0 && self.ccc(out[j - 1]) > c {
                out.swap(j, j - 1);
                j -= 1;
            }
        }
        out
    }
}

/// CompositionExclusions.txt: the script-specific and post-composition
/// version exclusions. Singletons and non-starter decompositions are
/// excluded by rule ([`build`]), not by this list.
pub(crate) fn parse_exclusions(text: &str) -> BTreeSet<u32> {
    let mut set = BTreeSet::new();
    for raw in text.lines() {
        let line = raw.split('#').next().expect("split").trim();
        if !line.is_empty() {
            set.insert(super::parse_cp(line, "CompositionExclusions"));
        }
    }
    assert!(!set.is_empty(), "CompositionExclusions: empty");
    set
}

/// One trie shaped for emission.
pub(crate) struct Trie {
    pub(crate) top: Vec<u8>,
    pub(crate) mid: Vec<u16>,
    pub(crate) data: Vec<u16>,
}

fn shape_trie(values: &BTreeMap<u32, u16>, name: &str) -> Trie {
    assert!(
        values.keys().all(|&cp| cp < TRIE_LIMIT),
        "{name}: a value at or above U+{TRIE_LIMIT:X}; the trie bound is unsound"
    );
    let mut blocks: BTreeMap<Vec<u16>, u16> = BTreeMap::new();
    let mut data: Vec<u16> = Vec::new();
    let mut rows: BTreeMap<Vec<u16>, u8> = BTreeMap::new();
    let mut mid: Vec<u16> = Vec::new();
    let mut top: Vec<u8> = Vec::new();
    for hi in 0..(TRIE_LIMIT >> TOP_SHIFT) {
        let mut row = Vec::with_capacity(MID_PER_TOP as usize);
        for m in 0..MID_PER_TOP {
            let base = (hi << TOP_SHIFT) | (m << BLOCK_SHIFT);
            let block: Vec<u16> = (0..BLOCK_LEN)
                .map(|i| values.get(&(base + i)).copied().unwrap_or(0))
                .collect();
            let start = *blocks.entry(block.clone()).or_insert_with(|| {
                let start = u16::try_from(data.len())
                    .unwrap_or_else(|_| panic!("{name}: trie data exceeds 64K entries"));
                data.extend_from_slice(&block);
                start
            });
            row.push(start);
        }
        let next = rows.len();
        let index = *rows.entry(row.clone()).or_insert_with(|| {
            mid.extend_from_slice(&row);
            u8::try_from(next).unwrap_or_else(|_| panic!("{name}: more than 256 trie rows"))
        });
        top.push(index);
    }
    Trie { top, mid, data }
}

/// The shaped model.
pub(crate) struct Shaped {
    pub(crate) canonical: Trie,
    pub(crate) canonical_pool: Vec<u16>,
    pub(crate) compatibility: Trie,
    pub(crate) compatibility_pool: Vec<u16>,
    pub(crate) min_maybe: u16,
    pub(crate) min_decomposition: u16,
    pub(crate) min_nfc_yes: u16,
    pub(crate) min_nfc_no: u16,
    /// Per form, the lowest code point the quick check cannot pass as
    /// inert: every unit below it is a starter that stays as it is.
    pub(crate) min_nfc: u32,
    pub(crate) min_nfd: u32,
    pub(crate) min_nfkc: u32,
    pub(crate) min_nfkd: u32,
    pub(crate) max_canonical_units: usize,
    pub(crate) max_compatibility_units: usize,
}

fn push_utf16(pool: &mut Vec<u16>, cp: u32) {
    if cp < 0x1_0000 {
        pool.push(u16::try_from(cp).expect("BMP"));
    } else {
        let v = cp - 0x1_0000;
        pool.push(u16::try_from(0xD800 + (v >> 10)).expect("high surrogate"));
        pool.push(u16::try_from(0xDC00 + (v & 0x3FF)).expect("low surrogate"));
    }
}

fn utf16_len(cps: &[u32]) -> usize {
    cps.iter().map(|&c| if c < 0x1_0000 { 1 } else { 2 }).sum()
}

fn is_hangul_syllable(cp: u32) -> bool {
    (HANGUL_S..HANGUL_S + HANGUL_COUNT).contains(&cp)
}

/// The composition pairs, keyed by their first code point, and the code
/// points those pairs make and combine back with.
struct Compositions {
    by_first: BTreeMap<u32, Vec<(u32, u32)>>,
    composites: BTreeSet<u32>,
    combines_back: BTreeSet<u32>,
}

fn compositions(ucd: &Ucd, exclusions: &BTreeSet<u32>) -> Compositions {
    // Hangul is arithmetic: the UCD must not decompose a syllable itself.
    assert!(
        ucd.canonical
            .keys()
            .chain(ucd.compatibility.keys())
            .all(|&cp| !is_hangul_syllable(cp)),
        "UnicodeData decomposes a Hangul syllable; the arithmetic path would disagree"
    );
    for (&cp, mapped) in &ucd.canonical {
        assert!(
            !mapped.iter().any(|&m| is_hangul_syllable(m)),
            "U+{cp:X} decomposes to a Hangul syllable; decomposition must recurse through the arithmetic"
        );
    }

    // Primary composites: canonical pairs that are not excluded by the
    // list, are not singletons (a pair), and are not non-starter
    // decompositions (the composite and its first part are starters).
    let mut by_first: BTreeMap<u32, Vec<(u32, u32)>> = BTreeMap::new();
    let mut composites: BTreeSet<u32> = BTreeSet::new();
    for (&cp, mapped) in &ucd.canonical {
        if mapped.len() == 2
            && !exclusions.contains(&cp)
            && ucd.ccc(cp) == 0
            && ucd.ccc(mapped[0]) == 0
        {
            composites.insert(cp);
            by_first.entry(mapped[0]).or_default().push((mapped[1], cp));
        }
    }
    let mut combines_back: BTreeSet<u32> = by_first
        .values()
        .flatten()
        .map(|&(second, _)| second)
        .collect();
    combines_back.extend(HANGUL_V..HANGUL_V + HANGUL_V_COUNT);
    combines_back.extend(HANGUL_T + 1..HANGUL_T + HANGUL_T_COUNT);
    for &cp in &combines_back {
        assert!(
            !ucd.canonical.contains_key(&cp),
            "U+{cp:X} combines back but decomposes; the quick check's regions assume not"
        );
    }
    for &first in by_first.keys() {
        assert_eq!(
            ucd.ccc(first),
            0,
            "composition first U+{first:X} is not a starter"
        );
        assert!(
            !ucd.canonical.contains_key(&first) || composites.contains(&first),
            "composition first U+{first:X} decomposes and is not a primary composite: its list is unreachable"
        );
    }
    for &cp in &composites {
        assert_eq!(
            ucd.ccc(cp),
            0,
            "primary composite U+{cp:X} is not a starter"
        );
    }

    Compositions {
        by_first,
        composites,
        combines_back,
    }
}

/// The canonical trie's values and pool, with the pool's region bounds.
struct CanonicalPool {
    pool: Vec<u16>,
    values: BTreeMap<u32, u16>,
    min_maybe: u16,
    min_decomposition: u16,
    min_nfc_yes: u16,
    min_nfc_no: u16,
}

/// A primary composite whose decomposition opens with a code point that
/// combines back (U+16D68 is U+16D67 twice, and U+16D67 composes with a
/// preceding U+16D63) is in NFC only if nothing before it composes: NFC
/// "maybe", like the code point it opens with.
fn opens_combining(ucd: &Ucd, composed: &Compositions, cp: u32) -> bool {
    composed
        .combines_back
        .contains(&ucd.decomposed(cp, false)[0])
}

/// The next pool offset, which must stay below the `MARK` values.
fn pool_offset(pool: &[u16]) -> u16 {
    u16::try_from(pool.len())
        .ok()
        .filter(|&o| o < MARK)
        .expect("canonical pool reaches the MARK values")
}

/// One code point's pool entry: its header, its full canonical
/// decomposition, and its composition list if it opens one.
fn push_entry(
    ucd: &Ucd,
    composed: &Compositions,
    pool: &mut Vec<u16>,
    values: &mut BTreeMap<u32, u16>,
    cp: u32,
) {
    values.insert(cp, pool_offset(pool));
    let decomposition: Vec<u32> = if ucd.canonical.contains_key(&cp) {
        ucd.decomposed(cp, false)
    } else {
        Vec::new()
    };
    let units = utf16_len(&decomposition);
    assert!(
        units <= usize::from(LENGTH_MASK),
        "U+{cp:X}: canonical decomposition of {units} units overflows the header"
    );
    let list = composed.by_first.get(&cp);
    let mut header = u16::try_from(units).expect("length");
    if list.is_some() {
        header |= HAS_COMPOSITIONS;
    }
    pool.push(header);
    for &d in &decomposition {
        push_utf16(pool, d);
    }
    if let Some(list) = list {
        let mut sorted = list.clone();
        sorted.sort_unstable();
        pool.push(u16::try_from(sorted.len()).expect("composition count"));
        for (second, composite) in sorted {
            assert!(second < 0x10_0000 && composite < 0x10_0000);
            pool.push(u16::try_from(second & 0xFFFF).expect("low"));
            pool.push(u16::try_from(composite & 0xFFFF).expect("low"));
            pool.push(u16::try_from((second >> 16) | ((composite >> 16) << 8)).expect("planes"));
        }
    }
}

/// The canonical pool, by region.
fn canonical_pool(ucd: &Ucd, composed: &Compositions) -> CanonicalPool {
    let mut pool: Vec<u16> = vec![0];
    let mut values: BTreeMap<u32, u16> = BTreeMap::new();
    let mut entry = |pool: &mut Vec<u16>, cp: u32| push_entry(ucd, composed, pool, &mut values, cp);
    let compose_only: Vec<u32> = composed
        .by_first
        .keys()
        .copied()
        .filter(|cp| !ucd.canonical.contains_key(cp))
        .collect();
    let back = &composed.combines_back;
    for &cp in compose_only.iter().filter(|cp| !back.contains(cp)) {
        entry(&mut pool, cp);
    }
    let min_maybe = pool_offset(&pool);
    for &cp in compose_only.iter().filter(|cp| back.contains(cp)) {
        entry(&mut pool, cp);
    }
    let min_decomposition = pool_offset(&pool);
    let composites = &composed.composites;
    for &cp in composites
        .iter()
        .filter(|&&cp| opens_combining(ucd, composed, cp))
    {
        entry(&mut pool, cp);
    }
    let min_nfc_yes = pool_offset(&pool);
    for &cp in composites
        .iter()
        .filter(|&&cp| !opens_combining(ucd, composed, cp))
    {
        entry(&mut pool, cp);
    }
    let min_nfc_no = pool_offset(&pool);
    for &cp in ucd.canonical.keys().filter(|cp| !composites.contains(cp)) {
        entry(&mut pool, cp);
    }
    let mut shaped = CanonicalPool {
        pool,
        values,
        min_maybe,
        min_decomposition,
        min_nfc_yes,
        min_nfc_no,
    };
    add_marks(ucd, composed, &mut shaped);
    shaped
}

/// Everything else with a ccc or combining back is a `MARK` value.
fn add_marks(ucd: &Ucd, composed: &Compositions, shaped: &mut CanonicalPool) {
    let combines_back = &composed.combines_back;
    let marks: BTreeSet<u32> = ucd
        .ccc
        .keys()
        .chain(combines_back.iter())
        .copied()
        .collect();
    for cp in marks {
        if let Some(&v) = shaped.values.get(&cp) {
            // A decomposable mark (U+0344, U+0F73) keeps its pool entry: its
            // ccc is never read, because the quick check stops at it and
            // decomposition replaces it. A starter that both composes
            // forward and combines back (U+113C2, U+16D67) keeps its entry
            // in the "maybe" region, which says both.
            assert!(
                ucd.canonical.contains_key(&cp)
                    || (combines_back.contains(&cp)
                        && ucd.ccc(cp) == 0
                        && (shaped.min_maybe..shaped.min_decomposition).contains(&v)),
                "U+{cp:X} has two canonical values"
            );
            continue;
        }
        let mut v = MARK | u16::from(ucd.ccc(cp));
        if combines_back.contains(&cp) {
            v |= MARK_COMBINES_BACK;
        }
        assert_ne!(v, MARK, "U+{cp:X}: an inert MARK value");
        shaped.values.insert(cp, v);
    }
}

/// The compatibility pool: its values, its units and its longest entry.
/// The longest full (recursive) compatibility decomposition the runtime is
/// built for, in code points: U+FDFA's, the longest in the UCD. Each code
/// point is at most two UTF-16 units, so the units a decomposition writes
/// stay within twice this, inside the per-code-point headroom
/// `NTS_NORM_PENDING_LIMIT` keeps in `runtime/c/nts_normalize.c`.
pub(crate) const MAX_COMPATIBILITY_CODE_POINTS: usize = 18;

/// The compatibility pool, its offsets, and the longest decomposition in
/// UTF-16 units. A full compatibility decomposition past
/// [`MAX_COMPATIBILITY_CODE_POINTS`] fails the build.
pub(crate) fn compatibility_pool(ucd: &Ucd) -> (Vec<u16>, BTreeMap<u32, u16>, usize) {
    // Only where the full decompositions differ.
    let mut compatibility_pool: Vec<u16> = vec![0];
    let mut compatibility_values: BTreeMap<u32, u16> = BTreeMap::new();
    let mut max_compatibility_units = 0;
    let decomposable: BTreeSet<u32> = ucd
        .canonical
        .keys()
        .chain(ucd.compatibility.keys())
        .copied()
        .collect();
    for &cp in &decomposable {
        let compatibility = ucd.decomposed(cp, true);
        if compatibility == ucd.decomposed(cp, false) {
            continue;
        }
        assert!(
            compatibility.len() <= MAX_COMPATIBILITY_CODE_POINTS,
            "the full compatibility decomposition of U+{cp:04X} is {} code points; the runtime \
             is built for at most {MAX_COMPATIBILITY_CODE_POINTS}",
            compatibility.len()
        );
        let units = utf16_len(&compatibility);
        max_compatibility_units = max_compatibility_units.max(units);
        compatibility_values.insert(
            cp,
            u16::try_from(compatibility_pool.len()).expect("compatibility pool fits u16"),
        );
        compatibility_pool.push(u16::try_from(units).expect("length"));
        for &d in &compatibility {
            push_utf16(&mut compatibility_pool, d);
        }
    }

    (
        compatibility_pool,
        compatibility_values,
        max_compatibility_units,
    )
}

pub(crate) fn build(ucd: &Ucd, exclusions: &BTreeSet<u32>) -> Shaped {
    let composed = compositions(ucd, exclusions);
    let canonical = canonical_pool(ucd, &composed);
    let (compatibility_pool, compatibility_values, max_compatibility_units) =
        compatibility_pool(ucd);
    let max_canonical_units = ucd
        .canonical
        .keys()
        .map(|&cp| utf16_len(&ucd.decomposed(cp, false)))
        .max()
        .expect("canonical decompositions");

    // The quick check's per-form floors: the first code point NFD, and NFC,
    // cannot pass as inert, and the first a compatibility mapping changes.
    let decomposing_floor = ucd
        .canonical
        .keys()
        .chain(ucd.ccc.keys())
        .copied()
        .chain([HANGUL_S])
        .min()
        .expect("canonical data");
    let composing_floor = ucd
        .canonical
        .keys()
        .filter(|&&cp| !composed.composites.contains(&cp) || opens_combining(ucd, &composed, cp))
        .chain(ucd.ccc.keys())
        .chain(composed.combines_back.iter())
        .copied()
        .min()
        .expect("canonical data");
    let compatibility_floor = *compatibility_values
        .keys()
        .next()
        .expect("compatibility data");
    // The facts the runtime's fast paths are built on.
    assert!(
        composing_floor > 0xFF,
        "a Latin-1 code point is no longer NFC-inert; the one-byte NFC path is unsound"
    );
    assert!(
        decomposing_floor > 0x7F && compatibility_floor > 0x7F,
        "an ASCII code point is no longer inert in every form; the ASCII path is unsound"
    );
    assert!(
        max_canonical_units <= 8,
        "canonical decompositions grew past 8 units"
    );

    Shaped {
        canonical: shape_trie(&canonical.values, "canonical"),
        canonical_pool: canonical.pool,
        compatibility: shape_trie(&compatibility_values, "compatibility"),
        compatibility_pool,
        min_maybe: canonical.min_maybe,
        min_decomposition: canonical.min_decomposition,
        min_nfc_yes: canonical.min_nfc_yes,
        min_nfc_no: canonical.min_nfc_no,
        min_nfc: composing_floor,
        min_nfd: decomposing_floor,
        min_nfkc: composing_floor.min(compatibility_floor),
        min_nfkd: decomposing_floor.min(compatibility_floor),
        max_canonical_units,
        max_compatibility_units,
    }
}

fn emit_u16s(out: &mut String, name: &str, values: &[u16]) {
    let _ = writeln!(out, "pub static {name}: [u16; {}] = [", values.len());
    for chunk in values.chunks(12) {
        let _ = write!(out, "   ");
        for v in chunk {
            let _ = write!(out, " {v:#06x},");
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "];");
}

fn emit_trie(out: &mut String, prefix: &str, trie: &Trie) {
    let _ = writeln!(out, "pub static {prefix}_TOP: [u8; {}] = [", trie.top.len());
    for chunk in trie.top.chunks(24) {
        let _ = write!(out, "   ");
        for v in chunk {
            let _ = write!(out, " {v},");
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "];");
    emit_u16s(out, &format!("{prefix}_MID"), &trie.mid);
    emit_u16s(out, &format!("{prefix}_DATA"), &trie.data);
}

pub(crate) fn emit(out: &mut String, shaped: &Shaped) {
    let _ = writeln!(out, "pub const TRIE_LIMIT: u32 = {TRIE_LIMIT:#x};");
    let _ = writeln!(out, "pub const TOP_SHIFT: u32 = {TOP_SHIFT};");
    let _ = writeln!(out, "pub const BLOCK_SHIFT: u32 = {BLOCK_SHIFT};");
    let _ = writeln!(out, "pub const MARK: u16 = {MARK:#06x};");
    let _ = writeln!(
        out,
        "pub const MARK_COMBINES_BACK: u16 = {MARK_COMBINES_BACK:#06x};"
    );
    let _ = writeln!(
        out,
        "pub const HAS_COMPOSITIONS: u16 = {HAS_COMPOSITIONS:#06x};"
    );
    let _ = writeln!(out, "pub const LENGTH_MASK: u16 = {LENGTH_MASK:#06x};");
    let _ = writeln!(out, "pub const MIN_MAYBE: u16 = {};", shaped.min_maybe);
    let _ = writeln!(
        out,
        "pub const MIN_DECOMPOSITION: u16 = {};",
        shaped.min_decomposition
    );
    let _ = writeln!(out, "pub const MIN_NFC_YES: u16 = {};", shaped.min_nfc_yes);
    let _ = writeln!(out, "pub const MIN_NFC_NO: u16 = {};", shaped.min_nfc_no);
    let _ = writeln!(out, "pub const MIN_NFC: u32 = {:#x};", shaped.min_nfc);
    let _ = writeln!(out, "pub const MIN_NFD: u32 = {:#x};", shaped.min_nfd);
    let _ = writeln!(out, "pub const MIN_NFKC: u32 = {:#x};", shaped.min_nfkc);
    let _ = writeln!(out, "pub const MIN_NFKD: u32 = {:#x};", shaped.min_nfkd);
    let _ = writeln!(
        out,
        "pub const MAX_CANONICAL_UNITS: usize = {};",
        shaped.max_canonical_units
    );
    let _ = writeln!(
        out,
        "pub const MAX_COMPATIBILITY_UNITS: usize = {};",
        shaped.max_compatibility_units
    );
    emit_trie(out, "CANONICAL", &shaped.canonical);
    emit_u16s(out, "CANONICAL_POOL", &shaped.canonical_pool);
    emit_trie(out, "COMPATIBILITY", &shaped.compatibility);
    emit_u16s(out, "COMPATIBILITY_POOL", &shaped.compatibility_pool);
}
