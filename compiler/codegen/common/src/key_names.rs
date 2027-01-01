//! The table a native backend emits for a closed list of property names:
//! the data `nts_key_index` reads (`NtsKeyNames`).
//!
//! A key's first and last bytes and its length pick its slot and are compared
//! with what the slot holds, so a key is read once and the cost does not grow
//! with the list. The table is open-addressed: a name another one keeps out of
//! its slot is in the next free one. A multiplier that keeps every name in its
//! own slot is looked for here.

use std::collections::{BTreeMap, BTreeSet};

use nts_core::hir::key_names::KeyNames;
use nts_core::hir::layout::RUNTIME_STATIC_STRINGS;
use nts_semantic_schema::JsText;

use crate::literals::Pool;

const MULTIPLIERS: u64 = 512;

/// Static string slots are numbered in the order the literals are emitted.
#[must_use]
pub fn literal_slots(definitions: &[(usize, JsText)]) -> BTreeMap<usize, usize> {
    let first = RUNTIME_STATIC_STRINGS as usize;
    definitions
        .iter()
        .enumerate()
        .map(|(at, (literal, _))| (*literal, first + at))
        .collect()
}

#[derive(Debug)]
pub struct StaticName {
    pub slot: usize,
    pub literal: usize,
    pub position: usize,
}

/// The native literal and header slot for each stored field.
#[must_use]
pub fn static_fields(
    names: &KeyNames,
    pool: &Pool,
    slots: &BTreeMap<usize, usize>,
) -> Vec<StaticName> {
    names
        .fields()
        .iter()
        .enumerate()
        .map(|(position, text)| {
            let literal = pool.string(text);
            StaticName {
                slot: slots[&literal],
                literal,
                position,
            }
        })
        .collect()
}

/// The hot path of a computed read considers short, one-byte field names.
/// The length and the most discriminating byte of that length select the
/// candidates. The usual lookup handles any spelling outside this path.
#[derive(Debug)]
pub struct FieldNames {
    pub length: usize,
    pub unit: usize,
    pub candidates: BTreeMap<u8, Vec<FieldName>>,
}

#[derive(Debug)]
pub struct FieldName {
    pub position: usize,
    pub bytes: Vec<u8>,
}

#[must_use]
pub fn short_fields(names: &KeyNames) -> Vec<FieldNames> {
    let mut by_length: BTreeMap<usize, Vec<FieldName>> = BTreeMap::new();
    for (position, name) in names.fields().iter().enumerate() {
        let units = name.utf16();
        if !(1..=16).contains(&units.len()) {
            continue;
        }
        let bytes: Result<Vec<_>, _> = units.iter().copied().map(u8::try_from).collect();
        if let Ok(bytes) = bytes {
            by_length
                .entry(bytes.len())
                .or_default()
                .push(FieldName { position, bytes });
        }
    }
    by_length
        .into_iter()
        .map(|(length, fields)| fields_at_length(length, fields))
        .collect()
}

fn fields_at_length(length: usize, fields: Vec<FieldName>) -> FieldNames {
    let unit = (0..length)
        .rev()
        .max_by_key(|&at| {
            fields
                .iter()
                .map(|field| field.bytes[at])
                .collect::<BTreeSet<_>>()
                .len()
        })
        .expect("a short field is nonempty");
    let mut candidates: BTreeMap<u8, Vec<_>> = BTreeMap::new();
    for field in fields {
        candidates.entry(field.bytes[unit]).or_default().push(field);
    }
    FieldNames {
        length,
        unit,
        candidates,
    }
}

/// The names of one list that are stored one byte a unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slots {
    pub multiplier: u64,
    /// What is left of the product's 64 bits is the slot.
    pub shift: u32,
    pub held: Vec<Option<Slot>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot {
    pub head: u64,
    pub tail: u64,
    pub length: u32,
    /// The name's position in the list.
    pub position: usize,
}

impl Slot {
    fn new(position: usize, name: &[u8]) -> Option<Self> {
        let (head, tail) = bytes(name);
        let length = u32::try_from(name.len()).ok()?;
        Some(Self {
            head,
            tail,
            length,
            position,
        })
    }

    fn word(&self) -> u64 {
        (self.head ^ self.tail.rotate_left(29)).wrapping_add(self.length.into())
    }
}

/// The runtime's `nts_key_bytes`.
fn bytes(name: &[u8]) -> (u64, u64) {
    let read = |part: &[u8]| {
        part.iter()
            .rev()
            .fold(0, |word, &byte| word << 8 | u64::from(byte))
    };
    match name.len() {
        0 => (0, 0),
        length @ 1..4 => (
            read(&name[..1]),
            read(&[name[length - 1], name[length / 2]]),
        ),
        length => {
            let part = if length < 8 { 4 } else { 8 };
            (read(&name[..part]), read(&name[length - part..]))
        }
    }
}

/// The table for `names`. The same list always answers the same one.
#[must_use]
pub fn slots(names: &KeyNames) -> Slots {
    let narrow: Vec<Slot> = names
        .names()
        .iter()
        .enumerate()
        .filter_map(|(position, name)| {
            let units = name.utf16();
            let narrow: Result<Vec<u8>, _> = units.iter().map(|&unit| u8::try_from(unit)).collect();
            Slot::new(position, &narrow.ok()?)
        })
        .collect();
    // Half of the slots stay free at least, which ends the search for a key
    // that is no name.
    let bits = narrow.len().max(1).next_power_of_two().ilog2() + 1;
    let tables = (1..=MULTIPLIERS).map(|step| {
        let multiplier = step.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        placed(&narrow, multiplier, bits)
    });
    let mut best: Option<(usize, Slots)> = None;
    for (displaced, slots) in tables {
        if best.as_ref().is_none_or(|(least, _)| displaced < *least) {
            best = Some((displaced, slots));
        }
        if displaced == 0 {
            break;
        }
    }
    best.expect("one multiplier is tried at least").1
}

/// The slot a name selects: the product's highest bits, few enough for any
/// target's index.
fn slot_of(name: &Slot, multiplier: u64, shift: u32) -> usize {
    usize::try_from(name.word().wrapping_mul(multiplier) >> shift)
        .expect("a table is shorter than its target's addresses")
}

/// Every name in its slot, and how many are not in their own.
fn placed(names: &[Slot], multiplier: u64, bits: u32) -> (usize, Slots) {
    let shift = u64::BITS - bits;
    let mut held = vec![None; 1 << bits];
    let mut displaced = 0;
    for name in names {
        let mut at = slot_of(name, multiplier, shift);
        displaced += usize::from(held[at].is_some());
        while held[at].is_some() {
            at = (at + 1) % held.len();
        }
        held[at] = Some(*name);
    }
    (
        displaced,
        Slots {
            multiplier,
            shift,
            held,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{Slots, bytes, slots};
    use nts_core::hir::key_names::KeyNames;

    fn table(names: &[String]) -> Slots {
        slots(&KeyNames::new(names.iter().map(Into::into)))
    }

    /// The slots a search for `name` reads, up to the one that ends it.
    fn position(slots: &Slots, name: &str) -> (Option<usize>, usize) {
        let found = super::Slot::new(0, name.as_bytes()).expect("a short name");
        let mut at = super::slot_of(&found, slots.multiplier, slots.shift);
        for read in 1.. {
            match slots.held[at] {
                None => return (None, read),
                Some(slot)
                    if (slot.head, slot.tail, slot.length)
                        == (found.head, found.tail, found.length) =>
                {
                    return (Some(slot.position), read);
                }
                Some(_) => at = (at + 1) % slots.held.len(),
            }
        }
        unreachable!()
    }

    #[test]
    fn a_name_is_found_in_the_first_slot_read() {
        for count in [0, 1, 2, 4, 5, 8, 30] {
            let names: Vec<_> = (0..count)
                .map(|at| format!("{}n{}", "x".repeat(at % 7), at * 31))
                .collect();
            let slots = table(&names);
            for (at, name) in names.iter().enumerate() {
                assert_eq!(position(&slots, name), (Some(at), 1), "{name}");
            }
            assert_eq!(position(&slots, "absent").0, None);
        }
    }

    #[test]
    fn names_that_share_a_slot_are_all_in_the_table() {
        // Alike in both words and in length: only their middles differ.
        let names: Vec<_> = (0..6)
            .map(|at| format!("{}{at}{}", "y".repeat(20), "y".repeat(20)))
            .collect();
        let mut held: Vec<_> = table(&names).held.into_iter().flatten().collect();
        held.sort_by_key(|slot| slot.position);
        let positions: Vec<_> = held.iter().map(|slot| slot.position).collect();
        assert_eq!(positions, [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn only_a_name_of_one_byte_units_has_a_slot() {
        let names = ["", "é", "日本", "a"].map(str::to_owned);
        let mut held: Vec<_> = table(&names).held.into_iter().flatten().collect();
        held.sort_by_key(|slot| slot.position);
        let positions: Vec<_> = held.iter().map(|slot| slot.position).collect();
        assert_eq!(positions, [0, 1, 3]);
    }

    #[test]
    fn a_short_name_is_the_whole_of_its_words() {
        assert_eq!(bytes(b""), (0, 0));
        assert_eq!(bytes(b"a"), (0x61, 0x6161));
        assert_eq!(bytes(b"abc"), (0x61, 0x6263));
        assert_eq!(bytes(b"abcde"), (0x6463_6261, 0x6564_6362));
        assert_eq!(
            bytes(b"abcdefghi"),
            (0x6867_6665_6463_6261, 0x6968_6766_6564_6362)
        );
    }
}
