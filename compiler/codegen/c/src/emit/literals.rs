use super::context::Emission;
use nts_codegen_common::CodeWriter;
use nts_codegen_common::key_names::{
    FieldNames, StaticName, literal_slots, short_fields, static_fields,
};
use nts_codegen_common::literals::Pool as Literals;
use nts_codegen_common::product::Product;
use nts_semantic_schema::{JsText, Origin};

/// The C name of a string literal's static data.
pub(super) fn literal_name(literals: &Literals, text: &JsText) -> String {
    format!("__nts_str_{}", literals.string(text))
}

/// A `_Static_assert` message holding `text`. The message is an *unevaluated*
/// string literal, where C forbids a numeric escape, so it cannot be
/// [`c_string`]'s: `"` and `\` take their simple escapes, a control character
/// becomes `?`, and everything else -- a name outside ASCII among it -- is
/// written as itself, in the UTF-8 the source already is.
pub(super) fn c_message(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push('?'),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A C string literal holding `text`: TypeScript names (a signal's, a
/// property's) may hold anything a C literal must escape, `"` and `\` among
/// them.
pub(super) fn c_string(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("\"");
    for byte in text.bytes() {
        match byte {
            b'"' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            b' '..=b'~' => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "\\{byte:03o}");
            }
        }
    }
    out.push('"');
    out
}

/// A double as a C expression.
///
/// Rust prints the three non-finite doubles as `inf`, `-inf` and `NaN`, none of
/// which is C. They reach here because `Infinity` and `NaN` are ordinary
/// constants in a TypeScript program and because the constant folder produces
/// them: dividing by zero is not an error in JavaScript, it is a value.
pub(super) fn float_literal(value: f64) -> String {
    if value.is_nan() {
        // The sign and payload of a NaN are not observable from JavaScript, so
        // any NaN will do and `NAN` is the one `math.h` names.
        return "(double)NAN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-(double)INFINITY".to_owned()
        } else {
            "(double)INFINITY".to_owned()
        };
    }
    // `{:?}` round-trips: it prints the shortest decimal that reads back as the
    // same double, and always with a decimal point so C reads it as one.
    format!("{value:?}")
}

/// String literals, as static data.
///
/// Emitted as numeric code units rather than as C string literals: a C literal
/// would need escaping rules that do not match JavaScript's, and would carry
/// its own idea of what a byte means.
///
/// Constant, so that the C compiler folds work over a literal's text. A
/// literal's hash word holds its index into the static-string hash table,
/// whose words after the runtime's own (`RUNTIME_STATIC_STRINGS`) are the
/// program's literals, in this order: `.bss` words that the runtime fills
/// under the process key the first time each literal is hashed
/// (`nts_hash_string`). The product's start installs the table, after the
/// key is drawn and before any program code runs. Nothing is hashed at compile
/// time. An index rather than a pointer, which would cost each literal a load
/// relocation and eight bytes.
pub(super) fn emit_literals(
    writer: &mut CodeWriter,
    origin: &Origin,
    literals: &[(usize, JsText)],
    (product, uses_runtime_helper): (Product, bool),
) {
    let first = nts_core::hir::layout::RUNTIME_STATIC_STRINGS as usize;
    for (at, (index, text)) in literals.iter().enumerate() {
        let slot = first + at;
        let units: Vec<u16> = text.encode_utf16().collect();
        let name = format!("__nts_str_{index}");
        // One byte per code unit whenever every one fits, which for ordinary
        // program text is always. The trailing zero is what makes a one-byte
        // string usable as a C string without copying.
        let wide = nts_core::hir::layout::string_literal_wide(&units);
        let (element, descriptor, width_flag) = if wide {
            ("uint16_t", "nts_desc_string2", "NTS_TWO_BYTE | ")
        } else {
            ("unsigned char", "nts_desc_string1", "")
        };
        let facts = nts_core::hir::layout::string_literal_flags(&units);
        let data: Vec<String> = units
            .iter()
            .map(std::string::ToString::to_string)
            .chain(std::iter::once("0".to_owned()))
            .collect();
        writer.line(
            origin,
            format!(
                "static const struct {{ NtsHeader __nts_header; const void *__nts_units; uint32_t __nts_hash; {element} __nts_data[{}]; }} \
                 {name} = {{ {{ &{descriptor}, NTS_IMMORTAL, {width_flag}{facts}u, {} }}, {name}.__nts_data, {slot}u, {{ {} }} }};",
                data.len(),
                units.len(),
                data.join(", ")
            ),
        );
        writer.line(
            origin,
            format!(
                "_Static_assert(offsetof(__typeof__({name}), __nts_data) == NTS_STRING_UNITS && NTS_STRING_UNITS % _Alignof({element}) == 0, \"literal unit layout differs\");"
            ),
        );
    }
    // The product's start, first of its constructors and before any of its
    // code, when it has one (`Product::starts`): a call to the runtime, which
    // establishes the process key and the static-string hash table, or keeps
    // the runtime's own when it has no literals, once however many threads
    // ask. A library's exports call it too, through `__nts_product_entry`:
    // an acquire load of the runtime's product state, which pairs with the
    // release store that makes it ready, and a branch predicted ready, the
    // start out of line. The LLVM backend's start and entry are the same.
    if !product.starts(literals.len(), uses_runtime_helper) {
        return;
    }
    let start = nts_codegen_common::product::START;
    let priority = nts_codegen_common::constructors::PRODUCT_START;
    let install = if literals.is_empty() {
        "nts_program_start(NULL, 0u);".to_owned()
    } else {
        let count = first + literals.len();
        writer.line(
            origin,
            format!("static uint32_t __nts_static_hashes[{count}];"),
        );
        format!("nts_program_start(__nts_static_hashes, {count}u);")
    };
    writer.line(
        origin,
        format!(
            "__attribute__((constructor({priority}), cold, noinline)) static void {start}(void) {{ {install} }}"
        ),
    );
    if product.enters(uses_runtime_helper) {
        let state = nts_codegen_common::product::STATE;
        let ready = nts_codegen_common::product::READY;
        writer.line(
            origin,
            format!(
                "_Static_assert(NTS_PRODUCT_READY == {ready}u, \"the runtime's ready product differs\");"
            ),
        );
        writer.line(
            origin,
            format!(
                "static inline void __nts_product_entry(void) {{ \
                 if (__builtin_expect(__atomic_load_n(&{state}, __ATOMIC_ACQUIRE) != {ready}u, 0)) {start}(); }}"
            ),
        );
    }
    writer.blank(origin);
}

/// Each list of property names a key is looked up in, as the runtime reads it
/// (`nts_key_index`). Constant, so that a list's length and its choice of
/// search are known where the lookup is compiled in place.
pub(super) fn emit_key_names(
    writer: &mut CodeWriter,
    origin: &Origin,
    literals: &Literals,
    lists: &[(usize, std::sync::Arc<nts_core::hir::key_names::KeyNames>)],
    definitions: &[(usize, JsText)],
) {
    let mut ids = None;
    for (index, list) in lists {
        let name = |at: usize| {
            format!(
                "(const NtsString *)(const void *)&{}",
                literal_name(literals, &list.names()[at])
            )
        };
        let count = list.names().len();
        let names: Vec<_> = (0..count).map(name).collect();
        let slots = nts_codegen_common::key_names::slots(list);
        let held: Vec<_> = slots
            .held
            .iter()
            .map(|slot| {
                slot.map_or_else(
                    || "{ 0, 0, 0, NTS_KEY_SLOT_EMPTY, -1 }".to_owned(),
                    |slot| {
                        format!(
                            "{{ {}, UINT64_C({}), UINT64_C({}), {}u, {} }}",
                            name(slot.position),
                            slot.head,
                            slot.tail,
                            slot.length,
                            slot.position
                        )
                    },
                )
            })
            .collect();
        writer.line(
            origin,
            format!(
                "static const NtsString *const __nts_names_{index}_each[] = {{ {} }};",
                names.join(", ")
            ),
        );
        writer.line(
            origin,
            format!(
                "static const NtsKeySlot __nts_names_{index}_slots[] = {{ {} }};",
                held.join(", ")
            ),
        );
        writer.line(
            origin,
            format!(
                "static const NtsKeyNames __nts_names_{index} = {{ __nts_names_{index}_each, \
                 __nts_names_{index}_slots, UINT64_C({}), {count}u, {}u }};",
                slots.multiplier, slots.shift
            ),
        );
        if !list.fields().is_empty() {
            let ids = ids.get_or_insert_with(|| literal_slots(definitions));
            let names = static_fields(list, literals, ids);
            emit_field_lookup(writer, origin, *index, &short_fields(list), &names);
        }
    }
}

fn emit_field_lookup(
    writer: &mut CodeWriter,
    origin: &Origin,
    list: usize,
    fields: &[FieldNames],
    names: &[StaticName],
) {
    writer.line(
        origin,
        format!("static inline int32_t __nts_find_name_{list}(const NtsString *key) {{"),
    );
    writer.line(origin, "  NTS_NOT_REFUSED(key);");
    writer.line(
        origin,
        "  unsigned kind = key->flags & (NTS_TWO_BYTE | NTS_STRING_STATIC);",
    );
    writer.line(origin, "  if (kind == 0) {");
    if !fields.is_empty() {
        emit_text_search(writer, origin, fields, names);
    }
    writer.line(origin, "  } else if (kind & NTS_STRING_STATIC) {");
    writer.line(origin, "    switch (nts_str_word(key)) {");
    for name in names {
        writer.line(origin, format!(
            "    case {}u: if (key == (const NtsString *)(const void *)&__nts_str_{}) return {}; break;",
            name.slot, name.literal, name.position
        ));
    }
    writer.line(origin, "    }");
    writer.line(origin, "  }");
    writer.line(
        origin,
        format!("  return nts_key_index(key, &__nts_names_{list});"),
    );
    writer.line(origin, "}");
}

fn emit_text_search(
    writer: &mut CodeWriter,
    origin: &Origin,
    fields: &[FieldNames],
    names: &[StaticName],
) {
    writer.line(
        origin,
        "    const unsigned char *data = NTS_ELEMENTS(key, const unsigned char);",
    );
    writer.line(origin, "    switch (key->length) {");
    for group in fields {
        writer.line(origin, format!("    case {}:", group.length));
        let choose = group.candidates.len() > 1;
        if choose {
            writer.line(origin, format!("      switch (data[{}]) {{", group.unit));
        }
        for (unit, fields) in &group.candidates {
            if choose {
                writer.line(origin, format!("      case {unit}:"));
            }
            for field in fields {
                let literal = names[field.position].literal;
                writer.line(origin, format!(
                    "        if (memcmp(data, __nts_str_{literal}.__nts_data, {}) == 0) return {};",
                    group.length, field.position
                ));
            }
            if choose {
                writer.line(origin, "        break;");
            }
        }
        if choose {
            writer.line(origin, "      }");
        }
        writer.line(origin, "      break;");
    }
    writer.line(origin, "    }");
}

/// Immutable arrays are static data. Their identity is the source site rather
/// than their contents; ordinary arrays retain their existing storage and ABI.
pub(super) fn emit_templates(
    writer: &mut CodeWriter,
    program: &Emission<'_>,
    literals: &Literals,
    needed: &std::collections::BTreeSet<u32>,
) {
    for object in nts_core::hir::templates::objects(program) {
        if !needed.contains(&object.site) {
            continue;
        }
        let site = object.site;
        let pieces: Vec<String> = object
            .cooked
            .iter()
            .map(|text| format!("(NtsString *)(void *)&{}", literal_name(literals, text)))
            .collect();
        writer.line(
            object.origin,
            format!(
                "static NtsString *const __nts_template_{site}_items[] = {{ {} }};",
                pieces.join(", ")
            ),
        );
        writer.line(object.origin, format!(
            "static const NtsArray __nts_template_{site} = {{ {{ &nts_desc_ref, NTS_IMMORTAL, NTS_ARRAY_IMMUTABLE, {} }}, {}, (void *)__nts_template_{site}_items, {{ 0, 0 }} }};",
            pieces.len(), pieces.len()));
    }
}

/// A 128-bit integer as C source, always of a signed type.
///
/// C has no literal wider than `long long`, so a `bigint` past 64 bits cannot
/// be written as digits: clang rejects `170141183460469231731687303715884105727`
/// with "integer literal is too large to be represented in any integer type",
/// which is what every `bigint` literal above 2^63 emitted.
///
/// A value that fits int64 is written in decimal, except int64's minimum. C
/// reads a negative literal as the negation of its magnitude, and
/// `9223372036854775808` does not fit int64, so `-9223372036854775808` is an
/// unsigned literal negated (`-Wimplicitly-unsigned-literal`). `INT64_MIN` is
/// the same value with type `int64_t`.
///
/// A wider value is built from its halves, which every C compiler accepts and
/// constant-folds away. They are put together as `unsigned __int128`: a high
/// half with its top bit set, which every value below int64's minimum has,
/// would overflow a signed shift into the sign bit, which C leaves undefined
/// (`-Wshift-sign-overflow`). The one conversion to `__int128` at the end
/// keeps the bits, as clang and GCC define it.
// Both casts reinterpret rather than convert, which is the whole job: the sign
// is carried by the top bit of the high half and the halves are put back
// together by the shift below.
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)]
pub(super) fn integer_literal(value: i128) -> String {
    if value == i128::from(i64::MIN) {
        return "INT64_MIN".to_owned();
    }
    if let Ok(narrow) = i64::try_from(value) {
        return format!("{narrow}");
    }
    let bits = value as u128;
    let high = (bits >> 64) as u64;
    let low = bits as u64;
    format!("((__int128)(((unsigned __int128)0x{high:x}ULL << 64) | 0x{low:x}ULL))")
}
