//! The JVM's normalizer (`runtime/jvm/src/nts/rt/NtsNormalize.java`) and the
//! tables it reads, against the compiler's Unicode model.
//!
//! # The tables are printed here, never copied
//!
//! `NtsNormalizeTables.java` (canonical) and `NtsNormalizeCompatTables.java`
//! (compatibility) are printed from `nts_unicode::normalization::tables`, the
//! model the C backend prints `nts_normalize_tables.h` from, and checked in
//! because the runtime is a jar built ahead of time (`runtime_jar.rs` holds
//! the jar to its sources). This test fails when a checked-in file differs
//! from the printout; `NTS_REGENERATE=1` writes them instead, after which the
//! jar is rebuilt the way `runtime_jar.rs` says.
//!
//! Each array is a call joining string constants, one 16-bit value per
//! `char`: a class file holds a string constant as at most 65,535 bytes of
//! modified UTF-8 (one byte for U+0001..U+007F, two for U+0000 and below
//! U+0800, three above), so every constant is cut by its encoded length, and
//! the static initializer is a few instructions per constant, far below the
//! 64 KiB method limit. Strings load the same on the JVM and on Dex; an array
//! initializer would be a method of millions of bytes, and a jar resource is
//! dropped by d8.
//!
//! # The algorithm is held to the reference
//!
//! The probe (`normalize/NormalizeProbe.java`) normalizes the corpus of
//! `nts_unicode::normalization::agreement` through the runtime's public entry
//! points, as `runtime/c`'s probe does, and prints the lines the reference
//! predicts: every code point in every form, and NormalizationTest.txt.
//!
//! # The tables load with their first use
//!
//! The tables are classes of their own, initialized by the first code point a
//! quick check cannot pass by its floor alone: a program that never
//! normalizes, or normalizes only text below the floor, loads neither, and
//! only NFKC and NFKD load the compatibility tables.
//!
//! Skips without a JDK, as `runtime_regression.rs` does.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use nts_unicode::normalization::{agreement, tables as t};

use crate::runtime_jar_support;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn tool(name: &str) -> Option<PathBuf> {
    if let Ok(home) = std::env::var("JAVA_HOME") {
        let path = PathBuf::from(home).join("bin").join(name);
        if path.exists() {
            return Some(path);
        }
    }
    let found = nts_codegen_jvm::toolchain::command("sh")
        .arg("-c")
        .arg(format!("command -v {name}"))
        .output()
        .ok()?;
    found
        .status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&found.stdout).trim().to_owned()))
}

/// The most bytes of modified UTF-8 one class-file string constant holds.
const CONSTANT_LIMIT: usize = 65_535;

/// Values per source line: long enough that a constant's `+` chain stays
/// shallow for javac, short enough to diff.
const PER_LINE: usize = 128;

const fn encoded_length(unit: u16) -> usize {
    match unit {
        0 | 0x80..=0x7FF => 2,
        1..=0x7F => 1,
        _ => 3,
    }
}

/// One value inside a Java string literal. Below U+0080 an octal escape (a
/// `\u` escape there would be read before the lexer, so `\u000a` ends the
/// line); above, a `\u` escape.
fn escape(out: &mut String, unit: u16) {
    match unit {
        0x20..=0x7E if unit != u16::from(b'"') && unit != u16::from(b'\\') => {
            out.push(char::from(u8::try_from(unit).unwrap()));
        }
        0..=0x7F => {
            let _ = write!(out, "\\{unit:03o}");
        }
        _ => {
            let _ = write!(out, "\\u{unit:04x}");
        }
    }
}

/// The values cut into runs of at most [`CONSTANT_LIMIT`] encoded bytes.
fn constants(values: &[u16]) -> Vec<&[u16]> {
    let mut cut = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (at, &value) in values.iter().enumerate() {
        let length = encoded_length(value);
        if bytes + length > CONSTANT_LIMIT {
            cut.push(&values[start..at]);
            start = at;
            bytes = 0;
        }
        bytes += length;
    }
    cut.push(&values[start..]);
    cut
}

struct Printer {
    text: String,
    constants: usize,
    arrays: usize,
}

impl Printer {
    fn array(&mut self, name: &str, values: &[u16]) {
        let _ = writeln!(
            self.text,
            "    /** {} values. */\n    static final char[] {name} = NtsNormalize.chars(",
            values.len()
        );
        let cut = constants(values);
        for (index, constant) in cut.iter().enumerate() {
            let encoded: usize = constant.iter().map(|&unit| encoded_length(unit)).sum();
            assert!(
                encoded <= CONSTANT_LIMIT,
                "{name}: a constant of {encoded} bytes of modified UTF-8"
            );
            if constant.is_empty() {
                self.text.push_str("        \"\"");
            }
            for (line, units) in constant.chunks(PER_LINE).enumerate() {
                self.text.push_str(if line == 0 {
                    "        \""
                } else {
                    "\n        + \""
                });
                for &unit in units {
                    escape(&mut self.text, unit);
                }
                self.text.push('"');
            }
            self.text
                .push_str(if index + 1 < cut.len() { ",\n" } else { ");\n" });
        }
        self.constants += cut.len();
        self.arrays += 1;
    }

    fn finish(self) -> String {
        // The static initializer: per array an array allocation and a call
        // and store (at most 14 bytes of code), per constant `dup`, an index,
        // `ldc_w` and `aastore` (at most 8). The method limit is 65,535.
        let code = self.arrays * 14 + self.constants * 8;
        assert!(code < 65_535, "a static initializer of up to {code} bytes");
        self.text
    }
}

fn header(what: &str) -> String {
    let (major, minor, patch) = nts_unicode::UNICODE_VERSION;
    format!(
        "/* Generated from the compiler's Unicode model of UCD {major}.{minor}.{patch} by\n \
         * compiler/codegen/jvm/tests/normalize.rs; do not edit. Regenerate with\n \
         * NTS_REGENERATE=1 and that test, then the jar (runtime_jar.rs).\n \
         * Unicode License V3: compiler/unicode/data/LICENSE. */\n\
         package nts.rt;\n\n\
         /** {what} */\n"
    )
}

/// The two generated sources, by file name under `runtime/jvm/src/nts/rt`.
fn java_tables() -> [(&'static str, String); 2] {
    let mut canonical = Printer {
        text: header(
            "The canonical normalization tables {@link NtsNormalize} reads, and the\n \
             * encoding's constants (compile-time constants, which load nothing).",
        ),
        constants: 0,
        arrays: 0,
    };
    canonical
        .text
        .push_str("final class NtsNormalizeTables {\n    private NtsNormalizeTables() {}\n\n");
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
        let _ = writeln!(canonical.text, "    static final int {name} = {value:#x};");
    }
    canonical.text.push('\n');
    let top: Vec<u16> = t::CANONICAL_TOP.iter().map(|&v| u16::from(v)).collect();
    canonical.array("CANONICAL_TOP", &top);
    canonical.array("CANONICAL_MID", &t::CANONICAL_MID);
    canonical.array("CANONICAL_DATA", &t::CANONICAL_DATA);
    canonical.array("CANONICAL_POOL", &t::CANONICAL_POOL);
    canonical.text.push_str("}\n");

    let mut compatibility = Printer {
        text: header(
            "The compatibility normalization tables {@link NtsNormalize} reads for\n \
             * NFKC and NFKD only, so the other forms never load them.",
        ),
        constants: 0,
        arrays: 0,
    };
    compatibility.text.push_str(
        "final class NtsNormalizeCompatTables {\n    private NtsNormalizeCompatTables() {}\n\n",
    );
    let top: Vec<u16> = t::COMPATIBILITY_TOP.iter().map(|&v| u16::from(v)).collect();
    compatibility.array("COMPATIBILITY_TOP", &top);
    compatibility.array("COMPATIBILITY_MID", &t::COMPATIBILITY_MID);
    compatibility.array("COMPATIBILITY_DATA", &t::COMPATIBILITY_DATA);
    compatibility.array("COMPATIBILITY_POOL", &t::COMPATIBILITY_POOL);
    compatibility.text.push_str("}\n");

    [
        ("NtsNormalizeTables.java", canonical.finish()),
        ("NtsNormalizeCompatTables.java", compatibility.finish()),
    ]
}

/// The checked-in tables are the model's printout. Regenerate with
/// `NTS_REGENERATE=1 cargo test -p nts-codegen-jvm --test integration
/// normalize::the_java_tables_are_the_models_printout -- --exact`, then the
/// jar.
#[test]
fn the_java_tables_are_the_models_printout() {
    let directory = repository().join("runtime/jvm/src/nts/rt");
    let regenerate = std::env::var("NTS_REGENERATE").is_ok_and(|value| value != "0");
    for (name, text) in java_tables() {
        let path = directory.join(name);
        if regenerate {
            std::fs::write(&path, text).unwrap();
            continue;
        }
        let checked_in = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(
            checked_in == text,
            "runtime/jvm/src/nts/rt/{name} is not the Unicode model's printout -- run \
             `NTS_REGENERATE=1 cargo test -p nts-codegen-jvm --test integration \
             normalize::the_java_tables_are_the_models_printout -- --exact`, then \
             rebuild the jar (runtime_jar.rs)"
        );
    }
}

/// The probe, compiled against the runtime jar, in a scratch directory the
/// returned value owns; `None` without a JDK.
fn probe(what: &str) -> Option<(PathBuf, crate::scratch::StdScratchDir)> {
    let (javac, java) = (tool("javac")?, tool("java")?);
    let dir = crate::scratch::StdScratchDir::in_std_target(&format!("nts-jvm-normalize-{what}"));
    let built = nts_codegen_jvm::toolchain::command(&javac)
        .arg("-nowarn")
        .arg("-cp")
        .arg(runtime_jar_support::runtime_jar(&repository()))
        .arg("-d")
        .arg(dir.as_path())
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/normalize/NormalizeProbe.java"))
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "javac: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    Some((java, dir))
}

fn class_path(dir: &Path) -> String {
    format!(
        "{}:{}",
        dir.display(),
        runtime_jar_support::runtime_jar(&repository()).display()
    )
}

#[test]
fn the_runtime_agrees_with_the_reference_on_every_code_point() {
    let Some((java, dir)) = probe("agreement") else {
        eprintln!("SKIP JVM normalization runtime: no JDK");
        return;
    };
    let (cases, count) = agreement::cases();
    std::fs::write(dir.join("cases.bin"), &cases).unwrap();
    let ran = nts_codegen_jvm::toolchain::command(&java)
        .arg("-ea")
        .arg("-cp")
        .arg(class_path(&dir))
        .arg("NormalizeProbe")
        .arg(dir.join("cases.bin"))
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "the probe failed: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    let printed = String::from_utf8(ran.stdout).unwrap();
    let want = agreement::expected(4, count);
    if printed != want {
        let differing: Vec<_> = printed
            .lines()
            .zip(want.lines())
            .filter(|(a, b)| a != b)
            .take(10)
            .collect();
        panic!("the JVM's normalizer disagrees with the reference: {differing:#?}");
    }
}

#[test]
fn the_tables_load_with_their_first_use() {
    let Some((java, dir)) = probe("loading") else {
        eprintln!("SKIP JVM normalization loading: no JDK");
        return;
    };
    let loaded = |mode: &str| -> Vec<String> {
        let ran = nts_codegen_jvm::toolchain::command(&java)
            .arg("-Xlog:class+load=info")
            .arg("-cp")
            .arg(class_path(&dir))
            .arg("NormalizeProbe")
            .arg("--load")
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            ran.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let log = String::from_utf8(ran.stdout).unwrap();
        assert!(
            log.contains("nts.rt.NtsRuntime "),
            "{mode}: no class log:\n{log}"
        );
        [
            "NtsNormalize",
            "NtsNormalizeTables",
            "NtsNormalizeCompat",
            "NtsNormalizeCompatTables",
        ]
        .into_iter()
        .filter(|class| log.contains(&format!("nts.rt.{class} ")))
        .map(str::to_owned)
        .collect()
    };
    assert_eq!(
        loaded("none"),
        Vec::<String>::new(),
        "a program that never normalizes"
    );
    assert_eq!(
        loaded("ascii"),
        ["NtsNormalize", "NtsNormalizeCompat"],
        "text below every floor"
    );
    assert_eq!(
        loaded("canonical"),
        ["NtsNormalize", "NtsNormalizeTables"],
        "NFC and NFD of text that may change"
    );
    assert_eq!(
        loaded("compatibility"),
        [
            "NtsNormalize",
            "NtsNormalizeTables",
            "NtsNormalizeCompat",
            "NtsNormalizeCompatTables"
        ],
        "NFKC"
    );
}
