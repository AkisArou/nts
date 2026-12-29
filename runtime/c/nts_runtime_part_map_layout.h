/* Map layout. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* --- Map and Set (one table) ----------------------------------------------
 *
 * JavaScript's `Map` and `Set` iterate in insertion order, which is observable
 * and therefore not negotiable: `for (const k of map.keys())` yields what was
 * inserted first, and a plain open-addressed table yields whatever the hash
 * decided. So this is the compact-dict shape -- a dense, insertion-ordered
 * array of entries, plus a sparse index of slots pointing into it.
 *
 *   index[]   slots, a power of two.  EMPTY, DELETED, or an entry number.
 *   keys[]    entries, in insertion order.  A removed one is a hole.
 *   values[]  the same length, or null for a Set.
 *
 * Iteration walks `keys` and skips holes: contiguous, in order, one array.
 * Lookup hashes into `index` and follows a linear probe, using the entry's
 * cached hash before loading its key. Deletion punches a
 * hole and marks the slot DELETED, so the entry numbers everything else holds
 * stay valid. Growth rebuilds the index without moving the holes.
 *
 * # Why one structure for both
 *
 * A Set is a Map that stores no values, and `values` being null is the whole
 * of the difference. Interleaving `{key, value}` pairs would have been better
 * for `entries()` and would have cost a Set sixteen bytes per element for a
 * slot it can never read -- and `has`, which is the most common operation on
 * both, only ever touches keys. Parallel arrays make the Set free and keep the
 * scan dense for the operation that matters.
 *
 * # Why the key kind is a field
 *
 * Keys are stored as `NtsValue`, which is what an erased value already is, so
 * `get` hands back the slot with no conversion: `map.get(k)` is typed `V |
 * undefined`, an absent key reads as `NTS_TAG_UNDEFINED`, and those are the
 * same sixteen bytes. What a uniform table would otherwise cost is a tag
 * dispatch on every probe.
 *
 * It does not, because the *static* key type decides the hash and the
 * comparison once, at construction, and `kind` records which. A
 * `Map<string, V>` compares strings in its probe loop and never looks at a
 * tag. Only a genuinely heterogeneous key type pays for being one.
 */

/* A removed entry.
 *
 * Not `undefined`, because `map.set(undefined, 1)` is legal JavaScript and the
 * hole has to be a value no key can be. This tag is produced nowhere else and
 * leaves the runtime nowhere: `NTS_TAG_IS_MANAGED` is false for it, so the
 * collector walks straight past a hole without being taught about holes. */
#define NTS_TAG_HOLE 0xFFFFFFFFu

/* Entry IDs reserve zero for an empty slot and the width's maximum for a
 * tombstone. A sparse index of either width uses sixteen bytes per reserved
 * entry, so the common, narrow index can afford twice as many slots. */
#define NTS_MAP_EMPTY 0u
#define NTS_MAP_TINY_CAPACITY 8u
#define NTS_MAP_MAX_CAPACITY (UINT32_C(1) << 29u)
#define NTS_MAP_INDEX_BYTES_PER_ENTRY 16u

static inline bool nts_map_index_narrow(uint32_t capacity) {
  return capacity < UINT16_MAX;
}

static inline uint32_t nts_map_slots_per_entry(uint32_t capacity) {
  return NTS_MAP_INDEX_BYTES_PER_ENTRY /
         (nts_map_index_narrow(capacity) ? sizeof(uint16_t) : sizeof(uint32_t));
}

static inline size_t nts_map_index_bytes(uint32_t capacity) {
  return (size_t)capacity * NTS_MAP_INDEX_BYTES_PER_ENTRY;
}

static inline uint32_t nts_map_index_deleted(bool narrow) {
  return narrow ? UINT16_MAX : UINT32_MAX;
}

static inline uint32_t nts_map_index_read(const void *index, uint32_t slot,
                                          bool narrow) {
  return narrow ? ((const uint16_t *)index)[slot]
                : ((const uint32_t *)index)[slot];
}

static inline void nts_map_index_write(void *index, uint32_t slot, uint32_t id,
                                       bool narrow) {
  if (narrow) {
    ((uint16_t *)index)[slot] = (uint16_t)id;
  } else {
    ((uint32_t *)index)[slot] = id;
  }
}

/* The high bit reserves zero for a hole. No index mask reads that bit,
 * so a rebuild can use the tagged hash to recover the same home slot. */
#define NTS_MAP_TAG(hash) ((hash) | UINT32_C(0x80000000))

#if defined(__aarch64__) && defined(__ARM_NEON)
#include <arm_neon.h>
#endif

static inline uint32_t nts_map_tiny_mask_scalar(const uint32_t *hashes,
                                                uint32_t tag) {
  uint32_t mask = 0;
  for (uint32_t at = 0; at < NTS_MAP_TINY_CAPACITY; at++) {
    mask |= (uint32_t)(hashes[at] == tag) << at;
  }
  return mask;
}

/* The eight cached hashes fit in one AVX2 vector or two baseline vectors.
 * Empty and deleted entries hold zero, so a matching bit names a live entry. */
static inline uint32_t nts_map_tiny_mask(const uint32_t *hashes, uint32_t tag) {
  _Static_assert(NTS_MAP_TINY_CAPACITY == 8u, "tiny masks cover eight hashes");
#if defined(__x86_64__) && defined(__AVX2__)
  const __m256i needle = _mm256_set1_epi32((int32_t)tag);
  const __m256i entries = _mm256_loadu_si256((const __m256i_u *)hashes);
  const __m256i equal = _mm256_cmpeq_epi32(entries, needle);
  const uint32_t mask =
      (uint32_t)_mm256_movemask_ps(_mm256_castsi256_ps(equal));
#elif defined(__x86_64__) && defined(__SSE2__)
  const __m128i needle = _mm_set1_epi32((int32_t)tag);
  const __m128i low = _mm_loadu_si128((const __m128i_u *)hashes);
  const __m128i high = _mm_loadu_si128((const __m128i_u *)(hashes + 4));
  const uint32_t mask = (uint32_t)_mm_movemask_ps(
                            _mm_castsi128_ps(_mm_cmpeq_epi32(low, needle))) |
                        ((uint32_t)_mm_movemask_ps(
                             _mm_castsi128_ps(_mm_cmpeq_epi32(high, needle)))
                         << 4u);
#elif defined(__aarch64__) && defined(__ARM_NEON)
  const uint32x4_t needle = vdupq_n_u32(tag);
  const uint32x4_t lanes = {1u, 2u, 4u, 8u};
  const uint32x4_t low = vceqq_u32(vld1q_u32(hashes), needle);
  const uint32x4_t high = vceqq_u32(vld1q_u32(hashes + 4), needle);
  const uint32_t mask = vaddvq_u32(vandq_u32(low, lanes)) |
                        (vaddvq_u32(vandq_u32(high, lanes)) << 4u);
#else
  const uint32_t mask = nts_map_tiny_mask_scalar(hashes, tag);
#endif
#if NTS_POISON
  assert(mask == nts_map_tiny_mask_scalar(hashes, tag));
#endif
  return mask;
}

static bool nts_map_is_hole(NtsValue key) {
  return nts_value_tag(key) == NTS_TAG_HOLE;
}
