//! Raw allocator calls in the native runtime belong to a reviewed owner.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::c_source::{Owner, walk};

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
// second raw operation cannot borrow an existing function's allowance. Every
// row must match a raw call, so none outlives the code it reviewed.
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

fn raw_calls(source: &str, mut record: impl FnMut(&str, &str, usize)) {
    walk(source, |tokens, index, owner| {
        let token = tokens[index];
        let before = index.checked_sub(1).map(|at| tokens[at]);
        let after = tokens.get(index + 1).map(|token| token.text);
        let direct = after == Some("(");
        let parenthesized = before.is_some_and(|before| before.text == "(")
            && after == Some(")")
            && tokens.get(index + 2).is_some_and(|token| token.text == "(");
        let alias = matches!(owner, Owner::Macro(_) | Owner::Directive)
            && tokens
                .get(index + 1)
                .is_none_or(|next| next.line != token.line);
        if RAW.contains(&token.text)
            && (direct || parenthesized || alias)
            && !before.is_some_and(|before| matches!(before.text, "." | "->"))
        {
            record(owner.name(), token.text, token.line);
        }
    });
}

/// Which reviewed rows some raw call used. A row nothing uses is an allowance
/// that outlived the code it reviewed, which a later function of the same name
/// could take unreviewed: a ceiling alone never fails it.
#[derive(Default)]
struct Used {
    core: BTreeSet<usize>,
    files: BTreeSet<usize>,
}

fn check_directory(root: &Path, directory: &Path, used: &mut Used, violations: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            check_directory(root, &path, used, violations);
        } else if path
            .extension()
            .is_some_and(|kind| matches!(kind.to_str(), Some("c" | "h" | "inc" | "cc" | "cpp")))
        {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let file = std::fs::read_to_string(&path).unwrap();
            let mut counts = BTreeMap::new();
            raw_calls(&file, |function, operation, line| {
                let file_limit = FILES
                    .iter()
                    .position(|&(path, _, _)| path == name)
                    .map(|row| {
                        used.files.insert(row);
                        let (_, limit, reason) = FILES[row];
                        (("", ""), limit, reason)
                    });
                let limit = file_limit.or_else(|| {
                    CORE.iter()
                        .position(|&(path, owner, raw, _, _)| {
                            (path, owner, raw) == (name, function, operation)
                        })
                        .map(|row| {
                            used.core.insert(row);
                            let (_, _, _, limit, reason) = CORE[row];
                            ((function, operation), limit, reason)
                        })
                });
                let (key, ceiling, reason) =
                    limit.unwrap_or(((function, operation), 0, "no reviewed owner"));
                let count = counts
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

/// Every reviewed row no raw call used, named.
fn unused_rows(used: &Used) -> Vec<String> {
    let core = CORE
        .iter()
        .enumerate()
        .filter(|(row, _)| !used.core.contains(row))
        .map(|(_, (path, owner, raw, _, reason))| {
            format!("{path}: {owner}: {raw} (reviewed row \"{reason}\" matches no raw call)")
        });
    let files = FILES
        .iter()
        .enumerate()
        .filter(|(row, _)| !used.files.contains(row))
        .map(|(_, (path, _, reason))| {
            format!("{path} (reviewed file row \"{reason}\" matches no raw call)")
        });
    core.chain(files).collect()
}

#[test]
fn raw_allocations_have_reviewed_owners() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../runtime/c");
    let mut used = Used::default();
    let mut violations = Vec::new();
    check_directory(&root, &root, &mut used, &mut violations);
    violations.sort();
    violations.extend(unused_rows(&used));
    assert!(
        violations.is_empty(),
        "raw allocations outside the census owners or above their reviewed count, \
         or reviewed rows no raw call uses:\n{}",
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
