//! Two contracts on the C runtime's helpers, checked over clang's call graph:
//! a no-raise helper must not reach the C pending-raise producer, and a
//! reads-only one (`NTS_READS_ONLY`, `runtime::READS_ONLY`) must write no
//! runtime object.

use nts_core::hir::runtime::{self, Raising};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::process::Stdio;

#[path = "runtime_effects/graph.rs"]
mod graph;
use graph::Graph;

/// These are protocol callbacks, not a claim about arbitrary function pointers.
/// Memory/host hooks have the non-raising contract in `nts_runtime.h`; task,
/// printer and synchronous pump hooks may enter language code.
fn callback_raises(owner: &str, target: &str) -> Option<bool> {
    match (owner, target) {
        ("nts_print_value", "to_string")
        | ("nts_to_primitive", "entry" | "printer")
        | ("nts_process_ticks_and_rejections" | "nts_task_run", "run")
        | ("nts_callback_call", "methods")
        | ("nts_node_timer_drain", "drain")
        | ("nts_promise_join", "pump_one") => Some(true),
        ("nts_free_storage", "free")
        | ("nts_each_erased_slot", "each")
        | (
            "nts_visit_managed"
            | "nts_promise_trace_fields"
            | "nts_reaction_trace_fields"
            | "nts_all_trace_fields"
            | "nts_all_reaction_trace_fields",
            "visit",
        )
        | ("nts_each_holder", "node" | "visit")
        | ("nts_each_reference", "each_held" | "trace_fields" | "visit")
        | ("nts_each_traced" | "nts_region_detach", "trace_fields")
        | ("nts_release_contents", "release_fields")
        | ("nts_give_up_foreign", "release_foreign")
        | ("nts_collect_pass", "sever")
        | ("nts_collect_at_checkpoint", "fallen")
        | ("nts_callback_leave", "returns_to_loop")
        | (
            "nts_array_at_counted"
            | "nts_value_retain"
            | "nts_array_fill_counted"
            | "nts_array_slice_counted"
            | "nts_array_extend_counted"
            | "nts_array_concat_counted"
            | "nts_array_from_handles",
            "retain",
        )
        | (
            "nts_call_foreign_release" | "nts_array_fill_counted" | "nts_array_set_length_counted",
            "release",
        )
        | ("nts_hash_key", "nts_objc_key_hash")
        | ("nts_key_eq", "nts_objc_key_equal")
        | ("nts_enqueue_microtask", "enqueue_microtask")
        | ("nts_pending_begin" | "nts_pending_end", "pending")
        | ("nts_host_loop", "loop")
        | ("nts_is_owner_thread", "is_owner_thread")
        | ("nts_post_task", "post_task")
        | ("nts_post_delayed", "post_delayed")
        | ("nts_cancel_delayed", "cancel_delayed")
        | ("nts_node_timer_now", "timer_now")
        | ("nts_node_timer_refer", "timer_refer")
        | ("nts_post_from_any_thread", "post_from_any_thread")
        // The bigint view descriptor installs nts_bigint_view_element.
        | ("nts_array_element_non_array", "element")
        | ("nts_regexp_test", "search") => Some(false),
        _ => None,
    }
}

#[test]
fn no_raise_contracts_cannot_reach_the_c_raise_producer() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let output = std::process::Command::new("clang")
        .args([
            "-std=c11",
            "-DNTS_PROVIDER_RC",
            "-Xclang",
            "-ast-dump",
            "-fsyntax-only",
        ])
        .arg(root.join("runtime/c/nts_runtime.c"))
        .arg(root.join("runtime/c/nts_table_prototype.c"))
        .output()
        .expect("clang is required to check C raising contracts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let graph = Graph::of(&String::from_utf8_lossy(&output.stdout));
    assert!(
        graph.edges.len() > 300,
        "the implementation call graph must be present"
    );
    assert!(
        graph.indirect.len() > 20,
        "indirect calls must be inspected"
    );
    let key_description = "nts_access_key_description";
    assert!(graph.defined.contains(key_description));
    let reaching_conversion_hook = graph.reaching(
        graph
            .indirect
            .iter()
            .filter(|(owner, target)| {
                matches!(
                    (owner.as_str(), target.as_str()),
                    ("nts_print_value", "to_string") | ("nts_to_primitive", "entry" | "printer")
                )
            })
            .map(|(owner, _)| owner.as_str()),
    );
    assert!(
        reaching_conversion_hook.contains("nts_value_to_string")
            && reaching_conversion_hook.contains("nts_to_primitive"),
        "generic conversions must still reach their descriptor callbacks"
    );
    assert!(
        !reaching_conversion_hook.contains(key_description),
        "{key_description} reaches a descriptor conversion callback"
    );

    let mut roots = vec!["nts_raise"];
    let mut unknown = Vec::new();
    for (owner, target) in &graph.indirect {
        match callback_raises(owner, target) {
            Some(true) => roots.push(owner),
            Some(false) => {}
            None => unknown.push((owner, target)),
        }
    }
    assert!(
        unknown.is_empty(),
        "indirect calls without effect contracts: {unknown:?}"
    );
    let raising = graph.reaching(roots);
    assert!(
        !raising.contains(key_description)
            && !graph.reaching(["nts_uncaught"]).contains(key_description),
        "{key_description} reaches a language-raising operation"
    );
    for name in runtime::helper_names() {
        if runtime::raising(name) == Some(Raising::NoRaise) {
            assert!(
                !raising.contains(name),
                "no-raise {name} reaches a language-raising operation"
            );
        }
    }
}

#[test]
fn transitive_raise_and_cycles_do_not_evade_the_check() {
    let graph = Graph {
        edges: BTreeMap::from([
            (
                "declared_no_raise".into(),
                BTreeSet::from(["middle".into()]),
            ),
            (
                "middle".into(),
                BTreeSet::from(["declared_no_raise".into(), "nts_raise".into()]),
            ),
        ]),
        ..Graph::default()
    };
    assert!(graph.reaching(["nts_raise"]).contains("declared_no_raise"));
    assert!(!graph.reaching(["absent"]).contains("declared_no_raise"));
}

#[test]
fn clang_sees_a_transitive_raise_but_not_diagnostic_text() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let scratch = crate::scratch::StdScratchDir::in_std_target("clang-runtime-effects");
    for (body, expected) in [
        ("hidden_raise();", true),
        ("(void)\" Function 0x 'nts_raise' \";", false),
    ] {
        let source = format!(
            "#include \"nts_runtime.h\"\n\
             static void hidden_raise(void) {{ nts_raise(nts_value_of_number(7)); }}\n\
             double nts_math_imul(double a, double b) {{ {body} return a + b; }}\n"
        );
        let mut child = std::process::Command::new("clang")
            .current_dir(scratch.as_path())
            .args(["-std=c11", "-Xclang", "-ast-dump", "-fsyntax-only", "-I"])
            .arg(root.join("runtime/c"))
            .args(["-x", "c", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("clang is required for the C effect control");
        child
            .stdin
            .take()
            .expect("piped source")
            .write_all(source.as_bytes())
            .expect("write source control");
        let output = child.wait_with_output().expect("C effect control result");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let graph = Graph::of(&String::from_utf8_lossy(&output.stdout));
        assert_eq!(
            graph.reaching(["nts_raise"]).contains("nts_math_imul"),
            expected
        );
    }
}

/// The runtime sources that need nothing else to compile. Every reads-only
/// helper is defined in one of them or in the header they include, except the
/// helpers in [`OUTSIDE_THE_GRAPH`].
const READS_ONLY_SOURCES: [&str; 5] = [
    "nts_runtime.c",
    "nts_json.c",
    "nts_table_prototype.c",
    "nts_unicode.c",
    "nts_normalize.c",
];

/// Reads-only helpers whose definitions this check cannot parse.
/// `nts_gobject_is_boxed` is in `nts_gobject.c`, which needs `GLib`'s headers.
/// It tests a `GType` against a value's handle and reads no runtime object's
/// header. A new reads-only helper outside the parsed sources fails below, so
/// it is either moved, or named here with its reason.
const OUTSIDE_THE_GRAPH: [&str; 1] = ["nts_gobject_is_boxed"];

/// The readers that memoize into a string's header: the content facts and
/// proved prefix, the hash (`nts_hash_string_first` computes it and calls
/// `nts_hash_string_remember` to store it), and the terminator. The check must
/// find each of them by both of its signals, or it is no longer looking.
const STRING_HEADER_MEMOS: [&str; 3] = [
    "nts_str_scan_facts",
    "nts_hash_string_remember",
    "nts_str_terminate",
];

/// Clang's AST dump of `source`, a runtime file or `-` for `input`.
fn ast_dump(generated: &Path, source: &str, definitions: &[&str], input: Option<&str>) -> String {
    let runtime = crate::repo_input::directory("runtime/c");
    let mut command = std::process::Command::new("clang");
    command
        .current_dir(generated)
        .args(["-std=c11", "-Xclang", "-ast-dump", "-fsyntax-only"])
        .args(definitions)
        .arg("-I")
        .arg(generated)
        .arg("-I")
        .arg(runtime.as_path());
    if input.is_some() {
        command.args(["-x", "c", "-"]);
    } else {
        command.arg(runtime.join(source));
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("clang is required to check C memory contracts");
    let mut stdin = child.stdin.take().expect("piped source");
    if let Some(input) = input {
        stdin
            .write_all(input.as_bytes())
            .expect("write the source control");
    }
    drop(stdin);
    let output = child.wait_with_output().expect("clang's AST dump");
    assert!(
        output.status.success(),
        "{source}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("clang prints UTF-8")
}

/// The generated tables `nts_unicode.c` and `nts_normalize.c` include.
fn generated_tables(name: &str) -> crate::scratch::StdScratchDir {
    let out = crate::scratch::StdScratchDir::in_std_target(name);
    for file in nts_codegen_c::support_files(nts_codegen_c::UnicodeNeeds::ALL) {
        if file.name.ends_with("_tables.h") {
            file.write(&out).expect("write a generated table");
        }
    }
    out
}

/// The graph of every reads-only source, under both memory providers: a
/// helper's promise must hold in the build the program chooses.
fn reads_only_graph(generated: &Path) -> Graph {
    let mut graph = Graph::default();
    for source in READS_ONLY_SOURCES {
        for provider in [&[][..], &["-DNTS_PROVIDER_RC"][..]] {
            graph.add(&ast_dump(generated, source, provider, None));
        }
    }
    graph
}

/// `pure` licenses the optimizer to answer a second call from the first and
/// to move a call across loads of what it reads. A reader that memoizes into
/// an object's header changes no value it returns, and is still not pure:
/// `nts_json_first_escape` was marked so while its scan wrote the string's
/// flags and proved prefix, and a facts read after the call could then be
/// folded with one before it. Such a helper takes a `runtime::MemoryEffect`
/// (`StringFacts`) instead. `READS_ONLY` is the one source: the header must
/// agree with it, and the LLVM tables are generated from the header.
#[test]
fn reads_only_helpers_write_no_runtime_object() {
    let generated = generated_tables("clang-reads-only");
    let graph = reads_only_graph(generated.as_path());
    for memo in STRING_HEADER_MEMOS {
        assert!(
            graph
                .stores
                .get(memo)
                .is_some_and(|writes| writes.anywhere.is_some()),
            "the store signal no longer finds {memo}"
        );
        assert!(
            graph.const_casts.contains_key(memo),
            "the const-cast signal no longer finds {memo}"
        );
    }
    let unplaced: Vec<_> = runtime::READS_ONLY
        .iter()
        .filter(|name| graph.defined.contains(**name) == OUTSIDE_THE_GRAPH.contains(name))
        .collect();
    assert!(
        unplaced.is_empty(),
        "reads-only helpers the graph does not define, or that OUTSIDE_THE_GRAPH \
         names though it does: {unplaced:?}"
    );
    let writes = graph.writes();
    assert_eq!(
        writes
            .get("nts_hash_string_first")
            .and_then(|effect| effect.anywhere.as_deref()),
        Some("calls nts_hash_string_remember")
    );
    let writing: Vec<_> = runtime::READS_ONLY
        .iter()
        .filter(|name| writes.get(**name).is_some_and(graph::Writes::any))
        .map(|name| Graph::explain(&writes, name))
        .collect();
    assert!(
        writing.is_empty(),
        "reads-only helpers that write a runtime object:\n{}",
        writing.join("\n")
    );
    let indirect = graph.reaching(graph.indirect.iter().map(|(owner, _)| owner.as_str()));
    let calling: Vec<_> = runtime::READS_ONLY
        .iter()
        .filter(|name| indirect.contains(**name))
        .collect();
    assert!(
        calling.is_empty(),
        "reads-only helpers that reach a call through a pointer, whose writes \
         this check cannot see: {calling:?}"
    );
}

/// Each way of writing is seen, through the runtime's own helpers, and a read
/// or a write to the caller's own frame is not taken for one.
#[test]
fn clang_sees_each_way_a_reader_writes() {
    let generated = generated_tables("clang-reads-only-controls");
    let runtime = ast_dump(
        generated.as_path(),
        "nts_runtime.c",
        &["-DNTS_PROVIDER_RC"],
        None,
    );
    for (body, expected) in [
        (
            "static bool prove(const NtsString *s) { return nts_str_proved(s, NTS_STRING_ASCII) != 0; }\n\
             bool probe(const NtsString *s) { return prove(s); }",
            true,
        ),
        (
            "bool probe(const NtsString *s) { ((NtsString *)s)->flags |= NTS_STRING_ASCII; return true; }",
            true,
        ),
        (
            "bool probe(NtsString *s) { s->flags |= NTS_STRING_ASCII; return true; }",
            true,
        ),
        (
            "static void fill(NtsUnits *out) { out->length = 1; }\n\
             bool probe(NtsUnits *units) { fill(units); return true; }",
            true,
        ),
        (
            "bool probe(const NtsString *s) { return (s->flags & NTS_STRING_ASCII) != 0; }",
            false,
        ),
        (
            "static void fill(NtsUnits *out) { out->length = 1; }\n\
             bool probe(const NtsString *s) { NtsUnits units; fill(&units); return units.length != (uint32_t)(s != 0); }",
            false,
        ),
    ] {
        let source = format!("#include \"nts_runtime.h\"\n{body}\n");
        let mut graph = Graph::of(&runtime);
        graph.add(&ast_dump(
            generated.as_path(),
            "control",
            &[],
            Some(&source),
        ));
        let writes = graph.writes();
        assert_eq!(
            writes.get("probe").is_some_and(graph::Writes::any),
            expected,
            "{body}: {}",
            Graph::explain(&writes, "probe")
        );
    }
}
