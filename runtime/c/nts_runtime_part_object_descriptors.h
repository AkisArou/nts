/* Object descriptors. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Cyclic: an array of references whose elements the compiler could not prove
   unable to lead back to it. The descriptor says nothing about what the
   elements point at, so unknown has to mean yes. */
/* How the runtime's own objects print (`NtsDescriptor.to_string`): what
 * `Object.prototype.toString` answers for each, `"[object " + tag + "]"`, and
 * for a typed array its elements joined, as `Array.prototype.toString` does. A
 * `Map` and a `Set` share a descriptor. A Set has no value column. */
#define NTS_TEXT(literal) nts_string_from_utf8(literal, sizeof(literal) - 1u)
/* Whether a table is a Set, in either key layout: it has no value column. */
static inline bool nts_map_is_set(const NtsMap *map) {
  return map->layout == NTS_SET_TAGGED || map->layout == NTS_SET_F64;
}
static NtsString *nts_map_to_string(NtsHeader *object) {
  return nts_map_is_set((const NtsMap *)object) ? NTS_TEXT("[object Set]")
                                                : NTS_TEXT("[object Map]");
}
static NtsString *nts_promise_to_string(NtsHeader *object) {
  (void)object;
  return NTS_TEXT("[object Promise]");
}
static NtsString *nts_buffer_to_string(NtsHeader *object) {
  (void)object;
  return NTS_TEXT("[object ArrayBuffer]");
}
static NtsString *nts_dataview_to_string(NtsHeader *object) {
  (void)object;
  return NTS_TEXT("[object DataView]");
}
NtsString *nts_view_to_string(NtsHeader *object) {
  NtsString *comma = NTS_TEXT(",");
  NtsString *text =
      nts_view_join_bounded((const NtsView *)object, comma, NTS_STRING_LIMIT);
  nts_release(comma);
  return text;
}

/* An object whose prototype chain adds nothing: a class with no `toString` of
 * its own, an object literal. Not a fallback -- that *is* its text. */
NtsString *nts_object_to_string(NtsHeader *object) {
  (void)object;
  return NTS_TEXT("[object Object]");
}

/* A bound function: a built-in node has no name for, although its `name` is
 * `"bound f"`. */
NtsString *nts_bound_function_to_string(NtsHeader *object) {
  (void)object;
  return NTS_TEXT("function () { [native code] }");
}

static const NtsDescriptor nts_desc_undefined = {.kind = NTS_KIND_OBJECT,
                                                 .size = sizeof(NtsHeader),
                                                 .name = "undefined-reference"};

/* Not allocated, counted or a collector candidate. In particular, its black
 * color is fixed so a trace restoring a live graph never writes this object. */
const NtsHeader nts_undefined_reference = {&nts_desc_undefined, NTS_IMMORTAL,
                                           NTS_BLACK, 0u};

/* The contents of either array of references: each slot a pointer, owned.
 * Releases them directly rather than through the generic walk, whose
 * per-element function-pointer call was most of a dying array's cost
 * (docs/records/memory-stage1-counts-877.md). A null slot is skipped before
 * the release, as that walk skipped it, so counted builds count the same.
 *
 * Called only from the dying-list drain (`nts_destroy`), so a child whose
 * count reaches zero is linked onto the list rather than destroyed here:
 * a wide array is this one loop, and a deep one is list links, never C stack.
 * Tracing keeps the generic walk; this never runs during collection. */
static void nts_release_reference_slots(NtsHeader *object) {
  NtsHeader **slots = NTS_ITEMS((NtsArray *)object, NtsHeader *);
  const uint32_t length = object->length;
  for (uint32_t index = 0; index < length; index++) {
    NtsHeader *child = slots[index];
    if (child) {
      nts_release(child);
    }
  }
}

const NtsDescriptor nts_desc_ref = {
    .kind = NTS_KIND_ARRAY,
    .size = sizeof(void *),
    .references = 1,
    .cyclic = 1,
    .name = "reference",
    .element = NTS_ARRAY_REFERENCE,
    .to_string = nts_array_to_string,
    .release_fields = nts_release_reference_slots,
};
/* The same array of references, for one whose elements the compiler proved
   can never lead back to it (`Cycles::array`): never buffered as a cycle
   candidate. Trial deletion still walks through one when a cycle reaches it
   from a candidate. */
const NtsDescriptor nts_desc_ref_acyclic = {
    .kind = NTS_KIND_ARRAY,
    .size = sizeof(void *),
    .references = 1,
    .name = "reference",
    .element = NTS_ARRAY_REFERENCE,
    .to_string = nts_array_to_string,
    .release_fields = nts_release_reference_slots,
};
const NtsDescriptor nts_desc_string1 = {
    .kind = NTS_KIND_STRING,
    .size = 1,
    .name = "string",
    .element = NTS_ARRAY_UNKNOWN,
};
const NtsDescriptor nts_desc_string2 = {
    .kind = NTS_KIND_STRING,
    .size = 2,
    .name = "string",
    .element = NTS_ARRAY_UNKNOWN,
};

static const NtsDescriptor nts_desc_bigint = {
    .kind = NTS_KIND_BIGINT,
    .size = (uint32_t)sizeof(NtsBigIntBox),
    .name = "bigint",
    .element = NTS_ARRAY_UNKNOWN,
};

NtsBigIntBox *nts_bigint_box(__int128 value) {
  NtsBigIntBox *box = (NtsBigIntBox *)nts_object_new(&nts_desc_bigint);
  box->value = value;
  return box;
}

__int128 nts_bigint_unbox(const NtsBigIntBox *box) { return box->value; }
