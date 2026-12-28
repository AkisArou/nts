/* Map keys. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* SameValueZero's two exceptions, both of them here rather than in the
 * comparison: `-0` and `+0` are one key, and every `NaN` is one key. Hashing
 * them together is what lets the comparison stay a plain `==`. */
static uint32_t nts_hash_number(double number) {
  uint64_t bits = 0x7ff8000000000000ULL;
  if (number == number) {
    if (number == 0.0) {
      number = 0.0;
    }
    memcpy(&bits, &number, sizeof bits);
  }
  return nts_hash_scalar(NTS_TAG_NUMBER, bits);
}

/* Every reference -- an object, a function, a handle -- is one identity
 * domain, hashed by its address: typed and erased tables agree. */
static inline uint32_t nts_hash_reference(const void *reference) {
  return nts_hash_scalar(NTS_TAG_OBJECT, (uint64_t)(uintptr_t)reference);
}

uint64_t (*nts_objc_key_hash)(const void *object);
bool (*nts_objc_key_equal)(const void *a, const void *b);

/* The CF host installs both hooks from a constructor, before `main`, and only
 * a program built for Apple's platforms links the host or makes a table of
 * this kind. A table made without them is a program this runtime was not
 * built for, which is said, rather than answered with a call through NULL. */
static void nts_objc_keys_required(void) {
  if (!nts_objc_key_hash || !nts_objc_key_equal) {
    fputs("nts: a table of Objective-C objects, in a program with no "
          "Objective-C host to hash and compare them\n",
          stderr);
    abort();
  }
}

/* The object an Objective-C key holds: its family's tag, checked, so a key
 * that arrives boxed -- the promise path still boxes a handle -- aborts saying
 * so rather than hashing the box's header. */
static inline const void *nts_objc_key_object(NtsValue key) {
  return nts_value_handle(key, NTS_TAG_HANDLE_OBJC);
}

static inline uint32_t nts_hash_symbol(NtsValue key) {
  return ((const NtsSymbol *)nts_value_reference(key))->hash;
}

/* Every value's hash, whatever table holds it: each domain carries its own
 * tag in the message, so the number 3 and the string "3" -- different keys --
 * hash apart, and a typed table's hash is the erased table's for the same key,
 * which is what lets a table widen without hashing anything again. The kind
 * only lets a typed call skip the tag's dispatch. */
static inline __attribute__((always_inline)) NTS_MAP_HASH_TYPE
nts_hash_key(NtsValue key, uint32_t kind) {
  switch (kind) {
  case NTS_KEY_STRING:
    return nts_hash_string((const NtsString *)nts_value_reference(key));
  case NTS_KEY_NUMBER:
    return nts_hash_number(nts_value_number(key));
  case NTS_KEY_REFERENCE:
    return nts_hash_reference(nts_value_reference(key));
  case NTS_KEY_SYMBOL:
    return nts_hash_symbol(key);
  case NTS_KEY_OBJC:
    /* Keyed over the host's own `-hash`: two objects it hashes alike stay
     * alike under any key, since `-isEqual:` decides equality. */
    nts_objc_keys_required();
    return nts_hash_scalar(NTS_TAG_HANDLE_OBJC,
                           nts_objc_key_hash(nts_objc_key_object(key)));
  default:
    break;
  }
  switch (nts_value_tag(key)) {
  case NTS_TAG_STRING:
    return nts_hash_string((const NtsString *)nts_value_reference(key));
  case NTS_TAG_NUMBER:
    return nts_hash_number(nts_value_number(key));
  case NTS_TAG_BIGINT: {
    /* The whole value in order, low word first: swapping the halves, or two
     * equal halves, is a different message, not a cancelled one. */
    const unsigned __int128 bits = (unsigned __int128)nts_bigint_unbox(
        (const NtsBigIntBox *)nts_value_reference(key));
    return (uint32_t)nts_keyed_hash_words(NTS_TAG_BIGINT, (uint64_t)bits,
                                          (uint64_t)(bits >> 64u),
                                          nts_process_key());
  }
  case NTS_TAG_BOOLEAN:
    return nts_hash_scalar(NTS_TAG_BOOLEAN, nts_value_boolean(key) ? 1u : 0u);
  case NTS_TAG_SYMBOL:
    return nts_hash_symbol(key);
  /* Each its own domain, because they are different keys:
   * `new Map([[null, 1], [undefined, 2]])` has size 2. */
  case NTS_TAG_UNDEFINED:
  case NTS_TAG_NULL:
    return (uint32_t)nts_keyed_hash_tag(nts_value_tag(key), nts_process_key());
  default:
    return nts_hash_reference(nts_value_reference(key));
  }
}

/* SameValueZero. `==` on doubles already answers `+0 === -0` with true, and
 * the only thing it gets wrong for this purpose is NaN, which is unequal to
 * itself and which a Map treats as one key. */
static bool nts_same_value_zero(double a, double b) {
  return a == b || (a != a && b != b);
}

/* A borrowed key has code units and no string header. The stored key can
 * use either width, including a wide slice whose units all fit in Latin-1. */
static inline bool nts_key_eq_text(NtsValue stored, NtsUnits text,
                                   uint32_t kind) {
  if (kind != NTS_KEY_STRING && nts_value_tag(stored) != NTS_TAG_STRING) {
    return false;
  }
  const NtsUnits key =
      nts_units((const NtsString *)nts_value_reference(stored));
  if (key.length != text.length) {
    return false;
  }
  if (key.wide == text.wide) {
    return memcmp(key.data, text.data,
                  (size_t)key.length * (key.wide ? 2u : 1u)) == 0;
  }
  return nts_string_eq_mixed(key.wide ? text.data : key.data,
                             key.wide ? key.data : text.data, key.length);
}

static inline __attribute__((always_inline)) bool
nts_key_eq(NtsValue a, NtsValue b, uint32_t kind) {
  switch (kind) {
  case NTS_KEY_STRING:
    return nts_string_eq((const NtsString *)nts_value_reference(a),
                         (const NtsString *)nts_value_reference(b));
  case NTS_KEY_NUMBER:
    return nts_same_value_zero(nts_value_number(a), nts_value_number(b));
  case NTS_KEY_REFERENCE:
  case NTS_KEY_SYMBOL:
    return nts_value_reference(a) == nts_value_reference(b);
  case NTS_KEY_OBJC: {
    const void *left = nts_objc_key_object(a);
    const void *right = nts_objc_key_object(b);
    /* Identity is equality, even for a class whose `-isEqual:` says an
     * object is not equal to itself: a key must find the entry it made. */
    if (left == right) {
      return true;
    }
    nts_objc_keys_required();
    return nts_objc_key_equal(left, right);
  }
  default:
    break;
  }
  if (nts_value_tag(a) != nts_value_tag(b)) {
    return false;
  }
  switch (nts_value_tag(a)) {
  case NTS_TAG_STRING:
    return nts_string_eq((const NtsString *)nts_value_reference(a),
                         (const NtsString *)nts_value_reference(b));
  case NTS_TAG_NUMBER:
    return nts_same_value_zero(nts_value_number(a), nts_value_number(b));
  case NTS_TAG_BIGINT:
    return nts_bigint_unbox((const NtsBigIntBox *)nts_value_reference(a)) ==
           nts_bigint_unbox((const NtsBigIntBox *)nts_value_reference(b));
  case NTS_TAG_BOOLEAN:
    return nts_value_boolean(a) == nts_value_boolean(b);
  case NTS_TAG_UNDEFINED:
  case NTS_TAG_NULL:
    return true;
  default:
    return nts_value_reference(a) == nts_value_reference(b);
  }
}

/* Cyclic: a map can hold the object that holds it, which is an ordinary cycle
 * and one the collector has to be able to see. The erased count is 1 in the
 * same sense an array's is -- "the elements are `NtsValue`s" -- and where they
 * are is a walk rather than a fixed offset, so `nts_each_reference` has a case
 * for this kind. */
static const NtsDescriptor nts_desc_map = {
    .kind = NTS_KIND_MAP,
    .size = (uint32_t)sizeof(NtsMap),
    .cyclic = 1u,
    .name = "Map",
    .erased = 1u,
    .element = NTS_ARRAY_UNKNOWN,
    .to_string = nts_map_to_string,
    .release_foreign = nts_release_foreign,
};

/* A table: an object used as a dictionary (`Record<string, T>`, an index
 * signature, `Object.create(null)`). The same storage as a `Map` and a
 * different type, and `Object.prototype.toString` is where the difference shows
 * (`hir::ManagedType::Table`): `"[object Object]"` here and `"[object Map]"`
 * there. So it has its own descriptor, which is all a value carries at run
 * time to say which it is. */
static const NtsDescriptor nts_desc_table = {
    .kind = NTS_KIND_MAP,
    .size = (uint32_t)sizeof(NtsMap),
    .cyclic = 1u,
    .name = "Object",
    .erased = 1u,
    .element = NTS_ARRAY_UNKNOWN,
    .to_string = nts_object_to_string,
    .release_foreign = nts_release_foreign,
};

#if NTS_POISON
static void nts_map_assert_index_bounds(const NtsMap *map) {
  assert((map->index == NULL) == (map->capacity == 0));
  assert(map->used <= map->capacity);
  assert(map->capacity == 0 ||
         map->slots ==
             (uint64_t)map->capacity * nts_map_slots_per_entry(map->capacity));
}

static void nts_map_assert_rebuilt_index(const NtsMap *map) {
  nts_map_assert_index_bounds(map);
  if (!map->index) {
    return;
  }
  const bool narrow = nts_map_index_narrow(map->capacity);
  uint32_t occupied = 0;
  for (uint32_t slot = 0; slot < map->slots; slot++) {
    const uint32_t id = nts_map_index_read(map->index, slot, narrow);
    if (id != NTS_MAP_EMPTY) {
      assert(id <= map->used && map->hashes[id - 1u] != 0);
      occupied++;
    }
  }
  assert(occupied <= map->used);
}

static void nts_map_assert_fresh_slot(const NtsMap *map, uint32_t slot) {
  nts_map_assert_index_bounds(map);
  assert(map->used < map->capacity);
  assert(slot < map->slots);
  /* Insertion can add one occupied index slot and adds one position to used.
   * Reusing a tombstone leaves the occupied count alone. */
  const bool narrow = nts_map_index_narrow(map->capacity);
  const uint32_t id = nts_map_index_read(map->index, slot, narrow);
  assert(id == NTS_MAP_EMPTY || id == nts_map_index_deleted(narrow));
}
#else
#define nts_map_assert_index_bounds(map) ((void)0)
#define nts_map_assert_rebuilt_index(map) ((void)0)
#define nts_map_assert_fresh_slot(map, slot) ((void)0)
#endif

static NtsMap *nts_map_alloc(const NtsDescriptor *descriptor, uint32_t kind,
                             uint8_t layout) {
  NtsMap *map = (NtsMap *)nts_alloc(sizeof(NtsMap));
  map->header.descriptor = descriptor;
  map->header.reserved = nts_fresh_count();
  map->header.flags = 0;
  map->header.length = 0;
  nts_note_allocation();
  map->used = 0;
  map->capacity = 0;
  map->slots = 0;
  map->kind = kind;
  map->layout = layout;
  map->holds = 0;
  map->generation = 0;
  map->index = 0;
  map->keys = 0;
  /* The arrays are allocated on the first insertion rather than here, so that
   * a map nothing is ever put into costs one header. */
  map->values = NULL;
  map->hashes = 0;
  nts_map_assert_rebuilt_index(map);
  return map;
}
