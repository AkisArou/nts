//! Every runtime name this lane can render resolves to a method the jar has.
//!
//! `hir::runtime::declared_names` is the single answer about what a
//! `Callee::External` can be. This lane answers a *subset* of them -- the rest
//! are refused by name, which is the contract -- and the question this file
//! exists to ask is whether the ones it claims to answer are real.
//!
//! **The gap it closes was found the expensive way.** The mapping had no entry
//! for `nts_array_set_length` while `runtime/jvm` had the Java method, so the
//! lane refused a call it could have rendered. Nothing failed until another
//! session's lowering started emitting it, and then the failure was in *their*
//! gate step. A typo in a descriptor is worse again: it resolves here and dies
//! as `NoSuchMethodError` when the class is finally run.
//!
//! Two directions, and they catch different things. A name that maps to a
//! method the jar does not have is a typo. A name the jar *does* have a method
//! for but the mapping cannot reach is the `set_length` shape -- capability
//! that exists and is unreachable, which no other test in this crate looks for.

use std::collections::BTreeSet;

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("root")
}

fn tool(name: &str) -> Option<std::path::PathBuf> {
    let home = std::env::var("JAVA_HOME").ok()?;
    let at = std::path::Path::new(&home).join("bin").join(name);
    at.exists().then_some(at)
}

/// Every `owner.method:descriptor` the runtime jar publishes, read back with
/// `javap` rather than from a list in this file -- a list would be a second
/// copy of the jar's contents and would go stale in the quiet direction.
fn published() -> Option<BTreeSet<String>> {
    let javap = tool("javap")?;
    let jar = root().join("runtime/jvm/nts-runtime.jar");
    // **Enumerated from the jar, not listed here.** The first version of this
    // file hardcoded six class names, and the test's own doc comment two
    // paragraphs up says why that is wrong -- a list is a second copy of the
    // jar's contents. It reported sixteen missing methods on its first run,
    // every one of them in a class the list did not mention. The instrument
    // found itself before it found anything else.
    let listing = nts_codegen_jvm::toolchain::command(tool("jar")?)
        .args(["--list", "--file"])
        .arg(&jar)
        .output()
        .ok()?;
    let names = String::from_utf8_lossy(&listing.stdout).into_owned();
    let classes: Vec<String> = names
        .lines()
        .filter_map(|line| line.strip_suffix(".class"))
        .map(|line| line.replace('/', "."))
        .collect();
    let mut out = BTreeSet::new();
    for class in &classes {
        let listing = nts_codegen_jvm::toolchain::command(&javap)
            .args(["-p", "-s", "-cp"])
            .arg(&jar)
            .arg(class.as_str())
            .output()
            .ok()?;
        if !listing.status.success() {
            continue;
        }
        let text = String::from_utf8_lossy(&listing.stdout).into_owned();
        // `javap -s` prints the member, then `descriptor: (..)V` beneath it.
        let mut member: Option<String> = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(descriptor) = trimmed.strip_prefix("descriptor: ") {
                if let Some(name) = member.take() {
                    out.insert(format!("{}.{name}:{descriptor}", class.replace('.', "/")));
                }
            } else if trimmed.ends_with(");") {
                // `public static void setLength(nts.rt.NtsArrayD, double);`
                //
                // **Requires the parenthesis.** Without it this also matched
                // `public static final double[] EMPTY;` and counted a field as
                // an unreachable helper, which is how the first floor came back
                // at 64 with fields in it.
                let head = trimmed.split('(').next().unwrap_or("");
                member = head.rsplit_once(' ').map(|(_, name)| name.to_owned());
            }
        }
    }
    Some(out)
}

/// `Promise.all`'s entries, one per kind of values array and per program shape
/// (`ops::promise_all_external`): each is a call some lowering emits, so all of
/// them must be real, not one of them as for a width the name does not carry.
fn promise_all_spellings() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for holds in ["D", "Z", "L", "V"] {
        for grows in [false, true] {
            let (owner, method, descriptor) =
                nts_codegen_jvm::ops::promise_all_external(holds, grows);
            out.push((
                format!("{owner}.{method}:{descriptor}"),
                format!(
                    "promise-all/{holds}/{}",
                    if grows { "growable" } else { "bare" }
                ),
            ));
        }
    }
    out
}

#[test]
fn every_promise_all_spelling_names_a_method_the_jar_has() {
    let Some(published) = published() else {
        eprintln!("SKIP runtime_agrees_with_hir: no JAVA_HOME/javap");
        return;
    };
    let missing: Vec<String> = promise_all_spellings()
        .into_iter()
        .filter(|(member, _)| !published.contains(member))
        .map(|(member, kind)| format!("{kind}: {member}"))
        .collect();
    assert!(
        missing.is_empty(),
        "Promise.all spellings the runtime jar does not publish:\n  {}",
        missing.join("\n  ")
    );
}

/// A typed parse's seven kernels, in both tape forms: each is a member of
/// `nts.rt.NtsJson`, since a program's arrays decide which form it calls and
/// either can be the one a program reaches.
#[test]
fn every_json_spelling_names_a_method_the_jar_has() {
    let Some(published) = published() else {
        eprintln!("SKIP runtime_agrees_with_hir: no JAVA_HOME/javap");
        return;
    };
    let names = [
        "nts_json_tape",
        "nts_json_syntax_message",
        "nts_json_key_index",
        "nts_json_string",
        "nts_json_number",
        "nts_json_mismatch",
        "nts_json_missing",
        "nts_json_refused_key",
    ];
    let mut missing = Vec::new();
    for name in names {
        for grows in [false, true] {
            let (owner, method, descriptor) = nts_codegen_jvm::ops::json_external(name, grows)
                .unwrap_or_else(|| panic!("{name} has no JVM kernel"));
            let member = format!("{owner}.{method}:{descriptor}");
            if !published.contains(&member) {
                missing.push(member);
            }
        }
    }
    assert!(
        missing.is_empty(),
        "typed JSON.parse kernels the runtime jar does not publish:\n  {}",
        missing.join("\n  ")
    );
}

/// What a call site could resolve `name` to: the array helpers need to be
/// told what the array holds, since the name alone does not say, so this tries
/// each width as a call site does, one at a time.
fn resolve(name: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    if let Some((owner, method, descriptor)) = nts_codegen_jvm::ops::external(name) {
        found.push((
            format!("{owner}.{method}:{descriptor}"),
            "external".to_owned(),
        ));
    }
    for holds in ["D", "Z", "L"] {
        if let Some((owner, method, descriptor)) =
            nts_codegen_jvm::ops::growable_external(name, holds)
        {
            found.push((
                format!("{owner}.{method}:{descriptor}"),
                format!("growable/{holds}"),
            ));
        }
        if let Some((owner, method, descriptor)) = nts_codegen_jvm::ops::array_external(name, holds)
        {
            found.push((
                format!("{owner}.{method}:{descriptor}"),
                format!("array/{holds}"),
            ));
        }
    }
    if name == "nts_promise_all" {
        found.extend(promise_all_spellings());
    }
    // A typed parse's tape is a bare `[D` or an `NtsArrayD` by the program,
    // and both forms are rendered.
    for grows in [false, true] {
        if let Some((owner, method, descriptor)) = nts_codegen_jvm::ops::json_external(name, grows)
        {
            found.push((
                format!("{owner}.{method}:{descriptor}"),
                format!("json/{}", if grows { "growable" } else { "bare" }),
            ));
        }
    }
    // A view's helpers are told its class as an array's are told what it
    // holds. Not trying them counted every one as refused -- `length` and
    // `byteLength` among them, which this lane renders on every typed
    // array.
    let float64 = nts_core::hir::HirType::Float { bits: 64 };
    if let Some(class) = nts_codegen_jvm::types::view_class(&float64)
        && let Some((owner, method, descriptor)) = nts_codegen_jvm::ops::view_external(name, class)
    {
        found.push((format!("{owner}.{method}:{descriptor}"), "view".to_owned()));
    }
    found
}

#[test]
fn every_name_this_lane_renders_names_a_method_the_jar_has() {
    let Some(published) = published() else {
        eprintln!("SKIP runtime_agrees_with_hir: no JAVA_HOME/javap");
        return;
    };
    assert!(
        published.len() > 50,
        "the listing read {} members, which is too few to be the real jar -- the parse is \
         probably wrong, and a parse that finds nothing makes every assertion below vacuous",
        published.len()
    );

    let mut rendered = 0usize;
    let mut refused = 0usize;
    let mut typos: Vec<String> = Vec::new();
    let mut reached: BTreeSet<String> = BTreeSet::new();
    let mut refused_names: BTreeSet<&str> = BTreeSet::new();
    let mut inline = 0usize;
    for name in nts_core::hir::runtime::declared_names() {
        // Rendered with no runtime method at all, so there is no jar member
        // for the checks below to find.
        if nts_codegen_jvm::ops::inline(name).is_some() {
            inline += 1;
            continue;
        }
        let found = resolve(name);
        if found.is_empty() {
            refused += 1;
            refused_names.insert(name);
            eprintln!("runtime_agrees_with_hir: refused {name}");
            continue;
        }
        rendered += 1;
        // **At least one, not all of them.** Asking whether *every* width
        // resolves to a real method asks more than the contract: the helpers
        // take a width the name does not carry, so `resolve` tries all three
        // and some combinations -- `arrayAt` on a boolean array answering a
        // double -- are shapes no lowering emits. Requiring all of them
        // reported eighteen failures, none of them real. A typo, which is what
        // this direction is for, makes *none* of the widths land.
        let real: Vec<&(String, String)> = found
            .iter()
            .filter(|(member, _)| published.contains(member))
            .collect();
        if real.is_empty() {
            typos.push(format!(
                "{name} -> {}",
                found
                    .iter()
                    .map(|(m, _)| m.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        for (member, _) in real {
            reached.insert(member.clone());
        }
    }

    assert!(
        typos.is_empty(),
        "{} name(s) map to no method the runtime jar publishes, at any width:\n  {}",
        typos.len(),
        typos.join("\n  ")
    );

    // **The other direction, and the one that would have caught `set_length`.**
    //
    // Not "which jar methods does no name reach" -- that was tried and measures
    // the wrong population. The backend reaches a helper two ways: through this
    // external table, and through the op lowering, where `ArrayGet` becomes
    // `NtsArrayD.get` with no `nts_` name involved at all. From the jar those
    // are indistinguishable, so the count came back at 28 with `get`, `set` and
    // `count` in it, every one of them wired up perfectly well.
    //
    // The population that *is* visible from here is the names `hir` declares
    // and this lane cannot render. `nts_array_set_length` sat in that set from
    // the moment `hir::runtime` gained the name until another session's
    // lowering emitted it -- so a floor over this number is the instrument that
    // would have spoken first, in my crate rather than in their gate step.
    //
    // It may fall and it may not rise, which means a new runtime helper reds
    // this test until this lane maps it. That is deliberate: the alternative is
    // the lane quietly refusing a call it could render.
    eprintln!(
        "runtime_agrees_with_hir: {rendered} rendered, {inline} inline, {refused} refused by name"
    );
    assert!(
        rendered >= 1,
        "this lane rendered no runtime names at all, which means `resolve` is broken rather \
         than the lane being empty"
    );
    for name in [
        "nts_str_bigint_fragment",
        "nts_str_bool_fragment",
        "nts_str_concat_alloc",
        "nts_str_concat_write_part",
        "nts_str_concat_write_u32",
        "nts_str_number_fragment",
        "nts_str_u32_length",
    ] {
        assert!(
            resolve(name).is_empty() && nts_codegen_jvm::ops::inline(name).is_none(),
            "{name} is emitted only by native backends"
        );
    }
    let uncounted: Vec<&&str> = NATIVE_COLUMN_HELPERS
        .iter()
        .chain(&NATIVE_SUBSTRING_KEY_HELPERS)
        .chain(&NATIVE_CONCAT_ABI_HELPERS)
        .chain(&NATIVE_INLINE_STRING_HELPERS)
        .chain(&NATIVE_STRING_VIEW_HELPERS)
        .chain(&NATIVE_ARRAY_HOLE_HELPERS)
        .filter(|name| !refused_names.contains(**name))
        .collect();
    assert!(
        uncounted.is_empty(),
        "expected these native-only helpers in the refusal count: {uncounted:?}"
    );
    assert!(
        refused <= REFUSED_FLOOR,
        "this lane now refuses {refused} runtime names by name, was {REFUSED_FLOOR}. A new \
         helper in `hir::runtime` with no entry in `ops::external` is a call this backend \
         could render and declines to -- add the mapping, or lower the floor if the refusal \
         is deliberate."
    );
}

/// Runtime names `hir` declares that this lane cannot render.
///
/// Most are deliberate: `Date`, native `RegExp` literals and the generator
/// helpers are unavailable on this lane. The rest are the queue.
///
/// 75 since the C-boundary helpers: `nts_string_to_cstring`,
/// `nts_cstring_release` and the `nts_closure_*` three exist to hand a string
/// or a closure to a C function, and this lane refuses native calls outright,
/// so it has no call that could reach them. Deliberate, and not the queue.
///
/// 76 for `nts_checkpoint_after_callbacks`, which a C `main` calls once for a
/// program whose loop is `GLib`'s or `AppKit`'s. The JVM's loop is its own, so there
/// is nothing here to embed.
///
/// 78 for `nts_string_from_cstring` and `nts_string_from_required_cstring`,
/// which read a string a C function returned: native calls again.
///
/// 80 for `nts_strings_to_cstrings` and `nts_cstrings_release`, which hand a
/// `string[]` to a C function as `char **`: native calls again.
///
/// 81 for `nts_strings_from_cstrings`, which reads a `char **` a C function
/// returned into a `string[]`: native calls again.
///
/// 82 for `nts_view_unlend`, which ends a `Uint8Array`'s loan to a C function:
/// native calls again.
///
/// 84 for `nts_promise_fulfill_pointer` and `nts_promise_pointer`, a promise
/// settling with a C handle and an `await` reading it back: only a native
/// call produces one.
///
/// 86 for `nts_closure_lend_once` and `nts_closure_unlend_once`, the pair for
/// a closure C calls once, later, counted while it is out: native calls again.
///
/// 88 for `nts_string_to_utf16` and `nts_utf16_release`, which hand a
/// `Utf16String` to a C function as `const uint16_t *`: native calls again.
///
/// 93 for the `_foreign` array helpers (`at`, `concat`, `extend`,
/// `set_length`, `slice`), which count an array's elements through a foreign
/// family's operations: an array of Objective-C objects or `GObject`s, which
/// only a binding's handles produce.
///
/// 94 for `nts_hresult_message`, the text of a failed HRESULT, which only a
/// COM or Windows Runtime call returns: Windows, and native calls again.
///
/// 99 for the four COM helpers a Windows Runtime binding calls
/// (`nts_com_query`, `nts_com_delegate`, `nts_winrt_activate`,
/// `nts_winrt_factory`), whose rows now carry their IID as two 64-bit words,
/// and `nts_block_carry`, which only a Core Foundation host's block calls:
/// Windows and Apple hosts, native calls again.
///
/// 100 for `nts_com_carry`, a delegate's `Invoke` called off its thread and
/// carried to it, which only a Windows Runtime delegate's adapter calls.
///
/// 101 for `nts_com_compose_named`, `new App()` of a class written over a
/// composable Windows Runtime class, which only a Windows runtime composes.
///
/// 102 for `nts_com_base`, `super.OnGotFocus(e)` in such a class.
///
/// 107 for a `GLib` boxed record held by the program (`GtkTextIter`):
/// `nts_boxed_new` and `nts_boxed_unlend`, which only a native call's
/// arguments and results reach, and `nts_gobject_boxed`,
/// `nts_gobject_boxed_copy` and `nts_gobject_boxed_new`, which the `GObject`
/// support file defines: GTK, and native calls again.
///
/// 108 for `nts_handle_family_register`, which only a family's C support file
/// calls, from a load-time constructor: the JVM holds no C handles, so nothing
/// here registers a family.
///
/// 109 for `nts_handle_check`, which reads a C handle back out of an erased
/// value: the JVM holds no C handles in its values.
///
/// 111 for `nts_winrt_listen` and `nts_winrt_unlisten`, a Windows Runtime
/// class's `addEventListener`: Windows, and native calls again.
///
/// 112 for `nts_winrt_box`, a string or number boxed where the Windows
/// Runtime takes an object: Windows again.
///
/// 113 for `nts_winrt_unbox`, an object a Windows Runtime getter answers read
/// back as the primitive it boxes: Windows again.
///
/// 114 for `nts_winrt_is`, `x instanceof Button` of a Windows Runtime value:
/// Windows again.
///
/// 115 for `nts_gobject_is_boxed`, `x instanceof GdkRGBA` of a boxed record:
/// GTK, and native calls again.
///
/// 116 for `nts_winrt_received`, an array a Windows Runtime call hands back,
/// copied into a typed array and its block freed: Windows again.
///
/// 118 for `nts_array_handles` and `nts_array_unlend`, an array of handles
/// lent to C as its element block (`CHandles`): the JVM holds no C handles.
///
/// 119 for `nts_array_from_handles`, C's array of objects made an array of
/// the program's for a callback: native calls again.
///
/// 120 for `nts_com_unlend`, the end of a Windows Runtime iterable's loan to
/// the iterator a `for...of` walks: Windows again.
///
/// 121 for `nts_winrt_received_handles`, an array of objects a Windows
/// Runtime call hands back, moved into an array of the program's: Windows
/// again.
///
/// 123 for `nts_com_query_array` and `nts_com_release_array`, an array of
/// objects asked for the interface a Windows Runtime call takes, element by
/// element, and given back after: Windows again.
///
/// 126 for `nts_strings_to_hstrings`, `nts_hstrings_release` and
/// `nts_winrt_received_strings`, a `string[]` lent to or handed back by a
/// Windows Runtime call as `HSTRING`s: Windows again.
///
/// 128 for `nts_winrt_alloc` and `nts_winrt_free`, the block of an array of
/// structs a Windows Runtime call is passed or hands back: Windows again.
///
/// 129 for `nts_winrt_array_items`, an array's own elements lent to a
/// Windows Runtime call -- objects it fills, booleans it reads or fills:
/// Windows again.
///
/// 130 for `nts_winrt_reference`, an `IReference<T>` made for a Windows
/// Runtime call that takes a `T | null`: Windows again.
///
/// 132 for `nts_string_from_view` and `nts_string_from_required_view`, which
/// copy a `StringView` a C function returned: native calls again.
///
/// 123 when the names this lane renders **inline** stopped being counted as
/// refused: the nine `nts_presence_*` bits had always been, and
/// `nts_bigint_box` / `nts_bigint_unbox` (identity here) would have reddened
/// the test the day `hir::runtime` declared them. `ops::inline` is now the
/// list, read by the renderer and here; the floor drops to the exact count
/// rather than leaving nine refusals' room.
///
/// 124 for `nts_string_unlend`, which ends a string's loan through a C
/// struct's `StringView` field: native calls again.
///
/// 125 for `nts_array_at_element`, `at` on a `(T | null)[]` as an erased value
/// so a stored `null` and `undefined` past the end are two answers, and 124
/// again once the JVM lane mapped it: `NtsRuntime.arrayAtElement` on a bare
/// array and `NtsArrayL.atElement` on a growable one, both reading a null slot
/// through `NtsValue.held` as `arrayElement` does.
/// 125 for `nts_hresult_clear`, which discards undefined native output bytes
/// after a failed HRESULT: the JVM never executes the native call or slot.
///
/// 128 for `nts_map_entry`, `nts_map_entry_get` and `nts_map_entry_set`, a
/// table key read and then written looked up once (`hir::entries`), which
/// preparation makes only where the tables are the C runtime's: a host-GC
/// program keeps the plain `get` and `set`, and this lane's string-key doors
/// with them. The day this lane's tables answer an entry, it opts in there and
/// maps these three.
///
/// 133 for `nts_str_append_number`, `_at`, `_char_at`, `_char_code` and
/// `_slice`, the appends that write a number, a unit or a slice into the
/// string they extend (`hir::destinations`). Preparation makes them only under
/// reference counting, which a host-GC program never has; this lane builds the
/// same strings in its `StringBuilder`s. 138 with their non-consuming twins
/// (`nts_str_concat_*`), which `rc` picks where the left side survives.
///
/// 139 for `nts_json_first_escape`, the C runtime's JSON escape scan. This lane
/// does not provide it (`nts_codegen_jvm::provides`), so `text.ts`'s guard
/// folds false here and its TypeScript scan runs: no call to it ever arrives.
/// 141 with stdout/stderr's per-descriptor isTTY queries. This runtime targets
/// Java 8 and Android; System.console cannot answer either descriptor's state,
/// and the native FFM route requires Java 22. Keep both calls refused by name.
///
/// The typed `JSON.parse` reads (`nts_json_key_index`, `_mismatch`,
/// `_missing`, `_number`, `_string`) are rendered, by `ops::json_external`
/// over `nts.rt.NtsJson`, so they do not count here.
// This population is runtime::declared_names(): scalar-normalization records.
// nts_view_lend_bytes has no such parameter record and does not add to this
// measured count.
// 152 for NATIVE_COLUMN_HELPERS, below: only native preparation produces them.
// 158 includes four literal RegExp constructor/test/index helpers and its
// two wide backtracking helpers. C and LLVM compile their matchers.
// 160 for NATIVE_CONCAT_ABI_HELPERS, below: only native emitters call them.
// 165 adds a raw Set's five forms to NATIVE_COLUMN_HELPERS.
// 173 for NATIVE_INLINE_STRING_HELPERS, below: the nine with parameter records.
// 178 for NATIVE_STRING_VIEW_HELPERS, below: the five with parameter records.
// 183 for NATIVE_ARRAY_HOLE_HELPERS, below: the five hole helpers.
// 194 includes the prepared substring range and hash.
// 199 for a cohort's region (`nts_region_cohort`, the `_in` allocations and
// appends that name it): native reference counting places them; this lane's
// collector has no region to reset.
// 203 includes native literal backreferences and their capture state.
// 204 for nts_key_index, the native backends' form of `OpKind::KeyIndex`: this
// lane renders the operation itself, as a switch on the key's hash.
const REFUSED_FLOOR: usize = 204;

/// Only C and LLVM replace substring keys with borrowed ranges.
const NATIVE_SUBSTRING_KEY_HELPERS: [&str; 10] = [
    "nts_map_entry_get_substring",
    "nts_map_entry_get_substring_f64",
    "nts_map_entry_set_substring",
    "nts_map_entry_set_substring_f64",
    "nts_map_entry_substring",
    "nts_map_get_substring",
    "nts_map_get_substring_f64",
    "nts_map_has_substring",
    "nts_str_substring_hash",
    "nts_str_substring_range",
];

const NATIVE_CONCAT_ABI_HELPERS: [&str; 2] = ["nts_str_bigint_fragment", "nts_str_concat_alloc"];

/// The inline-storage string reads, the storage-aware equality and the
/// changed-only case conversions. Only C and LLVM preparation proves inline
/// storage or splits a case continuation, so this lane never receives one.
const NATIVE_INLINE_STRING_HELPERS: [&str; 9] = [
    "nts_inline_char_code_at",
    "nts_inline_char_code_at_fn",
    "nts_inline_char_code_at_int",
    "nts_inline_char_code_at_int_fn",
    "nts_inline_unit",
    "nts_inline_unit_fn",
    "nts_str_to_lower_case_changed",
    "nts_str_to_upper_case_changed",
    "nts_string_eq_storage",
];

/// The reads through a string's view (`hir::string_units`), with names to
/// call. Only C and LLVM preparation plans views, so this lane never receives
/// one.
const NATIVE_STRING_VIEW_HELPERS: [&str; 5] = [
    "nts_units_at_fn",
    "nts_units_char_code_at",
    "nts_units_char_code_at_fn",
    "nts_units_char_code_at_int",
    "nts_units_char_code_at_int_fn",
];

/// The helpers of a hole in an array of references (`hir::holes::holey`).
/// This lane's arrays never grow by their length, so every element type is
/// packed here: the lowering's marks fold away before it, and preparation adds
/// no check. Each is refused by name and counted in the floor.
const NATIVE_ARRAY_HOLE_HELPERS: [&str; 6] = [
    "nts_array_dense",
    "nts_array_hole_checked",
    "nts_array_hole_is",
    "nts_array_hole_read",
    "nts_array_holes_carried",
    "nts_array_holes_filled",
];

/// The raw f64 column forms of a `Map`'s and a `Set`'s helpers
/// (`hir::tables::layout`). Only the C and LLVM preparation selects them; this
/// lane keeps its own tables and never receives one, so each is refused by
/// name and counted in the floor.
const NATIVE_COLUMN_HELPERS: [&str; 11] = [
    "nts_map_new_f64",
    "nts_map_get_f64",
    "nts_map_set_f64",
    "nts_map_entry_get_f64",
    "nts_map_entry_set_f64",
    "nts_map_value_at_f64",
    "nts_set_new_f64",
    "nts_set_add_f64",
    "nts_set_has_f64",
    "nts_set_delete_f64",
    "nts_set_key_at_f64",
];
