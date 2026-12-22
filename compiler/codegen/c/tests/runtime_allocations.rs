//! Raw allocator calls in the native runtime belong to a reviewed owner.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::Path;

const RAW: &[&str] = &[
    "malloc",
    "calloc",
    "realloc",
    "free",
    "aligned_alloc",
    "strdup",
    "_aligned_malloc",
    "_aligned_free",
];

// Each count is a ceiling. Function keys include the allocator name so a
// second raw operation cannot borrow an existing function's allowance.
const CORE: &[(&str, &str, &str, usize, &str)] = &[
    (
        "nts_runtime_part_allocation.h",
        "census_start",
        "calloc",
        1,
        "census counter table",
    ),
    (
        "nts_runtime_part_allocation.h",
        "census_take",
        "calloc",
        1,
        "census allocation metadata",
    ),
    (
        "nts_runtime_part_allocation.h",
        "census_give",
        "free",
        1,
        "releases census allocation metadata",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_region_reset",
        "free",
        1,
        "releases census region-allocation metadata",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_region_block_take",
        "malloc",
        1,
        "accounts for new region capacity",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_region_block_give",
        "free",
        1,
        "accounts for released region capacity",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_alloc",
        "malloc",
        2,
        "one managed-heap allocation with accounting, one bump allocation in the non-RC provider that cannot enable census",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_free_block",
        "free",
        1,
        "accounts for released managed heap blocks",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_elements_alloc_heap",
        "aligned_alloc",
        1,
        "nts_elements_alloc accounts for the Linux/macOS backing block",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_elements_free_heap",
        "free",
        1,
        "nts_elements_free accounts for the Linux/macOS backing release",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_elements_alloc_heap",
        "_aligned_malloc",
        1,
        "nts_elements_alloc accounts for the Windows backing block",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_elements_free_heap",
        "_aligned_free",
        1,
        "nts_elements_free accounts for the Windows backing release",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_heap_alloc",
        "malloc",
        1,
        "records standalone heap allocations",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_heap_free",
        "free",
        1,
        "accounts for standalone heap releases",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_heap_zeroed",
        "calloc",
        1,
        "records zeroed standalone heap allocations",
    ),
    (
        "nts_runtime_part_allocation.h",
        "nts_heap_resize",
        "realloc",
        1,
        "accounts for standalone heap growth and relocation",
    ),
    (
        "nts_runtime.c",
        "nts_resize_private_string",
        "realloc",
        1,
        "accounts for managed string growth and relocation",
    ),
    (
        "nts_runtime_storage.h",
        "nts_storage_alloc",
        "malloc",
        1,
        "ordinary-only heap interface; census calls the accounting owner",
    ),
    (
        "nts_runtime_storage.h",
        "nts_storage_resize",
        "realloc",
        1,
        "ordinary-only heap interface; census calls the accounting owner",
    ),
    (
        "nts_runtime_storage.h",
        "nts_storage_free",
        "free",
        1,
        "ordinary-only heap interface; census calls the accounting owner",
    ),
    (
        "tests/contracts.c",
        "c_conversions_bound_the_slice",
        "free",
        1,
        "foreign callers free an owned C string with libc",
    ),
    (
        "tests/contracts.c",
        "one_byte_comparison_reads_words",
        "malloc",
        2,
        "test-only exact-size texts whose bounds ASan checks",
    ),
    (
        "tests/contracts.c",
        "one_byte_comparison_reads_words",
        "free",
        2,
        "test-only exact-size text release",
    ),
    (
        "tests/contracts.c",
        "small_ranges_copy_into_the_slice_class",
        "malloc",
        1,
        "test-only exact-size text whose bounds ASan checks",
    ),
    (
        "tests/contracts.c",
        "small_ranges_copy_into_the_slice_class",
        "free",
        1,
        "test-only exact-size text release",
    ),
    (
        "tests/json_scan.c",
        "utf8",
        "malloc",
        1,
        "test-only copy used to compare Node's message",
    ),
    (
        "tests/json_scan.c",
        "the_table_is_nodes",
        "free",
        1,
        "test-only message copy release",
    ),
    (
        "tests/json_scan.c",
        "same",
        "free",
        1,
        "test-only value copy release",
    ),
    (
        "tests/json_scan.c",
        "nesting_is_bounded_by_memory",
        "malloc",
        1,
        "test-only construction of the deep input",
    ),
    (
        "tests/json_scan.c",
        "nesting_is_bounded_by_memory",
        "free",
        1,
        "test-only deep input release",
    ),
];

const FILES: &[(&str, usize, &str)] = &[
    (
        "nts_cf_host.c",
        12,
        "platform host accounting belongs to #1301",
    ),
    (
        "nts_glib_host.c",
        1,
        "platform host accounting belongs to #1301",
    ),
    (
        "nts_uv_host.c",
        8,
        "platform host accounting belongs to #1301",
    ),
    (
        "nts_winrt.c",
        25,
        "platform host accounting belongs to #1301",
    ),
];

#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    line: usize,
}

fn tokens(source: &str) -> Vec<Token<'_>> {
    let mut result = Vec::new();
    let mut line = 1;
    let mut offset = 0;
    let bytes = source.as_bytes();
    while let Some(&byte) = bytes.get(offset) {
        let rest = &bytes[offset..];
        let begin = offset;
        if byte.is_ascii_whitespace() {
            line += usize::from(byte == b'\n');
            offset += 1;
        } else if rest.starts_with(b"//") {
            offset += rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        } else if rest.starts_with(b"/*") {
            let length = rest[2..]
                .windows(2)
                .position(|pair| pair == b"*/")
                .map_or(rest.len(), |at| at + 4);
            line += source[begin..begin + length].matches('\n').count();
            offset += length;
        } else if matches!(byte, b'\'' | b'"') {
            offset += 1;
            while let Some(&part) = bytes.get(offset) {
                offset += 1;
                if part == byte {
                    break;
                }
                if part == b'\\' && offset < bytes.len() {
                    line += usize::from(bytes[offset] == b'\n');
                    offset += 1;
                }
            }
        } else {
            offset += if byte.is_ascii_alphanumeric() || byte == b'_' {
                rest.iter()
                    .take_while(|&&b| b.is_ascii_alphanumeric() || b == b'_')
                    .count()
            } else if rest.starts_with(b"->") {
                2
            } else {
                source[offset..].chars().next().unwrap().len_utf8()
            };
            result.push(Token {
                text: &source[begin..offset],
                line,
            });
        }
    }
    result
}

fn function_before<'a>(tokens: &[Token<'a>]) -> Option<&'a str> {
    if tokens.last()?.text != ")" {
        return None;
    }
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().rev() {
        if token.text == ")" {
            depth += 1;
        } else if token.text == "(" {
            depth -= 1;
            if depth == 0 {
                return Some(tokens.get(index.checked_sub(1)?)?.text);
            }
        }
    }
    None
}

fn raw_calls(source: &str, mut record: impl FnMut(&str, &str, usize)) {
    // C splices physical lines before recognizing comments or identifiers.
    let source = source.replace("\\\r\n", "").replace("\\\n", "");
    let tokens = tokens(&source);
    let mut depth = 0usize;
    let mut function = "<file scope>";
    let mut directive = None;
    for (index, token) in tokens.iter().enumerate() {
        let before = index.checked_sub(1).map(|at| tokens[at]);
        let after = tokens.get(index + 1).map(|token| token.text);
        let first = before.is_none_or(|before| before.line != token.line);
        if first {
            directive = (token.text == "#").then_some(
                tokens
                    .get(index + 1..index + 3)
                    .filter(|parts| parts[0].text == "define")
                    .map_or("<directive>", |parts| parts[1].text),
            );
        }
        if directive.is_none() {
            if token.text == "{" {
                if depth == 0 {
                    function = function_before(&tokens[..index]).unwrap_or("<file scope>");
                }
                depth += 1;
            } else if token.text == "}" {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    function = "<file scope>";
                }
            }
        }
        let direct = after == Some("(");
        let parenthesized = before.is_some_and(|before| before.text == "(")
            && after == Some(")")
            && tokens.get(index + 2).is_some_and(|token| token.text == "(");
        let alias = directive.is_some()
            && tokens
                .get(index + 1)
                .is_none_or(|next| next.line != token.line);
        if RAW.contains(&token.text)
            && (direct || parenthesized || alias)
            && !before.is_some_and(|before| matches!(before.text, "." | "->"))
        {
            record(directive.unwrap_or(function), token.text, token.line);
        }
    }
}

fn check_directory(root: &Path, directory: &Path, violations: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            check_directory(root, &path, violations);
        } else if path
            .extension()
            .is_some_and(|kind| matches!(kind.to_str(), Some("c" | "h" | "inc" | "cc" | "cpp")))
        {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let file = std::fs::read_to_string(&path).unwrap();
            let mut used = BTreeMap::new();
            raw_calls(&file, |function, operation, line| {
                let file_limit = FILES
                    .iter()
                    .find(|&&(path, _, _)| path == name)
                    .map(|&(_, limit, reason)| (("", ""), limit, reason));
                let limit = file_limit.or_else(|| {
                    CORE.iter()
                        .find(|&&(path, owner, raw, _, _)| {
                            (path, owner, raw) == (name, function, operation)
                        })
                        .map(|&(_, _, _, limit, reason)| ((function, operation), limit, reason))
                });
                let (key, ceiling, reason) =
                    limit.unwrap_or(((function, operation), 0, "no reviewed owner"));
                let count = used
                    .entry((key.0.to_owned(), key.1.to_owned()))
                    .or_insert(0);
                *count += 1;
                if *count > ceiling {
                    violations.push(format!("{name}:{line}: {function}: {operation} ({reason})"));
                }
            });
        }
    }
}

#[test]
fn raw_allocations_have_reviewed_owners() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../runtime/c");
    let mut violations = Vec::new();
    check_directory(&root, &root, &mut violations);
    violations.sort();
    assert!(
        violations.is_empty(),
        "raw allocations outside the census owners or above their reviewed count:\n{}",
        violations.join("\n")
    );
}

#[test]
fn the_audit_resolves_macro_and_function_owners_without_counting_member_calls() {
    let source = r#"
#define local_alloc(n) malloc \
    (n)
void function(void *p) {
  box->free(p);
  puts("malloc(1)");
  /* free(p) */
  if (p) { (free)(p); }
}
"#;
    let mut seen = Vec::new();
    raw_calls(source, |owner, operation, _| {
        seen.push((owner.to_owned(), operation.to_owned()));
    });
    assert_eq!(
        seen,
        [
            ("local_alloc".to_owned(), "malloc".to_owned()),
            ("function".to_owned(), "free".to_owned()),
        ]
    );
}
