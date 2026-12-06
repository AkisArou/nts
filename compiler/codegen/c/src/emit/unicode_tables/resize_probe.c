/* Exercise the real allocator implementation, with one deterministic moving
 * realloc control. The hook changes only that allocation, never the provider
 * or production source. All other realloc calls use the host implementation,
 * and every malloc is the host's exact request, so ASan reports a write past
 * the capacity a buffer was requested with.
 *
 * The case converter is included too: its speculative result is the buffer
 * the capacity boundary is for, and `boundary` drives it across that
 * boundary through `toUpperCase` itself. */
#define _POSIX_C_SOURCE 200809L
#define _XOPEN_SOURCE 700
#if defined(__APPLE__)
#define _DARWIN_C_SOURCE
#endif
#include "nts_runtime.h"
#include <stdio.h>
#include <stdlib.h>
static void *force_block;
static unsigned forced_moves;

static void *probe_realloc(void *block, size_t bytes) {
  if (block != force_block || !force_block)
    return realloc(block, bytes);
  const size_t old_bytes = *(size_t *)block + 16u;
  void *moved = malloc(bytes);
  assert(moved);
  memcpy(moved, block, bytes < old_bytes ? bytes : old_bytes);
  free(block);
  force_block = NULL;
  forced_moves++;
  return moved;
}

static unsigned reallocs;

static void *counting_realloc(void *block, size_t bytes) {
  reallocs++;
  return probe_realloc(block, bytes);
}

#define realloc counting_realloc
#include "nts_runtime.c"
#undef realloc
#include "nts_unicode.c"

/* Whether the heap provider keeps `source`'s block: the result fits the
 * capacity it was requested with, leaving at most the maker's spare unused. */
static int kept_in_place(size_t old_bytes, size_t new_bytes) {
#ifdef NTS_PROVIDER_RC
  return !nts_env->region && new_bytes != old_bytes && new_bytes <= old_bytes &&
         old_bytes - new_bytes <= NTS_STRING_SPARE_BYTES;
#else
  (void)old_bytes;
  (void)new_bytes;
  return 0;
#endif
}

static unsigned kept;
#ifdef NTS_PROVIDER_RC
static unsigned reallocated;
#endif

static void resize(uint32_t old_length, uint32_t prefix, uint32_t length,
                   int old_wide, int wide, int intervene, int moving) {
  const size_t before = nts_live_count();
  NtsString *source = nts_str_raw(old_length, old_wide);
  for (uint32_t at = 0; at < prefix; at++) {
    uint16_t value = (uint16_t)(at + (old_wide && wide ? 0x03a3u : 65u));
    if (old_wide)
      NTS_ELEMENTS(source, uint16_t)[at] = value;
    else
      NTS_ELEMENTS(source, uint8_t)[at] = (uint8_t)value;
  }
  NtsString *guard = intervene ? nts_str_raw(16, 0) : NULL;
  const size_t objects = nts_live_count();
  const uintptr_t address = (uintptr_t)source;
  const size_t old_bytes =
      (NTS_STRING_UNITS + ((size_t)old_length + 1u) * (old_wide ? 2u : 1u) +
       15u) &
      ~(size_t)15u;
  const size_t required =
      NTS_STRING_UNITS + ((size_t)length + 1u) * (wide ? 2u : 1u);
  const size_t new_bytes = (required + 15u) & ~(size_t)15u;
  const int in_place = kept_in_place(old_bytes, new_bytes);
  const unsigned moves = forced_moves;
#ifdef NTS_PROVIDER_RC
  if (moving && !nts_env->region && old_bytes != new_bytes && !in_place)
    force_block = (void *)(address - 16u);
#else
  (void)moving;
  (void)moves;
  (void)address;
  (void)old_bytes;
  (void)new_bytes;
  (void)in_place;
#endif
  NtsString *result = nts_str_resize_owned(source, prefix, length, wide);
  assert(nts_live_count() == objects);
  assert(result->length == length);
  assert(((result->flags & NTS_TWO_BYTE) != 0) == (wide != 0));
  for (uint32_t at = 0; at < prefix; at++) {
    uint16_t value = wide ? NTS_ELEMENTS(result, uint16_t)[at]
                          : NTS_ELEMENTS(result, uint8_t)[at];
    assert(value == at + (old_wide && wide ? 0x03a3u : 65u));
  }
  /* No maker writes a terminator, but every one leaves room for the unit a
   * C or UTF-16 borrow stores past the length: under ASan, this store is the
   * check that the resized block kept it. */
  if (wide)
    NTS_ELEMENTS(result, uint16_t)[length] = 0;
  else
    NTS_ELEMENTS(result, uint8_t)[length] = 0;
#ifdef NTS_PROVIDER_RC
  if ((nts_env->region && (!intervene || new_bytes <= old_bytes)) ||
      (!nts_env->region && (new_bytes == old_bytes || in_place)))
    assert((uintptr_t)result == address);
  if (in_place) {
    assert(forced_moves == moves);
    kept++;
  } else if (!nts_env->region && new_bytes > old_bytes) {
    reallocated++;
  }
  if (moving && !nts_env->region && old_bytes != new_bytes && !in_place) {
    assert(forced_moves == moves + 1u);
    assert((uintptr_t)result != address);
  }
#else
  if (!intervene || new_bytes <= old_bytes)
    assert((uintptr_t)result == address);
#endif
  if (guard)
    assert(guard->length == 16);
  nts_release(result);
  nts_release(guard);
#ifdef NTS_PROVIDER_RC
  if (!nts_env->region)
    assert(nts_live_count() == before);
#else
  (void)before;
#endif
}

static void population(void) {
  for (int old_wide = 0; old_wide <= 1; old_wide++) {
    for (int wide = 0; wide <= 1; wide++) {
      for (int intervene = 0; intervene <= 1; intervene++) {
        for (uint32_t prefix = 0; prefix <= 8; prefix++) {
          resize(8, prefix, 37, old_wide, wide, intervene, 0);
          resize(37, prefix, 8, old_wide, wide, intervene, 0);
          resize(8, prefix, 8, old_wide, wide, intervene, 0);
          resize(8, prefix, 37, old_wide, wide, intervene, 1);
        }
      }
    }
  }
}

/* Across the capacity boundary, through the converter's own speculative
 * result: `Ω` then `from - 1` units, `grow` of them `ß`, uppercase to `Ω`,
 * `SS` per `ß` and the rest as they are (`case-convert-latin1`'s 53 two-byte
 * units becoming 55 is `grow` 2). A result inside the spare keeps its block,
 * with no realloc; one past it reallocates once. Under ASan every unit is
 * written within what was requested. */
static void boundary(void) {
#ifdef NTS_PROVIDER_RC
  const uint32_t spare = NTS_STRING_SPARE_UNITS(1);
  for (uint32_t from = 50u; from <= 57u; from++) {
    for (uint32_t grow = 1; grow <= 2u * spare + 1u; grow++) {
      NtsString *source = nts_str_raw(from, 1);
      uint16_t *units = NTS_ELEMENTS(source, uint16_t);
      units[0] = 0x03a9u;
      for (uint32_t at = 1; at < from; at++)
        units[at] = at <= grow ? 0x00dfu : (uint16_t)('A' + at % 26u);
      const size_t objects = nts_live_count();
      const size_t bytes = nts_live_bytes();
      const unsigned before = reallocs;
      NtsString *result = nts_str_to_upper_case(source);
      assert(nts_live_count() == objects + 1u);
      assert(result->length == from + grow);
      assert(result->flags & NTS_TWO_BYTE);
      const uint16_t *out = NTS_ELEMENTS(result, uint16_t);
      assert(out[0] == 0x03a9u);
      for (uint32_t at = 1, put = 1; at < from; at++) {
        if (at <= grow) {
          assert(out[put] == 'S' && out[put + 1u] == 'S');
          put += 2u;
        } else {
          assert(out[put] == (uint16_t)('A' + at % 26u));
          put++;
        }
      }
      const size_t capacity =
          (NTS_STRING_UNITS + ((size_t)from + spare + 1u) * 2u + 15u) &
          ~(size_t)15u;
      const size_t exact =
          (NTS_STRING_UNITS + ((size_t)from + grow + 1u) * 2u + 15u) &
          ~(size_t)15u;
      const int inside =
          exact <= capacity && capacity - exact <= NTS_STRING_SPARE_BYTES;
      assert(nts_live_bytes() - bytes == (inside ? capacity : exact));
      assert(reallocs - before == (inside ? 0u : 1u));
      if (inside)
        kept++;
      else
        reallocated++;
      NTS_ELEMENTS(result, uint16_t)[result->length] = 0;
      nts_release(result);
      nts_release(source);
    }
  }
#endif
}

int main(void) {
  population();
  const unsigned direct = kept;
  boundary();
#ifdef NTS_PROVIDER_RC
  assert(kept > direct && reallocated > 0u);
#else
  (void)direct;
  (void)reallocs;
#endif
#ifdef NTS_PROVIDER_RC
  const size_t before = nts_live_count();
  const size_t bytes = nts_live_bytes();
  NtsRegion *region = nts_region_open();
  population();
  nts_region_reset(region);
  assert(nts_live_count() == before);
  assert(nts_live_bytes() == bytes);
#endif
  puts("owned resize preserves prefix, width and provider bookkeeping");
}
