//! The generated runtime signature table, checked against the C header.
//!
//! `src/hir/runtime.rs` says what the C runtime declares its parameters and
//! results to be, and the middle end inserts conversions from it. A table that
//! has drifted would insert the *wrong* conversion, which is a wrong answer
//! rather than a build failure -- `fptoui` where `fptosi` belongs reads
//! 4294967295 as -1.
//!
//! So it is checked against clang, the same way `nts-codegen-llvm` checks its
//! own. That one reads LLVM types and this one reads C types, because LLVM's
//! carry no signedness: `i32` is `int32_t` and `uint32_t` both.
//!
//! Skips without clang. *Fails* when clang runs and refuses, because that is a
//! broken header rather than a missing tool.

use nts_core::hir::{HirType, runtime};

#[path = "../../codegen/c/src/emit/support/runtime_files.rs"]
mod runtime_files;

/// What a C type name means as a representation, or `None` when it is not a
/// scalar -- a pointer or an `NtsValue`, neither of which is converted.
fn scalar(spelling: &str) -> Option<HirType> {
    Some(match spelling.trim() {
        "double" => HirType::Float { bits: 64 },
        "float" => HirType::Float { bits: 32 },
        "bool" | "_Bool" => HirType::Bool,
        "int8_t" => HirType::Int {
            bits: 8,
            signed: true,
        },
        "uint8_t" => HirType::Int {
            bits: 8,
            signed: false,
        },
        "int16_t" => HirType::Int {
            bits: 16,
            signed: true,
        },
        "uint16_t" => HirType::Int {
            bits: 16,
            signed: false,
        },
        "int32_t" => HirType::Int {
            bits: 32,
            signed: true,
        },
        "uint32_t" => HirType::Int {
            bits: 32,
            signed: false,
        },
        "int64_t" => HirType::Int {
            bits: 64,
            signed: true,
        },
        "uint64_t" | "size_t" => HirType::Int {
            bits: 64,
            signed: false,
        },
        "__int128" => HirType::BigInt,
        _ => return None,
    })
}

/// A parameter list split at its own commas, not those inside a parameter's
/// parentheses: `void (*)(const void *, void *)` is one parameter, and was
/// read as two once a helper took a callback (`nts_block_carry`).
fn top_level(list: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (at, character) in list.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&list[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&list[start..]);
    parts
}

/// One helper as clang reports it: name, parameters, result.
type Reported = (String, Vec<Option<HirType>>, Option<HirType>);

/// clang's flags for `x86_64` Windows against zig's mingw headers, where the
/// helpers under `#if defined(_WIN32)` are declared. `None` without zig.
fn windows_flags() -> Option<Vec<String>> {
    let env = std::process::Command::new("zig").arg("env").output().ok()?;
    let text = String::from_utf8_lossy(&env.stdout);
    let lib = text.lines().find_map(|line| {
        line.trim()
            .strip_prefix(".lib_dir = \"")?
            .strip_suffix("\",")
    })?;
    let headers = std::path::Path::new(lib).join("libc/include");
    let mut flags = vec![
        "--target=x86_64-w64-windows-gnu".to_owned(),
        "-nostdlibinc".to_owned(),
    ];
    for directory in [
        "x86_64-windows-gnu",
        "generic-mingw",
        "x86_64-windows-any",
        "any-windows-any",
    ] {
        flags.push("-isystem".to_owned());
        flags.push(headers.join(directory).to_string_lossy().into_owned());
    }
    Some(flags)
}

/// Every `nts_` function the header declares for the target `flags` name,
/// with its C types.
fn from_clang(root: &std::path::Path, flags: &[String]) -> Option<Vec<Reported>> {
    let header = root.join("runtime/c/nts_runtime.h");
    let dir = crate::scratch::StdScratchDir::path_in_std_target(&format!(
        "nts-runtime-sigs-{}",
        flags.len()
    ));
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::copy(&header, dir.join("nts_runtime.h")).ok()?;
    std::fs::copy(
        root.join("runtime/c/nts_string_view.h"),
        dir.join("nts_string_view.h"),
    )
    .ok()?;
    std::fs::write(dir.join("probe.c"), "#include \"nts_runtime.h\"\n").ok()?;

    let output = std::process::Command::new("clang")
        .args(flags)
        .args(["-Xclang", "-ast-dump", "-fsyntax-only", "-I"])
        .arg(&dir)
        .arg(dir.join("probe.c"))
        .output()
        .ok()?;
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "clang refused the header:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let dump = String::from_utf8_lossy(&output.stdout);
    let mut found = Vec::new();
    for line in dump.lines() {
        let Some(at) = line.find("FunctionDecl ") else {
            continue;
        };
        // `FunctionDecl 0x… <…> … name 'returns (params)'`
        let rest = &line[at..];
        let Some(open) = rest.find(" '") else {
            continue;
        };
        let Some(close) = rest.rfind('\'') else {
            continue;
        };
        if close <= open + 2 {
            continue;
        }
        let name = rest[..open].split_whitespace().last().unwrap_or("");
        if !name.starts_with("nts_") {
            continue;
        }
        let signature = &rest[open + 2..close];
        let Some(paren) = signature.find('(') else {
            continue;
        };
        let returns = scalar(&signature[..paren]);
        // The list's own closing parenthesis only: a function-pointer
        // parameter (`void (*run)(const void *, void *)`) ends in one too.
        let inside = signature[paren + 1..]
            .strip_suffix(')')
            .unwrap_or(&signature[paren + 1..]);
        let params: Vec<Option<HirType>> = if inside.trim().is_empty() || inside.trim() == "void" {
            Vec::new()
        } else {
            top_level(inside).into_iter().map(scalar).collect()
        };
        if params.iter().all(Option::is_none) && returns.is_none() {
            continue;
        }
        found.push((name.to_owned(), params, returns));
    }
    (!found.is_empty()).then_some(found)
}

#[test]
fn the_table_still_matches_the_header() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Some(mut fresh) = from_clang(&root, &[]) else {
        eprintln!("SKIP: clang or the runtime header is unavailable");
        return;
    };
    // And what only Windows declares (`#if defined(_WIN32)`): the table is the
    // middle end's, which is the same for every target, so it carries both.
    let host: Vec<String> = fresh.iter().map(|(name, _, _)| name.clone()).collect();
    match windows_flags().and_then(|flags| from_clang(&root, &flags)) {
        Some(windows) => {
            for (name, params, returns) in windows {
                if host.contains(&name) {
                    continue;
                }
                // **A Windows-only helper taking a scalar must be here**, since
                // nothing on the host notices it missing. Absent, the middle end
                // converts its arguments as it would a `number`:
                // `nts_hresult_message(int32_t)` was handed a `double`, which
                // C's implicit conversion put right and LLVM passed in the
                // wrong register.
                assert!(
                    params.iter().all(Option::is_none) || runtime::parameters(&name).is_some(),
                    "`{name}` is declared only for Windows, takes a scalar, and is not in src/hir/runtime.rs"
                );
                fresh.push((name, params, returns));
            }
        }
        None => eprintln!("SKIP the Windows-only helpers: no zig for mingw headers"),
    }
    let mut checked = 0;
    let mut unrowed_wide = Vec::new();
    for (name, params, returns) in &fresh {
        let Some(known) = runtime::parameters(name) else {
            // A helper the table does not carry has its scalar arguments
            // converted as numbers, which is right only for a `double` -- and
            // for a 64-bit integer is a rounding through 53 bits, since a
            // declared helper is the only kind `specialize` passes an integer
            // to exactly (MemoryBuffer's factory IID word arrived rounded,
            // and Windows answered E_NOINTERFACE). So one of those must have
            // a row; a narrower parameter's absence still costs a register on
            // LLVM but not the value.
            if params
                .iter()
                .flatten()
                .any(|ty| matches!(ty, HirType::Int { bits: 64, .. }))
            {
                unrowed_wide.push(name.clone());
            }
            continue;
        };
        assert_eq!(
            known,
            params.as_slice(),
            "`{name}` takes something else now; regenerate src/hir/runtime.rs"
        );
        assert_eq!(
            runtime::result(name),
            returns.as_ref(),
            "`{name}` returns something else now; regenerate src/hir/runtime.rs"
        );
        checked += 1;
    }
    assert!(
        unrowed_wide.is_empty(),
        "helpers taking a 64-bit integer with no row in src/hir/runtime.rs, so the value rounds through a double: {unrowed_wide:?}"
    );
    eprintln!("checked {checked} helpers against the header");
    assert!(
        checked > 80,
        "only {checked} helpers checked; the parse is wrong"
    );
}

/// `runtime::RETAINS_ONLY_ITS_RESULT` names helpers that are **not**
/// `NTS_READS_ONLY` and return a pointer or a tagged `NtsValue`: what retains
/// its result can be neither `pure` (two calls fold into one retain) nor inert (the caller owns
/// what it is handed), which is the leak `nts_array_at_ref` caused while it was
/// marked. A name here that the header marks belongs on `READS_ONLY` instead,
/// and a name the header does not declare is a list that has drifted.
#[test]
fn a_helper_that_retains_its_result_is_not_marked_read_only() {
    let header =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/c/nts_runtime.h");
    let Ok(text) = std::fs::read_to_string(header) else {
        return;
    };
    for name in runtime::RETAINS_ONLY_ITS_RESULT {
        let declaration = text
            .lines()
            .map(str::trim_start)
            .find(|line| {
                line.split_once(&format!("{name}("))
                    .is_some_and(|(returns, _)| {
                        let returns = returns.trim_end();
                        returns.ends_with('*')
                            || returns.split_whitespace().next_back() == Some("NtsValue")
                    })
            })
            .unwrap_or_else(|| panic!("`{name}` is on RETAINS_ONLY_ITS_RESULT and the header declares no pointer- or NtsValue-returning `{name}`"));
        assert!(
            !declaration.starts_with("NTS_READS_ONLY"),
            "`{name}` retains what it returns and the header marks it `NTS_READS_ONLY`"
        );
        assert!(
            !runtime::READS_ONLY.contains(name),
            "`{name}` is on both READS_ONLY and RETAINS_ONLY_ITS_RESULT"
        );
    }
}

#[test]
fn table_entry_readers_only_retain_their_result() {
    for name in ["nts_map_key_at", "nts_map_value_at"] {
        assert!(runtime::RETAINS_ONLY_ITS_RESULT.contains(&name));
        assert!(runtime::stores_nothing(name));
        assert!(
            !runtime::reads_only(name),
            "retaining is an observable effect"
        );
    }
}

/// A leaf string's maker allocates and returns; it releases nothing, so no
/// path through it reaches `nts_maybe_collect`, and it runs no program code.
/// Not pure: each call makes a new string.
#[test]
fn a_leaf_string_maker_keeps_every_borrow_without_becoming_pure() {
    for name in runtime::MAKES_A_LEAF_STRING {
        assert!(runtime::stores_nothing(name), "{name} keeps every borrow");
        assert!(!runtime::reads_only(name), "{name} makes a new string");
        assert!(
            runtime::declared_names().any(|declared| declared == *name)
                || runtime::helper_names().any(|declared| declared == *name),
            "{name} is a runtime helper"
        );
        assert!(
            runtime_files::TOPICS
                .iter()
                .any(|&(_, source)| source.contains(&format!("NtsString *{name}("))),
            "{name} is defined in the C runtime"
        );
    }
}

#[test]
fn clearing_a_failed_output_writes_but_does_not_keep_the_slot() {
    assert_eq!(runtime::keeps("nts_hresult_clear"), Some(&[][..]));
    assert!(!runtime::reads_only("nts_hresult_clear"));
    assert!(!runtime::stores_nothing("nts_hresult_clear"));
}

#[test]
fn a_diagnostic_stop_stores_nothing_without_becoming_pure() {
    let header = include_str!("../../../runtime/c/nts_runtime.h");
    let declaration = header
        .lines()
        .find(|line| line.contains("void nts_refused("))
        .expect("the runtime must still declare the stop");
    assert!(declaration.starts_with("_Noreturn "));
    assert!(!declaration.contains("NTS_READS_ONLY"));
    assert!(!runtime::reads_only("nts_refused"));
    assert!(!runtime::RETAINS_ONLY_ITS_RESULT.contains(&"nts_refused"));
    assert!(runtime::stores_nothing("nts_refused"));
    // Uncaught exceptions can longjmp to a landing after changing program
    // state: neither an unreachable terminator nor _Noreturn implies this fact.
    assert!(!runtime::stores_nothing("nts_uncaught"));
}

#[test]
fn the_stack_check_and_its_stop_keep_a_borrow_without_becoming_pure() {
    let header = include_str!("../../../runtime/c/nts_runtime.h");
    for name in runtime::READS_THE_STACK {
        let declaration = header
            .lines()
            .find(|line| line.contains(&format!(" {name}(")))
            .expect("the runtime must still declare the stack helpers");
        assert!(!declaration.contains("NTS_READS_ONLY"), "{declaration}");
        assert!(
            !runtime::reads_only(name),
            "{name} answers by where it runs"
        );
        assert!(runtime::stores_nothing(name), "{name} keeps every borrow");
    }
}

/// Read a marked declaration through its parameter-list opener, including a
/// return type and function name split across lines by clang-format.
fn read_only_helpers(text: &str) -> Vec<String> {
    let mut lines = text.lines();
    let mut marked = Vec::new();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim_start().strip_prefix("NTS_READS_ONLY ") else {
            continue;
        };
        let mut declaration = rest.to_owned();
        while !declaration.contains('(') {
            let Some(next) = lines.next() else { break };
            declaration.push(' ');
            declaration.push_str(next.trim());
        }
        let Some(open) = declaration.find('(') else {
            continue;
        };
        let name = declaration[..open]
            .rsplit(|c: char| !(c.is_alphanumeric() || c == '_'))
            .next()
            .unwrap_or("");
        if name.starts_with("nts_") {
            marked.push(name.to_owned());
        }
    }
    marked.sort_unstable();
    marked
}

#[test]
fn read_only_declaration_wrapping_cannot_hide_a_helper() {
    assert_eq!(
        read_only_helpers("NTS_READS_ONLY double nts_probe(const void *p);"),
        read_only_helpers("NTS_READS_ONLY double\nnts_probe(const void *p);")
    );
    assert_eq!(
        read_only_helpers("NTS_READS_ONLY double\nnts_probe(const void *p);"),
        ["nts_probe"]
    );
}

/// `runtime::READS_ONLY` names exactly the helpers the header marks.
///
/// Two lists again, and the failure this prevents is the quiet one: a helper
/// that loses `NTS_READS_ONLY` in the header while staying on this list makes
/// `own::quiet` answer that a call which *can* store is one a borrow survives —
/// and the result is a use after free that no answer would differ over, because
/// the object is usually still there.
///
/// The other direction is only a missed elision, which is why the message says
/// which way it went.
///
/// Every header that declares helpers is read: `nts_unicode.h` marks
/// `nts_str_normalization_form`.
#[test]
fn the_read_only_helpers_are_the_ones_the_header_marks() {
    let runtime = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/c");
    let mut text = String::new();
    for header in ["nts_runtime.h", "nts_unicode.h", "nts_table_prototype.h"] {
        let Ok(declared) = std::fs::read_to_string(runtime.join(header)) else {
            return;
        };
        text.push_str(&declared);
        text.push('\n');
    }
    let marked = read_only_helpers(&text);

    let mut ours: Vec<&str> = runtime::READS_ONLY.to_vec();
    ours.sort_unstable();

    for name in &ours {
        assert!(
            marked.iter().any(|marked| marked == name),
            "`{name}` is on `runtime::READS_ONLY` and the header does not mark it \
             `NTS_READS_ONLY` -- a borrow is being kept across a call that may store"
        );
    }
    for name in &marked {
        assert!(
            ours.contains(&name.as_str()),
            "the header marks `{name}` `NTS_READS_ONLY` and `runtime::READS_ONLY` \
             does not list it -- a missed elision rather than a hazard, but the two \
             lists are meant to be one fact"
        );
    }
}

/// The payload readers an `await` resumes through stop by name on a promise in
/// the wrong state, so none is `NTS_READS_ONLY` -- a `pure` call may be
/// deleted -- and each stores nothing, so a borrow of the awaited promise
/// survives it.
#[test]
fn a_settlement_reader_stores_nothing_without_becoming_pure() {
    let header = include_str!("../../../runtime/c/nts_runtime.h");
    for name in runtime::READS_A_SETTLEMENT {
        let declaration = header
            .lines()
            .map(str::trim_start)
            .find(|line| line.contains(&format!("{name}(const NtsPromise *promise)")))
            .unwrap_or_else(|| panic!("the runtime must still declare `{name}`"));
        assert!(
            !declaration.starts_with("NTS_READS_ONLY"),
            "`{name}` may stop"
        );
        assert!(!runtime::reads_only(name), "`{name}` may stop");
        assert!(runtime::stores_nothing(name));
    }
    assert!(runtime::reads_only("nts_promise_is_rejected"));
}

/// The helpers a header declares to answer an `NtsValue`, through a return
/// type and name split across lines by clang-format.
fn erased_answering_helpers(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("NtsValue") {
        let preceded = rest[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        rest = &rest[at + "NtsValue".len()..];
        if preceded || !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let after = rest.trim_start();
        let name: String = after
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if name.starts_with("nts_") && after[name.len()..].trim_start().starts_with('(') {
            found.push(name);
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

#[test]
fn erased_answer_declarations_are_read_through_wrapping() {
    assert_eq!(
        erased_answering_helpers(
            "NtsValue nts_a(void);\nstatic inline NtsValue\nnts_b(double v) {\n  NtsValue v = nts_c(1);\n}\nMyNtsValue nts_d(void);"
        ),
        ["nts_a", "nts_b"]
    );
}

/// Every helper the header declares to answer an erased value says whether it
/// may make an erased array (`runtime::erased_arrays`), and the table names no
/// other. `String(value)` of an erased value drops its test of the runtime's
/// refusal only in a program that cannot make an erased array, and a helper
/// that answers one without saying so would make that answer wrong silently:
/// the array's text would wrap past the string limit.
#[test]
fn every_erased_answering_helper_says_whether_it_makes_an_array() {
    let declared = erased_answering_helpers(include_str!("../../../runtime/c/nts_runtime.h"));
    assert!(
        declared.len() > 10,
        "the header read found {} NtsValue-returning helpers; the reader is broken",
        declared.len()
    );
    for name in &declared {
        assert!(
            runtime::erased_arrays(name).is_some(),
            "`{name}` answers an NtsValue and `runtime::erased_arrays` does not say \
             whether it may make an erased array: add it to ERASED_ANSWERS"
        );
    }
    let answered: Vec<&str> = runtime::erased_answer_names().collect();
    let mut sorted = answered.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        answered, sorted,
        "ERASED_ANSWERS must be sorted with no repeats"
    );
    for name in answered {
        assert!(
            declared.iter().any(|it| it == name),
            "`{name}` is in ERASED_ANSWERS and the header declares no NtsValue-returning `{name}`"
        );
    }
}
