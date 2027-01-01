/* Maps. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

NtsMap *nts_map_new(double kind) {
  return nts_map_alloc(&nts_desc_map, (uint32_t)kind, NTS_MAP_TAGGED);
}
NtsMap *nts_map_new_f64(double kind) {
  return nts_map_alloc(&nts_desc_map, (uint32_t)kind, NTS_MAP_F64_VALUES);
}
NtsMap *nts_set_new(double kind) {
  return nts_map_alloc(&nts_desc_map, (uint32_t)kind, NTS_SET_TAGGED);
}
NtsMap *nts_set_new_f64(double kind) {
  /* Whatever the static element type's kind, a raw Set's keys are numbers. */
  (void)kind;
  return nts_map_alloc(&nts_desc_map, NTS_KEY_NUMBER, NTS_SET_F64);
}
NtsMap *nts_table_new(double kind) {
  return nts_map_alloc(&nts_desc_table, (uint32_t)kind, NTS_MAP_TAGGED);
}

/* Dictionary prototype identity uses a table-specific bit in its header. A
 * copy gets a fresh header and therefore the ordinary Object prototype. */
enum { NTS_TABLE_NULL_PROTOTYPE = 1u };

NtsMap *nts_table_new_null_proto(double kind) {
  NtsMap *table = nts_table_new(kind);
  table->header.flags |= NTS_TABLE_NULL_PROTOTYPE;
  return table;
}

bool nts_table_has_null_proto(const NtsMap *table) {
  return (table->header.flags & NTS_TABLE_NULL_PROTOTYPE) != 0;
}

/* Whether `key` is of the sort the table's kind hashes and compares.
 *
 * The kind is chosen at the constructor from the table's static key type
 * (`key_kind_of` in lowering), and a view can widen that type: method
 * parameters are bivariant, so a `Map<string, number>` is a `Map<unknown,
 * unknown>`, and through that view a number may arrive as a key. A key the
 * kind cannot hash is one no entry can equal -- a narrow table holds only keys
 * that fit, and equal keys carry equal tags -- so a read answers "absent", and
 * a write widens the table first (`nts_map_widen`). The JVM's table does the
 * same (`NtsTable.eraseKeys`).
 *
 * An object key fits by any of the tags an object is erased with: a closure
 * is `FUNCTION` where the compiler knew and `OBJECT` where it did not
 * (`nts_tag_of_reference`), and identity is all a `REFERENCE` table reads. */
static inline __attribute__((always_inline)) bool
nts_map_fits(const NtsMap *map, NtsValue key) {
  uint32_t tag = nts_value_tag(key);
  switch (map->kind) {
  case NTS_KEY_STRING:
    return tag == NTS_TAG_STRING;
  case NTS_KEY_NUMBER:
    return tag == NTS_TAG_NUMBER;
  case NTS_KEY_REFERENCE:
    return tag == NTS_TAG_FUNCTION || tag == NTS_TAG_OBJECT;
  case NTS_KEY_SYMBOL:
    return tag == NTS_TAG_SYMBOL;
  case NTS_KEY_OBJC:
    return tag == NTS_TAG_HANDLE_OBJC;
  default:
    return true;
  }
}

static void nts_map_reindex(NtsMap *map);

/* A tagged key helper handed a raw number Set would read its doubles as
 * `NtsValue`s. The compiler rewrites a raw Set's allocation and every access
 * to it together (`hir::tables::layout`), so reaching one is a defect: named
 * under poison, free otherwise. */
static inline void nts_map_check_tagged_keys(const NtsMap *map,
                                             const char *helper) {
#if NTS_POISON
  if (map->layout == NTS_SET_F64) {
    fprintf(stderr, "nts: %s reached a raw number set\n", helper);
    abort();
  }
#else
  (void)map;
  (void)helper;
#endif
}

/* A table that a key of another sort is written to becomes erased: from here
 * on it hashes and compares every key by its tag, as a table created as
 * `Map<unknown, unknown>` does. A key's hash is the same in either
 * (`nts_hash_key`), so the entries keep theirs and the index stands.
 *
 * An Objective-C table is the exception, refused by name: its keys compare by
 * `-isEqual:`, which an erased table does not ask, so widening it would make
 * two equal strings two keys. */
static void nts_map_widen(NtsMap *map) {
  nts_map_check_tagged_keys(map, "nts_map_widen");
  if (map->kind == NTS_KEY_OBJC) {
    fflush(stdout);
    fputs("nts: refused at run time: a key that is not an Objective-C "
          "object, written to a table of them\n",
          stderr);
    abort();
  }
#if defined(NTS_POISON) && NTS_POISON
  for (uint32_t at = 0; at < map->used; at++) {
    if (map->hashes[at] != 0 &&
        map->hashes[at] !=
            NTS_MAP_TAG(
                nts_hash_key(nts_value_load(&map->keys[at]), NTS_KEY_ERASED))) {
      fprintf(stderr, NTS_REFUSED "a typed table's key hashes differently "
                                  "once the table is erased\n");
      abort();
    }
  }
#endif
  map->kind = NTS_KEY_ERASED;
}

/* The bytes a table's block holds, for its accounting. */
static size_t nts_map_value_width(uint8_t layout) {
  switch (layout) {
  case NTS_MAP_TAGGED:
    return sizeof(NtsValue);
  case NTS_MAP_F64_VALUES:
    return sizeof(double);
  default:
    return 0;
  }
}

static size_t nts_map_key_width(uint8_t layout) {
  return layout == NTS_SET_F64 ? sizeof(double) : sizeof(NtsValue);
}

static size_t nts_map_block_bytes(uint32_t capacity, uint8_t layout) {
  return (size_t)capacity *
             (nts_map_key_width(layout) + sizeof(NTS_MAP_HASH_TYPE) +
              nts_map_value_width(layout)) +
         nts_map_index_bytes(capacity);
}

static inline __attribute__((always_inline)) bool
nts_map_key_matches(const NtsMap *map, uint32_t at, NtsValue key,
                    const NtsUnits *text, NTS_MAP_HASH_TYPE hash,
                    uint32_t kind) {
  const NtsValue stored = nts_value_load(&map->keys[at]);
  const bool equal = text ? nts_key_eq_text(stored, *text, kind)
                          : nts_key_eq(stored, key, kind);
#if NTS_POISON
  if (equal && text) {
    assert(hash ==
           nts_hash_units((const NtsString *)nts_value_reference(stored)));
  }
#else
  (void)hash;
#endif
  return equal;
}

static inline __attribute__((always_inline)) int32_t
nts_map_probe_tiny(const NtsMap *map, NtsValue key, const NtsUnits *text,
                   NTS_MAP_HASH_TYPE hash, uint32_t kind) {
  uint32_t matches = nts_map_tiny_mask(map->hashes, NTS_MAP_TAG(hash));
  while (matches) {
    const uint32_t at = (uint32_t)__builtin_ctz(matches);
    if (nts_map_key_matches(map, at, key, text, hash, kind)) {
      return (int32_t)at;
    }
    matches &= matches - 1u;
  }
  return -1;
}

/* A host equality callback can change the table. Read its width again
 * after calling it, since the callback can grow the index across tiers. */
static __attribute__((noinline, cold)) int32_t
nts_map_probe_objc(const NtsMap *map, NtsValue key, NTS_MAP_HASH_TYPE hash,
                   uint32_t *insert_at) {
  if (map->slots == 0) {
    if (insert_at) {
      *insert_at = 0;
    }
    return -1;
  }
  const uint32_t mask = map->slots - 1u;
  uint32_t slot = hash & mask;
  uint32_t reuse = UINT32_MAX;
  bool narrow = nts_map_index_narrow(map->capacity);
  for (uint32_t step = 0; step < map->slots; step++) {
    const uint32_t id = nts_map_index_read(map->index, slot, narrow);
    if (id == NTS_MAP_EMPTY) {
      if (insert_at) {
        *insert_at = reuse == UINT32_MAX ? slot : reuse;
      }
      return -1;
    }
    if (id == nts_map_index_deleted(narrow)) {
      if (insert_at && reuse == UINT32_MAX) {
        reuse = slot;
      }
    } else if (map->hashes[id - 1u] == NTS_MAP_TAG(hash)) {
      if (nts_key_eq(nts_value_load(&map->keys[id - 1u]), key, NTS_KEY_OBJC)) {
        if (insert_at) {
          *insert_at = slot;
        }
        return (int32_t)id - 1;
      }
      narrow = nts_map_index_narrow(map->capacity);
    }
    slot = (slot + 1u) & mask;
  }
  if (insert_at) {
    *insert_at = reuse == UINT32_MAX ? 0u : reuse;
  }
  return -1;
}

/* Where `key` lives, or -1.
 *
 * `insert_at` receives the slot a fresh key would take: the first DELETED slot
 * on the chain if there was one, so that deleting and reinserting does not
 * make the table grow, and the terminating EMPTY otherwise. */
static __attribute__((noinline, cold)) int32_t nts_map_probe_after_delete(
    const NtsMap *map, NtsValue key, const NtsUnits *text,
    NTS_MAP_HASH_TYPE hash, uint32_t *insert_at, uint32_t kind, bool narrow,
    uint32_t slot);

static inline __attribute__((always_inline)) int32_t
nts_map_probe_width(const NtsMap *map, NtsValue key, const NtsUnits *text,
                    NTS_MAP_HASH_TYPE hash, uint32_t *insert_at, uint32_t kind,
                    bool narrow, bool after_delete, uint32_t removed_slot) {
  uint32_t mask = map->slots - 1u;
  uint32_t slot = (after_delete ? removed_slot + 1u : hash) & mask;
  /* The occupied slots, including tombstones, fit within used positions.
   * At least three quarters of the index is empty at either width. */
  for (;;) {
    uint32_t entry = nts_map_index_read(map->index, slot, narrow);
    if (entry == NTS_MAP_EMPTY) {
      if (insert_at && !after_delete) {
        *insert_at = slot;
      }
      return -1;
    }
    if (entry == nts_map_index_deleted(narrow)) {
      if (insert_at && !after_delete) {
        *insert_at = slot;
        return nts_map_probe_after_delete(map, key, text, hash, insert_at, kind,
                                          narrow, slot);
      }
    } else {
      uint32_t at = entry - 1u;
      if (map->hashes[at] != NTS_MAP_TAG(hash)) {
        slot = (slot + 1u) & mask;
        continue;
      }
      const NtsValue stored = nts_value_load(&map->keys[at]);
      if (text ? nts_key_eq_text(stored, *text, kind)
               : nts_key_eq(stored, key, kind)) {
#if NTS_POISON
        if (text) {
          assert(hash == nts_hash_units(
                             (const NtsString *)nts_value_reference(stored)));
        }
#endif
        if (insert_at) {
          *insert_at = slot;
        }
        return (int32_t)at;
      }
    }
    slot = (slot + 1u) & mask;
  }
}

static __attribute__((noinline, cold)) int32_t nts_map_probe_after_delete(
    const NtsMap *map, NtsValue key, const NtsUnits *text,
    NTS_MAP_HASH_TYPE hash, uint32_t *insert_at, uint32_t kind, bool narrow,
    uint32_t slot) {
  if (narrow)
    return nts_map_probe_width(map, key, text, hash, insert_at, kind, true,
                               true, slot);
  return nts_map_probe_width(map, key, text, hash, insert_at, kind, false, true,
                             slot);
}

static __attribute__((noinline, cold)) int32_t
nts_map_probe_wide(const NtsMap *map, NtsValue key, const NtsUnits *text,
                   NTS_MAP_HASH_TYPE hash, uint32_t *insert_at, uint32_t kind) {
  return nts_map_probe_width(map, key, text, hash, insert_at, kind, false,
                             false, 0);
}

static inline __attribute__((always_inline)) int32_t
nts_map_probe(const NtsMap *map, NtsValue key, const NtsUnits *text,
              NTS_MAP_HASH_TYPE hash, uint32_t *insert_at, uint32_t kind) {
  nts_map_check_tagged_keys(map, "a tagged key lookup");
  if (__builtin_expect(!text && kind == NTS_KEY_OBJC, 0)) {
    return nts_map_probe_objc(map, key, hash, insert_at);
  }
  if (!insert_at && kind != NTS_KEY_OBJC &&
      map->capacity == NTS_MAP_TINY_CAPACITY)
    return nts_map_probe_tiny(map, key, text, hash, kind);
  if (map->slots == 0) {
    if (insert_at) {
      *insert_at = 0;
    }
    return -1;
  }
  if (__builtin_expect(!nts_map_index_narrow(map->capacity), 0)) {
    return nts_map_probe_wide(map, key, text, hash, insert_at, kind);
  }
  return nts_map_probe_width(map, key, text, hash, insert_at, kind, true, false,
                             0);
}

static inline __attribute__((always_inline)) int32_t
nts_map_find(const NtsMap *map, NtsValue key, NTS_MAP_HASH_TYPE hash,
             uint32_t *insert_at, uint32_t kind) {
  return nts_map_probe(map, key, NULL, hash, insert_at, kind);
}

static inline bool nts_map_has_string_keys(const NtsMap *map) {
  return map->kind == NTS_KEY_STRING || map->kind == NTS_KEY_ERASED;
}

static inline __attribute__((always_inline)) int32_t nts_map_probe_substring(
    const NtsMap *map, const NtsString *source, uint64_t range,
    NTS_MAP_HASH_TYPE hash, uint32_t *slot) {
  if (!nts_map_has_string_keys(map)) {
    if (slot) {
      *slot = 0;
    }
    return -1;
  }
  NtsUnits text = nts_substring_units(source, range);
  return nts_map_probe(map, nts_value_of_undefined(), &text, hash, slot,
                       map->kind);
}

static inline __attribute__((always_inline)) int32_t nts_map_find_substring(
    const NtsMap *map, const NtsString *source, uint64_t range) {
  if (!nts_map_has_string_keys(map) || !map->capacity) {
    return -1;
  }
  NtsUnits text = nts_substring_units(source, range);
  return nts_map_probe(map, nts_value_of_undefined(), &text,
                       nts_hash_text(text), NULL, map->kind);
}

/* Grow the entry arrays and rebuild the index, keeping every entry where it is.
 *
 * # Why the holes are not dropped here
 *
 * They were, and it was wrong. A walk's whole state is an entry index, and
 * compaction renumbers entries -- so a `for (const v of s) { s.add(x); }` that
 * grew the table would leave the cursor pointing at a different entry than the
 * one it had reached, silently skipping or repeating elements.
 *
 * That is not a hypothetical shape. node visits an entry appended during a walk
 * (`x, k1, k2` for the loop in `nts_map_next`'s comment), so this is a pattern
 * the language defines rather than one nobody writes.
 *
 * Keeping the positions makes a cursor valid for as long as it exists, which is
 * what lets iteration be a number rather than an object with a registration
 * protocol. What it costs is that a hole is not reclaimed until `clear`: a
 * table inserted into and deleted from forever grows with its total insertions
 * rather than with what it holds. The fix when that matters is the one V8 uses
 * -- a list of live iterators, updated when the table compacts -- and it is a
 * real feature rather than a tweak to this function.
 */
static void nts_map_rehash(NtsMap *map) {
  nts_map_assert_index_bounds(map);
  /* At the wide tier four slots per entry must fit in the 32-bit slot
   * address carried in a cached entry. */
  if (map->used >= NTS_MAP_MAX_CAPACITY) {
    fprintf(stderr, "nts: a map cannot hold more than %u entries\n",
            (unsigned)NTS_MAP_MAX_CAPACITY);
    abort();
  }
  /* The holes keep their positions. The initial capacity and its
   * successors are powers of two, as is the index length. */
  uint32_t wanted = map->used * 2u;
  if (wanted < NTS_MAP_TINY_CAPACITY) {
    wanted = NTS_MAP_TINY_CAPACITY;
  }
  if (wanted > NTS_MAP_MAX_CAPACITY) {
    wanted = NTS_MAP_MAX_CAPACITY;
  }

  /* One block, sliced, rather than four.
   *
   * The arrays are allocated and freed together and always have been -- they
   * are the same table -- so nothing was buying separate `malloc`s except the
   * code being written that way. A table of seventeen entries grows three
   * times, and `tooling/memory/cases/map-and-set` counted 3 blocks a rehash
   * for a `Map` and 2 for a `Set`: seventeen allocations for two containers.
   *
   * `keys` first, so the block's base is what `free` is given. A key is a
   * sixteen-byte `NtsValue` or an eight-byte double, so `values` and then
   * `index` are aligned by construction. The index uses sixteen bytes per
   * entry of capacity, so the hash column after it is aligned too. */
  size_t key_width = nts_map_key_width(map->layout);
  size_t value_width = nts_map_value_width(map->layout);
  if ((uint64_t)wanted * (key_width + value_width + sizeof(NTS_MAP_HASH_TYPE) +
                          NTS_MAP_INDEX_BYTES_PER_ENTRY) >
      SIZE_MAX) {
    fprintf(stderr, "nts: out of address space growing a map\n");
    abort();
  }
  size_t key_bytes = (size_t)wanted * key_width;
  size_t value_bytes = (size_t)wanted * value_width;
  size_t index_bytes = nts_map_index_bytes(wanted);
  size_t hash_bytes = (size_t)wanted * sizeof(NTS_MAP_HASH_TYPE);
  unsigned char *block = (unsigned char *)nts_side_alloc(
      key_bytes + value_bytes + index_bytes + hash_bytes);
  if (!block) {
    fprintf(stderr, "nts: out of memory growing a map\n");
    abort();
  }
  void *keys = block;
  void *values = block + key_bytes;
  void *index = block + key_bytes + value_bytes;
  NTS_MAP_HASH_TYPE *hashes =
      (NTS_MAP_HASH_TYPE *)(void *)(block + key_bytes + value_bytes +
                                    index_bytes);
  /* Counted, which they were not.
   *
   * `nts_note_allocation` says "objects, arrays, strings and maps all come
   * through it", and a map's *header* did while the blocks holding its actual
   * contents did not -- so `tooling/memory`'s allocation column showed `1` for
   * a table of any size, and could not have shown otherwise. */
  nts_note_allocation();

  /* Every entry at the index it already had, holes included, with its hash. */
  uint32_t out = map->used;
  if (wanted == NTS_MAP_TINY_CAPACITY) {
    memset(hashes, 0, hash_bytes);
  }
  if (out) {
    memcpy(keys, map->keys, (size_t)out * key_width);
    memcpy(hashes, map->hashes, (size_t)out * sizeof(NTS_MAP_HASH_TYPE));
  }
  if (out && value_width) {
    memcpy(values, map->values, (size_t)out * value_width);
  }

  nts_env->bytes_held += nts_map_block_bytes(wanted, map->layout);
  if (map->keys) {
    nts_env->bytes_held -= nts_map_block_bytes(map->capacity, map->layout);
    /* Paired with the one above, or `nts_live_count` -- which is
     * `allocated - reclaimed` -- would read every grown table as a leak. */
    nts_env->reclaimed++;
    /* `keys` is the block: the other columns point into it. */
    nts_side_free(map->keys, "a table");
  }
  /* A raw layout's doubles are first written through `nts_map_number_values`
   * or `nts_set_number_keys`, which gives the column its effective type. */
  map->keys = (NtsValue *)keys;
  map->values = value_width ? (NtsValue *)values : NULL;
  map->index = index;
  map->hashes = hashes;
  map->capacity = wanted;
  map->slots = wanted * nts_map_slots_per_entry(wanted);
  map->used = out;
  nts_map_reindex(map);
}

static inline __attribute__((always_inline)) uint32_t nts_map_empty_slot(
    const void *index, uint32_t mask, NTS_MAP_HASH_TYPE hash, bool narrow) {
  uint32_t slot = hash & mask;
  while (nts_map_index_read(index, slot, narrow) != NTS_MAP_EMPTY) {
    slot = (slot + 1u) & mask;
  }
  return slot;
}

/* The index rebuilt from the live entries' cached hashes. */
static inline __attribute__((always_inline)) void
nts_map_place_entries(NtsMap *map, bool narrow) {
  void *index = map->index;
  const uint32_t mask = map->slots - 1u;
  for (uint32_t at = 0; at < map->used; at++) {
    const NTS_MAP_HASH_TYPE hash = map->hashes[at];
    if (hash == 0) {
      continue;
    }
    const uint32_t slot = nts_map_empty_slot(index, mask, hash, narrow);
    nts_map_index_write(index, slot, at + 1u, narrow);
  }
}

static void nts_map_reindex(NtsMap *map) {
  nts_map_assert_index_bounds(map);
  memset(map->index, 0, nts_map_index_bytes(map->capacity));
  if (nts_map_index_narrow(map->capacity)) {
    nts_map_place_entries(map, true);
  } else {
    nts_map_place_entries(map, false);
  }
  map->generation++;
  nts_map_assert_rebuilt_index(map);
}

/* A raw layout's value column (`NTS_MAP_F64_VALUES`), the one place `values`
 * is read as doubles. The column lives in `nts_side_alloc` memory, whose
 * effective type is `double` from its first write; on such a map nothing reads
 * or writes it as an `NtsValue`, which the tagged helpers check under
 * `NTS_POISON`. */
static inline double *nts_map_number_values(const NtsMap *map) {
  return (double *)(void *)map->values;
}

/* A tagged helper handed a raw number table would read its doubles as
 * `NtsValue`s. The compiler rewrites a raw table's allocation and every access
 * to it together (`hir::tables::layout`), so reaching one is a defect: named
 * under poison, free otherwise. */
static inline void nts_map_check_tagged(const NtsMap *map, const char *helper) {
#if NTS_POISON
  if (map->layout == NTS_MAP_F64_VALUES) {
    fprintf(stderr, "nts: %s reached a raw number map\n", helper);
    abort();
  }
#else
  (void)map;
  (void)helper;
#endif
}

/* `map.get(k)`, and `undefined` when there is no such key.
 *
 * The slot is returned whole. A map may legitimately hold `undefined` as a
 * value, so this cannot distinguish "absent" from "present and undefined" --
 * and neither can JavaScript's, which is why `has` exists. */
/* What a table hands back is the *caller's*, so a reference in it is retained.
 *
 * A parameter is borrowed and a call's result is owned, and an erased value is
 * counted like any other -- the compiler releases what `get` returned when the
 * temporary dies. Returning the slot unchanged handed out a count nobody had
 * taken, so reading one key five times released the value five times while the
 * table still held it.
 *
 * The same for the two cursor reads below: a `for...of` over a table reads a
 * key and a value per step and gives each back at the end of the step. */
/* `get`, `has`, `set` and `add` are inlined, and `nts_map_rehash` is not.
 *
 * That split is the whole of it. A lookup is a hash, a masked index and a probe
 * that almost always hits on the first slot -- twenty or so instructions, with
 * `nts_map_find` and `nts_hash_key` already folded into them -- so out of line
 * the call was a third of the cost of the thing it called. Growing is a
 * `malloc`, a copy and a reinsert of every entry, it happens log n times, and
 * it stays where it is: `nts_map_rehash` is 15.6% of the benchmark as a call
 * and would be far more as a copy at every `set`.
 *
 * `benches/cases/map-and-set` walked down as each went in: 6.82us with none of
 * them, 6.12 with `get` and `has`, 5.53 with `set`, 5.35 with `add`. That is
 * 1.35x bun to 1.01x, and 0.72x `std::unordered_map` to 0.56x. */
/* # Two halves to every keyed call
 *
 * A call whose kind is the table's has its static type's promise that the key
 * fits, and runs the `_as` body with that kind: a constant once inlined, so
 * what is left is one compare of `map->kind` and the one hash and comparison
 * the kind names. A call whose kind is not -- a view widened the key type --
 * takes the `_unpromised` half, out of line: it asks the key
 * (`nts_map_fits`), and runs the same body with the table's own kind.
 *
 * Measured before it was built, with each benchmark's kind forced constant in
 * the runtime: map-and-set 0.90x, the word counts 0.89-0.95x, str-map-keys
 * 0.89x, symbol-keyed-map 0.94x (C and LLVM, 2026-10-23). */
static inline NtsValue nts_map_value_or_undefined(const NtsMap *map,
                                                  int32_t at) {
  if (at < 0 || !map->values) {
    return nts_value_of_undefined();
  }
  nts_value_retain(nts_value_load(&map->values[at]));
  return nts_value_load(&map->values[at]);
}

static inline __attribute__((always_inline)) NtsValue
nts_map_get_as(const NtsMap *map, NtsValue key, uint32_t kind) {
  nts_map_check_tagged(map, "nts_map_get");
  return nts_map_value_or_undefined(
      map, nts_map_find(map, key, nts_hash_key(key, kind), 0, kind));
}

static NTS_NOINLINE NtsValue nts_map_get_unpromised(const NtsMap *map,
                                                    NtsValue key) {
  if (!nts_map_fits(map, key)) {
    return nts_value_of_undefined();
  }
  return nts_map_get_as(map, key, map->kind);
}

__attribute__((always_inline)) NtsValue nts_map_get(const NtsMap *map,
                                                    NtsValue key,
                                                    uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0)) {
    return nts_map_get_unpromised(map, key);
  }
  return nts_map_get_as(map, key, kind);
}

static inline NtsOptionalF64 nts_map_number_at(const NtsMap *map, int32_t at) {
  if (at < 0) {
    return (NtsOptionalF64){0};
  }
  return (NtsOptionalF64){.payload = nts_map_number_values(map)[at],
                          .defined = true};
}

static NTS_NOINLINE NtsOptionalF64 nts_map_get_f64_unpromised(const NtsMap *map,
                                                              NtsValue key) {
  if (!nts_map_fits(map, key)) {
    return (NtsOptionalF64){0};
  }
  return nts_map_number_at(
      map, nts_map_find(map, key, nts_hash_key(key, map->kind), 0, map->kind));
}

__attribute__((always_inline)) NtsOptionalF64 nts_map_get_f64(const NtsMap *map,
                                                              NtsValue key,
                                                              uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0)) {
    return nts_map_get_f64_unpromised(map, key);
  }
  return nts_map_number_at(
      map, nts_map_find(map, key, nts_hash_key(key, kind), 0, kind));
}

static NTS_NOINLINE bool nts_map_has_unpromised(const NtsMap *map,
                                                NtsValue key) {
  return nts_map_fits(map, key) &&
         nts_map_find(map, key, nts_hash_key(key, map->kind), 0, map->kind) >=
             0;
}

__attribute__((always_inline)) bool nts_map_has(const NtsMap *map, NtsValue key,
                                                uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0)) {
    return nts_map_has_unpromised(map, key);
  }
  return nts_map_find(map, key, nts_hash_key(key, kind), 0, kind) >= 0;
}

__attribute__((always_inline)) NtsValue nts_map_get_substring(
    const NtsMap *map, const NtsString *source, uint64_t range) {
  nts_map_check_tagged(map, "nts_map_get_substring");
  return nts_map_value_or_undefined(map,
                                    nts_map_find_substring(map, source, range));
}

__attribute__((always_inline)) NtsOptionalF64 nts_map_get_substring_f64(
    const NtsMap *map, const NtsString *source, uint64_t range) {
  return nts_map_number_at(map, nts_map_find_substring(map, source, range));
}

__attribute__((always_inline)) bool
nts_map_has_substring(const NtsMap *map, const NtsString *source,
                      uint64_t range) {
  return nts_map_find_substring(map, source, range) >= 0;
}

int32_t nts_table_membership(NtsValue receiver, NtsValue key) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(receiver))) {
    return -1;
  }
  const NtsHeader *object = nts_value_reference(receiver);
  if (!object || object->descriptor != &nts_desc_table) {
    return -1;
  }
  return nts_map_has((const NtsMap *)object, key, NTS_KEY_ERASED) ? 1 : 0;
}

/* `map.set(k, v)` / `set.add(v)`, returning the collection, which is what both
 * evaluate to in JavaScript. */
/* `Map.prototype.set` step 6: "If key is -0, set key to +0."
 *
 * The normalization is at *insertion*, not at comparison, and the difference
 * is observable -- `m.set(-0, 1)` then `[...m.keys()][0]` is `+0` in node, so
 * storing the key as written would be wrong even though every lookup would
 * still find it. Transcribed from the oracle rather than reasoned about: the
 * first version kept the key it was given and node disagreed. */
static NtsValue nts_map_normalize(NtsValue key) {
  if (nts_value_tag(key) == NTS_TAG_NUMBER && nts_value_number(key) == 0.0) {
    return nts_value_of_number(0.0);
  }
  return key;
}

/* Hand back the table that was passed in, *borrowed*. `nts_array_same`'s twin,
 * and under the same convention for the same reason.
 *
 * The retain this used to do was covering a real crash: `stringKeys` released
 * the same `NtsMap` four times, once for the map and once for each `set` that
 * returned it. It had been that way since `Map` landed, and every gate reported
 * `examples/map-and-set` as agreeing on every case, because the driver
 * segfaulted before flushing a single line and "agreed" did not ask whether
 * anything had been checked.
 *
 * The count is balanced at the caller now -- see `nts_array_same` -- which is
 * the end of it a `set` in a loop can be free at. */
static NtsMap *nts_map_same(NtsMap *map) { return map; }

/* A present key's new value. The key stays as it was -- `set` replaces the
 * value and not the key, which is observable for `-0` against `+0`. */
static inline __attribute__((always_inline)) void
nts_map_overwrite(NtsMap *map, int32_t at, NtsValue value) {
  nts_map_check_tagged(map, "nts_map_set");
  if (map->values) {
    if (NTS_TAG_IS_POINTER(nts_value_tag(value))) {
      map->holds |= NTS_MAP_HOLDS_VALUES;
    }
    nts_value_retain(value);
    nts_value_release(nts_value_load(&map->values[at]));
    map->values[at] = value;
  }
}

/* Commit a fresh entry's index slot and hash after storing its key, in the
 * key column's layout, and its value. At this point the caller has found the
 * slot and made room for one more entry. */
static inline __attribute__((always_inline)) void
nts_map_record_insert(NtsMap *map, uint32_t slot, NTS_MAP_HASH_TYPE hash,
                      uint8_t holds) {
  nts_map_assert_fresh_slot(map, slot);
  map->holds |= holds;
  map->hashes[map->used] = NTS_MAP_TAG(hash);
  nts_map_index_write(map->index, slot, map->used + 1u,
                      nts_map_index_narrow(map->capacity));
  map->used++;
  map->header.length++;
  map->generation++;
  nts_map_assert_index_bounds(map);
}

static inline __attribute__((always_inline)) void
nts_map_insert_at(NtsMap *map, NtsValue key, NtsValue value, uint32_t slot,
                  NTS_MAP_HASH_TYPE hash, bool owned_key) {
  nts_map_check_tagged(map, "nts_map_set");
  nts_map_assert_fresh_slot(map, slot);
  if (!owned_key) {
    nts_value_retain(key);
  }
  if (map->values) {
    nts_value_retain(value);
    map->values[map->used] = value;
  }
  uint8_t holds =
      (NTS_TAG_IS_POINTER(nts_value_tag(key)) ? NTS_MAP_HOLDS_KEYS : 0u) |
      (map->values && NTS_TAG_IS_POINTER(nts_value_tag(value))
           ? NTS_MAP_HOLDS_VALUES
           : 0u);
  map->keys[map->used] = key;
  nts_map_record_insert(map, slot, hash, holds);
}

static inline __attribute__((always_inline)) void
nts_map_insert_f64_at(NtsMap *map, NtsValue key, double value, uint32_t slot,
                      NTS_MAP_HASH_TYPE hash, bool owned_key) {
  nts_map_assert_fresh_slot(map, slot);
  if (!owned_key) {
    nts_value_retain(key);
  }
  nts_map_number_values(map)[map->used] = value;
  uint8_t holds =
      NTS_TAG_IS_POINTER(nts_value_tag(key)) ? NTS_MAP_HOLDS_KEYS : 0u;
  map->keys[map->used] = key;
  nts_map_record_insert(map, slot, hash, holds);
}

/* A key a table of `kind` stores: -0 as +0, which only a number can be. */
static inline __attribute__((always_inline)) NtsValue
nts_map_stored(NtsValue key, uint32_t kind) {
  return kind == NTS_KEY_NUMBER || kind == NTS_KEY_ERASED
             ? nts_map_normalize(key)
             : key;
}

static NTS_NOINLINE __attribute__((cold)) uint32_t
nts_map_grow_for_insert(NtsMap *map, NTS_MAP_HASH_TYPE hash) {
  nts_map_rehash(map);
  /* The first lookup established absence. Rebuilding the index removed the
   * deleted slots, so the first empty slot is where this key goes. */
  const uint32_t mask = map->slots - 1u;
  if (nts_map_index_narrow(map->capacity)) {
    return nts_map_empty_slot(map->index, mask, hash, true);
  }
  return nts_map_empty_slot(map->index, mask, hash, false);
}

/* Find a key, growing only for a fresh insertion that needs room. The key
 * has already been normalized. A miss gives its insertion slot. */
static inline __attribute__((always_inline)) int32_t
nts_map_find_for_write(NtsMap *map, NtsValue key, NTS_MAP_HASH_TYPE hash,
                       uint32_t *slot, uint32_t kind) {
  int32_t at = nts_map_find(map, key, hash, slot, kind);
  if (at < 0 && map->used == map->capacity) {
    *slot = nts_map_grow_for_insert(map, hash);
  }
  return at;
}

static inline __attribute__((always_inline)) NtsMap *
nts_map_set_as(NtsMap *map, NtsValue key, NtsValue value, uint32_t kind) {
  key = nts_map_stored(key, kind);
  NTS_MAP_HASH_TYPE hash = nts_hash_key(key, kind);
  uint32_t slot = 0;
  int32_t at = nts_map_find_for_write(map, key, hash, &slot, kind);
  if (at >= 0) {
    nts_map_overwrite(map, at, value);
  } else {
    nts_map_insert_at(map, key, value, slot, hash, false);
  }
  return nts_map_same(map);
}

static inline __attribute__((always_inline)) NtsMap *
nts_map_set_f64_as(NtsMap *map, NtsValue key, double value, uint32_t kind) {
  key = nts_map_stored(key, kind);
  NTS_MAP_HASH_TYPE hash = nts_hash_key(key, kind);
  uint32_t slot = 0;
  int32_t at = nts_map_find_for_write(map, key, hash, &slot, kind);
  if (at >= 0) {
    nts_map_number_values(map)[at] = value;
  } else {
    nts_map_insert_f64_at(map, key, value, slot, hash, false);
  }
  return nts_map_same(map);
}

static NTS_NOINLINE NtsMap *nts_map_set_unpromised(NtsMap *map, NtsValue key,
                                                   NtsValue value) {
  if (!nts_map_fits(map, key)) {
    nts_map_widen(map);
  }
  return nts_map_set_as(map, key, value, map->kind);
}

__attribute__((always_inline)) NtsMap *
nts_map_set(NtsMap *map, NtsValue key, NtsValue value, uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0)) {
    return nts_map_set_unpromised(map, key, value);
  }
  return nts_map_set_as(map, key, value, kind);
}

/* The native compiler's closed-literal data format (hir/literal_data/trees.rs).
 * Keys retain source insertion order and use the ordinary map insertion path.
 * Each child is newly allocated, and its initial count moves to its parent. */
typedef struct {
  const unsigned char *next;
  const NtsString *const *strings;
  const NtsDescriptor *const *descriptors;
  const uint32_t *keys;
} NtsLiteralReader;

enum NtsLiteralKind {
  NTS_LITERAL_UNDEFINED,
  NTS_LITERAL_NULL,
  NTS_LITERAL_FALSE,
  NTS_LITERAL_TRUE,
  NTS_LITERAL_INTEGER,
  NTS_LITERAL_NUMBER,
  NTS_LITERAL_STRING,
  NTS_LITERAL_ARRAY,
  NTS_LITERAL_TABLE,
  NTS_LITERAL_RECORD,
  NTS_LITERAL_FUNCTION_RECORD
};

enum NtsLiteralStorage {
  NTS_LITERAL_VALUE,
  NTS_LITERAL_REFERENCE,
  NTS_LITERAL_BOOL,
  NTS_LITERAL_I8,
  NTS_LITERAL_I16,
  NTS_LITERAL_I32,
  NTS_LITERAL_I64,
  NTS_LITERAL_F32,
  NTS_LITERAL_F64
};

static inline uint32_t nts_literal_word(NtsLiteralReader *reader) {
  uint32_t word;
  memcpy(&word, reader->next, sizeof word);
  reader->next += sizeof word;
#if __BYTE_ORDER__ == __ORDER_BIG_ENDIAN__
  word = __builtin_bswap32(word);
#endif
  return word;
}

static inline uint64_t nts_literal_quad(NtsLiteralReader *reader) {
  uint64_t word;
  memcpy(&word, reader->next, sizeof word);
  reader->next += sizeof word;
#if __BYTE_ORDER__ == __ORDER_BIG_ENDIAN__
  word = __builtin_bswap64(word);
#endif
  return word;
}

static NtsValue nts_literal_read(NtsLiteralReader *reader);

static inline void nts_literal_store(void *into, unsigned char storage,
                                     NtsValue value) {
  switch (storage) {
  case NTS_LITERAL_VALUE:
    *(NtsValue *)into = value;
    return;
  case NTS_LITERAL_REFERENCE: {
    NtsHeader *reference = nts_value_reference(value);
    memcpy(into, &reference, sizeof reference);
    return;
  }
  case NTS_LITERAL_BOOL: {
    bool boolean = nts_value_boolean(value);
    memcpy(into, &boolean, sizeof boolean);
    return;
  }
  case NTS_LITERAL_I8: {
    uint8_t integer = (uint8_t)value.payload;
    memcpy(into, &integer, sizeof integer);
    return;
  }
  case NTS_LITERAL_I16: {
    uint16_t integer = (uint16_t)value.payload;
    memcpy(into, &integer, sizeof integer);
    return;
  }
  case NTS_LITERAL_I32: {
    uint32_t integer = (uint32_t)value.payload;
    memcpy(into, &integer, sizeof integer);
    return;
  }
  case NTS_LITERAL_I64:
  case NTS_LITERAL_F64:
    memcpy(into, &value.payload, sizeof value.payload);
    return;
  case NTS_LITERAL_F32: {
    float number = (float)nts_value_number(value);
    memcpy(into, &number, sizeof number);
    return;
  }
  }
  __builtin_unreachable();
}

static NtsArray *nts_literal_array(NtsLiteralReader *reader) {
  const NtsDescriptor *descriptor =
      reader->descriptors[nts_literal_word(reader)];
  uint32_t count = nts_literal_word(reader);
  unsigned char storage = *reader->next++;
  NtsArray *array = nts_array_new(descriptor, count);
  if (storage == NTS_LITERAL_VALUE) {
    NtsValue *items = NTS_ITEMS(array, NtsValue);
    for (uint32_t at = 0; at < count; ++at) {
      items[at] = nts_literal_read(reader);
    }
  } else {
    unsigned char *items = NTS_ITEMS(array, unsigned char);
    for (uint32_t at = 0; at < count; ++at) {
      nts_literal_store(items, storage, nts_literal_read(reader));
      items += descriptor->size;
    }
  }
  return array;
}

static NtsMap *nts_literal_table(NtsLiteralReader *reader) {
  const uint32_t *keys = reader->keys + nts_literal_word(reader);
  uint32_t count = *keys++;
  NtsMap *table = nts_table_new(NTS_KEY_STRING);
  for (uint32_t at = 0; at < count; ++at) {
    NtsValue key = nts_value_of_reference(
        (NtsHeader *)reader->strings[keys[at]], NTS_TAG_STRING);
    bool owned = *reader->next >= NTS_LITERAL_ARRAY;
    NtsValue value = nts_literal_read(reader);
    nts_map_set(table, key, value, NTS_KEY_STRING);
    if (owned) {
      nts_release(nts_value_reference(value));
    }
  }
  return table;
}

static NtsHeader *nts_literal_record(NtsLiteralReader *reader) {
  const NtsDescriptor *descriptor =
      reader->descriptors[nts_literal_word(reader)];
  uint32_t count = nts_literal_word(reader);
  NtsHeader *object = nts_object_new(descriptor);
  for (uint32_t at = 0; at < count; ++at) {
    uint32_t offset = nts_literal_word(reader);
    unsigned char storage = *reader->next++;
    nts_literal_store((unsigned char *)object + offset, storage,
                      nts_literal_read(reader));
  }
  return object;
}

static NtsValue nts_literal_read(NtsLiteralReader *reader) {
  switch (*reader->next++) {
  case NTS_LITERAL_UNDEFINED:
    return nts_value_of_undefined();
  case NTS_LITERAL_NULL:
    return nts_value_of_null();
  case NTS_LITERAL_FALSE:
    return nts_value_of_boolean(false);
  case NTS_LITERAL_TRUE:
    return nts_value_of_boolean(true);
  case NTS_LITERAL_INTEGER:
    return (NtsValue){0, nts_literal_quad(reader)};
  case NTS_LITERAL_NUMBER:
    return (NtsValue){NTS_TAG_NUMBER, nts_literal_quad(reader)};
  case NTS_LITERAL_STRING:
    return nts_value_of_reference(
        (NtsHeader *)reader->strings[nts_literal_word(reader)], NTS_TAG_STRING);
  case NTS_LITERAL_ARRAY:
    return nts_value_of_reference((NtsHeader *)nts_literal_array(reader),
                                  NTS_TAG_OBJECT);
  case NTS_LITERAL_TABLE:
    return nts_value_of_reference((NtsHeader *)nts_literal_table(reader),
                                  NTS_TAG_OBJECT);
  case NTS_LITERAL_RECORD:
    return nts_value_of_reference(nts_literal_record(reader), NTS_TAG_OBJECT);
  case NTS_LITERAL_FUNCTION_RECORD:
    return nts_value_of_reference(nts_literal_record(reader), NTS_TAG_FUNCTION);
  }
  __builtin_unreachable();
}

NtsHeader *nts_literal_tree(const unsigned char *bytes,
                            const NtsString *const *strings,
                            const NtsDescriptor *const *descriptors,
                            const uint32_t *keys) {
  NtsLiteralReader reader = {bytes, strings, descriptors, keys};
  return nts_value_reference(nts_literal_read(&reader));
}

static NTS_NOINLINE NtsMap *
nts_map_set_f64_unpromised(NtsMap *map, NtsValue key, double value) {
  if (!nts_map_fits(map, key)) {
    nts_map_widen(map);
  }
  return nts_map_set_f64_as(map, key, value, map->kind);
}

__attribute__((always_inline)) NtsMap *
nts_map_set_f64(NtsMap *map, NtsValue key, double value, uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0)) {
    return nts_map_set_f64_unpromised(map, key, value);
  }
  return nts_map_set_f64_as(map, key, value, kind);
}

/* A current token's low word is the hit position or the complemented
 * insertion slot. Both occupy the nonnegative int32_t range before encoding. */
static inline uint64_t nts_map_entry_of(const NtsMap *map, int32_t at,
                                        uint32_t slot) {
  const uint32_t payload = at >= 0 ? (uint32_t)at : ~slot;
  return ((uint64_t)map->generation << 32) | payload;
}

static inline uint64_t nts_map_entry_stale(const NtsMap *map) {
  return (uint64_t)~map->generation << 32;
}

static inline bool nts_map_entry_current(const NtsMap *map, uint64_t entry) {
  return (uint32_t)(entry >> 32) == map->generation;
}

static inline int32_t nts_map_entry_index(uint64_t entry) {
  return (int32_t)(uint32_t)entry;
}

__attribute__((always_inline)) uint64_t nts_map_entry(const NtsMap *map,
                                                      NtsValue key,
                                                      uint32_t kind) {
  if (__builtin_expect(map->kind != kind || kind == NTS_KEY_OBJC, 0)) {
    return nts_map_entry_stale(map);
  }
  uint32_t slot = 0;
  const int32_t at =
      nts_map_find(map, key, nts_hash_key(key, kind), &slot, kind);
  return nts_map_entry_of(map, at, slot);
}

/* `nts_map_get` through an entry, retaining what it hands back as that does. A
 * current hit reads the saved position directly. */
__attribute__((always_inline)) NtsValue nts_map_entry_get(const NtsMap *map,
                                                          uint64_t entry,
                                                          NtsValue key,
                                                          uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0)) {
    return nts_map_get_unpromised(map, key);
  }
  if (!nts_map_entry_current(map, entry)) {
    return nts_map_get_as(map, key, kind);
  }
  nts_map_check_tagged(map, "nts_map_entry_get");
  return nts_map_value_or_undefined(map, nts_map_entry_index(entry));
}

/* `nts_map_set` through an entry: the value overwritten in place, or a fresh
 * key stored at the slot the lookup found, with no second hash or probe. A
 * stale entry, or a table that must grow first, takes `nts_map_set` itself. */
__attribute__((always_inline)) NtsMap *
nts_map_entry_set(NtsMap *map, uint64_t entry, NtsValue key, NtsValue value,
                  uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0)) {
    return nts_map_set_unpromised(map, key, value);
  }
  if (!nts_map_entry_current(map, entry)) {
    return nts_map_set_as(map, key, value, kind);
  }
  const int32_t at = nts_map_entry_index(entry);
  if (at >= 0) {
    nts_map_overwrite(map, at, value);
    return nts_map_same(map);
  }
  if (map->used == map->capacity) {
    return nts_map_set_as(map, key, value, kind);
  }
  /* A fresh key, so its hash is taken again: the entry has room for the slot
   * and not for it, and the insertion is the rarer half of an update. */
  key = nts_map_stored(key, kind);
  nts_map_insert_at(map, key, value, ~(uint32_t)entry, nts_hash_key(key, kind),
                    false);
  return nts_map_same(map);
}

__attribute__((always_inline)) NtsOptionalF64 nts_map_entry_get_f64(
    const NtsMap *map, uint64_t entry, NtsValue key, uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0) ||
      !nts_map_entry_current(map, entry)) {
    return nts_map_get_f64(map, key, kind);
  }
  return nts_map_number_at(map, nts_map_entry_index(entry));
}

__attribute__((always_inline)) NtsMap *
nts_map_entry_set_f64(NtsMap *map, uint64_t entry, NtsValue key, double value,
                      uint32_t kind) {
  if (__builtin_expect(map->kind != kind, 0) ||
      !nts_map_entry_current(map, entry)) {
    return nts_map_set_f64(map, key, value, kind);
  }
  const int32_t at = nts_map_entry_index(entry);
  if (at >= 0) {
    nts_map_number_values(map)[at] = value;
    return nts_map_same(map);
  }
  if (map->used == map->capacity) {
    return nts_map_set_f64_as(map, key, value, kind);
  }
  key = nts_map_stored(key, kind);
  nts_map_insert_f64_at(map, key, value, ~(uint32_t)entry,
                        nts_hash_key(key, kind), false);
  return nts_map_same(map);
}

__attribute__((always_inline)) uint64_t
nts_map_entry_substring(const NtsMap *map, const NtsString *source,
                        uint64_t range, NTS_MAP_HASH_TYPE hash) {
  if (!nts_map_has_string_keys(map)) {
    return nts_map_entry_stale(map);
  }
  uint32_t slot;
  const int32_t at = nts_map_probe_substring(map, source, range, hash, &slot);
  return nts_map_entry_of(map, at, slot);
}

static inline __attribute__((always_inline)) int32_t nts_map_substring_index(
    const NtsMap *map, uint64_t entry, const NtsString *source, uint64_t range,
    NTS_MAP_HASH_TYPE hash) {
  return nts_map_entry_current(map, entry)
             ? nts_map_entry_index(entry)
             : nts_map_probe_substring(map, source, range, hash, NULL);
}

__attribute__((always_inline)) NtsValue nts_map_entry_get_substring(
    const NtsMap *map, uint64_t entry, const NtsString *source, uint64_t range,
    NTS_MAP_HASH_TYPE hash) {
  nts_map_check_tagged(map, "nts_map_entry_get_substring");
  return nts_map_value_or_undefined(
      map, nts_map_substring_index(map, entry, source, range, hash));
}

__attribute__((always_inline)) NtsOptionalF64 nts_map_entry_get_substring_f64(
    const NtsMap *map, uint64_t entry, const NtsString *source, uint64_t range,
    NTS_MAP_HASH_TYPE hash) {
  return nts_map_number_at(
      map, nts_map_substring_index(map, entry, source, range, hash));
}

static NTS_NOINLINE int32_t nts_map_substring_reprobe(NtsMap *map,
                                                      const NtsString *source,
                                                      uint64_t range,
                                                      NTS_MAP_HASH_TYPE hash,
                                                      uint32_t *slot) {
  if (!nts_map_has_string_keys(map)) {
    nts_map_widen(map);
  }
  return nts_map_probe_substring(map, source, range, hash, slot);
}

/* A current miss already found its insertion slot. A stale entry needs
 * a fresh probe. Both retain the range and hash prepared by the lookup. */
static inline __attribute__((always_inline)) int32_t
nts_map_substring_slot_for_write(NtsMap *map, uint64_t entry,
                                 const NtsString *source, uint64_t range,
                                 NTS_MAP_HASH_TYPE hash, uint32_t *slot) {
  int32_t at;
  if (nts_map_entry_current(map, entry)) {
    at = nts_map_entry_index(entry);
    if (at < 0)
      *slot = ~(uint32_t)entry;
  } else {
    at = nts_map_substring_reprobe(map, source, range, hash, slot);
  }
  if (at < 0 && map->used == map->capacity) {
    *slot = nts_map_grow_for_insert(map, hash);
  }
  return at;
}

static NTS_NOINLINE NtsValue nts_map_substring_key(const NtsString *source,
                                                   uint64_t range,
                                                   NTS_MAP_HASH_TYPE hash) {
  const uint32_t start = nts_substring_start(range);
  const uint32_t length = nts_substring_length(range);
  const uint32_t end = start + length;
  NtsString *key;
  if (length <= 1u) {
    key = nts_str_range(NULL, source, start, end);
  } else {
    const size_t width = (source->flags & NTS_TWO_BYTE) ? 2u : 1u;
    const size_t bytes = (size_t)length * width;
    const uint32_t facts = nts_str_range_facts(source, start, end);
    if (nts_str_fits_slice_class(bytes, width)) {
      key = width == 1u ? nts_str_copy_short(source, start, length, facts)
                        : nts_str_copy_range(NULL, source, start, end, facts);
    } else {
      const NtsString *owner = nts_str_slice_owner(source);
      if (nts_str_can_slice(owner, bytes)) {
        NtsStringSlice *out =
            (NtsStringSlice *)nts_alloc(sizeof(NtsStringSlice));
        const uintptr_t count = nts_fresh_count();
        const uint32_t flags = (source->flags & NTS_TWO_BYTE) | facts |
                               NTS_STRING_SLICE |
                               (count != NTS_IMMORTAL ? NTS_HASHED : 0u);
        out->header = (NtsHeader){source->descriptor, count, flags, length};
        nts_hash_word_store(&out->hash, hash);
        key = nts_str_finish_slice(out, source, owner, (size_t)start * width);
        return nts_value_of_reference(key, NTS_TAG_STRING);
      }
      key = nts_str_copy_range(NULL, source, start, end, facts);
    }
  }
  nts_hash_string_remember(key, key->flags, hash);
  return nts_value_of_reference(key, NTS_TAG_STRING);
}

__attribute__((always_inline)) NtsMap *
nts_map_entry_set_substring(NtsMap *map, uint64_t entry,
                            const NtsString *source, uint64_t range,
                            NtsValue value, NTS_MAP_HASH_TYPE hash) {
  uint32_t slot;
  const int32_t at =
      nts_map_substring_slot_for_write(map, entry, source, range, hash, &slot);
  if (at >= 0) {
    nts_map_overwrite(map, at, value);
  } else {
    NtsValue key = nts_map_substring_key(source, range, hash);
    nts_map_insert_at(map, key, value, slot, hash, true);
  }
  return nts_map_same(map);
}

__attribute__((always_inline)) NtsMap *
nts_map_entry_set_substring_f64(NtsMap *map, uint64_t entry,
                                const NtsString *source, uint64_t range,
                                double value, NTS_MAP_HASH_TYPE hash) {
  uint32_t slot;
  const int32_t at =
      nts_map_substring_slot_for_write(map, entry, source, range, hash, &slot);
  if (at >= 0) {
    nts_map_number_values(map)[at] = value;
  } else {
    NtsValue key = nts_map_substring_key(source, range, hash);
    nts_map_insert_f64_at(map, key, value, slot, hash, true);
  }
  return nts_map_same(map);
}

/* Unlink a found entry whose columns the caller has already given up: its
 * hash becomes the hole every walk skips, and its index slot DELETED rather
 * than EMPTY, because a key further along the probe chain was placed past
 * this slot and would become unreachable if the chain ended here. */
static inline void nts_map_remove_entry(NtsMap *map, uint32_t at,
                                        uint32_t slot) {
  map->hashes[at] = 0;
  const bool narrow = nts_map_index_narrow(map->capacity);
  nts_map_index_write(map->index, slot, nts_map_index_deleted(narrow), narrow);
  map->header.length--;
  map->generation++;
}

bool nts_map_delete(NtsMap *map, NtsValue key, uint32_t kind) {
  if (map->kind != kind) {
    if (!nts_map_fits(map, key)) {
      return false;
    }
    kind = map->kind;
  }
  NTS_MAP_HASH_TYPE hash = nts_hash_key(key, kind);
  uint32_t slot = 0;
  int32_t at = nts_map_find(map, key, hash, &slot, kind);
  if (at < 0) {
    return false;
  }
  nts_value_release(nts_value_load(&map->keys[at]));
  map->keys[at].tag = NTS_TAG_HOLE;
  map->keys[at].payload = 0;
  if (map->layout == NTS_MAP_TAGGED) {
    nts_value_release(nts_value_load(&map->values[at]));
    map->values[at] = nts_value_of_undefined();
  }
  nts_map_remove_entry(map, (uint32_t)at, slot);
  return true;
}

void nts_map_clear(NtsMap *map) {
  nts_map_assert_index_bounds(map);
  NtsValue *values = map->layout == NTS_MAP_TAGGED ? map->values : NULL;
  /* A raw Set's keys hold nothing to give up and no tag to mark: its holes
   * are only the zero hashes. */
  if (map->layout == NTS_SET_F64 && map->used) {
    memset(map->hashes, 0, (size_t)map->used * sizeof(NTS_MAP_HASH_TYPE));
  }
  for (uint32_t at = 0; map->layout != NTS_SET_F64 && at < map->used; at++) {
    if (nts_map_is_hole(map->keys[at])) {
      continue;
    }
    nts_value_release(nts_value_load(&map->keys[at]));
    /* Marked as a hole and *cleared*, not just released. The collector walks
     * these arrays as far as `used`, so a slot still naming a released object
     * is a reference it would follow into freed memory. */
    map->keys[at].tag = NTS_TAG_HOLE;
    map->keys[at].payload = 0;
    map->hashes[at] = 0;
    if (values) {
      nts_value_release(nts_value_load(&values[at]));
      values[at] = nts_value_of_undefined();
    }
  }
  if (map->capacity) {
    memset(map->index, 0, nts_map_index_bytes(map->capacity));
  }
  /* `used` is deliberately *not* reset.
   *
   * A walk's whole state is an entry index, and the contract beside
   * `nts_map_next` is that an entry appended during one is visited. Resetting
   * `used` puts the next insertion at slot zero, which a cursor already past it
   * never reaches: walking `[1, 2]`, clearing after the first element and
   * adding `3` must yield `[1, 3]` and yielded `[1]`.
   *
   * The cost is that a clear does not give the storage back, so a
   * clear-and-refill loop grows. That is the price of the minimal repair and it
   * is worth naming: reclaiming the dead prefix needs a logical base the
   * cursors are relative to, which is a design rather than a line. */
  map->header.length = 0;
  map->generation++;
  nts_map_assert_rebuilt_index(map);
}

__attribute__((always_inline)) NtsMap *nts_set_add(NtsMap *map, NtsValue key,
                                                   uint32_t kind) {
  return nts_map_set(map, key, nts_value_of_undefined(), kind);
}

/* A raw Set's key column (`NTS_SET_F64`), the one place `keys` is read as
 * doubles. Its effective type is `double` from its first write, as for
 * `nts_map_number_values`; on such a set nothing reads or writes it as an
 * `NtsValue`, which the tagged key helpers check under `NTS_POISON`. */
static inline double *nts_set_number_keys(const NtsMap *set) {
  return (double *)(void *)set->keys;
}

static inline __attribute__((always_inline)) int32_t
nts_set_find_f64_tiny(const NtsMap *set, double key, NTS_MAP_HASH_TYPE hash) {
  uint32_t matches = nts_map_tiny_mask(set->hashes, NTS_MAP_TAG(hash));
  const double *keys = nts_set_number_keys(set);
  while (matches) {
    const uint32_t at = (uint32_t)__builtin_ctz(matches);
    if (nts_same_value_zero(keys[at], key)) {
      return (int32_t)at;
    }
    matches &= matches - 1u;
  }
  return -1;
}

/* `nts_map_find` over a raw key column: the same index, probe and insertion
 * slot, comparing doubles by SameValueZero. Its hash is `nts_hash_number`'s,
 * so -0 and +0 meet in one chain, and so does every NaN. */
static __attribute__((noinline, cold)) int32_t nts_set_find_f64_after_delete(
    const NtsMap *set, double key, NTS_MAP_HASH_TYPE hash, uint32_t *insert_at,
    bool narrow, uint32_t slot);

static inline __attribute__((always_inline)) int32_t nts_set_find_f64_width(
    const NtsMap *set, double key, NTS_MAP_HASH_TYPE hash, uint32_t *insert_at,
    bool narrow, bool after_delete, uint32_t removed_slot) {
  const double *keys = nts_set_number_keys(set);
  uint32_t mask = set->slots - 1u;
  uint32_t slot = (after_delete ? removed_slot + 1u : hash) & mask;
  /* No step limit: no comparison here runs program code, and an empty slot
   * ends every probe (`nts_map_find`'s bound). */
  for (;;) {
    uint32_t entry = nts_map_index_read(set->index, slot, narrow);
    if (entry == NTS_MAP_EMPTY) {
      if (insert_at && !after_delete) {
        *insert_at = slot;
      }
      return -1;
    }
    if (entry == nts_map_index_deleted(narrow)) {
      if (insert_at && !after_delete) {
        *insert_at = slot;
        return nts_set_find_f64_after_delete(set, key, hash, insert_at, narrow,
                                             slot);
      }
    } else {
      uint32_t at = entry - 1u;
      if (set->hashes[at] != NTS_MAP_TAG(hash)) {
        slot = (slot + 1u) & mask;
        continue;
      }
      if (nts_same_value_zero(keys[at], key)) {
        if (insert_at) {
          *insert_at = slot;
        }
        return (int32_t)at;
      }
    }
    slot = (slot + 1u) & mask;
  }
}

static __attribute__((noinline, cold)) int32_t nts_set_find_f64_after_delete(
    const NtsMap *set, double key, NTS_MAP_HASH_TYPE hash, uint32_t *insert_at,
    bool narrow, uint32_t slot) {
  if (narrow)
    return nts_set_find_f64_width(set, key, hash, insert_at, true, true, slot);
  return nts_set_find_f64_width(set, key, hash, insert_at, false, true, slot);
}

static __attribute__((noinline, cold)) int32_t
nts_set_find_f64_wide(const NtsMap *set, double key, NTS_MAP_HASH_TYPE hash,
                      uint32_t *insert_at) {
  return nts_set_find_f64_width(set, key, hash, insert_at, false, false, 0);
}

static inline __attribute__((always_inline)) int32_t
nts_set_find_f64(const NtsMap *set, double key, NTS_MAP_HASH_TYPE hash,
                 uint32_t *insert_at) {
  if (!insert_at && set->capacity == NTS_MAP_TINY_CAPACITY)
    return nts_set_find_f64_tiny(set, key, hash);
  if (set->slots == 0) {
    if (insert_at) {
      *insert_at = 0;
    }
    return -1;
  }
  if (__builtin_expect(!nts_map_index_narrow(set->capacity), 0)) {
    return nts_set_find_f64_wide(set, key, hash, insert_at);
  }
  return nts_set_find_f64_width(set, key, hash, insert_at, true, false, 0);
}

static inline void nts_set_check_f64(const NtsMap *set, const char *helper) {
#if NTS_POISON
  if (set->layout != NTS_SET_F64) {
    fprintf(stderr, "nts: %s reached a tagged table\n", helper);
    abort();
  }
#else
  (void)set;
  (void)helper;
#endif
}

__attribute__((always_inline)) NtsMap *nts_set_add_f64(NtsMap *set,
                                                       double key) {
  nts_set_check_f64(set, "nts_set_add_f64");
  /* -0 is stored as +0 (`Set.prototype.add` step 4), which iteration shows. */
  if (key == 0.0) {
    key = 0.0;
  }
  NTS_MAP_HASH_TYPE hash = nts_hash_number(key);
  uint32_t slot = 0;
  if (nts_set_find_f64(set, key, hash, &slot) >= 0) {
    return nts_map_same(set);
  }
  if (set->used == set->capacity) {
    slot = nts_map_grow_for_insert(set, hash);
  }
  nts_map_assert_fresh_slot(set, slot);
  nts_set_number_keys(set)[set->used] = key;
  nts_map_record_insert(set, slot, hash, 0u);
  return nts_map_same(set);
}

__attribute__((always_inline)) bool nts_set_has_f64(const NtsMap *set,
                                                    double key) {
  nts_set_check_f64(set, "nts_set_has_f64");
  return nts_set_find_f64(set, key, nts_hash_number(key), 0) >= 0;
}

bool nts_set_delete_f64(NtsMap *set, double key) {
  nts_set_check_f64(set, "nts_set_delete_f64");
  uint32_t slot = 0;
  int32_t at = nts_set_find_f64(set, key, nts_hash_number(key), &slot);
  if (at < 0) {
    return false;
  }
  nts_map_remove_entry(set, (uint32_t)at, slot);
  return true;
}

/* Walking a table, and walking text.
 *
 * # Why a cursor and not an iterator object
 *
 * JavaScript's iteration over a `Map` is defined against the live table rather
 * than against a snapshot of it, and both halves of that are observable. node:
 *
 *     const g = new Map([["x", 1]]);
 *     for (const [k] of g) { ...; g.set("k" + n, 1); }   // visits x, k1, k2
 *
 *     const d = new Map([["p",1],["q",2],["r",3]]);
 *     for (const [k] of d) { if (k === "p") d.delete("q"); }   // visits p, r
 *
 * An entry appended while the loop runs *is* reached, and one deleted ahead of
 * the cursor is *not*. An iterator holding a copy of the entries would get both
 * wrong, and holding a length would get the first wrong. Re-reading `used` and
 * the hole tag on every step gets both right for free, so the whole of the
 * state is one integer -- which means the loop carries a number, allocates
 * nothing, and specializes like any other counter.
 */

/* The next live entry at or after `from`, or -1 when there is none.
 *
 * `used` is read on every call rather than once, which is what makes an entry
 * appended during the walk visible to it. */
int32_t nts_map_next(const NtsMap *map, int32_t from) {
  if (from < 0) {
    return -1;
  }
  for (uint32_t at = (uint32_t)from; at < map->used; at++) {
    if (map->hashes[at] != 0) {
      return (int32_t)at;
    }
  }
  return -1;
}

/* Read an entry the cursor has already landed on.
 *
 * No bounds test: `nts_map_next` returned this index and the only thing that
 * could invalidate it is a rehash, which cannot happen between the two -- the
 * loop body runs after the read, not between it and the step. An out-of-range
 * index would be a compiler bug rather than a program's, so it is not a check
 * this pays for on every element. */
/* The key and the value at `at`, **borrowed**: what a walk inside this file
 * reads, to hand to something that keeps its own count -- `nts_map_set`, or
 * an array slot retained where it is written.
 *
 * `nts_map_key_at` and `nts_map_value_at` are the program's readers, and hand
 * back a count the caller owns. Read here, they retained once more than
 * anything released: `nts_map_copy`, `nts_map_extend` and `nts_map_keys_str`
 * each kept one count of every key (and value) they walked, which reference
 * counting reports as objects never given back --
 * `tests/programs/a-function-that-can-fall-off-its-end` under `rc`, the first
 * program to enumerate keys it had built. Literal keys hid it: they are
 * immortal, and a retain of one does nothing. */
static inline NtsValue nts_map_key_borrowed(const NtsMap *map, int32_t at) {
  if (map->layout == NTS_SET_F64) {
    return nts_value_of_number(nts_set_number_keys(map)[(uint32_t)at]);
  }
  return nts_value_load(&map->keys[(uint32_t)at]);
}

static inline NtsValue nts_map_value_borrowed(const NtsMap *map, int32_t at) {
  switch (map->layout) {
  case NTS_MAP_F64_VALUES:
    return nts_value_of_number(nts_map_number_values(map)[(uint32_t)at]);
  case NTS_MAP_TAGGED:
    return nts_value_load(&map->values[(uint32_t)at]);
  default:
    return nts_value_of_undefined();
  }
}

/* `{ ...table }`, and every other copy of a string-keyed table.
 *
 * Insertion order, because that is what a copy of a JavaScript object is: the
 * walk visits live entries in the order they were written, and `nts_map_set`
 * appends. `{ ...obj, k: v }` therefore puts `k` where node puts it -- last if
 * it is new, in place if it is not -- which is the difference a differential
 * over generated queries found once already and no pinned test covers.
 *
 * The new table takes the source's `kind`, so the hash and comparison it was
 * built with are the ones it keeps. Guessing one would find nothing, which is
 * the failure that looks like an empty table rather than like a bug.
 *
 * Values are retained by `nts_map_set`; the source keeps its own counts. */
NtsMap *nts_map_copy(const NtsMap *map) {
  /* The source's type with its contents: a table's copy is a table. */
  NtsMap *out =
      nts_map_alloc(map->header.descriptor, map->kind,
                    nts_map_is_set(map) ? NTS_SET_TAGGED : NTS_MAP_TAGGED);
  /* Every key fits the kind the source was built with -- a table holds only
   * keys that do -- and the copy is built with the same one. */
  for (int32_t at = nts_map_next(map, 0); at >= 0;
       at = nts_map_next(map, at + 1)) {
    nts_map_set(out, nts_map_key_borrowed(map, at),
                nts_map_value_borrowed(map, at), map->kind);
  }
  return out;
}

NtsMap *nts_map_extend(NtsMap *target, const NtsMap *source) {
  if (target->layout == NTS_MAP_F64_VALUES) {
    fprintf(stderr, "nts: a table cannot extend a raw number map\n");
    abort();
  }
  /* The source's kind is what its keys are known to fit; a target built for
   * another asks each of them. */
  for (int32_t at = nts_map_next(source, 0); at >= 0;
       at = nts_map_next(source, at + 1)) {
    nts_map_set(target, nts_map_key_borrowed(source, at),
                nts_map_value_borrowed(source, at), source->kind);
  }
  return target;
}

/* `Object.keys(table)`, as the array of keys in insertion order.
 *
 * Strings only, which is what the caller has: a table reaches here from an
 * index signature, and `hir::lower` admits only a string key for one. A
 * general map's keys are `NtsValue`s and `Object.keys` of one is `[]` anyway,
 * since a `Map`'s entries are not own properties.
 *
 * Each key is retained: the array owns what it holds, and the table it came
 * from is still holding its own count. */
/* Whether a key is an *array index* in the specification's sense, which is what
 * decides where it goes in `Object.keys`.
 *
 * `ToString(ToUint32(P)) === P` and `ToUint32(P) != 2^32 - 1`, spelled out: all
 * digits, no leading zero unless the whole string is `"0"`, and below
 * 4294967295. So `"0"` and `"101"` are indices; `"01"`, `"1.0"`, `"-1"` and
 * `""` are ordinary string keys. */
static bool nts_array_index_key(const NtsString *key, uint32_t *out) {
  uint32_t units = key->length;
  if (units == 0 || units > 10) {
    return false;
  }
  if (units > 1 && nts_unit(key, 0) == (uint16_t)'0') {
    return false;
  }
  uint64_t value = 0;
  for (uint32_t at = 0; at < units; at++) {
    uint16_t unit = nts_unit(key, at);
    if (unit < (uint16_t)'0' || unit > (uint16_t)'9') {
      return false;
    }
    value = value * 10u + (uint64_t)(unit - (uint16_t)'0');
  }
  if (value >= 4294967295u) {
    return false;
  }
  *out = (uint32_t)value;
  return true;
}

NtsArray *nts_map_keys_str(const NtsMap *map) {
  NtsArray *out =
      nts_array_new(&nts_desc_ref_acyclic, (double)map->header.length);
  uint32_t written = 0;
  /* Two passes, because JavaScript's own-property order is not insertion
     order: every key that is an array index comes first, **ascending**, and the
     rest follow in insertion order.

     This walked once and wrote each key as it came, and its comment said
     "`Object.keys(table)`, as the array of keys in insertion order" -- which
     described the function accurately and left out that the language's order is
     something else. `http`'s status table is `{ 100: "Continue", 101: ... }`,
     every key an index, so any enumeration of it was wrong unless the insertion
     happened to be ascending. */
  uint32_t indices = 0;
  for (int32_t at = nts_map_next(map, 0); at >= 0;
       at = nts_map_next(map, at + 1)) {
    NtsHeader *key = nts_value_reference(nts_map_key_borrowed(map, at));
    uint32_t slot = 0;
    if (!nts_array_index_key((const NtsString *)key, &slot)) {
      continue;
    }
    nts_retain(key);
    NTS_ITEMS(out, NtsHeader *)[written] = key;
    written++;
    indices++;
  }
  /* Insertion sort over the index keys alone. They are few in every table this
     compiles -- a status table is the large case at sixty -- and the value is
     re-derived rather than carried, because parsing ten digits is cheaper than
     an allocation to hold them. */
  for (uint32_t i = 1; i < indices; i++) {
    NtsHeader *held = NTS_ITEMS(out, NtsHeader *)[i];
    uint32_t value = 0;
    (void)nts_array_index_key((const NtsString *)held, &value);
    uint32_t j = i;
    while (j > 0) {
      uint32_t before = 0;
      (void)nts_array_index_key(
          (const NtsString *)NTS_ITEMS(out, NtsHeader *)[j - 1], &before);
      if (before <= value) {
        break;
      }
      NTS_ITEMS(out, NtsHeader *)[j] = NTS_ITEMS(out, NtsHeader *)[j - 1];
      j--;
    }
    NTS_ITEMS(out, NtsHeader *)[j] = held;
  }
  for (int32_t at = nts_map_next(map, 0); at >= 0;
       at = nts_map_next(map, at + 1)) {
    NtsHeader *key = nts_value_reference(nts_map_key_borrowed(map, at));
    uint32_t slot = 0;
    if (nts_array_index_key((const NtsString *)key, &slot)) {
      continue;
    }
    nts_retain(key);
    NTS_ITEMS(out, NtsHeader *)[written] = key;
    written++;
  }
  return out;
}

/* An entry of a kind the array's elements are not, which a wider alias of the
 * table stored: the copy stops by name, as a walk's read of it does
 * (`hir::claims::declined`). */
__attribute__((noreturn, cold)) static void nts_map_misread(const char *what) {
  nts_assertion_failed(nts_string_from_utf8(what, strlen(what)));
}

static inline double nts_map_entry_number(NtsValue value) {
  if (nts_value_tag(value) != NTS_TAG_NUMBER) {
    nts_map_misread("an erased value read as a number, which it is not");
  }
  return nts_value_number(value);
}

/* The live entries of `source` -- a table's keys or values, `used` written,
 * holes where `keys` says so -- into `out` at its own element kind. The table
 * holds every entry as an `NtsValue`; the destination is whatever the compiler
 * allocated for the element type, which is the table's own type or erased, so
 * each case reads the payload the tag already is. The kind is one for the
 * whole copy, so it is chosen once and each case is a loop of its own. */
static void nts_map_fill(const NtsMap *map, const NtsValue *source,
                         NtsArray *out) {
  const NtsDescriptor *descriptor = out->header.descriptor;
  const NtsValue *keys = map->keys;
  const uint32_t used = map->used;
  uint32_t written = 0;
  switch (descriptor->element) {
  case NTS_ARRAY_VALUE:
    for (uint32_t at = 0; at < used; at++) {
      if (!nts_map_is_hole(keys[at])) {
        nts_value_retain(nts_value_load(&source[at]));
        NTS_ITEMS(out, NtsValue)[written++] = nts_value_load(&source[at]);
      }
    }
    break;
  case NTS_ARRAY_REFERENCE:
    for (uint32_t at = 0; at < used; at++) {
      if (!nts_map_is_hole(keys[at])) {
        NtsValue value = nts_value_load(&source[at]);
        if (nts_value_tag(value) == NTS_TAG_NUMBER ||
            nts_value_tag(value) == NTS_TAG_BOOLEAN) {
          nts_map_misread("an erased value read as an object, which it is not");
        }
        NtsHeader *reference = NTS_TAG_IS_MANAGED(nts_value_tag(value))
                                   ? nts_value_reference(value)
                                   : NULL;
        nts_retain(reference);
        NTS_ITEMS(out, NtsHeader *)[written++] = reference;
      }
    }
    break;
  case NTS_ARRAY_FLOAT:
    if (descriptor->size == sizeof(float)) {
      for (uint32_t at = 0; at < used; at++) {
        if (!nts_map_is_hole(keys[at])) {
          NTS_ITEMS(out, float)
          [written++] = (float)nts_map_entry_number(source[at]);
        }
      }
    } else {
      for (uint32_t at = 0; at < used; at++) {
        if (!nts_map_is_hole(keys[at])) {
          NTS_ITEMS(out, double)[written++] = nts_map_entry_number(source[at]);
        }
      }
    }
    break;
  case NTS_ARRAY_BOOL:
    for (uint32_t at = 0; at < used; at++) {
      if (!nts_map_is_hole(keys[at])) {
        if (nts_value_tag(source[at]) != NTS_TAG_BOOLEAN) {
          nts_map_misread("an erased value read as a boolean, which it is not");
        }
        NTS_ITEMS(out, bool)[written++] = nts_value_boolean(source[at]);
      }
    }
    break;
  case NTS_ARRAY_BIGINT:
    for (uint32_t at = 0; at < used; at++) {
      if (!nts_map_is_hole(keys[at])) {
        NtsValue value = nts_value_load(&source[at]);
        if (nts_value_tag(value) != NTS_TAG_BIGINT) {
          nts_map_misread("an erased value read as a bigint, which it is not");
        }
        NTS_ITEMS(out, __int128)
        [written++] =
            nts_bigint_unbox((const NtsBigIntBox *)nts_value_reference(value));
      }
    }
    break;
  default:
    /* A defect, not a refusal: the compiler emits this copy only where the
     * array's element type is the table's own, and no table stores an
     * integer-narrowed or foreign element. */
    fprintf(stderr,
            "nts: a table copied into `%s`, an array of element kind %u, "
            "which no table stores\n",
            descriptor->name ? descriptor->name : "?", descriptor->element);
    abort();
  }
  /* The caller sized `out` at the live count, and every live entry is one
   * slot: a count that disagrees is a contract broken on one side or the
   * other, and the slots past it would read as zeros. One comparison a call. */
  if (written != out->header.length) {
    fprintf(stderr,
            "nts: a table of %u live entries copied into an array of %u\n",
            written, out->header.length);
    abort();
  }
}

/* `nts_map_fill` for a raw column of doubles: a raw Map's values or a raw
 * Set's keys. The live entries are the ones with a hash, since a raw column
 * has no hole tag, and the destination is one of the arrays the compiler
 * admits for a raw column (`hir::tables::accepts_raw_column`). */
static void nts_map_fill_numbers(const NtsMap *map, const double *column,
                                 NtsArray *out) {
  const NtsDescriptor *descriptor = out->header.descriptor;
  const NTS_MAP_HASH_TYPE *hashes = map->hashes;
  const uint32_t used = map->used;
  uint32_t written = 0;
  if (descriptor->element == NTS_ARRAY_FLOAT &&
      descriptor->size == sizeof(double)) {
    double *items = NTS_ITEMS(out, double);
    for (uint32_t at = 0; at < used; at++) {
      if (hashes[at] != 0) {
        items[written++] = column[at];
      }
    }
  } else if (descriptor->element == NTS_ARRAY_FLOAT &&
             descriptor->size == sizeof(float)) {
    float *items = NTS_ITEMS(out, float);
    for (uint32_t at = 0; at < used; at++) {
      if (hashes[at] != 0) {
        items[written++] = (float)column[at];
      }
    }
  } else if (descriptor->element == NTS_ARRAY_VALUE) {
    NtsValue *items = NTS_ITEMS(out, NtsValue);
    for (uint32_t at = 0; at < used; at++) {
      if (hashes[at] != 0) {
        items[written++] = nts_value_of_number(column[at]);
      }
    }
  } else {
    fprintf(stderr, "nts: a raw number column copied into the wrong array "
                    "kind\n");
    abort();
  }
  if (written != out->header.length) {
    fprintf(stderr,
            "nts: a raw number column of %u entries copied into an array of "
            "%u\n",
            written, out->header.length);
    abort();
  }
}

void nts_map_keys_into(const NtsMap *map, NtsArray *out) {
  if (map->layout == NTS_SET_F64) {
    nts_map_fill_numbers(map, nts_set_number_keys(map), out);
    return;
  }
  nts_map_fill(map, map->keys, out);
}

void nts_map_values_into(const NtsMap *map, NtsArray *out) {
  switch (map->layout) {
  case NTS_MAP_F64_VALUES:
    nts_map_fill_numbers(map, nts_map_number_values(map), out);
    return;
  case NTS_SET_F64:
    /* A Set's values are its keys (`Set.prototype.values`). */
    nts_map_fill_numbers(map, nts_set_number_keys(map), out);
    return;
  default:
    nts_map_fill(map, map->values ? map->values : map->keys, out);
    return;
  }
}

NtsValue nts_map_key_at(const NtsMap *map, int32_t at) {
  nts_map_check_tagged_keys(map, "nts_map_key_at");
  nts_value_retain(nts_value_load(&map->keys[(uint32_t)at]));
  return nts_value_load(&map->keys[(uint32_t)at]);
}

NtsValue nts_map_value_at(const NtsMap *map, int32_t at) {
  nts_map_check_tagged(map, "nts_map_value_at");
  if (!map->values) {
    return nts_value_of_undefined();
  }
  nts_value_retain(nts_value_load(&map->values[(uint32_t)at]));
  return nts_value_load(&map->values[(uint32_t)at]);
}

double nts_map_value_at_f64(const NtsMap *map, int32_t at) {
  return nts_map_number_values(map)[(uint32_t)at];
}

double nts_set_key_at_f64(const NtsMap *set, int32_t at) {
  return nts_set_number_keys(set)[(uint32_t)at];
}
