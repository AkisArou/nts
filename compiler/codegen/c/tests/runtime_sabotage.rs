//! Whether the runtime's own suites can still fail.
//!
//! # Why this exists as a test rather than as a habit
//!
//! A suite that passes tells you nothing until something has tried to make it
//! fail. Both sessions on this project have been running sabotages by hand --
//! break one line, rebuild, check the suite goes red -- and reporting the
//! result in a message. That evidence is unreproducible by anyone, including
//! whoever produced it, a week later.
//!
//! Worse, it decays. A sabotage anchored on a line of C stops meaning what it
//! meant the moment that line appears somewhere else in the file. That is not
//! hypothetical: `nts_promise_fulfill_value` retains with
//! `nts_retain(value.as.reference);`, a later `nts_value_retain` was added
//! containing the identical line *above* it, and a by-hand sabotage patching
//! the first occurrence silently began breaking the wrong function. The suite
//! passed. Nothing was wrong with the suite, and nothing said so.
//!
//! # What it asserts, and in which order
//!
//! For each sabotage, in this order, because each step is a different failure:
//!
//! 1. the named function exists;
//! 2. the pattern occurs **exactly once inside that function** -- presence is
//!    not uniqueness, and uniqueness across the file is not location;
//! 3. the patched runtime still compiles, so a sabotage that merely breaks the
//!    build is not counted as caught;
//! 4. the suite then **fails**, by any means: a reported check, an abort, or a
//!    hang. Counting `FAIL` lines misses two of those three, which is how the
//!    strongest sabotage here once looked clean.

use nts_codegen_c::{RUNTIME_SOURCE, RUNTIME_SOURCE_NAME, Support, UnicodeNeeds, support_files};

/// One way to break the runtime, and where.
struct Sabotage {
    /// The suite that should notice.
    suite: &'static str,
    /// The function to break, so a pattern that moves cannot land elsewhere.
    function: &'static str,
    pattern: &'static str,
    replacement: &'static str,
    /// What the suite would stop checking if this went unnoticed.
    guards: &'static str,
}

const SABOTAGES: &[Sabotage] = &[
    // The four below were written against a promise that decomposed an erased
    // value into a tag beside two typed slots. The payload is one `NtsValue`
    // now, stored whole and listed in the descriptor's erased table, so each
    // pattern moved -- but every one guards the property it guarded before,
    // which is the only thing that had to survive the change.
    Sabotage {
        suite: "erased",
        function: "nts_promise_fulfill",
        pattern: "promise->value = value;",
        // Forces the tag to `number` while leaving the payload bits alone,
        // which is the tightest way to isolate "the tag survives" now that the
        // representation is NaN-boxed and the two are one word. Overwriting
        // the whole value would guard the store as well and be coarser.
        replacement: "promise->value = nts_value_of_number(nts_value_number(value));",
        guards: "that the tag survives, which is the whole point of the payload",
    },
    Sabotage {
        suite: "erased",
        function: "nts_promise_fulfill",
        // `nts_value_retain`, which counts a handle too, since a container
        // gives back the handles it holds when it dies; the property is the
        // same one.
        pattern: "nts_value_retain(value);",
        replacement: "(void)0;",
        guards: "that a settled reference is retained rather than aliased",
    },
    Sabotage {
        suite: "erased",
        function: "nts_promise_said",
        pattern: "NtsValue value = nts_value_load(&promise->value);",
        replacement: "NtsValue value = nts_value_of_number(nts_value_number(nts_value_load(&promise->value)));",
        guards: "that the reader reports the tag it was given",
    },
    Sabotage {
        suite: "erased",
        function: "nts_promise_fulfill_reference",
        // The derivation moved when the compiler stopped needing it: a caller
        // that knows the tag now calls `nts_promise_fulfill_tagged` directly,
        // and this helper is the one-line wrapper for callers that do not. The
        // property is the same and so is the sabotage.
        pattern: "nts_tag_of_reference(object)",
        replacement: "NTS_TAG_OBJECT",
        guards: "that a string settled through the typed helper still says it is a string",
    },
    Sabotage {
        suite: "erased",
        function: "nts_promise_forward",
        pattern: "nts_promise_fulfill_value(to, nts_value_load(&from->value));",
        replacement: "nts_promise_fulfill_void(to);",
        guards: "that `race` forwards an erased payload instead of `undefined`",
    },
];

/// The body of `name`, from its opening line to the first line that is a lone
/// closing brace.
///
/// Crude, and adequate because the runtime is formatted: what matters is that
/// it is *bounded by the function*, so a pattern cannot be matched in a
/// neighbour that happens to contain the same line.
fn function_body(source: &str, name: &str) -> Option<(usize, usize)> {
    let signature = format!("{name}(");
    for (at, _) in source.match_indices(&signature) {
        let start = source[..at].rfind('\n').map_or(0, |n| n + 1);
        let prefix = &source[start..at];
        // A definition's name follows its return type on the same line, or
        // starts the line.
        let defines = prefix.is_empty()
            || (prefix.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && prefix.ends_with(' ')
                && !prefix.contains('('));
        if !defines {
            continue;
        }
        let brace = at + signature.len() + source[at + signature.len()..].find(['{', ';'])?;
        if source.as_bytes()[brace] != b'{' {
            continue;
        }
        let end = source[brace..]
            .find("\n}\n")
            .unwrap_or_else(|| panic!("`{name}` has no closing brace"))
            + brace;
        return Some((start, end));
    }
    None
}

/// Build `suite` against a runtime with one line changed, and report whether
/// the suite noticed.
fn survives(sabotage: &Sabotage) -> bool {
    let runtime = crate::repo_input::directory("runtime/c");
    let files = support_files(UnicodeNeeds::NONE);
    let definitions: Vec<_> = files
        .iter()
        .filter_map(|file| function_body(file.contents, sabotage.function).map(|body| (file, body)))
        .collect();
    let [(file, (start, end))] = definitions[..] else {
        panic!(
            "`{}` must have one definition in the runtime",
            sabotage.function
        );
    };
    let source = file.contents;
    let body = &source[start..end];
    let hits = body.matches(sabotage.pattern).count();
    assert_eq!(
        hits, 1,
        "`{}` occurs {hits} times inside `{}`; a sabotage that is not unique \
         inside its own function patches something else and reports a clean run",
        sabotage.pattern, sabotage.function
    );

    let patched = format!(
        "{}{}{}",
        &source[..start],
        body.replace(sabotage.pattern, sabotage.replacement),
        &source[end..]
    );

    let out = crate::scratch::StdScratchDir::in_std_target(&format!(
        "nts-sabotage-{}-{}",
        sabotage.suite, sabotage.function
    ));
    for support in &files {
        let contents = if support.name == file.name {
            &patched
        } else {
            support.contents
        };
        Support {
            contents,
            ..*support
        }
        .write(out.as_path())
        .expect("stage runtime support");
    }
    let runtime_c = out.join(RUNTIME_SOURCE_NAME);
    let binary = out.join("suite");

    let compile = std::process::Command::new("clang")
        .args(["-std=c11", "-Wall", "-Wextra", "-O1", "-DNTS_PROVIDER_RC"])
        .arg("-I")
        .arg(runtime.as_path())
        .arg("-o")
        .arg(&binary)
        .arg(runtime.join(format!("tests/{}.c", sabotage.suite)))
        .arg(runtime.join("nts_test_host.c"))
        .arg(&runtime_c)
        .arg("-lm")
        .output()
        .expect("clang should run");
    // Not `-Werror`: a sabotage may leave a variable unused, and a suite that
    // "caught" it by failing to build would be catching the wrong thing.
    assert!(
        compile.status.success(),
        "the sabotaged runtime did not compile, so nothing was measured:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    // Bounded, because a sabotage can make the suite *hang* rather than fail:
    // freeing a payload something still points at sends the allocator round a
    // loop. Reaching the CPU bound or the hang guard is a caught sabotage, not
    // an inconclusive one; only a pass is not.
    let run = crate::bounded_run::command(&binary, 60).run();

    // Success means the suite passed against a runtime that is wrong.
    run.success()
}

#[test]
fn runtime_bundle_contains_every_fragment_in_include_order() {
    const PREFIX: &str = "nts_runtime_part_";
    let is_fragment = |name: &str| {
        name.starts_with(PREFIX)
            && std::path::Path::new(name)
                .extension()
                .is_some_and(|extension| extension == "h")
    };
    let includes: Vec<_> = RUNTIME_SOURCE
        .lines()
        .filter_map(|line| line.strip_prefix("#include \"")?.strip_suffix('"'))
        .filter(|name| is_fragment(name))
        .collect();
    let files = support_files(UnicodeNeeds::NONE);
    let fragments: Vec<_> = files.iter().filter(|file| is_fragment(file.name)).collect();
    let catalog: Vec<_> = fragments.iter().map(|file| file.name).collect();
    assert_eq!(includes, catalog, "every include must ship in root order");
    let (_, symbol_region) = RUNTIME_SOURCE
        .rsplit_once("\nNTS_RUNTIME_SYMBOLS_BEGIN\n")
        .expect("runtime symbol region begins");
    let (symbol_region, _) = symbol_region
        .split_once("\nNTS_RUNTIME_SYMBOLS_END")
        .expect("runtime symbol region ends");
    let (_, rooted) = symbol_region
        .split_once("#define NTS_RUNTIME_ROOT\n")
        .expect("runtime root defines the include guard");
    let (rooted, _) = rooted
        .split_once("#undef NTS_RUNTIME_ROOT")
        .expect("runtime root scopes the include guard");
    for file in fragments {
        assert!(rooted.contains(&format!("#include \"{}\"", file.name)));
        assert!(!file.compiled, "{} is include-only", file.name);
        assert!(
            file.contents.lines().nth(1) == Some("#ifndef NTS_RUNTIME_ROOT"),
            "{} needs the root guard",
            file.name,
        );
    }
    assert_eq!(
        files
            .iter()
            .filter(|file| file.compiled)
            .map(|file| file.name)
            .collect::<Vec<_>>(),
        [RUNTIME_SOURCE_NAME],
    );

    let runtime = crate::repo_input::directory("runtime/c");
    let mut on_disk: Vec<_> = std::fs::read_dir(runtime.as_path())
        .expect("read the runtime directory")
        .map(|entry| {
            entry
                .expect("read a runtime directory entry")
                .file_name()
                .into_string()
                .expect("runtime filenames are UTF-8")
        })
        .filter(|name| is_fragment(name))
        .collect();
    on_disk.sort_unstable();
    let mut catalog = catalog;
    catalog.sort_unstable();
    assert_eq!(
        on_disk, catalog,
        "runtime fragments on disk must match the bundle"
    );

    // A test binary built before a fragment edit still embeds the old bytes,
    // so names alone cannot say the bundle is the checkout's runtime.
    for file in files
        .iter()
        .filter(|file| file.name == RUNTIME_SOURCE_NAME || is_fragment(file.name))
    {
        let checkout = std::fs::read_to_string(runtime.join(file.name))
            .unwrap_or_else(|error| panic!("read {}: {error}", file.name));
        assert!(
            file.contents == checkout,
            "{} as emitted differs from runtime/c/{}",
            file.name,
            file.name,
        );
    }
}

#[test]
fn every_sabotage_of_the_erased_payload_is_caught() {
    let mut survived = Vec::new();
    for sabotage in SABOTAGES {
        if survives(sabotage) {
            survived.push(format!(
                "  {}: breaking `{}` in `{}` changed nothing, so the suite is \
                 not checking {}",
                sabotage.suite, sabotage.pattern, sabotage.function, sabotage.guards
            ));
        }
    }
    assert!(
        survived.is_empty(),
        "{} sabotage(s) went unnoticed:\n{}",
        survived.len(),
        survived.join("\n")
    );
}
