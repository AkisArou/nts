#include "nts_runtime.h"
#include <stdio.h>

/* Read through both access paths in the optimized caller. If the declaration
 * hides a key write, clang can forward a pre-lookup read past the call. */
static void check_lookup_header(NtsMap *map, NtsString *s, bool record,
                                bool present) {
  const NtsValue key = nts_value_of_reference(s, NTS_TAG_STRING);
  const uint32_t mask = NTS_STRING_PREFIX | NTS_HASHED | NTS_STRING_EXACT;
  const bool immortal = s->reserved == NTS_IMMORTAL;
  assert(nts_json_first_escape(s, 0.0) == 0.0);
  const uint32_t before = s->flags & mask;
  const uint32_t word_before = NTS_STRING_PROVED(s);
  assert(before == NTS_STRING_PREFIX);
  assert(word_before == s->length);

  if (record) {
    const NtsValue receiver =
        nts_value_of_reference(&map->header, NTS_TAG_OBJECT);
    assert(nts_table_membership(receiver, key) == (int32_t)present);
  } else {
    assert(nts_map_has(map, key, NTS_KEY_STRING) == present);
  }

  const uint32_t after = s->flags & mask;
  const uint32_t word_after = NTS_STRING_HASH(s);
  const volatile uint32_t *observed_word =
      (const volatile uint32_t *)((const unsigned char *)s +
                                  offsetof(NtsInlineString, hash));
  assert(after == (((const volatile NtsString *)s)->flags & mask));
  assert(word_after == *observed_word);
  if (immortal) {
    assert(after == before);
    assert(word_after == word_before);
  } else {
    assert(after == (NTS_HASHED | NTS_STRING_EXACT));
  }
}

int main(void) {
  NtsString *name = nts_string_from_cstring("key");
  NtsValue key = nts_value_of_reference(name, NTS_TAG_STRING);
  NtsMap *table = nts_table_new(NTS_KEY_STRING);
  NtsValue record = nts_value_of_reference(&table->header, NTS_TAG_OBJECT);
  assert(nts_table_membership(record, key) == 0);
  nts_map_set(table, key, nts_value_of_undefined(), NTS_KEY_STRING);
  assert(nts_table_membership(record, key) == 1);
  NtsMap *map = nts_map_new(NTS_KEY_STRING);
  nts_map_set(map, key, nts_value_of_undefined(), NTS_KEY_STRING);
  assert(nts_table_membership(
             nts_value_of_reference(&map->header, NTS_TAG_OBJECT), key) == -1);
  assert(nts_table_membership(nts_value_of_number(9), key) == -1);
  nts_release(&map->header);
  nts_release(name);

  NtsMap *set = nts_set_new(NTS_KEY_STRING);
  NtsString *miss = nts_string_from_char_code_into(NULL, 34.0);
  check_lookup_header(set, miss, false, false);
  nts_release(miss);

  NtsString *stored = nts_string_from_char_code_into(NULL, 34.0);
  NtsValue stored_key = nts_value_of_reference(stored, NTS_TAG_STRING);
  nts_set_add(set, stored_key, NTS_KEY_STRING);
  nts_map_set(table, stored_key, nts_value_of_undefined(), NTS_KEY_STRING);
  nts_release(stored);

  NtsString *set_hit = nts_string_from_char_code_into(NULL, 34.0);
  check_lookup_header(set, set_hit, false, true);
  nts_release(set_hit);
  NtsString *record_hit = nts_string_from_char_code_into(NULL, 34.0);
  check_lookup_header(table, record_hit, true, true);
  nts_release(record_hit);

  NTS_FRAME_STRING(1) frame;
  check_lookup_header(set, nts_string_from_char_code_into(&frame.header, 34.0),
                      false, true);
  check_lookup_header(
      table, nts_string_from_char_code_into(&frame.header, 34.0), true, true);

  nts_release(&set->header);
  nts_release(&table->header);
  puts("all record membership checks passed");
  return 0;
}
