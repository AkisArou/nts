/* Unicode normalization: `String.prototype.normalize`, all four forms.
 *
 * The data is `nts_normalize_tables.h`, generated at emission from the
 * compiler's Unicode model (UCD 17.0, the version the pinned node reports);
 * `compiler/unicode/build/normalization.rs` documents its encoding. This file
 * is the algorithm over it, and mirrors the compiler's reference
 * (`nts_unicode::normalization::normalize`) step for step, which a runtime
 * probe holds it to over every code point.
 *
 * # The shapes, fastest first
 *
 * A one-byte string is already NFC (every Latin-1 code point is a starter NFC
 * keeps), and one holding only ASCII is already in every form: both come back
 * as they are. Otherwise a quick check walks the string to the first code
 * point that may change. Below the form's floor (`__nts_NORM_MIN_*`) a unit is
 * a starter the form keeps, decided by one comparison; above it the canonical
 * trie's value says, without reading the pool, whether the code point is kept,
 * and its combining class for the ordering check. A string the check passes
 * comes back retained, with no allocation -- node allocates a copy even then.
 *
 * # When something may change
 *
 * Back up to the last segment boundary before that code point (a starter
 * nothing before it can compose with or reorder across), copy the prefix, and
 * normalize the rest one segment at a time: decompose each code point (Hangul
 * by arithmetic, the compatibility pool for NFKC and NFKD, the canonical pool
 * otherwise), cut the segment before each boundary, put each segment's marks
 * in canonical order, compose it for NFC and NFKC, and write it as UTF-16. The
 * result is built in scratch and stored at the width its units need.
 *
 * The result is owned (+1) either way. The compiler models it as
 * `MakesOrRetains`, exactly as case conversion's.
 *
 * Lone surrogates are inert starters: kept where they are, composing with
 * nothing, as in node. */

/* Before any system header, which is what a feature-test macro requires. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
/* Darwin: see `nts_runtime.c`, which needs this for the same header. */
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif

#define NTS_RUNTIME_STORAGE
#include "nts_normalize_tables.h"
#include "nts_unicode.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The product's own from here on (nts_runtime.h's symbol region). */
NTS_RUNTIME_SYMBOLS_BEGIN

/* The forms, numbered as `nts_str_normalization_form` answers them. */
enum { NTS_NFC = 0, NTS_NFD = 1, NTS_NFKC = 2, NTS_NFKD = 3 };

static inline int nts_norm_composes(int form) { return (form & 1) == 0; }

static inline uint32_t nts_norm_floor(int form) {
  switch (form) {
  case NTS_NFC:
    return __nts_NORM_MIN_NFC;
  case NTS_NFD:
    return __nts_NORM_MIN_NFD;
#ifdef __nts_NORMALIZE_COMPAT
  case NTS_NFKC:
    return __nts_NORM_MIN_NFKC;
  default:
    return __nts_NORM_MIN_NFKD;
#else
  default:
    return __nts_NORM_MIN_NFD;
#endif
  }
}

#define NTS_NORM_ROW_SHIFT (__nts_NORM_TOP_SHIFT - __nts_NORM_BLOCK_SHIFT)

static inline uint16_t nts_norm_lookup(const uint8_t *top, const uint16_t *mid,
                                       const uint16_t *data, uint32_t c) {
  if (c >= __nts_NORM_TRIE_LIMIT) {
    return 0;
  }
  const uint32_t row = (uint32_t)top[c >> __nts_NORM_TOP_SHIFT]
                       << NTS_NORM_ROW_SHIFT;
  const uint32_t block = mid[row + ((c >> __nts_NORM_BLOCK_SHIFT) &
                                    ((1u << NTS_NORM_ROW_SHIFT) - 1u))];
  return data[block + (c & ((1u << __nts_NORM_BLOCK_SHIFT) - 1u))];
}

static inline uint16_t nts_norm_canonical(uint32_t c) {
  return nts_norm_lookup(__nts_norm_canonical_top, __nts_norm_canonical_mid,
                         __nts_norm_canonical_data, c);
}

#ifdef __nts_NORMALIZE_COMPAT
static inline uint16_t nts_norm_compat(uint32_t c) {
  return nts_norm_lookup(__nts_norm_compat_top, __nts_norm_compat_mid,
                         __nts_norm_compat_data, c);
}
#endif

/* Hangul, by the arithmetic the standard gives. */
#define NTS_HANGUL_S 0xAC00u
#define NTS_HANGUL_L 0x1100u
#define NTS_HANGUL_V 0x1161u
#define NTS_HANGUL_T 0x11A7u
#define NTS_HANGUL_L_COUNT 19u
#define NTS_HANGUL_V_COUNT 21u
#define NTS_HANGUL_T_COUNT 28u
#define NTS_HANGUL_N_COUNT (NTS_HANGUL_V_COUNT * NTS_HANGUL_T_COUNT)
#define NTS_HANGUL_COUNT (NTS_HANGUL_L_COUNT * NTS_HANGUL_N_COUNT)

static inline int nts_norm_hangul(uint32_t c) {
  return c - NTS_HANGUL_S < NTS_HANGUL_COUNT;
}

/* A segment boundary: a starter no earlier code point composes with or
 * reorders across. Pool values past the compose-only region answer no, which
 * only makes a segment longer. */
static inline int nts_norm_boundary(uint16_t value) {
  return value < __nts_NORM_MIN_MAYBE;
}

/* What the quick check makes of one code point at or above the floor: -1 when
 * it may change under `form`, else its combining class. */
static inline int nts_norm_check(uint32_t c, int form) {
  if (nts_norm_hangul(c)) {
    return nts_norm_composes(form) ? 0 : -1;
  }
#ifdef __nts_NORMALIZE_COMPAT
  if (form >= NTS_NFKC && nts_norm_compat(c) != 0) {
    return -1;
  }
#endif
  const uint16_t v = nts_norm_canonical(c);
  if (v >= __nts_NORM_MARK) {
    if ((v & __nts_NORM_MARK_COMBINES_BACK) && nts_norm_composes(form)) {
      return -1;
    }
    return v & 0xFFu;
  }
  if (v < __nts_NORM_MIN_MAYBE) {
    return 0;
  }
  if (v < __nts_NORM_MIN_DECOMPOSITION) {
    return nts_norm_composes(form) ? -1 : 0;
  }
  if (v >= __nts_NORM_MIN_NFC_YES && v < __nts_NORM_MIN_NFC_NO &&
      nts_norm_composes(form)) {
    return 0;
  }
  return -1;
}

/* The index of the first unit that may change, or `length`. */
static inline uint32_t nts_norm_span8(const unsigned char *bytes,
                                      uint32_t length, int form) {
  const uint32_t floor = nts_norm_floor(form);
  int previous = 0;
  for (uint32_t at = 0; at < length; at++) {
    const uint32_t c = bytes[at];
    if (c < floor) {
      previous = 0;
      continue;
    }
    const int class = nts_norm_check(c, form);
    if (class < 0 || (class != 0 && class < previous)) {
      return at;
    }
    previous = class;
  }
  return length;
}

static inline uint32_t nts_norm_span16(const uint16_t *units, uint32_t length,
                                       int form) {
  const uint32_t floor = nts_norm_floor(form);
  int previous = 0;
  uint32_t at = 0;
  while (at < length) {
    uint32_t c = units[at];
    if (c < floor) {
      previous = 0;
      at++;
      continue;
    }
    uint32_t width = 1;
    if (c - 0xD800u < 0x400u && at + 1u < length &&
        units[at + 1u] - 0xDC00u < 0x400u) {
      c = 0x10000u + ((c - 0xD800u) << 10) + (units[at + 1u] - 0xDC00u);
      width = 2;
    }
    const int class = nts_norm_check(c, form);
    if (class < 0 || (class != 0 && class < previous)) {
      return at;
    }
    previous = class;
    at += width;
  }
  return length;
}

/* The code point at `at` in either width, and how many units it took; a lone
 * surrogate is its own unit. */
static uint32_t nts_norm_at(const NtsString *s, uint32_t at, uint32_t *width) {
  *width = 1;
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    return NTS_ELEMENTS(s, unsigned char)[at];
  }
  const uint16_t *units = NTS_ELEMENTS(s, uint16_t);
  const uint32_t unit = units[at];
  if (unit - 0xD800u < 0x400u && at + 1u < s->length &&
      units[at + 1u] - 0xDC00u < 0x400u) {
    *width = 2;
    return 0x10000u + ((unit - 0xD800u) << 10) + (units[at + 1u] - 0xDC00u);
  }
  return unit;
}

/* The start of the code point ending just before `at`. */
static uint32_t nts_norm_back(const NtsString *s, uint32_t at) {
  if ((s->flags & NTS_TWO_BYTE) != 0 && at >= 2u) {
    const uint16_t *units = NTS_ELEMENTS(s, uint16_t);
    if (units[at - 1u] - 0xDC00u < 0x400u &&
        units[at - 2u] - 0xD800u < 0x400u) {
      return at - 2u;
    }
  }
  return at - 1u;
}

static _Noreturn void nts_norm_out_of_memory(void) {
  fprintf(stderr, NTS_REFUSED "out of memory normalizing a string\n");
  abort();
}

/* A scratch array starting in the caller's stack buffer. */
typedef struct NtsNormScratch {
  void *items;
  void *stack;
  size_t length;
  size_t capacity;
  size_t size;
} NtsNormScratch;

static void nts_norm_reserve(NtsNormScratch *scratch, size_t more) {
  const size_t wanted = scratch->length + more;
  if (wanted <= scratch->capacity) {
    return;
  }
  size_t next = scratch->capacity * 2u;
  if (next < wanted) {
    next = wanted;
  }
  if (next > (size_t)NTS_MAX_LENGTH * 2u) {
    nts_norm_out_of_memory();
  }
  void *grown;
  if (scratch->items == scratch->stack) {
    grown = nts_storage_alloc(next * scratch->size);
    if (grown) {
      memcpy(grown, scratch->items, scratch->length * scratch->size);
    }
  } else {
    grown = nts_storage_resize(scratch->items, next * scratch->size);
  }
  if (!grown) {
    nts_norm_out_of_memory();
  }
  scratch->items = grown;
  scratch->capacity = next;
}

static void nts_norm_release(NtsNormScratch *scratch) {
  if (scratch->items != scratch->stack) {
    nts_storage_free(scratch->items);
  }
}

static void nts_norm_put(NtsNormScratch *out, uint32_t c) {
  nts_norm_reserve(out, 2u);
  uint16_t *units = (uint16_t *)out->items;
  if (c >= 0x10000u) {
    units[out->length++] = (uint16_t)(0xD800u + ((c - 0x10000u) >> 10));
    units[out->length++] = (uint16_t)(0xDC00u + ((c - 0x10000u) & 0x3FFu));
  } else {
    units[out->length++] = (uint16_t)c;
  }
}

/* The primary composite of `first` and `second`, or 0. */
static uint32_t nts_norm_compose_pair(uint32_t first, uint32_t second) {
  if (first - NTS_HANGUL_L < NTS_HANGUL_L_COUNT &&
      second - NTS_HANGUL_V < NTS_HANGUL_V_COUNT) {
    return NTS_HANGUL_S + ((first - NTS_HANGUL_L) * NTS_HANGUL_V_COUNT +
                           (second - NTS_HANGUL_V)) *
                              NTS_HANGUL_T_COUNT;
  }
  if (nts_norm_hangul(first) &&
      (first - NTS_HANGUL_S) % NTS_HANGUL_T_COUNT == 0 &&
      second - (NTS_HANGUL_T + 1u) < NTS_HANGUL_T_COUNT - 1u) {
    return first + (second - NTS_HANGUL_T);
  }
  const uint16_t v = nts_norm_canonical(first);
  if (v == 0 || v >= __nts_NORM_MARK) {
    return 0;
  }
  const uint16_t header = __nts_norm_canonical_pool[v];
  if ((header & __nts_NORM_HAS_COMPOSITIONS) == 0) {
    return 0;
  }
  const uint32_t list = (uint32_t)v + 1u + (header & __nts_NORM_LENGTH_MASK);
  const uint32_t count = __nts_norm_canonical_pool[list];
  const uint16_t *entry = &__nts_norm_canonical_pool[list + 1u];
  for (uint32_t i = 0; i < count; i++, entry += 3) {
    const uint32_t planes = entry[2];
    const uint32_t s = entry[0] | ((planes & 0xFFu) << 16);
    if (s == second) {
      return entry[1] | ((planes >> 8) << 16);
    }
    if (s > second) {
      break;
    }
  }
  return 0;
}

/* A segment entry: the code point above its combining class. */
#define NTS_NORM_CLASS(entry) ((entry) & 0xFFu)
#define NTS_NORM_CODE(entry) ((entry) >> 8)

/* Order, compose if the form does, and write one segment. */
static void nts_norm_flush(NtsNormScratch *segment, NtsNormScratch *out,
                           int form) {
  uint32_t *items = (uint32_t *)segment->items;
  const size_t length = segment->length;
  for (size_t i = 1; i < length; i++) {
    const uint32_t entry = items[i];
    const uint32_t class = NTS_NORM_CLASS(entry);
    if (class == 0) {
      continue;
    }
    size_t j = i;
    while (j > 0 && NTS_NORM_CLASS(items[j - 1u]) > class) {
      items[j] = items[j - 1u];
      j--;
    }
    items[j] = entry;
  }
  size_t kept = length;
  if (nts_norm_composes(form) && length > 1u) {
    /* `starter` is an index, or `length` for none; 256 marks a segment that
     * opens with a non-starter as blocked. */
    size_t starter = NTS_NORM_CLASS(items[0]) == 0 ? 0 : length;
    uint32_t last = starter == 0 ? 0u : 256u;
    kept = 1;
    for (size_t i = 1; i < length; i++) {
      const uint32_t entry = items[i];
      const uint32_t class = NTS_NORM_CLASS(entry);
      if (starter != length && (last < class || last == 0)) {
        const uint32_t composite = nts_norm_compose_pair(
            NTS_NORM_CODE(items[starter]), NTS_NORM_CODE(entry));
        if (composite != 0) {
          items[starter] = composite << 8;
          continue;
        }
      }
      if (class == 0) {
        starter = kept;
      }
      last = class;
      items[kept++] = entry;
    }
  }
  for (size_t i = 0; i < kept; i++) {
    nts_norm_put(out, NTS_NORM_CODE(items[i]));
  }
  segment->length = 0;
}

/* Append one decomposed code point, cutting the segment before a boundary. */
static void nts_norm_push(NtsNormScratch *segment, NtsNormScratch *out,
                          uint32_t c, int form) {
  const uint16_t v = nts_norm_canonical(c);
  if (segment->length != 0 && nts_norm_boundary(v)) {
    nts_norm_flush(segment, out, form);
  }
  nts_norm_reserve(segment, 1u);
  const uint32_t class = v >= __nts_NORM_MARK ? (v & 0xFFu) : 0u;
  ((uint32_t *)segment->items)[segment->length++] = (c << 8) | class;
}

/* Push a pool entry's UTF-16 units as code points. */
static void nts_norm_push_units(NtsNormScratch *segment, NtsNormScratch *out,
                                const uint16_t *units, uint32_t count,
                                int form) {
  for (uint32_t i = 0; i < count; i++) {
    uint32_t c = units[i];
    if (c - 0xD800u < 0x400u && i + 1u < count) {
      c = 0x10000u + ((c - 0xD800u) << 10) + (units[i + 1u] - 0xDC00u);
      i++;
    }
    nts_norm_push(segment, out, c, form);
  }
}

static void nts_norm_decompose(NtsNormScratch *segment, NtsNormScratch *out,
                               uint32_t c, int form) {
  if (nts_norm_hangul(c)) {
    const uint32_t index = c - NTS_HANGUL_S;
    nts_norm_push(segment, out, NTS_HANGUL_L + index / NTS_HANGUL_N_COUNT,
                  form);
    nts_norm_push(
        segment, out,
        NTS_HANGUL_V + (index % NTS_HANGUL_N_COUNT) / NTS_HANGUL_T_COUNT, form);
    if (index % NTS_HANGUL_T_COUNT != 0) {
      nts_norm_push(segment, out, NTS_HANGUL_T + index % NTS_HANGUL_T_COUNT,
                    form);
    }
    return;
  }
#ifdef __nts_NORMALIZE_COMPAT
  if (form >= NTS_NFKC) {
    const uint16_t k = nts_norm_compat(c);
    if (k != 0) {
      nts_norm_push_units(segment, out, &__nts_norm_compat_pool[k + 1u],
                          __nts_norm_compat_pool[k], form);
      return;
    }
  }
#endif
  const uint16_t v = nts_norm_canonical(c);
  if (v >= __nts_NORM_MIN_DECOMPOSITION && v < __nts_NORM_MARK) {
    nts_norm_push_units(segment, out, &__nts_norm_canonical_pool[v + 1u],
                        __nts_norm_canonical_pool[v] & __nts_NORM_LENGTH_MASK,
                        form);
    return;
  }
  nts_norm_push(segment, out, c, form);
}

/* Normalize from the first unit that may change (`span`). Out of line: the
 * quick check is what most calls run, and it is inlined per form. */
__attribute__((noinline)) static NtsString *
nts_normalize_from(const NtsString *s, uint32_t span, int form) {
  const uint32_t length = s->length;
  uint32_t start = span;
  while (start > 0) {
    start = nts_norm_back(s, start);
    uint32_t width;
    const uint32_t c = nts_norm_at(s, start, &width);
    if (nts_norm_hangul(c) || nts_norm_boundary(nts_norm_canonical(c))) {
      break;
    }
  }

  uint16_t out_stack[256];
  uint32_t segment_stack[64];
  NtsNormScratch out = {out_stack, out_stack, 0, 256, sizeof(uint16_t)};
  NtsNormScratch segment = {segment_stack, segment_stack, 0, 64,
                            sizeof(uint32_t)};
  nts_norm_reserve(&out, (size_t)length + 16u);
  uint16_t *units = (uint16_t *)out.items;
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    const unsigned char *bytes = NTS_ELEMENTS(s, unsigned char);
    for (uint32_t at = 0; at < start; at++) {
      units[at] = bytes[at];
    }
  } else if (start > 0) {
    memcpy(units, NTS_ELEMENTS(s, uint16_t), (size_t)start * 2u);
  }
  out.length = start;

  uint32_t at = start;
  while (at < length) {
    uint32_t width;
    const uint32_t c = nts_norm_at(s, at, &width);
    at += width;
    nts_norm_decompose(&segment, &out, c, form);
  }
  if (segment.length != 0) {
    nts_norm_flush(&segment, &out, form);
  }
  NtsString *result =
      nts_str_alloc((const uint16_t *)out.items, (uint32_t)out.length);
  nts_norm_release(&segment);
  nts_norm_release(&out);
  return result;
}

/* The answer when nothing would change: the input, retained. Owned (+1)
 * exactly as a fresh answer is. */
static NtsString *nts_norm_unchanged(const NtsString *s) {
  nts_retain((NtsHeader *)s);
  return (NtsString *)s;
}

__attribute__((always_inline)) static inline NtsString *
nts_normalize_as(const NtsString *s, int form) {
  const uint32_t length = s->length;
  uint32_t span;
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    if (form == NTS_NFC) {
      return nts_norm_unchanged(s);
    }
    span = nts_norm_span8(NTS_ELEMENTS(s, unsigned char), length, form);
  } else {
    span = nts_norm_span16(NTS_ELEMENTS(s, uint16_t), length, form);
  }
  if (span == length) {
    return nts_norm_unchanged(s);
  }
  return nts_normalize_from(s, span, form);
}

NtsString *nts_str_normalize_nfc(const NtsString *s) {
  return nts_normalize_as(s, NTS_NFC);
}

NtsString *nts_str_normalize_nfd(const NtsString *s) {
  return nts_normalize_as(s, NTS_NFD);
}

#ifdef __nts_NORMALIZE_COMPAT
NtsString *nts_str_normalize_nfkc(const NtsString *s) {
  return nts_normalize_as(s, NTS_NFKC);
}

NtsString *nts_str_normalize_nfkd(const NtsString *s) {
  return nts_normalize_as(s, NTS_NFKD);
}

/* A form chosen at run time, already checked by `nts_str_normalization_form`
 * (the compiler throws the RangeError for -1 before calling this). */
NtsString *nts_str_normalize(const NtsString *s, double form) {
  switch ((int)form) {
  case NTS_NFC:
    return nts_normalize_as(s, NTS_NFC);
  case NTS_NFD:
    return nts_normalize_as(s, NTS_NFD);
  case NTS_NFKC:
    return nts_normalize_as(s, NTS_NFKC);
  default:
    return nts_normalize_as(s, NTS_NFKD);
  }
}
#endif

/* "NFC", "NFD", "NFKC" or "NFKD" as 0 to 3, anything else as -1. */
double nts_str_normalization_form(const NtsString *name) {
  const uint32_t length = name->length;
  if (length < 3u || length > 4u) {
    return -1.0;
  }
  uint32_t c[4] = {0, 0, 0, 0};
  for (uint32_t at = 0; at < length; at++) {
    c[at] = (name->flags & NTS_TWO_BYTE)
                ? NTS_ELEMENTS(name, uint16_t)[at]
                : NTS_ELEMENTS(name, unsigned char)[at];
  }
  if (c[0] != 'N' || c[1] != 'F') {
    return -1.0;
  }
  if (length == 3u) {
    return c[2] == 'C' ? NTS_NFC : c[2] == 'D' ? NTS_NFD : -1.0;
  }
  if (c[2] != 'K') {
    return -1.0;
  }
  return c[3] == 'C' ? NTS_NFKC : c[3] == 'D' ? NTS_NFKD : -1.0;
}

NTS_RUNTIME_SYMBOLS_END
