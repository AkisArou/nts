//! What `toLocaleUpperCase` and `toLocaleLowerCase` read beyond the default
//! case tables, for the four languages V8 maps differently: Azerbaijani and
//! Turkish, Lithuanian, and Greek.
//!
//! The first three are conditional lines of `SpecialCasing.txt`, whose
//! conditions ask for combining classes and `Soft_Dotted`. Greek uppercase is
//! not in the UCD: it is CLDR's `el-Upper`, which removes accents and keeps a
//! dialytika. Its letters follow from the canonical decompositions, so they
//! are derived here ([`greek_letters`]) rather than copied.

use crate::normalization::{Form, normalize};
use crate::{CaseMapping, Direction, generated, map_case, property_escape};

/// Combining class 230 (Above), as sorted inclusive ranges.
pub const COMBINING_ABOVE_RANGES: &[(u32, u32)] = &generated::COMBINING_ABOVE_RANGES;
/// Every other nonzero combining class, as sorted inclusive ranges.
pub const COMBINING_OTHER_RANGES: &[(u32, u32)] = &generated::COMBINING_OTHER_RANGES;

/// `Soft_Dotted`: the letters whose dot an accent above replaces.
///
/// # Panics
///
/// Never: the generated tables hold every binary property ECMA-262 names.
#[must_use]
pub fn soft_dotted_ranges() -> &'static [(u32, u32)] {
    property_escape("Soft_Dotted", None).expect("a generated property")
}

/// The blocks holding Greek letters, as inclusive ranges. U+2126 (OHM SIGN)
/// is the one Greek letter outside them.
pub const GREEK_BLOCKS: [(u32, u32); 2] = [(0x0370, 0x03ff), (0x1f00, 0x1fff)];

/// The flags a [`greek_letters`] entry carries above its ten-bit capital.
#[derive(Clone, Copy, Debug)]
pub struct GreekLetter {
    /// The letter is a vowel, which an accent marks for the next one.
    pub vowel: u16,
    /// It carries a tonos, varia or perispomeni.
    pub accent: u16,
    /// It carries a dialytika.
    pub dialytika: u16,
    /// It carries an iota subscript, a capital iota in uppercase.
    pub ypogegrammeni: u16,
    /// The capital's own bits: U+0370..U+03FF.
    pub capital: u16,
}

pub const GREEK_LETTER: GreekLetter = GreekLetter {
    vowel: 0x1000,
    accent: 0x2000,
    dialytika: 0x4000,
    ypogegrammeni: 0x8000,
    capital: 0x03ff,
};

/// Every code point of [`GREEK_BLOCKS`], in order: `0` for one that maps by
/// default, or a Greek letter's unaccented capital with [`GREEK_LETTER`]'s
/// flags for the marks its decomposition carries.
#[must_use]
pub fn greek_letters() -> Vec<u16> {
    GREEK_BLOCKS
        .iter()
        .flat_map(|&(lo, hi)| lo..=hi)
        .map(greek_letter)
        .collect()
}

fn has(ranges: &[(u32, u32)], cp: u32) -> bool {
    crate::in_ranges(ranges, cp)
}

fn greek_letter(cp: u32) -> u16 {
    let letters = property_escape("L", None).expect("a generated category");
    let greek = property_escape("Script", Some("Greek")).expect("a generated script");
    let unit = u16::try_from(cp).expect("the Greek blocks are in the BMP");
    let decomposed = normalize(Form::Nfd, &[unit]);
    let base = u32::from(decomposed[0]);
    if !has(greek, cp) || !(has(letters, cp) || has(letters, base)) {
        return 0;
    }
    let mut flags = 0;
    for &mark in &decomposed[1..] {
        flags |= match mark {
            0x0300 | 0x0301 | 0x0342 => GREEK_LETTER.accent,
            0x0308 => GREEK_LETTER.dialytika,
            0x0345 => GREEK_LETTER.ypogegrammeni,
            // Breathings, macron and breve are dropped without a trace.
            0x0304 | 0x0306 | 0x0313 | 0x0314 => 0,
            _ => return 0,
        };
    }
    let capital = match map_case(Direction::Upper, base) {
        CaseMapping::Unchanged => base,
        CaseMapping::Single(capital) => capital,
        CaseMapping::Exception(_) => return 0,
    };
    let capital = u16::try_from(capital).expect("a Greek capital is in the BMP");
    assert_eq!(
        capital & !GREEK_LETTER.capital,
        0,
        "the capital of U+{cp:04X} leaves its ten bits"
    );
    if matches!(
        capital,
        0x0391 | 0x0395 | 0x0397 | 0x0399 | 0x039f | 0x03a5 | 0x03a9
    ) {
        flags |= GREEK_LETTER.vowel;
    }
    flags | capital
}

#[cfg(test)]
mod tests {
    use super::{COMBINING_ABOVE_RANGES, COMBINING_OTHER_RANGES, GREEK_LETTER, greek_letters, has};

    fn letter(cp: u32) -> u16 {
        let at = if cp < 0x0400 {
            cp - 0x0370
        } else {
            0x90 + cp - 0x1f00
        };
        greek_letters()[usize::try_from(at).expect("a Greek code point")]
    }

    #[test]
    fn greek_letters_lose_their_accents_and_keep_what_uppercase_shows() {
        let flags = GREEK_LETTER;
        assert_eq!(letter(0x03b1), 0x0391 | flags.vowel); // alpha
        assert_eq!(letter(0x03ac), 0x0391 | flags.vowel | flags.accent);
        assert_eq!(
            letter(0x0390), // iota with dialytika and tonos
            0x0399 | flags.vowel | flags.accent | flags.dialytika
        );
        assert_eq!(letter(0x1f80), 0x0391 | flags.vowel | flags.ypogegrammeni);
        assert_eq!(letter(0x03b2), 0x0392); // beta, no vowel
        assert_eq!(letter(0x0385), 0); // a spacing mark, not a letter
        assert_eq!(letter(0x0378), 0); // unassigned
    }

    #[test]
    fn the_combining_classes_separate_above_from_the_rest() {
        assert!(has(COMBINING_ABOVE_RANGES, 0x0307) && !has(COMBINING_OTHER_RANGES, 0x0307));
        assert!(has(COMBINING_OTHER_RANGES, 0x0323) && !has(COMBINING_ABOVE_RANGES, 0x0323));
        assert!(!has(COMBINING_ABOVE_RANGES, 0x41) && !has(COMBINING_OTHER_RANGES, 0x41));
    }
}
