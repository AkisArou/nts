#include "nts_runtime.h"
#include "nts_table_prototype.h"

#include <stdio.h>
#include <stdlib.h>

static void check(const char *name, const NtsHeader *result,
                  const NtsDescriptor *input, const char *contract) {
  printf("%s\t%s\t%u\n", name, contract, result->descriptor->cyclic);
  if (input != NULL && result->descriptor != input) {
    fprintf(stderr, "%s did not preserve the descriptor\n", name);
    exit(1);
  }
}

#define FIXED(fn, ...) check(#fn, (NtsHeader *)fn(__VA_ARGS__), NULL, "fixed")
#define COPY(fn, input, ...)                                                   \
  check(#fn, (NtsHeader *)fn(input __VA_OPT__(, ) __VA_ARGS__),                \
        input->header.descriptor, "first")
#define EXPLICIT(fn, descriptor, ...)                                          \
  check(#fn, (NtsHeader *)fn(__VA_ARGS__), descriptor, "explicit")

static void *retain_foreign(void *value) { return value; }

static const NtsFamilyOps foreign_ops = {.retain = retain_foreign};
static const NtsForeignSlot foreign_slots[] = {{.ops = &foreign_ops}};
static const NtsDescriptor foreign_descriptor = {
    .kind = NTS_KIND_ARRAY,
    .size = sizeof(void *),
    .element = NTS_ARRAY_FOREIGN,
    .foreign = 1,
    .foreign_slots = foreign_slots,
};
static const NtsDescriptor erased_descriptor = {
    .kind = NTS_KIND_ARRAY,
    .size = sizeof(NtsValue),
    .element = NTS_ARRAY_VALUE,
    .cyclic = 1,
    .erased = 1,
};
static const NtsDescriptor boolean_descriptor = {
    .kind = NTS_KIND_ARRAY,
    .size = sizeof(bool),
    .element = NTS_ARRAY_BOOL,
};

static void check_promise_payload(NtsArray *value) {
  NtsPromise *promise = nts_promise_new();
  nts_promise_fulfill_reference(promise, (NtsHeader *)value);
  check("nts_promise_reference", nts_promise_reference(promise),
        value->header.descriptor, "payload");
}

static void put_slots(NtsArray *array, uint32_t element, int count) {
  for (int at = 0; at < count; at++) {
    switch (element) {
    case NTS_ARRAY_FLOAT:
      nts_array_push(array, at);
      break;
    case NTS_ARRAY_BOOL:
      nts_array_push_bool(array, at % 2 == 0);
      break;
    case NTS_ARRAY_VALUE:
      nts_array_push_value(array, nts_value_of_number(at));
      break;
    default:
      nts_array_push_ref(array, nts_string_from_cstring("text"));
      break;
    }
  }
}

/* A kindless array passes a read and stays one, stands aside for an empty array
 * of the kind asked for before a copy, and becomes that kind before a write. */
static void check_unset_array(void) {
  static const struct {
    uint32_t element, size, holds;
  } kinds[] = {
      {NTS_ARRAY_VALUE, sizeof(NtsValue), 0},
      {NTS_ARRAY_FLOAT, sizeof(double), 0},
      {NTS_ARRAY_BOOL, sizeof(bool), 0},
      {NTS_ARRAY_REFERENCE, sizeof(NtsHeader *), NTS_TAG_STRING},
      {NTS_ARRAY_REFERENCE, sizeof(NtsHeader *),
       NTS_TAG_STRING | NTS_HOLDS_NULLS},
  };
  for (size_t i = 0; i < sizeof kinds / sizeof *kinds; i++) {
    const uint32_t element = kinds[i].element, size = kinds[i].size,
                   holds = kinds[i].holds;
    const size_t live = nts_live_bytes();
    NtsArray *array = nts_array_unset();
    const bool read =
        nts_array_with_slots(array, element, size, holds) == array &&
        array->header.descriptor->element == NTS_ARRAY_UNSET;
    const NtsArray *copied =
        nts_array_with_slots(array, element, size, holds | NTS_SLOTS_COPY);
    const bool copy = copied != array && !copied->header.length &&
                      copied->header.descriptor->element == element &&
                      copied->header.descriptor->size == size &&
                      array->header.descriptor->element == NTS_ARRAY_UNSET;
    const bool filled = nts_array_with_slots(array, element, size,
                                             holds | NTS_SLOTS_FILL) == array &&
                        array->header.descriptor->element == element &&
                        array->header.descriptor->size == size;
    const bool again =
        nts_array_with_slots(array, element, size, holds) == array &&
        nts_array_with_slots(array, element, size, holds | NTS_SLOTS_COPY) ==
            array;
    if (!read || !copy || !filled || !again) {
      fprintf(stderr, "nts_array_unset and kind %zu: %d %d %d %d\n", i, read,
              copy, filled, again);
      exit(1);
    }
    /* Emptied, it has no kind again, whatever it was first given. */
    for (size_t to = 0; to < sizeof kinds / sizeof *kinds; to++) {
      const uint32_t other = kinds[to].element, width = kinds[to].size,
                     held = kinds[to].holds;
      put_slots(array, element, 9);
      const bool same =
          nts_array_with_slots(array, element, size, holds) == array;
      nts_array_set_length_any(array, 0);
      const bool passed =
          nts_array_with_slots(array, other, width, held) == array;
      const bool given = nts_array_with_slots(array, other, width,
                                              held | NTS_SLOTS_FILL) == array &&
                         array->header.descriptor->element == other &&
                         array->header.descriptor->size == width;
      put_slots(array, other, 9);
      nts_array_set_length_any(array, 0);
      nts_array_with_slots(array, element, size, holds | NTS_SLOTS_FILL);
      const bool nulls = (array->header.flags & NTS_NULL_SLOTS) != 0u;
      const bool marked =
          other == element || nulls == !!(holds & NTS_HOLDS_NULLS);
      if (!same || !passed || !given || !marked) {
        fprintf(stderr, "emptied kind %zu and kind %zu: %d %d %d %d\n", i, to,
                same, passed, given, marked);
        exit(1);
      }
    }
    /* Shorter, it keeps its kind; longer than none, it holds values. */
    put_slots(array, element, 9);
    nts_array_set_length_any(array, 4);
    const bool kept =
        array->header.length == 4 &&
        nts_array_with_slots(array, element, size, holds) == array;
    nts_array_set_length_any(array, 0);
    nts_array_set_length_any(array, 3);
    if (!kept || array->header.length != 3 ||
        !array->header.descriptor->erased) {
      fprintf(stderr, "the length of kind %zu: %d %u\n", i, kept,
              array->header.length);
      exit(1);
    }
    nts_release((NtsHeader *)array);
    if (nts_live_bytes() != live) {
      fprintf(stderr, "kind %zu holds %zu bytes, and held %zu\n", i,
              nts_live_bytes(), live);
      exit(1);
    }
  }
}

int main(int argc, NtsCommandLineChar **argv) {
  nts_process_start();
  nts_command_line_capture(argc, argv);
  NtsString *text = nts_string_from_cstring("a,b");
  NtsString *comma = nts_string_from_cstring(",");
  NtsString *empty = nts_string_from_cstring("");
  NtsArray *numbers = nts_array_of_numbers(0);
  NtsArray *booleans = nts_array_new(&boolean_descriptor, 0);
  NtsArray *foreign = nts_array_new(&foreign_descriptor, 0);
  NtsArray *erased = nts_array_new(&erased_descriptor, 0);
  NtsArray *strings = nts_array_new(&nts_desc_ref_acyclic, 0);
  NtsArray *cyclic = nts_array_new(&nts_desc_ref, 0);
  NtsMap *map = nts_map_new(NTS_KEY_STRING);
  const char *items[] = {"x", NULL};
  const NtsValue undefined = NTS_VALUE_UNDEFINED;

  EXPLICIT(nts_array_new, &nts_desc_ref, &nts_desc_ref, 0);
  EXPLICIT(nts_array_new_uninitialized, &nts_desc_ref_acyclic,
           &nts_desc_ref_acyclic, 0);
  NtsHeader *cohort = nts_region_cohort();
  EXPLICIT(nts_array_new_in, &nts_desc_ref, cohort, &nts_desc_ref, 1);
  EXPLICIT(nts_array_new_uninitialized_in, &nts_desc_ref_acyclic, cohort,
           &nts_desc_ref_acyclic, 1);
  nts_release(cohort);
  EXPLICIT(nts_array_from_handles, &foreign_descriptor, NULL, 0,
           &foreign_descriptor);
  FIXED(nts_array_of_numbers, 0);
  FIXED(nts_array_unset);
  check_unset_array();
  FIXED(nts_json_tape, nts_string_from_cstring("null"));
  FIXED(nts_map_keys_str, map);
  FIXED(nts_str_split, text, comma);
  FIXED(nts_str_split, text, empty);
  FIXED(nts_strings_from_cstrings, items, true);
  FIXED(nts_command_line_argv);
  FIXED(nts_command_line_exec_argv);
  FIXED(nts_map_new, NTS_KEY_STRING);
  FIXED(nts_map_new_f64, NTS_KEY_STRING);
  FIXED(nts_map_copy, map);
  FIXED(nts_set_new, NTS_KEY_STRING);
  FIXED(nts_set_new_f64, NTS_KEY_NUMBER);
  FIXED(nts_table_new, NTS_KEY_STRING);
  FIXED(nts_table_new_null_proto, NTS_KEY_STRING);
  check_promise_payload(strings);
  check_promise_payload(cyclic);

  COPY(nts_array_writable, strings);
  COPY(nts_array_with_slots, erased, NTS_ARRAY_VALUE, sizeof(NtsValue), 0);
  COPY(nts_array_with_slots, strings, NTS_ARRAY_REFERENCE, sizeof(NtsHeader *),
       NTS_TAG_STRING);
  nts_array_mark_family(strings, NTS_TAG_STRING);
  COPY(nts_array_with_family_slots, strings, NTS_ARRAY_REFERENCE,
       sizeof(NtsHeader *), NTS_TAG_STRING);
  COPY(nts_array_splice, numbers, 0, 0);
  COPY(nts_array_concat, numbers, numbers);
  COPY(nts_array_concat_ref, strings, cyclic);
  COPY(nts_array_concat_ref, cyclic, strings);
  COPY(nts_array_concat_foreign, foreign, foreign);
  COPY(nts_array_slice_foreign, foreign, 0, 0);
  COPY(nts_array_fill_foreign, foreign, NULL);
  COPY(nts_array_concat_value, erased, erased);
  COPY(nts_array_slice_value, erased, 0, 0);
  COPY(nts_array_splice_ref, cyclic, 0, 0);
  COPY(nts_array_slice_ref, cyclic, 0, 0);
  COPY(nts_array_slice_ref, strings, 0, 0);
  COPY(nts_array_reverse_ref, strings);
  COPY(nts_array_sort_str, strings, 0);
  COPY(nts_array_fill, numbers, 0);
  COPY(nts_array_fill_bool, booleans, false);
  COPY(nts_array_fill_ref, strings, NULL);
  NtsArray *fresh_strings = nts_array_new(&nts_desc_ref_acyclic, 1);
  COPY(nts_array_fill_ref_fresh, fresh_strings, text);
  COPY(nts_array_reverse, numbers);
  COPY(nts_array_slice, numbers, 0, 0);
  COPY(nts_array_splice_bool, booleans, 0, 0);
  COPY(nts_array_concat_bool, booleans, booleans);
  COPY(nts_array_slice_bool, booleans, 0, 0);
  COPY(nts_array_reverse_bool, booleans);
  COPY(nts_array_splice_value, erased, 0, 0);
  COPY(nts_array_reverse_value, erased);
  COPY(nts_array_fill_value, erased, undefined);
  NtsArray *fresh_values = nts_array_new(&erased_descriptor, 1);
  COPY(nts_array_fill_value_fresh, fresh_values, undefined);
}
