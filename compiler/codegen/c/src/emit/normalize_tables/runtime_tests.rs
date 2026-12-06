#![allow(clippy::unwrap_used)]

//! The run-time normalization (`nts_normalize.c`, over the emitted tables)
//! against the compiler's reference, over every code point and the whole of
//! NormalizationTest.txt (`nts_unicode::normalization::agreement`, the corpus
//! the JVM's normalizer answers to as well). Built once per table variant
//! under the flags the benchmark compiles with, so a table or helper one
//! variant leaves unused fails here, with the runtime's poisoning on, so a
//! read through a released or retained string's data pointer is caught.

use std::process::Command;

use nts_unicode::normalization::agreement;

use super::super::{Normalization, UnicodeNeeds};

#[test]
fn the_runtime_agrees_with_the_reference_on_every_code_point() {
    if Command::new("clang").arg("--version").output().is_err() {
        eprintln!("SKIP native normalization runtime: clang unavailable");
        return;
    }
    let (cases, count) = agreement::cases();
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
            "-DNTS_POISON",
            "-fsanitize=address,undefined",
            "-fno-omit-frame-pointer",
            "-Wl,--wrap=malloc,--wrap=calloc,--wrap=realloc",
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
        let want = agreement::expected(if compatibility { 4 } else { 2 }, count);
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
