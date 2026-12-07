//! `nts_normalize_tables.h`: the normalization tables as C data, printed
//! from the compiler's Unicode model ([`nts_unicode::normalization::tables`])
//! so an emitted program carries exactly that model.
//!
//! The header is data only; `nts_normalize.c` holds the algorithm. The
//! canonical tables (ccc, canonical decompositions, compositions) serve every
//! form. The compatibility tables are printed only for a program that reaches
//! NFKC or NFKD -- by name, or through a form chosen at run time -- and their
//! presence is `__nts_NORMALIZE_COMPAT`, which compiles the compatibility
//! paths in.

use std::fmt::Write as _;
use std::sync::LazyLock;

use nts_unicode::normalization::tables as t;

use super::{Normalization, UnicodeNeeds};

// The probe counts allocations through GNU ld's `--wrap`, an ELF linker flag.
#[cfg(all(test, target_os = "linux"))]
#[path = "normalize_tables/runtime_tests.rs"]
mod runtime_tests;

/// The name the generated tables ship under, beside `nts_normalize.c`.
pub(super) const HEADER_NAME: &str = "nts_normalize_tables.h";

/// The generated header for one program's recorded needs. Fixed per needs
/// for a compiler build, so each shape is generated once per process.
pub(super) fn header(needs: UnicodeNeeds) -> &'static str {
    static CANONICAL: LazyLock<String> = LazyLock::new(|| generate(false));
    static BOTH: LazyLock<String> = LazyLock::new(|| generate(true));
    #[cfg(test)]
    super::notices::TABLES_RENDERED.with(|count| count.set(count.get() + 1));
    match needs.normalization {
        Normalization::Compatibility => &BOTH,
        Normalization::Canonical => &CANONICAL,
        Normalization::None => "",
    }
}

fn array_u16(out: &mut String, name: &str, values: &[u16]) {
    let _ = writeln!(out, "static const uint16_t {name}[{}] = {{", values.len());
    for chunk in values.chunks(12) {
        let _ = write!(out, " ");
        for v in chunk {
            let _ = write!(out, " {v:#06x},");
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "}};");
}

fn array_u8(out: &mut String, name: &str, values: &[u8]) {
    let _ = writeln!(out, "static const uint8_t {name}[{}] = {{", values.len());
    for chunk in values.chunks(24) {
        let _ = write!(out, " ");
        for v in chunk {
            let _ = write!(out, " {v},");
        }
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "}};");
}

fn generate(compatibility: bool) -> String {
    let (major, minor, patch) = nts_unicode::UNICODE_VERSION;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "/* Generated from the compiler's Unicode model of UCD {major}.{minor}.{patch};"
    );
    let _ = writeln!(
        out,
        " * do not edit. Unicode License V3: notices/unicode-data/LICENSE. */"
    );
    let _ = writeln!(out, "#ifndef __nts_NORMALIZE_TABLES_H");
    let _ = writeln!(out, "#define __nts_NORMALIZE_TABLES_H");
    let _ = writeln!(out);
    let _ = writeln!(out, "#include <stdint.h>");
    let _ = writeln!(out);
    for (name, value) in [
        ("TRIE_LIMIT", t::TRIE_LIMIT),
        ("TOP_SHIFT", t::TOP_SHIFT),
        ("BLOCK_SHIFT", t::BLOCK_SHIFT),
        ("MARK", u32::from(t::MARK)),
        ("MARK_COMBINES_BACK", u32::from(t::MARK_COMBINES_BACK)),
        ("HAS_COMPOSITIONS", u32::from(t::HAS_COMPOSITIONS)),
        ("LENGTH_MASK", u32::from(t::LENGTH_MASK)),
        ("MIN_MAYBE", u32::from(t::MIN_MAYBE)),
        ("MIN_DECOMPOSITION", u32::from(t::MIN_DECOMPOSITION)),
        ("MIN_NFC_YES", u32::from(t::MIN_NFC_YES)),
        ("MIN_NFC_NO", u32::from(t::MIN_NFC_NO)),
        ("MIN_NFC", t::MIN_NFC),
        ("MIN_NFD", t::MIN_NFD),
        ("MIN_NFKC", t::MIN_NFKC),
        ("MIN_NFKD", t::MIN_NFKD),
    ] {
        let _ = writeln!(out, "#define __nts_NORM_{name} {value:#x}u");
    }
    let _ = writeln!(out);
    array_u8(&mut out, "__nts_norm_canonical_top", &t::CANONICAL_TOP);
    array_u16(&mut out, "__nts_norm_canonical_mid", &t::CANONICAL_MID);
    array_u16(&mut out, "__nts_norm_canonical_data", &t::CANONICAL_DATA);
    array_u16(&mut out, "__nts_norm_canonical_pool", &t::CANONICAL_POOL);
    if compatibility {
        let _ = writeln!(out);
        let _ = writeln!(out, "#define __nts_NORMALIZE_COMPAT 1");
        array_u8(&mut out, "__nts_norm_compat_top", &t::COMPATIBILITY_TOP);
        array_u16(&mut out, "__nts_norm_compat_mid", &t::COMPATIBILITY_MID);
        array_u16(&mut out, "__nts_norm_compat_data", &t::COMPATIBILITY_DATA);
        array_u16(&mut out, "__nts_norm_compat_pool", &t::COMPATIBILITY_POOL);
    }
    let _ = writeln!(out, "#endif");
    out
}

#[cfg(test)]
mod tests {
    use super::super::{Normalization, UnicodeNeeds};

    fn needs(normalization: Normalization) -> UnicodeNeeds {
        UnicodeNeeds {
            normalization,
            ..UnicodeNeeds::NONE
        }
    }

    /// Each variant prints only the data its forms read: the compatibility
    /// tables, and the switch that compiles their paths in, only with NFKC,
    /// NFKD or a form chosen at run time.
    #[test]
    fn each_variant_prints_only_its_tables() {
        assert_eq!(super::header(needs(Normalization::None)), "");
        let canonical = super::header(needs(Normalization::Canonical));
        assert!(canonical.contains("__nts_norm_canonical_pool"));
        assert!(!canonical.contains("__nts_norm_compat_"));
        assert!(!canonical.contains("__nts_NORMALIZE_COMPAT"));
        let both = super::header(needs(Normalization::Compatibility));
        assert!(both.contains("__nts_norm_canonical_pool"));
        assert!(both.contains("__nts_norm_compat_pool"));
        assert!(both.contains("#define __nts_NORMALIZE_COMPAT 1"));
        let (major, minor, patch) = nts_unicode::UNICODE_VERSION;
        assert!(canonical.contains(&format!("UCD {major}.{minor}.{patch}")));
    }

    /// The recorded needs, by the helper names lowering emits.
    #[test]
    fn helper_names_select_the_tables() {
        for (name, level) in [
            ("nts_str_normalize_nfc", Normalization::Canonical),
            ("nts_str_normalize_nfd", Normalization::Canonical),
            ("nts_str_normalize_nfkc", Normalization::Compatibility),
            ("nts_str_normalize_nfkd", Normalization::Compatibility),
            ("nts_str_normalize", Normalization::Compatibility),
            ("nts_str_normalization_form", Normalization::Canonical),
            ("nts_str_to_lower_case", Normalization::None),
        ] {
            let mut recorded = UnicodeNeeds::NONE;
            recorded.record(name);
            assert_eq!(recorded.normalization, level, "{name}");
        }
    }
}
