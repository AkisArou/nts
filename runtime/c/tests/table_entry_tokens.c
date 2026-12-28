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

int main(void) {
  for (Change change = DELETE_KEY; change <= CLEAR_TABLE; change++) {
    check_token_across(change, false);
    check_token_across(change, true);
  }
  puts("all table entry token checks passed");
  return 0;
}
