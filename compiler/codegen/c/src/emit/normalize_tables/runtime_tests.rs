#![allow(clippy::unwrap_used)]

//! The run-time normalization (`nts_normalize.c`, over the emitted tables)
//! against the compiler's reference, over every code point and the whole of
//! NormalizationTest.txt. Built once per table variant under the flags the
//! benchmark compiles with, so a table or helper one variant leaves unused
//! fails here.

use std::fmt::Write as _;
use std::process::Command;

use nts_unicode::normalization::{Form, normalize};

use super::super::{Normalization, UnicodeNeeds};

fn encode(out: &mut Vec<u16>, cp: u32) {
    if cp >= 0x1_0000 {
        let v = cp - 0x1_0000;
        out.push(u16::try_from(0xD800 + (v >> 10)).unwrap());
        out.push(u16::try_from(0xDC00 + (v & 0x3FF)).unwrap());
    } else {
        out.push(u16::try_from(cp).unwrap());
    }
}

struct Digests {
    forms: usize,
    values: [u32; 4],
    lines: String,
}

impl Digests {
    fn new(forms: usize) -> Self {
        Self {
            forms,
            values: [0x811c_9dc5; 4],
            lines: String::new(),
        }
    }

    fn run(&mut self, units: &[u16]) {
        for (form, value) in Form::ALL.iter().zip(&mut self.values).take(self.forms) {
            let out = normalize(*form, units);
            for &unit in &out {
                *value = (*value ^ u32::from(unit)).wrapping_mul(0x0100_0193);
            }
            let length = u32::try_from(out.len()).unwrap();
            *value = (*value ^ (0x1_0000 + length)).wrapping_mul(0x0100_0193);
        }
    }

    fn flush(&mut self, group: &str, block: u32) {
        for form in 0..self.forms {
            let _ = writeln!(
                self.lines,
                "{group} {block} {form} {:08x}",
                self.values[form]
            );
            self.values[form] = 0x811c_9dc5;
        }
    }
}

/// What the probe prints for the generated inputs, from the reference.
fn expected(forms: usize, cases: usize) -> String {
    let mut digests = Digests::new(forms);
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

/// NormalizationTest.txt's strings with the reference's four answers.
fn cases_file() -> (Vec<u8>, usize) {
    let text = include_str!("../../../../../unicode/data/ucd-17.0.0/NormalizationTest.txt");
    let mut bytes = Vec::new();
    let mut count = 0;
    let put = |bytes: &mut Vec<u8>, units: &[u16]| {
        bytes.extend(u32::try_from(units.len()).unwrap().to_ne_bytes());
        for unit in units {
            bytes.extend(unit.to_ne_bytes());
        }
    };
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap().trim();
        if line.is_empty() || line.starts_with('@') {
            continue;
        }
        for field in line.split(';').take(5) {
            let mut units = Vec::new();
            for hex in field.split_whitespace() {
                encode(&mut units, u32::from_str_radix(hex, 16).unwrap());
            }
            put(&mut bytes, &units);
            for form in Form::ALL {
                put(&mut bytes, &normalize(form, &units));
            }
            count += 1;
        }
    }
    (bytes, count)
}

#[test]
fn the_runtime_agrees_with_the_reference_on_every_code_point() {
    if Command::new("clang").arg("--version").output().is_err() {
        eprintln!("SKIP native normalization runtime: clang unavailable");
        return;
    }
    let (cases, count) = cases_file();
    for (variant, compatibility) in [("canonical", false), ("both", true)] {
        let needs = UnicodeNeeds {
            normalization: if compatibility {
                Normalization::Compatibility
            } else {
                Normalization::Canonical
            },
            ..UnicodeNeeds::NONE
        };
        let dir = crate::scratch::StdScratchDir::path_in_std_target(&format!(
            "nts-normalize-runtime-{variant}"
        ));
        std::fs::create_dir_all(&dir).unwrap();
        for support in crate::support_files(needs) {
            support.write(&dir).unwrap();
        }
        std::fs::write(dir.join("probe.c"), include_str!("runtime_probe.c")).unwrap();
        std::fs::write(dir.join("cases.bin"), &cases).unwrap();
        let mut compile = Command::new("clang");
        compile.current_dir(&dir).args([
            "-std=c11",
            "-O2",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-DNTS_PROVIDER_RC",
            "-fsanitize=address,undefined",
            "-fno-omit-frame-pointer",
            "probe.c",
            "nts_normalize.c",
            "nts_runtime.c",
            "-lm",
            "-o",
            "probe",
        ]);
        if compatibility {
            compile.arg("-DPROBE_COMPAT");
        }
        let built = compile.output().unwrap();
        assert!(built.status.success(), "{variant}: {built:?}");
        let ran = Command::new(dir.join("probe"))
            .arg("cases.bin")
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(ran.status.success(), "{variant}: {ran:?}");
        let printed = String::from_utf8(ran.stdout).unwrap();
        let want = expected(if compatibility { 4 } else { 2 }, count);
        if printed != want {
            let differing: Vec<_> = printed
                .lines()
                .zip(want.lines())
                .filter(|(a, b)| a != b)
                .take(10)
                .collect();
            panic!("{variant}: the runtime disagrees with the reference: {differing:#?}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
