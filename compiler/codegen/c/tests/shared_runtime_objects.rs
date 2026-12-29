//! `test-support/runtime_objects.rs` gives two commands one object only when
//! both would have built it.
#![allow(clippy::unwrap_used)]

use crate::runtime_objects::RuntimeObjects as _;
use crate::scratch::StdScratchDir;
use std::path::Path;
use std::process::Command;

/// A stand-in for the runtime: it answers through a header beside it, and
/// says which file it was compiled from.
const SOURCE: &str = "#include \"nts_answer.h\"\n\
    const char *compiled_from(void) { return __FILE__; }\n\
    int answer(void) { return ANSWER; }\n";
const MAIN: &str = "#include <stdio.h>\n\
    const char *compiled_from(void);\n\
    int answer(void);\n\
    int main(void) { printf(\"%d %s\", answer(), compiled_from()); return 0; }\n";

/// What the program built in `dir` prints: its answer, and the source its
/// runtime object was compiled from.
fn built(dir: &Path, header: Option<&str>, flags: &[&str]) -> (String, String) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("nts_answer.c"), SOURCE).unwrap();
    std::fs::write(dir.join("main.c"), MAIN).unwrap();
    if let Some(header) = header {
        std::fs::write(dir.join("nts_answer.h"), header).unwrap();
    }
    let binary = dir.join("run");
    let linked = Command::new("clang")
        .args(["-std=c11", "-Wall", "-Werror", "-I"])
        .arg(dir)
        .args(flags)
        .arg(dir.join("main.c"))
        .arg(dir.join("nts_answer.c"))
        .args(["-lm", "-o"])
        .arg(&binary)
        .output_with_runtime_objects()
        .unwrap();
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    let said = String::from_utf8(Command::new(binary).output().unwrap().stdout).unwrap();
    let (answer, from) = said.split_once(' ').unwrap();
    (answer.to_owned(), from.to_owned())
}

#[test]
fn equal_runtimes_share_one_object_and_any_difference_builds_another() {
    const ONE: &str = "#define ANSWER 1\n";
    let scratch = StdScratchDir::in_std_target("shared-runtime-objects");
    let from = |name: &str| {
        scratch
            .join(name)
            .join("nts_answer.c")
            .display()
            .to_string()
    };

    let first = built(&scratch.join("first"), Some(ONE), &[]);
    assert_eq!(first, ("1".to_owned(), from("first")));
    // The same runtime in another directory is the first one's object.
    let same = built(&scratch.join("same"), Some(ONE), &[]);
    assert_eq!(same, ("1".to_owned(), from("first")));

    // Each of these differs from `same` in one thing.
    let header = built(&scratch.join("header"), Some("#define ANSWER 2\n"), &[]);
    assert_eq!(header, ("2".to_owned(), from("header")));
    let flags = built(&scratch.join("flags"), Some(ONE), &["-O1"]);
    assert_eq!(flags, ("1".to_owned(), from("flags")));
    let nested = "#include \"nts_inner.h\"\n#define ANSWER INNER\n";
    for (name, inner) in [("inner-3", 3), ("inner-4", 4)] {
        let dir = scratch.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nts_inner.h"), format!("#define INNER {inner}\n")).unwrap();
        assert_eq!(
            built(&dir, Some(nested), &[]),
            (inner.to_string(), from(name))
        );
    }
}

/// A runtime clang warns about or refuses is compiled by the test's own
/// command, whose words and status the test then reads.
#[test]
fn a_runtime_that_does_not_compile_cleanly_reports_clangs_own_words() {
    let scratch = StdScratchDir::in_std_target("unclean-runtime-objects");
    for (source, flags, succeeds, says) in [
        (
            "int answer(void) { return missing; }\n",
            &[][..],
            false,
            "undeclared identifier",
        ),
        (
            "int answer(void) { int unread; return 1; }\n",
            &["-Wall"][..],
            true,
            "unused variable",
        ),
    ] {
        std::fs::write(scratch.join("nts_answer.c"), source).unwrap();
        std::fs::write(scratch.join("main.c"), "int main(void) { return 0; }\n").unwrap();
        let output = Command::new("clang")
            .current_dir(&*scratch)
            .args(flags)
            .args(["main.c", "nts_answer.c", "-o", "run"])
            .output_with_runtime_objects()
            .unwrap();
        assert_eq!(output.status.success(), succeeds);
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(said.contains(says), "{said}");
    }
}
