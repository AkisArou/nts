//! The initial own properties of builtin objects, independent of call admission.

use nts_semantic_schema::WellKnownSymbol;
use serde::{Serialize, Serializer};

mod indexed;

pub(super) use indexed::{ARRAY, STRING};

/// A canonical intrinsic identity. A path is its stable spelling, even if
/// another property (or another global) refers to the same object.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct IntrinsicId(pub &'static str);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RealmKey<'a> {
    String(&'a str),
    WellKnownSymbol(WellKnownSymbol),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RealmValue {
    Intrinsic(IntrinsicId),
    String(&'static str),
    Number(RealmNumber),
    Boolean(bool),
}

/// Exact binary64 bits, including the sign of zero and nonfinite numbers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RealmNumber(u64);

impl RealmNumber {
    const fn new(value: f64) -> Self {
        Self(value.to_bits())
    }

    #[must_use]
    pub const fn value(self) -> f64 {
        f64::from_bits(self.0)
    }
}

impl Serialize for RealmNumber {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&format_args!("{:016x}", self.0))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RealmPropertyKind {
    Data {
        value: RealmValue,
        writable: bool,
    },
    Accessor {
        get: Option<IntrinsicId>,
        set: Option<IntrinsicId>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct RealmProperty {
    pub key: RealmKey<'static>,
    #[serde(flatten)]
    pub kind: RealmPropertyKind,
    pub enumerable: bool,
    pub configurable: bool,
}

impl RealmProperty {
    const fn data(
        key: &'static str,
        value: RealmValue,
        writable: bool,
        configurable: bool,
    ) -> Self {
        Self {
            key: RealmKey::String(key),
            kind: RealmPropertyKind::Data { value, writable },
            enumerable: false,
            configurable,
        }
    }

    const fn method(key: &'static str, id: &'static str) -> Self {
        Self::data(key, RealmValue::Intrinsic(IntrinsicId(id)), true, true)
    }

    const fn fixed(key: &'static str, value: RealmValue) -> Self {
        Self::data(key, value, false, false)
    }

    const fn number(key: &'static str, value: f64) -> Self {
        Self::fixed(key, RealmValue::Number(RealmNumber::new(value)))
    }

    const fn symbol(mut self, key: WellKnownSymbol) -> Self {
        self.key = RealmKey::WellKnownSymbol(key);
        self
    }
}

/// Internal slots are independent of the object's lookup parent.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RealmSlots {
    Ordinary,
    Number(RealmNumber),
    Array,
    String(&'static str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RealmEntry {
    Number,
    OwnKey,
    ArrayAt,
    StringIdentity,
    StringIndex(StringIndex),
    StringSearch {
        helper: &'static str,
    },
    StringRepeat,
    StringHelper {
        helper: &'static str,
        numbers: u8,
        predicate: bool,
    },
    Unsupported,
}

impl RealmEntry {
    /// Extracted indexed methods perform their receiver checks and coercions
    /// inside the callable entry. Coercion can run user code.
    pub(crate) const fn indexed_call_can_raise(self) -> bool {
        match self {
            Self::OwnKey
            | Self::ArrayAt
            | Self::StringIdentity
            | Self::StringIndex(_)
            | Self::StringSearch { .. }
            | Self::StringRepeat
            | Self::StringHelper { .. } => true,
            Self::Number | Self::Unsupported => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum StringIndex {
    Relative,
    CodeUnit,
    CodePoint,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct RealmFunction {
    pub constructible: bool,
    #[serde(skip)]
    pub(crate) entry: RealmEntry,
}

/// Function defaults are stored once. Inventory and lookup see the same
/// leading name and length descriptors and the same subsequent own keys.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct RealmObject {
    pub id: IntrinsicId,
    pub parent: Option<IntrinsicId>,
    pub slots: RealmSlots,
    pub function: Option<RealmFunction>,
    #[serde(skip)]
    head: Option<[RealmProperty; 2]>,
    #[serde(skip)]
    tail: &'static [RealmProperty],
}

impl RealmObject {
    const fn function(
        id: &'static str,
        name: &'static str,
        length: u8,
        constructible: bool,
        tail: &'static [RealmProperty],
    ) -> Self {
        Self {
            id: IntrinsicId(id),
            parent: Some(IntrinsicId("Function.prototype")),
            slots: RealmSlots::Ordinary,
            function: Some(RealmFunction {
                constructible,
                entry: RealmEntry::Number,
            }),
            head: Some([
                RealmProperty::data(
                    "length",
                    RealmValue::Number(RealmNumber::new(length as f64)),
                    false,
                    true,
                ),
                RealmProperty::data("name", RealmValue::String(name), false, true),
            ]),
            tail,
        }
    }

    const fn with_entry(mut self, entry: RealmEntry) -> Self {
        if let Some(function) = &mut self.function {
            function.entry = entry;
        }
        self
    }

    const fn object(
        id: &'static str,
        parent: Option<IntrinsicId>,
        slots: RealmSlots,
        tail: &'static [RealmProperty],
    ) -> Self {
        Self {
            id: IntrinsicId(id),
            parent,
            slots,
            function: None,
            head: None,
            tail,
        }
    }

    pub fn own_properties(&self) -> impl Iterator<Item = &RealmProperty> {
        self.head.iter().flatten().chain(self.tail)
    }

    #[must_use]
    pub fn own_property(&self, key: RealmKey<'_>) -> Option<&RealmProperty> {
        self.own_properties().find(|property| property.key == key)
    }
}

const NUMBER_PROPERTIES: &[RealmProperty] = &[
    RealmProperty::fixed(
        "prototype",
        RealmValue::Intrinsic(IntrinsicId("Number.prototype")),
    ),
    RealmProperty::method("isFinite", "Number.isFinite"),
    RealmProperty::method("isInteger", "Number.isInteger"),
    RealmProperty::method("isNaN", "Number.isNaN"),
    RealmProperty::method("isSafeInteger", "Number.isSafeInteger"),
    RealmProperty::method("parseFloat", "parseFloat"),
    RealmProperty::method("parseInt", "parseInt"),
    RealmProperty::number("MAX_VALUE", f64::MAX),
    RealmProperty::number("MIN_VALUE", f64::from_bits(1)),
    RealmProperty::number("NaN", f64::NAN),
    RealmProperty::number("NEGATIVE_INFINITY", f64::NEG_INFINITY),
    RealmProperty::number("POSITIVE_INFINITY", f64::INFINITY),
    RealmProperty::number("MAX_SAFE_INTEGER", 9_007_199_254_740_991.0),
    RealmProperty::number("MIN_SAFE_INTEGER", -9_007_199_254_740_991.0),
    RealmProperty::number("EPSILON", f64::EPSILON),
];

const NUMBER_PROTOTYPE: &[RealmProperty] = &[
    RealmProperty::method("constructor", "Number"),
    RealmProperty::method("toExponential", "Number.prototype.toExponential"),
    RealmProperty::method("toFixed", "Number.prototype.toFixed"),
    RealmProperty::method("toPrecision", "Number.prototype.toPrecision"),
    RealmProperty::method("toString", "Number.prototype.toString"),
    RealmProperty::method("valueOf", "Number.prototype.valueOf"),
    RealmProperty::method("toLocaleString", "Number.prototype.toLocaleString"),
];

pub(super) const OBJECT: &[RealmObject] = &[RealmObject::function(
    "Object.prototype.hasOwnProperty",
    "hasOwnProperty",
    1,
    false,
    &[],
)
.with_entry(RealmEntry::OwnKey)];

pub(super) const NUMBER: &[RealmObject] = &[
    RealmObject::function("Number", "Number", 1, true, NUMBER_PROPERTIES),
    RealmObject {
        id: IntrinsicId("Number.prototype"),
        parent: Some(IntrinsicId("Object.prototype")),
        slots: RealmSlots::Number(RealmNumber::new(0.0)),
        function: None,
        head: None,
        tail: NUMBER_PROTOTYPE,
    },
    RealmObject::function("Number.isFinite", "isFinite", 1, false, &[]),
    RealmObject::function("Number.isInteger", "isInteger", 1, false, &[]),
    RealmObject::function("Number.isNaN", "isNaN", 1, false, &[]),
    RealmObject::function("Number.isSafeInteger", "isSafeInteger", 1, false, &[]),
    RealmObject::function(
        "Number.prototype.toExponential",
        "toExponential",
        1,
        false,
        &[],
    ),
    RealmObject::function("Number.prototype.toFixed", "toFixed", 1, false, &[]),
    RealmObject::function("Number.prototype.toPrecision", "toPrecision", 1, false, &[]),
    RealmObject::function("Number.prototype.toString", "toString", 1, false, &[]),
    RealmObject::function("Number.prototype.valueOf", "valueOf", 0, false, &[]),
    RealmObject::function(
        "Number.prototype.toLocaleString",
        "toLocaleString",
        0,
        false,
        &[],
    ),
];

pub(super) const PARSE_FLOAT: &[RealmObject] = &[RealmObject::function(
    "parseFloat",
    "parseFloat",
    1,
    false,
    &[],
)];
pub(super) const PARSE_INT: &[RealmObject] =
    &[RealmObject::function("parseInt", "parseInt", 2, false, &[])];

pub(in crate::hir) fn number_constant(name: &str) -> Option<f64> {
    let property = NUMBER.first()?.own_property(RealmKey::String(name))?;
    match property.kind {
        RealmPropertyKind::Data {
            value: RealmValue::Number(number),
            ..
        } if !property.configurable => Some(number.value()),
        _ => None,
    }
}
