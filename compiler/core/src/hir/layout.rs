//! Where a field lives in an object, computed rather than asked for.
//!
//! # Why this exists
//!
//! Descriptors have always been built with `offsetof`, on the principle that
//! the compiler which laid the struct out is the one that says where its fields
//! are. That is exactly right while C owns the layout, and it stops being
//! available the moment anything else does — a second backend emits its own
//! aggregates and has no `offsetof` to ask.
//!
//! So the placement moves here, where both backends read the same answer, and
//! the C backend keeps `offsetof` for one purpose only: to *check* this, on
//! every build, with a `_Static_assert` per field. Until those have gone a long
//! time without firing, clang is the oracle and this is the claim.
//!
//! # What it models
//!
//! The platform C ABI's rule for a struct, which `SysV` and AAPCS64 agree on for
//! everything here: a field starts at the next offset that is a multiple of its
//! alignment, the struct's alignment is the widest field's, and its size is
//! rounded up to that. No packing, no bitfields, no `alignas` — the emitted
//! structs use none of them, and a rule with no case behind it is one nothing
//! keeps honest.
//!
//! The one thing it does *not* model is a field whose type has no layout. It
//! does not have to: such a field is emitted as an opaque pointer, and a
//! pointer is a pointer whatever it points at.

use crate::hir::native::NativeAbi;
use crate::hir::{Field, HirType, ManagedType};

/// How wide a value is, and what it must be aligned to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub size: u32,
    pub align: u32,
}

/// The target's pointer width, in bytes.
///
/// Named rather than assumed, because it is the one number here that a second
/// target would change: `wasm32` makes it 4 and moves every offset after the
/// header. Nothing selects a target yet, so this is a constant with a name
/// rather than a configuration nobody sets.
pub const POINTER: u32 = 8;

/// `NtsHeader`: a descriptor pointer, the provider's word, and two `uint32_t`.
///
/// Every managed object starts with one, so every field offset is measured from
/// after it. Checked by the same `_Static_assert` mechanism as the fields, so a
/// change to the runtime header cannot silently move every object's contents.
pub const HEADER: Shape = Shape {
    size: 3 * POINTER,
    align: POINTER,
};

/// The count word's value for storage that must never be freed.
///
/// `NTS_IMMORTAL` in the runtime, which is `UINT32_MAX` -- **not** all ones.
/// `reserved` is a `uintptr_t`, so a backend writing `-1` into it writes
/// `0xFFFFFFFFFFFFFFFF`, which does not compare equal and would let the
/// collector free a frame object or a string literal.
///
/// Which is not hypothetical: the LLVM backend wrote `-1` for exactly one
/// commit, and every test passed because the default provider emits no release
/// at all. Named here so both backends read one number, and asserted from the C
/// backend so clang checks it against the macro.
pub const IMMORTAL: u64 = u32::MAX as u64;

/// The header flag `nts_destroy` sets before an object's count word stops
/// being a count (`NTS_DYING`). A typed release (`nts_runtime.h`) sets it as
/// it gives an object's fields up; asserted from the C backend like
/// [`IMMORTAL`], so the LLVM backend writes the macro's number.
pub const DYING: u32 = 8;

/// Array-only immutability flag, checked against the native header by C.
pub const TEMPLATE_IMMUTABLE: u32 = 1 << 6;

/// Where `NtsHeader::flags` sits, in bytes from the object's address.
pub const FLAGS_OFFSET: u32 = 2 * POINTER;

/// Where `NtsHeader::length` sits, in bytes from the object's address.
///
/// The header is a descriptor pointer, the provider's word, `flags` and
/// `length` -- so the count is the last four bytes of it. The C backend never
/// needs this number, because it writes `a->header.length` and lets clang find
/// it; a backend without a struct type does need it, which is why it is named
/// here rather than spelled twice.
///
/// Checked by the same means as everything else: every emitted object asserts
/// its first field is at `HEADER.size`, which cannot hold if the header's own
/// shape is wrong.
pub const LENGTH_OFFSET: u32 = FLAGS_OFFSET + 4;

/// The data pointer follows the common header. Inline units follow the pointer
/// and 32-bit hash. LLVM sizes its frame strings from this same layout.
pub const STRING_DATA: u32 = HEADER.size;
pub const STRING_UNITS: u32 = STRING_DATA + POINTER + 4;
pub const STRING_WIDE: u32 = 1;
/// A native concat part holds a data pointer, a u32 length and a byte tag.
pub const STRING_PART_BYTES: u32 = 16;
pub const STRING_FRAGMENT_BYTES: u32 = STRING_PART_BYTES + 40;

pub const STRING_ASCII: u32 = 1 << 8;
pub const STRING_JSON_CLEAN: u32 = 1 << 9;
pub const STRING_WELL_FORMED: u32 = 1 << 10;
pub const STRING_TERMINATED: u32 = 1 << 11;
pub const STRING_STATIC: u32 = 1 << 13;
pub const STRING_NUL_FREE: u32 = 1 << 14;

/// The runtime's own static strings, which take the static-string hash
/// table's first words (`NTS_RUNTIME_STATIC_STRINGS`): a program's literals
/// index the words after them.
pub const RUNTIME_STATIC_STRINGS: u32 = 258;

/// Whether a literal's storage is two bytes a unit: whenever one unit does
/// not fit a byte. Both native literal emitters store by this rule, and
/// [`super::string_width`] proves a literal narrow by it.
#[must_use]
pub fn string_literal_wide(units: &[u16]) -> bool {
    units.iter().any(|unit| *unit > 0xFF)
}

/// Facts known for native literal storage and its UTF-16 contents: exact, as
/// the runtime trusts a static string's facts without scanning it.
#[must_use]
pub fn string_literal_flags(units: &[u16]) -> u32 {
    let mut flags =
        STRING_TERMINATED | STRING_STATIC | STRING_ASCII | STRING_JSON_CLEAN | STRING_NUL_FREE;
    for &unit in units {
        if unit == 0 {
            flags &= !STRING_NUL_FREE;
        }
        if unit >= 0x80 {
            flags &= !STRING_ASCII;
        }
        if unit < 0x20 || unit == u16::from(b'"') || unit == u16::from(b'\\') {
            flags &= !STRING_JSON_CLEAN;
        }
    }
    if char::decode_utf16(units.iter().copied()).all(|point| point.is_ok()) {
        flags |= STRING_WELL_FORMED;
    }
    flags
}

/// Where `NtsArray::elements` sits.
///
/// The header, then `capacity` as a `uint32_t`, then the block pointer -- which
/// the alignment pushes to the next word. The block is a separate allocation
/// so that an array can grow without the object moving, which is the whole
/// reason it is a pointer rather than a tail.
pub const ELEMENTS_OFFSET: u32 = HEADER.size + POINTER;

/// The shape of a value of this type in memory, or `None` where it has none.
///
/// `Void` and `Never` have no storage; `Erased` is `NtsValue`, a tag beside a
/// union of a double, a bool and a pointer, so it is two words wide and word
/// aligned. A `bigint` is `__int128`, which is sixteen bytes aligned to
/// sixteen — the one type here whose alignment exceeds a pointer's.
#[must_use]
pub fn shape_of(ty: &HirType) -> Option<Shape> {
    Some(match ty {
        HirType::Bool => Shape { size: 1, align: 1 },
        // An integer and a float are both naturally aligned: as wide as they
        // are, aligned to their own width. Written as one arm because that is
        // one rule, not two that happen to agree.
        HirType::Int { bits, .. } | HirType::Float { bits } => {
            let bytes = u32::from(*bits) / 8;
            Shape {
                size: bytes,
                align: bytes,
            }
        }
        HirType::BigInt => Shape {
            size: 16,
            align: 16,
        },
        // Native and managed pointers occupy one word. Tracing is a separate
        // question; a native pointer never enters the descriptor's roots.
        // Every managed value is one pointer, which is what lets a field whose
        // type has no layout be emitted opaque and still be placed exactly.
        HirType::NativePointer(_) | HirType::Managed(
            ManagedType::String
            | ManagedType::BoxedBigInt
            | ManagedType::Symbol
            | ManagedType::Date
            | ManagedType::RegExp
            | ManagedType::Region
            | ManagedType::Buffer
            | ManagedType::View(_)
            | ManagedType::AnyView
            | ManagedType::DataView
            | ManagedType::Object(_)
            | ManagedType::Identity
            | ManagedType::Array(_)
            | ManagedType::Template
            | ManagedType::Promise(_)
            | ManagedType::Map(_, _)
            // The same pointer to the same `NtsMap`. This is the arm the
            // `Table` variant's documentation calls the expected shape.
            | ManagedType::Table(_, _)
            | ManagedType::Set(_),
        ) => Shape {
            size: POINTER,
            align: POINTER,
        },
        HirType::Erased => Shape {
            size: 2 * POINTER,
            align: POINTER,
        },
        HirType::PossiblyUndefined(payload) if payload.is_managed() => Shape {
            size: POINTER,
            align: POINTER,
        },
        HirType::PossiblyUndefined(payload) => {
            let payload = shape_of(payload)?;
            Shape { size: (payload.size + 1).next_multiple_of(payload.align), align: payload.align }
        },
        HirType::Void | HirType::Never => return None,
    })
}

/// Where every field of an object sits, and how big the whole thing is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    /// One offset per field, in declaration order, measured from the object's
    /// address — so the header is already accounted for.
    pub offsets: Vec<u32>,
    /// Where a bit-field sits inside the byte at its offset, and how wide it
    /// is. `None` for every member that begins on a byte, which is all of them
    /// unless the record declares a `Bits<T, N>`.
    ///
    /// Empty when nothing in the record is a bit-field, so the common case
    /// allocates no vector and every existing reader that ignores this sees
    /// exactly what it saw before.
    pub bits: Vec<Option<BitPlace>>,
    pub size: u32,
    pub align: u32,
}

/// A bit-field's position, as clang's `-fdump-record-layouts` reports one.
///
/// `lo` is counted from the least significant bit of the byte at the field's
/// offset, so it is always under 8; the field itself may run past that byte and
/// clang prints the end that way -- `0:3-9` is a 7-bit field three bits into
/// byte zero. Little-endian only, which this compiler is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitPlace {
    pub lo: u32,
    pub width: u32,
}

/// Lay out an object's fields after its header.
///
/// `None` if any field has no shape, which is a field of type `void` or
/// `never`: there is nothing to place and the object is not one this can
/// describe.
#[must_use]
pub fn place(fields: &[Field]) -> Option<Placement> {
    place_shapes(fields.iter().map(|field| shape_of(&field.ty)), HEADER)
}

/// A native C payload starts at zero, independently of the managed header.
///
/// Three layouts, not one. A union's members all begin at the same address and
/// the whole is as large as the largest, rounded to the strictest alignment. A
/// packed struct has no padding anywhere and an alignment of one, so its members
/// are a running sum. Only the ordinary struct is `place_shapes`.
///
/// **On `abi`, which is required.** A `long` member is 8 bytes on `SysV` and 4
/// on Win64, and every offset after it moves with it.
#[must_use]
pub fn native_place(layout: &crate::hir::native::Record, abi: NativeAbi) -> Option<Placement> {
    use crate::hir::native::{Pointee, RecordKind};
    let shapes = layout
        .fields
        .iter()
        .map(|field| native_shape(&field.ty, abi))
        .collect::<Option<Vec<_>>>()?;
    if layout.kind == RecordKind::Union {
        // A union of nothing has no alignment to round to, and C has no such
        // type: a member list is required. Refused rather than given a size.
        let align = shapes.iter().map(|s| s.align).max()?;
        let largest = shapes.iter().map(|s| s.size).max()?;
        return Some(Placement {
            offsets: vec![0; shapes.len()],
            bits: Vec::new(),
            size: round_up(largest, align)?,
            align,
        });
    }
    if layout
        .fields
        .iter()
        .any(|f| matches!(f.ty, Pointee::Bits { .. }))
    {
        // MS bit-field placement (a new unit whenever the declared type
        // changes, among other rules) is not `place_bit_fields`, which is
        // System V's. No layout, rather than System V's answer on Windows.
        if abi.convention == crate::hir::native::PlatformConvention::Win64 {
            return None;
        }
        return place_bit_fields(layout, &shapes);
    }
    if layout.packed {
        let mut at = 0u32;
        let mut offsets = Vec::with_capacity(shapes.len());
        for shape in &shapes {
            offsets.push(at);
            at = at.checked_add(shape.size)?;
        }
        // Alignment 1 and *no* final rounding: that pair is what makes
        // `struct epoll_event` 12 bytes rather than 16, and an array of them
        // contiguous rather than padded.
        return Some(Placement {
            offsets,
            bits: Vec::new(),
            size: at,
            align: 1,
        });
    }
    place_shapes(shapes.into_iter().map(Some), Shape { size: 0, align: 1 })
}

/// The size and alignment of native storage on `abi`, which is required: see
/// `NativeAbi` for why there is no default, and `NativeAbi::BOUND` for the
/// one a target-independent stage passes.
#[must_use]
pub fn native_shape(pointee: &crate::hir::native::Pointee, abi: NativeAbi) -> Option<Shape> {
    use crate::hir::native::Pointee;
    match pointee {
        Pointee::Record(layout) => native_place(layout, abi).map(|p| Shape {
            size: p.size,
            align: p.align,
        }),
        Pointee::Opaque(_) => None,
        // `T[N]` is N elements with the element's alignment, and named here
        // rather than left to the catch-all below: `element_type` decays an
        // array to its element, so falling through would have sized a
        // `char[65]` as one byte -- a wrong answer that the emitted
        // `_Static_assert` would have caught only because the C compiler
        // disagreed, and nothing would have caught at all had the assert not
        // existed.
        Pointee::Array { element, length } => {
            let inner = native_shape(element, abi)?;
            Some(Shape {
                size: inner.size.checked_mul(*length)?,
                align: inner.align,
            })
        }
        // No extent, and the element's alignment. `struct cmsghdr` is 16
        // bytes with `__cmsg_data` at 16: the member raises the record's
        // alignment and the record's size is rounded to it, and the member
        // itself contributes nothing. Named here rather than left to the
        // catch-all below, which would size it as the *pointer* its read decays
        // to and make every record holding one eight bytes too long.
        Pointee::Flexible(element) => Some(Shape {
            size: 0,
            align: native_shape(element, abi)?.align,
        }),
        // The same bytes, with no alignment to promise. Naming it here rather
        // than letting it fall through matters for a packed record inside
        // another: the inner one's alignment must not raise the outer's.
        Pointee::Unaligned(inner) => native_shape(inner, abi).map(|s| Shape {
            size: s.size,
            align: 1,
        }),
        // The same bytes, only read: a `const` changes neither size nor
        // alignment, and a record behind one is still sized as a record --
        // which the catch-all below, asking for a scalar element, could not.
        Pointee::Const(inner) => native_shape(inner, abi),
        _ => shape_of(&pointee.abi_element_type(abi)?),
    }
}

/// A struct holding at least one bit-field, allocated in bits rather than bytes.
///
/// The rule is not read from the ABI document but from clang, on three probe
/// structs written to separate the cases:
///
/// ```text
/// unsigned int a : 3;  unsigned int b : 7;     0:0-2   0:3-9
/// unsigned int a : 30; unsigned int b : 5;     0:0-29  4:0-4
/// unsigned char p : 6; unsigned int  q : 30;   0:0-5   4:0-29
/// ```
///
/// The first says a bit-field simply continues where the last one ended, across
/// a byte boundary. The second and third say **when it does not**: a field is
/// bumped to the next multiple of its own unit's width whenever staying put
/// would straddle one. The third is the discriminating case, because the unit
/// that decides the bump is the *new* field's, not the previous field's.
///
/// An ordinary member still begins on a byte, at its own alignment, after
/// whatever bits precede it.
fn place_bit_fields(layout: &crate::hir::native::Record, shapes: &[Shape]) -> Option<Placement> {
    use crate::hir::native::Pointee;
    let mut at = 0u64; // bits from the start of the record
    let mut align = 1u32;
    // `__attribute__((packed))` removes both roundings, and the bit one is the
    // less obvious of the two: a packed bit-field is **never** bumped, so it
    // may straddle its own storage unit. Read off clang rather than assumed --
    // `unsigned char p : 6; unsigned int q : 30;` packed puts `q` at `0:6-35`,
    // which is six bits into a byte and four bits past the 32-bit unit it is
    // declared in. A reader that loads "the unit containing it" gets 26 of its
    // 30 bits.
    let packed = layout.packed;
    let mut offsets = Vec::with_capacity(shapes.len());
    let mut bits = Vec::with_capacity(shapes.len());
    for (field, shape) in layout.fields.iter().zip(shapes) {
        align = align.max(shape.align);
        if let Pointee::Bits { width, .. } = field.ty {
            let unit = u64::from(shape.size).checked_mul(8)?;
            if unit == 0 {
                return None;
            }
            if !packed && at % unit + u64::from(width) > unit {
                at = at.checked_add(unit - at % unit)?;
            }
            let byte = at / 8;
            offsets.push(u32::try_from(byte).ok()?);
            bits.push(Some(BitPlace {
                lo: u32::try_from(at - byte * 8).ok()?,
                width,
            }));
            at = at.checked_add(u64::from(width))?;
            continue;
        }
        // An ordinary member still begins on a byte, and on its own alignment
        // unless the record is packed.
        let byte = u32::try_from(at.div_ceil(8)).ok()?;
        let byte = if packed {
            byte
        } else {
            round_up(byte, shape.align)?
        };
        offsets.push(byte);
        bits.push(None);
        at = u64::from(byte.checked_add(shape.size)?).checked_mul(8)?;
    }
    let align = if packed { 1 } else { align };
    Some(Placement {
        offsets,
        bits,
        size: round_up(u32::try_from(at.div_ceil(8)).ok()?, align)?,
        align,
    })
}

fn place_shapes(
    shapes: impl IntoIterator<Item = Option<Shape>>,
    prefix: Shape,
) -> Option<Placement> {
    let mut at = prefix.size;
    let mut align = prefix.align;
    let mut offsets = Vec::new();
    for shape in shapes {
        let shape = shape?;
        at = round_up(at, shape.align)?;
        offsets.push(at);
        at = at.checked_add(shape.size)?;
        align = align.max(shape.align);
    }
    Some(Placement {
        offsets,
        bits: Vec::new(),
        size: round_up(at, align)?,
        align,
    })
}

/// The next multiple of `align` at or after `value`.
///
/// `align` is a power of two for every shape above, so this is the usual mask —
/// written as arithmetic anyway, because the one case that is not a power of
/// two would be silently wrong under the mask and merely wrong here.
fn round_up(value: u32, align: u32) -> Option<u32> {
    if align == 0 {
        return None;
    }
    value.checked_add(align - 1).map(|n| n / align * align)
}

#[cfg(test)]
mod tests {
    use super::{HEADER, POINTER, Placement, place, shape_of};
    use crate::hir::{Field, HirType, ManagedType};

    fn field(name: &str, ty: HirType) -> Field {
        Field {
            name: name.to_owned().into(),
            ty,
            readonly: false,
            // Placement depends on width and order, never on who declared what.
            declared_by: None,
            written: None,
        }
    }

    /// The header is three words, and the first field starts after it.
    #[test]
    fn an_object_starts_after_its_header() {
        assert_eq!(HEADER.size, 24);
        let placed = place(&[field("a", HirType::NUMBER)]).expect("a shape");
        assert_eq!(placed.offsets, vec![24]);
        assert_eq!(placed.size, 32);
        assert_eq!(placed.align, POINTER);
    }

    /// Padding is inserted for alignment and counted in the size, which is the
    /// whole reason this cannot be `sum(sizes)`.
    #[test]
    fn a_narrow_field_before_a_wide_one_is_padded() {
        let placed = place(&[
            field("flag", HirType::Bool),
            field("value", HirType::NUMBER),
        ])
        .expect("a shape");
        // `flag` at 24, one byte; `value` cannot start at 25.
        assert_eq!(placed.offsets, vec![24, 32]);
        assert_eq!(placed.size, 40);
    }

    /// And trailing padding, so an array of them keeps every element aligned.
    #[test]
    fn the_size_is_rounded_up_to_the_alignment() {
        let placed = place(&[field("flag", HirType::Bool)]).expect("a shape");
        assert_eq!(placed.offsets, vec![24]);
        assert_eq!(placed.size, 32, "not 25: the next one has to start aligned");
    }

    /// A `bigint` is the one type wider than a word, and it drags the whole
    /// object's alignment with it.
    #[test]
    fn a_bigint_aligns_the_object_to_sixteen() {
        let placed = place(&[field("small", HirType::Bool), field("big", HirType::BigInt)])
            .expect("a shape");
        assert_eq!(placed.offsets, vec![24, 32]);
        assert_eq!(placed.align, 16);
        assert_eq!(placed.size, 48);
    }

    /// Every managed type is one pointer, whatever it points at -- which is
    /// what lets a field with no layout be placed without one.
    #[test]
    fn every_reference_is_a_pointer() {
        let one = shape_of(&HirType::Managed(ManagedType::String)).expect("a shape");
        for ty in [
            HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER))),
            HirType::Managed(ManagedType::Promise(Box::new(HirType::NUMBER))),
        ] {
            assert_eq!(shape_of(&ty), Some(one), "{ty:?}");
        }
    }

    /// An erased value is a tag beside a union of a double, a bool and a
    /// pointer: two words, word aligned.
    #[test]
    fn an_erased_value_is_two_words() {
        let placed = place(&[field("v", HirType::Erased)]).expect("a shape");
        assert_eq!(placed.offsets, vec![24]);
        assert_eq!(placed.size, 40);
    }

    /// `void` has no storage, so an object with such a field is not one this
    /// can describe -- said rather than guessed at.
    #[test]
    fn a_field_with_no_storage_has_no_placement() {
        assert_eq!(place(&[field("nothing", HirType::Void)]), None);
        assert_eq!(
            place(&[field("a", HirType::NUMBER)]).map(|p: Placement| p.size),
            Some(32)
        );
    }

    /// A static string's facts are trusted without a scan, so each is exact:
    /// set exactly when it holds of the literal's units.
    #[test]
    fn literal_facts_are_exact() {
        use super::{
            STRING_ASCII, STRING_JSON_CLEAN, STRING_NUL_FREE, STRING_STATIC, STRING_TERMINATED,
            STRING_WELL_FORMED, string_literal_flags,
        };
        let storage = STRING_STATIC | STRING_TERMINATED;
        let facts = |text: &[u16]| string_literal_flags(text) & !storage;
        let utf16 = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        let all = STRING_ASCII | STRING_JSON_CLEAN | STRING_NUL_FREE | STRING_WELL_FORMED;
        assert_eq!(string_literal_flags(&[]) & storage, storage);
        assert_eq!(facts(&utf16("plain")), all);
        assert_eq!(facts(&utf16("a\"b")), all & !STRING_JSON_CLEAN);
        assert_eq!(facts(&utf16("a\\b")), all & !STRING_JSON_CLEAN);
        assert_eq!(facts(&utf16("a\nb")), all & !STRING_JSON_CLEAN);
        assert_eq!(
            facts(&utf16("a\0b")),
            all & !STRING_JSON_CLEAN & !STRING_NUL_FREE
        );
        assert_eq!(facts(&utf16("caf\u{e9}")), all & !STRING_ASCII);
        assert_eq!(facts(&utf16("\u{1f600}")), all & !STRING_ASCII);
        assert_eq!(facts(&[0xd800]), STRING_JSON_CLEAN | STRING_NUL_FREE);
        assert_eq!(
            facts(&[0xdc00, 0xd800]),
            STRING_JSON_CLEAN | STRING_NUL_FREE
        );
    }
}
