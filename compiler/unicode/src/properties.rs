//! `RegExp` property escapes: the code points `\p{Name}` and
//! `\p{Name=Value}` name, exactly as ECMA-262 spells them (no loose
//! matching), generated from the vendored UCD by `build.rs`.

#[allow(
    unreachable_pub,
    dead_code,
    clippy::unreadable_literal,
    clippy::too_many_lines
)]
pub(crate) mod generated {
    include!(concat!(env!("OUT_DIR"), "/property_tables.rs"));
}

/// The set a property escape names, as sorted, disjoint, non-adjacent
/// inclusive code-point ranges; `None` for a name ECMA-262 does not accept.
///
/// `value` is `Some` for `\p{Name=Value}`, where `Name` is
/// `General_Category`, `Script` or `Script_Extensions` (or `gc`, `sc`,
/// `scx`). A lone name is a `General_Category` value or a binary property.
/// The result is the property itself; `\P`, classes and case folding are
/// the pattern compiler's.
#[must_use]
pub fn property_escape(name: &str, value: Option<&str>) -> Option<&'static [(u32, u32)]> {
    match value {
        Some(value) => match name {
            "General_Category" | "gc" => generated::general_category(value),
            "Script" | "sc" => generated::script(value),
            "Script_Extensions" | "scx" => generated::script_extensions(value),
            _ => None,
        },
        None => generated::general_category(name).or_else(|| generated::binary(name)),
    }
}

/// A property of strings: its one-code-point members as inclusive ranges,
/// and its longer members as code-point sequences.
pub type StringProperty = (&'static [(u32, u32)], &'static [&'static [u32]]);

/// The set a `v`-mode property of strings names (`\p{RGI_Emoji}` and the
/// six it unites): its one-code-point members as sorted, merged inclusive
/// ranges, and its longer members as code-point sequences, sorted. `None`
/// for any other name; these names are valid only under `v`.
#[must_use]
pub fn string_property(name: &str) -> Option<StringProperty> {
    generated::string_property(name)
}

#[cfg(test)]
mod tests {
    use super::{generated, property_escape};

    fn has(name: &str, value: Option<&str>, cp: u32) -> bool {
        property_escape(name, value)
            .expect("an accepted name")
            .iter()
            .any(|&(lo, hi)| (lo..=hi).contains(&cp))
    }

    #[test]
    fn every_set_is_sorted_merged_and_in_range() {
        let kinds = [
            generated::GENERAL_CATEGORY_NAMES,
            generated::SCRIPT_NAMES,
            generated::SCRIPT_EXTENSIONS_NAMES,
            generated::BINARY_NAMES,
        ];
        for (kind, names) in kinds.into_iter().enumerate() {
            for names in names {
                let set = match kind {
                    0 => generated::general_category(names[0]),
                    1 => generated::script(names[0]),
                    2 => generated::script_extensions(names[0]),
                    _ => generated::binary(names[0]),
                }
                .expect("a listed name resolves");
                for pair in set.windows(2) {
                    assert!(pair[0].1 + 1 < pair[1].0, "{names:?}: {pair:?}");
                }
                for &(lo, hi) in set {
                    assert!(lo <= hi && hi <= 0x10_FFFF, "{names:?}");
                }
                for name in *names {
                    let again = match kind {
                        0 => generated::general_category(name),
                        1 => generated::script(name),
                        2 => generated::script_extensions(name),
                        _ => generated::binary(name),
                    };
                    assert_eq!(again, Some(set), "{name} is an alias of {}", names[0]);
                }
            }
        }
    }

    #[test]
    fn names_are_exact() {
        for name in [
            "L",
            "Letter",
            "LC",
            "Cased_Letter",
            "digit",
            "punct",
            "cntrl",
        ] {
            assert!(property_escape(name, None).is_some(), "{name}");
        }
        for name in ["space", "White_Space", "Alpha", "Bidi_M", "EBase", "Any"] {
            assert!(property_escape(name, None).is_some(), "{name}");
        }
        // No loose matching, no non-ECMA properties or aliases, no
        // Katakana_Or_Hiragana.
        for name in [
            "WSpace",
            "letter",
            "L&",
            "lc",
            "isL",
            "IDSU",
            "Basic_Emoji",
            "InGreek",
        ] {
            assert!(property_escape(name, None).is_none(), "{name}");
        }
        assert!(property_escape("Script", Some("Hrkt")).is_none());
        assert!(property_escape("scx", Some("Katakana_Or_Hiragana")).is_none());
        assert!(property_escape("Script", Some("Unknown")).is_some());
        assert!(property_escape("sc", Some("Qaai")).is_some());
        assert!(property_escape("Lu", Some("Lu")).is_none());
        assert!(property_escape("gc", Some("Alphabetic")).is_none());
    }

    #[test]
    fn properties_of_strings() {
        let (keycap_points, keycaps) =
            super::string_property("Emoji_Keycap_Sequence").expect("keycaps");
        assert_eq!(keycap_points, []);
        assert!(keycaps.contains(&&[0x23, 0xFE0F, 0x20E3][..]));
        let (points, strings) = super::string_property("RGI_Emoji").expect("RGI_Emoji");
        assert!(points.iter().any(|&(lo, hi)| (lo..=hi).contains(&0x231A)));
        assert!(strings.contains(&&[0x1F1EC, 0x1F1EB][..])); // flag: French Guiana
        assert!(strings.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(super::string_property("Emoji").is_none());
        assert!(property_escape("RGI_Emoji", None).is_none());
    }

    #[test]
    fn memberships() {
        assert!(has("Lu", None, 0x41) && !has("Lu", None, 0x61));
        assert!(has("gc", Some("L"), 0x1_0400)); // Deseret capital long I
        assert!(has("Cn", None, 0x0378) && has("Assigned", None, 0x41));
        assert!(!has("Assigned", None, 0x0378));
        assert!(has("Cs", None, 0xD800) && has("Co", None, 0xE000));
        // U+0342 (combining perispomeni) is Inherited by Script, Greek by
        // Script_Extensions.
        assert!(has("sc", Some("Zinh"), 0x0342) && !has("sc", Some("Grek"), 0x0342));
        assert!(has("scx", Some("Grek"), 0x0342) && !has("scx", Some("Zinh"), 0x0342));
        assert!(has("sc", Some("Zzzz"), 0x0378) && has("scx", Some("Unknown"), 0x0378));
        assert!(has("Bidi_Mirrored", None, 0x28) && !has("Bidi_M", None, 0x41));
        assert!(has("CWKCF", None, 0x41) && !has("CWKCF", None, 0x61));
        assert!(has("Extended_Pictographic", None, 0x1_F600));
        assert!(has("ASCII", None, 0x7F) && !has("ASCII", None, 0x80));
    }
}
