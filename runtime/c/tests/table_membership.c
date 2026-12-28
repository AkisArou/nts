#include "nts_runtime.h"
#include <stdio.h>
#include <stdlib.h>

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
  const uint32_t word_after = nts_str_word(s);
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

static double tiny_key_unit(unsigned at) {
  return at % 2u ? 0x300u + at : 34u + at;
}

static void check_tiny_table(void) {
  NtsMap *table = nts_table_new(NTS_KEY_STRING);
  NtsValue record = nts_value_of_reference(&table->header, NTS_TAG_OBJECT);
  for (unsigned at = 0; at < 8; at++) {
    NtsString *key = nts_string_from_char_code_into(NULL, tiny_key_unit(at));
    nts_map_set(table, nts_value_of_reference(key, NTS_TAG_STRING),
                nts_value_of_number(at + 1u), NTS_KEY_STRING);
    nts_release(key);
  }
  assert(table->capacity == 8 && table->slots == 64);

  NtsString *removed = nts_string_from_char_code_into(NULL, tiny_key_unit(5));
  assert(nts_map_delete(table, nts_value_of_reference(removed, NTS_TAG_STRING),
                        NTS_KEY_STRING));
  nts_release(removed);
  /* Exercise every lane with fresh strings of both widths, including a hole
   * and a miss. An entry lookup still goes through the sparse index. Poison
   * builds also compare the vector's mask with the scalar mask on this table.
   */
  for (unsigned at = 0; at <= 8; at++) {
    const bool present = at < 8 && at != 5;
    NtsString *key = nts_string_from_char_code_into(NULL, tiny_key_unit(at));
    const NtsValue erased = nts_value_of_reference(key, NTS_TAG_STRING);
    assert(nts_table_membership(record, erased) == (int32_t)present);
    const uint64_t entry = nts_map_entry(table, erased, NTS_KEY_STRING);
    const NtsValue value =
        nts_map_entry_get(table, entry, erased, NTS_KEY_STRING);
    if (present) {
      assert(nts_value_number(value) == at + 1u);
    } else {
      assert(nts_value_tag(value) == NTS_TAG_UNDEFINED);
    }
    nts_release(key);
  }
  nts_map_clear(table);
  NtsString *key = nts_string_from_char_code_into(NULL, tiny_key_unit(7));
  assert(nts_table_membership(
             record, nts_value_of_reference(key, NTS_TAG_STRING)) == 0);
  nts_release(key);
  nts_release(&table->header);
}

static uint32_t slot_holding(const NtsMap *map, uint64_t token) {
  const uint32_t id = (uint32_t)token + 1u;
  for (uint32_t slot = 0; slot < map->slots; slot++) {
    const uint32_t held = map->capacity < UINT16_MAX
                              ? ((const uint16_t *)map->index)[slot]
                              : ((const uint32_t *)map->index)[slot];
    if (held == id) {
      return slot;
    }
  }
  abort();
}

static void check_index_width_growth(void) {
  NtsMap *map = nts_map_new_f64(NTS_KEY_NUMBER);
  for (uint32_t at = 0; at < 32768u; at++) {
    nts_map_set_f64(map, nts_value_of_number(at), at + 0.5, NTS_KEY_NUMBER);
  }
  assert(map->capacity == 32768u && map->slots == 32768u * 8u);
  const int32_t cursor = nts_map_next(map, 1);
  assert(cursor == 1);
  const NtsValue narrow_key = nts_value_of_number(2.0);
  const uint64_t narrow_entry = nts_map_entry(map, narrow_key, NTS_KEY_NUMBER);
  const uint32_t narrow_slot = slot_holding(map, narrow_entry);
  assert(nts_map_delete(map, narrow_key, NTS_KEY_NUMBER));
  assert(((const uint16_t *)map->index)[narrow_slot] == UINT16_MAX);

  nts_map_set_f64(map, nts_value_of_number(32768.0), 32768.5, NTS_KEY_NUMBER);
  assert(map->capacity == 65536u && map->slots == 65536u * 4u);
  assert(nts_map_next(map, cursor + 1) == 3);
  assert(!nts_map_entry_get_f64(map, narrow_entry, narrow_key, NTS_KEY_NUMBER)
              .defined);
  for (uint32_t at = 32769u; at <= 65536u; at++) {
    nts_map_set_f64(map, nts_value_of_number(at), at + 0.5, NTS_KEY_NUMBER);
  }
  const NtsValue last = nts_value_of_number(65536.0);
  const NtsValue wide_key = nts_value_of_number(65535.0);
  const uint64_t wide_entry = nts_map_entry(map, wide_key, NTS_KEY_NUMBER);
  const NtsOptionalF64 value = nts_map_get_f64(map, last, NTS_KEY_NUMBER);
  assert(value.defined && value.payload == 65536.5);
  const uint32_t wide_slot = slot_holding(map, wide_entry);
  assert(nts_map_delete(map, wide_key, NTS_KEY_NUMBER));
  assert(((const uint32_t *)map->index)[wide_slot] == UINT32_MAX);
  assert(nts_map_next(map, 65535) == 65536);

  nts_map_entry_set_f64(map, wide_entry, wide_key, 19.0, NTS_KEY_NUMBER);
  const uint64_t replacement = nts_map_entry(map, wide_key, NTS_KEY_NUMBER);
  assert((uint32_t)replacement != (uint32_t)wide_entry);
  assert(((const uint32_t *)map->index)[wide_slot] ==
         (uint32_t)replacement + 1u);
  assert(nts_map_next(map, 65537) == 65537);
  assert(nts_value_number(nts_map_key_at(map, 65537)) == 65535.0);
  assert(nts_map_value_at_f64(map, 65537) == 19.0);
  assert(nts_map_next(map, 65538) == -1);
  assert(nts_map_next(map, cursor + 1) == 3);
  nts_release(&map->header);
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
  check_tiny_table();
  check_index_width_growth();
  puts("all record membership checks passed");
  return 0;
}
