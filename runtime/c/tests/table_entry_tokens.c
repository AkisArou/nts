/* Compile with the runtime in the same translation unit to exercise a
 * same-capacity index rebuild without publishing a runtime entry point. */
#include "../nts_runtime.c"

typedef enum {
  DELETE_KEY,
  GROW_INDEX,
  COMPACT_INDEX,
  WIDEN_INDEX,
  CLEAR_TABLE,
} Change;

static void insert_keys(NtsMap *map, uint32_t first, uint32_t end) {
  for (uint32_t at = first; at < end; at++) {
    nts_map_set_f64(map, nts_value_of_number(at), at + 0.5, NTS_KEY_NUMBER);
  }
}

static void check_token_across(Change change, bool mutate) {
  NtsMap *map = nts_map_new_f64(NTS_KEY_NUMBER);
  const uint32_t initial_keys = change == WIDEN_INDEX ? 32768u : 8u;
  insert_keys(map, 0, initial_keys);
  if (change == COMPACT_INDEX) {
    assert(nts_map_delete(map, nts_value_of_number(3), NTS_KEY_NUMBER));
  }

  const NtsValue key = nts_value_of_number(2);
  const NtsValue absent = nts_value_of_number(-1);
  const uint64_t hit = nts_map_entry(map, key, NTS_KEY_NUMBER);
  const uint64_t miss = nts_map_entry(map, absent, NTS_KEY_NUMBER);
  const NtsOptionalF64 first =
      nts_map_entry_get_f64(map, hit, key, NTS_KEY_NUMBER);
  assert(first.defined && first.payload == 2.5);
  assert(!nts_map_entry_get_f64(map, miss, absent, NTS_KEY_NUMBER).defined);
  const int32_t cursor = nts_map_next(map, 1);
  assert(cursor == 1);

  if (mutate) {
    switch (change) {
    case DELETE_KEY:
      assert(nts_map_delete(map, key, NTS_KEY_NUMBER));
      break;
    case GROW_INDEX:
      insert_keys(map, initial_keys, initial_keys + 1u);
      assert(map->capacity == 16);
      break;
    case COMPACT_INDEX: {
      const uint32_t capacity = map->capacity;
      nts_map_reindex(map);
      assert(map->capacity == capacity);
      break;
    }
    case WIDEN_INDEX:
      assert(nts_map_index_narrow(map->capacity));
      insert_keys(map, initial_keys, 65536u);
      assert(map->capacity == 65536u && !nts_map_index_narrow(map->capacity));
      assert(map->slots == map->capacity * 4u);
      break;
    case CLEAR_TABLE:
      nts_map_clear(map);
      break;
    }
  }

  assert(nts_map_entry_current(map, hit) == !mutate);
  assert(nts_map_entry_current(map, miss) == !mutate);
  const bool removed =
      mutate && (change == DELETE_KEY || change == CLEAR_TABLE);
  const NtsOptionalF64 after =
      nts_map_entry_get_f64(map, hit, key, NTS_KEY_NUMBER);
  assert(after.defined == !removed);
  assert(!after.defined || after.payload == 2.5);
  const int32_t next_before_set = nts_map_next(map, cursor + 1);
  assert(next_before_set == (removed ? (change == CLEAR_TABLE ? -1 : 3) : 2));

  nts_map_entry_set_f64(map, hit, key, 29.0, NTS_KEY_NUMBER);
  const NtsOptionalF64 updated = nts_map_get_f64(map, key, NTS_KEY_NUMBER);
  assert(updated.defined && updated.payload == 29.0);
  nts_map_entry_set_f64(map, miss, absent, 36.0, NTS_KEY_NUMBER);
  const NtsOptionalF64 inserted = nts_map_get_f64(map, absent, NTS_KEY_NUMBER);
  assert(inserted.defined && inserted.payload == 36.0);
  const int32_t next = nts_map_next(map, cursor + 1);
  assert(next ==
         (removed ? (change == CLEAR_TABLE ? (int32_t)initial_keys : 3) : 2));
  assert(nts_value_number(nts_map_key_at(map, next)) ==
         (mutate && change == DELETE_KEY ? 3.0 : 2.0));
  const uint32_t last = map->used - 1u;
  assert(nts_value_number(nts_map_key_at(map, (int32_t)last)) == -1.0);
  assert(nts_map_next(map, (int32_t)last + 1) == -1);
  nts_release(&map->header);
}

static void put_substring(NtsMap *map, const NtsString *source, uint32_t start,
                          uint32_t length, double value) {
  const uint64_t range = nts_str_substring_range(source, start, start + length);
  const NTS_MAP_HASH_TYPE hash = nts_str_substring_hash(source, range);
  const uint64_t entry = nts_map_entry_substring(map, source, range, hash);
  nts_map_entry_set_substring_f64(map, entry, source, range, value, hash);
}

static void check_substring_keys(uint32_t repeats, bool shares_backing) {
  const size_t baseline = nts_live_count();
  NtsMap *map = nts_map_new_f64(NTS_KEY_STRING);
  NtsString *pattern = nts_string_from_utf8("abcdefghijklmnop", 16);
  NtsString *source = nts_str_repeat(pattern, repeats);
  nts_release(pattern);

  put_substring(map, source, 0, 12, 1);
  put_substring(map, source, 1, 12, 2);
  const uint32_t capacity = map->capacity;
  const size_t before_overwrite = nts_live_count();
  put_substring(map, source, 16, 12, 9);
  assert(map->header.length == 2 && nts_live_count() == before_overwrite);
  for (uint32_t start = 0; start < 16; start++) {
    put_substring(map, source, start, 1, start);
  }
  assert(map->capacity > capacity);

  const size_t before_source_dies = nts_live_count();
  nts_release(source);
  assert(nts_live_count() == before_source_dies - (shares_backing ? 0u : 1u));

  const int32_t first = nts_map_next(map, 0);
  const int32_t second = nts_map_next(map, first + 1);
  NtsValue held = nts_map_key_at(map, first);
  NtsValue next = nts_map_key_at(map, second);
  NtsString *key = nts_string_from_utf8("abcdefghijkl", 12);
  NtsString *other = nts_string_from_utf8("bcdefghijklm", 12);
  assert(nts_string_eq(nts_value_reference(held), key));
  assert(nts_string_eq(nts_value_reference(next), other));
  assert(((nts_value_reference(held)->flags & NTS_STRING_SLICE) != 0) ==
         shares_backing);
  assert(nts_map_value_at_f64(map, first) == 9.0);
  assert(nts_map_value_at_f64(map, second) == 2.0);
  nts_value_release(next);

  assert(nts_map_delete(map, nts_value_of_reference(other, NTS_TAG_STRING),
                        NTS_KEY_STRING));
  assert(nts_map_delete(map, nts_value_of_reference(key, NTS_TAG_STRING),
                        NTS_KEY_STRING));
  assert(!nts_map_get_f64(map, held, NTS_KEY_STRING).defined);
  assert(nts_string_eq(nts_value_reference(held), key));
  const size_t before_last_key_dies = nts_live_count();
  nts_value_release(held);
  assert(nts_live_count() == before_last_key_dies - (shares_backing ? 2u : 1u));
  nts_release(other);
  nts_release(key);
  nts_release(&map->header);
  assert(nts_live_count() == baseline);
}

int main(void) {
  for (Change change = DELETE_KEY; change <= CLEAR_TABLE; change++) {
    check_token_across(change, false);
    check_token_across(change, true);
  }
  check_substring_keys(2560, true);  /* 40 KiB of shared backing. */
  check_substring_keys(8192, false); /* 128 KiB for two short keys. */
  puts("all table entry token checks passed");
  return 0;
}
