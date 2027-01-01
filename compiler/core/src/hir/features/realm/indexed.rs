//! Initial properties and extracted entry points of Array and String.

use super::{
    IntrinsicId, RealmEntry, RealmKey, RealmNumber, RealmObject, RealmProperty, RealmPropertyKind,
    RealmSlots, RealmValue, StringIndex, WellKnownSymbol,
};

const OBJECT: Option<IntrinsicId> = Some(IntrinsicId("Object.prototype"));
const ARRAY_SPECIES: &str = "get Array.species";
const UNSCOPABLES: &str = "Array.prototype.unscopables";

// Keep the method property and its canonical function in the same row.
macro_rules! indexed_realm {
    (
        $catalogue:ident, $root:literal, $slots:expr, $length_writable:literal;
        static { $( $static_name:literal : $static_length:literal ),* $(,)? }
        static_properties [ $( $static_property:expr ),* $(,)? ]
        methods { $( $name:literal $( | $alias:literal )? : $length:literal $( => $entry:expr )? ),* $(,)? }
        prototype_properties [ $( $prototype_property:expr ),* $(,)? ]
        extra [ $( $extra:expr ),* $(,)? ]
    ) => {
        pub(in crate::hir::features) const $catalogue: &[RealmObject] = &[
            RealmObject::function($root, $root, 1, true, &[
                RealmProperty::fixed(
                    "prototype",
                    RealmValue::Intrinsic(IntrinsicId(concat!($root, ".prototype"))),
                ),
                $( RealmProperty::method($static_name, concat!($root, ".", $static_name)), )*
                $( $static_property, )*
            ]).with_entry(RealmEntry::Unsupported),
            RealmObject::object(
                concat!($root, ".prototype"),
                OBJECT,
                $slots,
                &[
                    RealmProperty::data(
                        "length",
                        RealmValue::Number(RealmNumber::new(0.0)),
                        $length_writable,
                        false,
                    ),
                    RealmProperty::method("constructor", $root),
                    $(
                        RealmProperty::method($name, concat!($root, ".prototype.", $name)),
                        $( RealmProperty::method($alias, concat!($root, ".prototype.", $name)), )?
                    )*
                    $( $prototype_property, )*
                ],
            ),
            $(
                RealmObject::function(
                    concat!($root, ".", $static_name), $static_name, $static_length, false, &[],
                ).with_entry(RealmEntry::Unsupported),
            )*
            $(
                RealmObject::function(
                    concat!($root, ".prototype.", $name), $name, $length, false, &[],
                ).with_entry(indexed_realm!(@entry $( $entry )?)),
            )*
            $( $extra, )*
        ];
    };
    (@entry $entry:expr) => { $entry };
    (@entry) => { RealmEntry::Unsupported };
}

macro_rules! unscopables {
    ($($name:literal),* $(,)?) => {
        RealmObject::object(UNSCOPABLES, None, RealmSlots::Ordinary, &[
            $( RealmProperty {
                enumerable: true,
                ..RealmProperty::data($name, RealmValue::Boolean(true), true, true)
            }, )*
        ])
    };
}

indexed_realm! {
    ARRAY, "Array", RealmSlots::Array, true;
    static { "isArray": 1, "from": 1, "fromAsync": 1, "of": 0 }
    static_properties [
        RealmProperty {
            key: RealmKey::WellKnownSymbol(WellKnownSymbol::Species),
            kind: RealmPropertyKind::Accessor { get: Some(IntrinsicId(ARRAY_SPECIES)), set: None },
            enumerable: false,
            configurable: true,
        },
    ]
    methods {
        "at": 1 => RealmEntry::ArrayAt,
        "concat": 1,
        "copyWithin": 2,
        "fill": 1,
        "find": 1,
        "findIndex": 1,
        "findLast": 1,
        "findLastIndex": 1,
        "lastIndexOf": 1,
        "pop": 0,
        "push": 1,
        "reverse": 0,
        "shift": 0,
        "unshift": 1,
        "slice": 2,
        "sort": 1,
        "splice": 2,
        "includes": 1,
        "indexOf": 1,
        "join": 1,
        "keys": 0,
        "entries": 0,
        "values": 0,
        "forEach": 1,
        "filter": 1,
        "flat": 0,
        "flatMap": 1,
        "map": 1,
        "every": 1,
        "some": 1,
        "reduce": 1,
        "reduceRight": 1,
        "toReversed": 0,
        "toSorted": 1,
        "toSpliced": 2,
        "with": 2,
        "toLocaleString": 0,
        "toString": 0,
    }
    prototype_properties [
        RealmProperty::method("", "Array.prototype.values").symbol(WellKnownSymbol::Iterator),
        RealmProperty::data("", RealmValue::Intrinsic(IntrinsicId(UNSCOPABLES)), false, true)
            .symbol(WellKnownSymbol::Unscopables),
    ]
    extra [
        RealmObject::function(ARRAY_SPECIES, "get [Symbol.species]", 0, false, &[])
            .with_entry(RealmEntry::Unsupported),
        unscopables!(
            "at", "copyWithin", "entries", "fill", "find", "findIndex", "findLast",
            "findLastIndex", "flat", "flatMap", "includes", "keys", "toReversed", "toSorted",
            "toSpliced", "values",
        ),
    ]
}

const fn text(helper: &'static str, numbers: u8) -> RealmEntry {
    RealmEntry::StringHelper {
        helper,
        numbers,
        predicate: false,
    }
}

indexed_realm! {
    STRING, "String", RealmSlots::String(""), false;
    static { "fromCharCode": 1, "fromCodePoint": 1, "raw": 1 }
    static_properties []
    methods {
        "anchor": 1,
        "at": 1 => RealmEntry::StringIndex(StringIndex::Relative),
        "big": 0,
        "blink": 0,
        "bold": 0,
        "charAt": 1 => text("nts_str_char_at", 1),
        "charCodeAt": 1 => RealmEntry::StringIndex(StringIndex::CodeUnit),
        "codePointAt": 1 => RealmEntry::StringIndex(StringIndex::CodePoint),
        "concat": 1,
        "endsWith": 1,
        "fontcolor": 1,
        "fontsize": 1,
        "fixed": 0,
        "includes": 1,
        "indexOf": 1 => RealmEntry::StringSearch { helper: "nts_str_index_of_from" },
        "isWellFormed": 0 => RealmEntry::StringHelper {
            helper: "nts_str_is_well_formed", numbers: 0, predicate: true,
        },
        "italics": 0,
        "lastIndexOf": 1 => RealmEntry::StringSearch { helper: "nts_str_last_index_of_from" },
        "link": 1,
        "localeCompare": 1,
        "match": 1,
        "matchAll": 1,
        "normalize": 0,
        "padEnd": 1,
        "padStart": 1,
        "repeat": 1 => RealmEntry::StringRepeat,
        "replace": 2,
        "replaceAll": 2,
        "search": 1,
        "slice": 2 => text("nts_str_slice", 2),
        "small": 0,
        "split": 2,
        "strike": 0,
        "sub": 0,
        "substr": 2,
        "substring": 2 => text("nts_str_substring", 2),
        "sup": 0,
        "startsWith": 1,
        "toString": 0 => RealmEntry::StringIdentity,
        "toWellFormed": 0 => text("nts_str_to_well_formed", 0),
        "trim": 0 => text("nts_str_trim", 0),
        "trimStart" | "trimLeft": 0 => text("nts_str_trim_start", 0),
        "trimEnd" | "trimRight": 0 => text("nts_str_trim_end", 0),
        "toLocaleLowerCase": 0,
        "toLocaleUpperCase": 0,
        "toLowerCase": 0 => text("nts_str_to_lower_case", 0),
        "toUpperCase": 0 => text("nts_str_to_upper_case", 0),
        "valueOf": 0 => RealmEntry::StringIdentity,
    }
    prototype_properties [
        RealmProperty::method("", "String.prototype.iterator").symbol(WellKnownSymbol::Iterator),
    ]
    extra [
        RealmObject::function("String.prototype.iterator", "[Symbol.iterator]", 0, false, &[])
            .with_entry(RealmEntry::Unsupported),
    ]
}
