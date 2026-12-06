//! The corpus every run-time normalizer is held to: what a runtime must
//! print for the generated inputs, and NormalizationTest.txt's strings with
//! the reference's four answers.
//!
//! Each runtime (`runtime/c/nts_normalize.c`, the JVM's `NtsNormalize`) has a
//! probe that normalizes the same inputs and prints the same lines; its test
//! compares them with [`expected`] here, so every runtime answers to one
//! reference over one corpus rather than to a copy of it.
//!
//! # The generated inputs
//!
//! Every code point alone, every code point between a base letter and two
//! marks (`a`, the code point, U+0301, U+0323), and every run of 32 code
//! points from a multiple of 32. Each result is folded into an FNV-1a digest
//! per block of 4096 code points and form: each UTF-16 unit, then
//! `0x10000 + length`. A probe prints, after `cases <count>`, one line per
//! block and form: `<group> <block> <form> <digest as 8 hex digits>`, groups
//! `alone`, `framed` and `runs` in that order, forms in [`Form::ALL`] order.
//!
//! # The cases file
//!
//! [`cases`] gives a sequence of records, little-endian: a `u32` unit count
//! and the source's UTF-16 units, then for each form in [`Form::ALL`] order a
//! `u32` count and the reference's answer. A probe compares each answer
//! exactly and prints `case <index> form <form> disagrees` for each that is
//! not, and `case <index> form <form> copies an unchanged input` for an answer
//! equal to its source that is not the source itself, then `cases <count>`.
//!
//! # Unchanged answers are the input
//!
//! An answer equal to its input is the input, never an equal copy, and is
//! reached without allocating. The cases file checks that per case (`case
//! <index> form <form> allocates for an unchanged input`); over the generated
//! inputs a probe counts the copies and the allocating answers and prints
//! `copies <count>` and `allocates <count>` after the digests when there are
//! any, which no expected output holds. A runtime with a fixed-size first
//! buffer also runs inputs longer than it: the C probe runs each framed input
//! behind 300 alphas, and every code point after `q` behind them, and prints
//! `long inputs disagree <count>` when a long answer is not the alphas and
//! then the short one.

use std::fmt::Write as _;

use super::{Form, encode, normalize};

const FNV_BASIS: u32 = 0x811c_9dc5;
const FNV_PRIME: u32 = 0x0100_0193;

struct Digests {
    forms: usize,
    values: [u32; 4],
    lines: String,
}

impl Digests {
    fn run(&mut self, units: &[u16]) {
        for (form, value) in Form::ALL.iter().zip(&mut self.values).take(self.forms) {
            let out = normalize(*form, units);
            for &unit in &out {
                *value = (*value ^ u32::from(unit)).wrapping_mul(FNV_PRIME);
            }
            let length = u32::try_from(out.len()).expect("a short result");
            *value = (*value ^ (0x1_0000 + length)).wrapping_mul(FNV_PRIME);
        }
    }

    fn flush(&mut self, group: &str, block: u32) {
        for form in 0..self.forms {
            let _ = writeln!(
                self.lines,
                "{group} {block} {form} {:08x}",
                self.values[form]
            );
            self.values[form] = FNV_BASIS;
        }
    }
}

/// What a probe prints for the generated inputs in the first `forms` forms
/// (2 for a runtime built without the compatibility tables, else 4), after
/// `cases <cases>` for the cases file.
#[must_use]
pub fn expected(forms: usize, cases: usize) -> String {
    let mut digests = Digests {
        forms,
        values: [FNV_BASIS; 4],
        lines: String::new(),
    };
    let mut units = Vec::new();
    for cp in 0..0x11_0000u32 {
        units.clear();
        encode(&mut units, cp);
        digests.run(&units);
        if cp & 4095 == 4095 {
            digests.flush("alone", cp >> 12);
        }
    }
    for cp in 0..0x11_0000u32 {
        units.clear();
        units.push(u16::from(b'a'));
        encode(&mut units, cp);
        units.extend([0x0301, 0x0323]);
        digests.run(&units);
        if cp & 4095 == 4095 {
            digests.flush("framed", cp >> 12);
        }
    }
    for start in (0..0x11_0000u32).step_by(32) {
        units.clear();
        for cp in start..start + 32 {
            encode(&mut units, cp);
        }
        digests.run(&units);
        if (start + 32).is_multiple_of(4096) {
            digests.flush("runs", start >> 12);
        }
    }
    format!("cases {cases}\n{}", digests.lines)
}

/// Single segments longer than a runtime's 256-unit stack buffer: a letter
/// under hundreds of marks, kept (marks nothing composes with, already in
/// canonical order, after a starter that decomposes and recomposes) and
/// changed (a composition first or last, marks out of order), alone and
/// between other segments. And segments a kept answer must sort: é over
/// overlays and an acute decomposes with its acute first, so the run is put
/// back in order before it composes to the input again, on either side of
/// the length where a runtime's sort leaves its stack scratch.
fn long_segments() -> Vec<Vec<u16>> {
    let mut strings = Vec::new();
    for count in [31usize, 32, 33, 62, 63, 64, 65, 100, 150, 190, 200, 300] {
        strings.push(
            std::iter::once(0xE9)
                .chain(std::iter::repeat_n(0x0334, count))
                .chain(std::iter::once(0x0301))
                .collect(),
        );
    }
    for count in [200usize, 254, 255, 256, 300, 600] {
        let mark = |unit: u16| std::iter::repeat_n(unit, count);
        // Kept: `q` composes with no mark.
        strings.push(std::iter::once(0x71).chain(mark(0x0301)).collect());
        // Kept: two classes in order, read in two passes.
        strings.push(
            std::iter::once(0x71)
                .chain(std::iter::repeat_n(0x0323, count / 2))
                .chain(std::iter::repeat_n(0x0301, count / 2))
                .collect(),
        );
        // Kept: é decomposes, its acute recomposes, the rest are blocked.
        strings.push(std::iter::once(0xE9).chain(mark(0x0301)).collect());
        // Changed: the first acute composes.
        strings.push(std::iter::once(0x65).chain(mark(0x0301)).collect());
        // Changed: the last mark composes past the dots below.
        strings.push(
            std::iter::once(0x65)
                .chain(mark(0x0323))
                .chain(std::iter::once(0x0302))
                .collect(),
        );
        // Changed: marks out of canonical order.
        strings.push(
            std::iter::once(0x71)
                .chain((0..count).map(|i| if i % 2 == 0 { 0x0301 } else { 0x0323 }))
                .collect(),
        );
        // Kept and changed segments between others, astral marks included.
        let mut between = vec![0x03B1, 0x71];
        for _ in 0..count / 4 {
            encode(&mut between, 0x1D167);
        }
        between.extend([0x03B1, 0xFB01]);
        between.extend(mark(0x0301));
        between.push(0x78);
        strings.push(between);
    }
    strings
}

/// NormalizationTest.txt's strings (every one of each line's five fields)
/// and [`long_segments`], with the reference's four answers, as the cases
/// file's bytes, and how many strings it holds.
#[must_use]
pub fn cases() -> (Vec<u8>, usize) {
    let text = include_str!("../../data/ucd-17.0.0/NormalizationTest.txt");
    let mut bytes = Vec::new();
    let mut count = 0;
    let put = |bytes: &mut Vec<u8>, units: &[u16]| {
        bytes.extend(
            u32::try_from(units.len())
                .expect("a short case")
                .to_le_bytes(),
        );
        for unit in units {
            bytes.extend(unit.to_le_bytes());
        }
    };
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or_default().trim();
        if line.is_empty() || line.starts_with('@') {
            continue;
        }
        for field in line.split(';').take(5) {
            let mut units = Vec::new();
            for hex in field.split_whitespace() {
                encode(
                    &mut units,
                    u32::from_str_radix(hex, 16).expect("a hex code point"),
                );
            }
            put(&mut bytes, &units);
            for form in Form::ALL {
                put(&mut bytes, &normalize(form, &units));
            }
            count += 1;
        }
    }
    for units in long_segments() {
        put(&mut bytes, &units);
        for form in Form::ALL {
            put(&mut bytes, &normalize(form, &units));
        }
        count += 1;
    }
    (bytes, count)
}
