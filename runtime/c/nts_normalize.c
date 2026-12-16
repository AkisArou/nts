/* Unicode normalization: `String.prototype.normalize`, all four forms.
 *
 * The data is `nts_normalize_tables.h`, generated at emission from the
 * compiler's Unicode model (UCD 17.0, the version the pinned node reports);
 * `compiler/unicode/build/normalization.rs` documents its encoding. This file
 * is the algorithm over it; `runtime/jvm`'s `NtsNormalize` is the same
 * algorithm, and both are held to the compiler's reference
 * (`nts_unicode::normalization::normalize`) by a probe over every code point
 * in every form and NormalizationTest.txt.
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
 * write the rest straight into the output, as ICU's normalizer does: each
 * code point decomposed (Hangul by arithmetic, the compatibility pool for
 * NFKC and NFKD, the canonical pool otherwise), each run of marks put in
 * canonical order when it ends, and for NFC and NFKC each segment composed
 * in place when the next boundary arrives. A starter that cannot change is
 * copied without a lookup below the floor, and with one above it. The result
 * is built in scratch and stored at the width its units need.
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

#include "nts_normalize_tables.h"
#include "nts_runtime_storage.h"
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
/* Every form's floor is above ASCII, so an ASCII byte is a starter every
 * form keeps and the quick check skips ASCII 16 bytes at a time. */
_Static_assert(__nts_NORM_MIN_NFD >= 0x80u && __nts_NORM_MIN_NFC >= 0x80u &&
                   __nts_NORM_MIN_NFKC >= 0x80u && __nts_NORM_MIN_NFKD >= 0x80u,
               "a normalization floor below 0x80");

static inline int nts_norm_ascii16(const unsigned char *bytes) {
  uint64_t low;
  uint64_t high;
  memcpy(&low, bytes, sizeof low);
  memcpy(&high, bytes + 8, sizeof high);
  return ((low | high) & UINT64_C(0x8080808080808080)) == 0;
}

/* The length of the ASCII prefix, or at least where it ends to within 16
 * bytes; the final block overlaps the one before rather than reading past
 * the string. */
static inline uint32_t nts_norm_ascii_prefix(const unsigned char *bytes,
                                             uint32_t length) {
  uint32_t at = 0;
  while (at + 16u <= length) {
    if (!nts_norm_ascii16(bytes + at)) {
      return at;
    }
    at += 16u;
  }
  if (at < length && length >= 16u && nts_norm_ascii16(bytes + length - 16u)) {
    return length;
  }
  return at;
}

static inline uint32_t nts_norm_span8(const unsigned char *bytes,
                                      uint32_t length, int form) {
  const uint32_t floor = nts_norm_floor(form);
  int previous = 0;
  for (uint32_t at = nts_norm_ascii_prefix(bytes, length); at < length; at++) {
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
 * surrogate is its own unit. The input is read through its view
 * (`NtsUnits`), taken once per call: it does not change while it is
 * normalized, and the loops here store and call between reads, after which
 * the string's own header would be read again. */
static uint32_t nts_norm_at(NtsUnits in, uint32_t at, uint32_t *width) {
  *width = 1;
  if (!in.wide) {
    return ((const unsigned char *)in.data)[at];
  }
  const uint16_t *units = (const uint16_t *)in.data;
  const uint32_t unit = units[at];
  if (unit - 0xD800u < 0x400u && at + 1u < in.length &&
      units[at + 1u] - 0xDC00u < 0x400u) {
    *width = 2;
    return 0x10000u + ((unit - 0xD800u) << 10) + (units[at + 1u] - 0xDC00u);
  }
  return unit;
}

/* The start of the code point ending just before `at`. */
static uint32_t nts_norm_back(NtsUnits in, uint32_t at) {
  if (in.wide && at >= 2u) {
    const uint16_t *units = (const uint16_t *)in.data;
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

/* The combining class of `c`. */
static inline uint32_t nts_norm_class(uint32_t c) {
  const uint16_t v = nts_norm_canonical(c);
  return v >= __nts_NORM_MARK ? (v & 0xFFu) : 0u;
}

/* The output: UTF-16 in scratch that starts in the caller's stack buffer,
 * and the state of its tail.
 *
 * `run` is where the run of non-starters that ends the output begins (just
 * past the last starter) and `last_class` the highest class in it; a mark
 * that arrives below that sets `unsorted`, and the run is put in canonical
 * order -- a stable sort by class -- once, before anything follows it.
 * Sorting at the run's end rather than inserting each mark keeps a long run
 * in reverse order linear: JavaScript applies no stream-safe limit.
 *
 * `segment` (NFC and NFKC) is where the segment being built begins: its
 * starter, or where normalization started. A segment is composed in place
 * when the next boundary arrives, and at the end.
 *
 * While `pending` (NFC and NFKC), nothing has differed yet: the output holds
 * only the segment being built, the input up to `base` is what came before
 * it, and each segment, once composed, is compared with the input it came
 * from and dropped when equal. The first that differs makes the output real
 * (`nts_norm_materialize`), so an input the form keeps is answered without
 * touching the heap: a segment that would outgrow the stack buffer is
 * decided against the input instead (`nts_norm_kept`). `here` is
 * where the code point being decomposed starts in the input, and `mark` the
 * output's length then. */
/* The output's stack buffer, in units. */
#define NTS_NORM_STACK 256u

typedef struct NtsNormOut {
  uint16_t *units;
  uint16_t *stack;
  size_t length;
  size_t capacity;
  size_t run;
  size_t segment;
  uint32_t last_class;
  int unsorted;
  int pending;
  NtsUnits source;
  uint32_t base;
  uint32_t here;
  size_t mark;
} NtsNormOut;

static void nts_norm_grow(NtsNormOut *out, size_t more) {
  const size_t wanted = out->length + more;
  size_t next = out->capacity * 2u;
  if (next < wanted) {
    next = wanted;
  }
  if (next > (size_t)NTS_MAX_LENGTH * 2u) {
    nts_norm_out_of_memory();
  }
  uint16_t *grown;
  if (out->units == out->stack) {
    grown = nts_storage_alloc(next * sizeof(uint16_t));
    if (grown) {
      memcpy(grown, out->units, out->length * sizeof(uint16_t));
    }
  } else {
    grown = nts_storage_resize(out->units, next * sizeof(uint16_t));
  }
  if (!grown) {
    nts_norm_out_of_memory();
  }
  out->units = grown;
  out->capacity = next;
}

__attribute__((always_inline)) static inline void
nts_norm_write(NtsNormOut *out, uint32_t c) {
  if (out->length + 2u > out->capacity) {
    nts_norm_grow(out, 2u);
  }
  if (c >= 0x10000u) {
    out->units[out->length++] = (uint16_t)(0xD800u + ((c - 0x10000u) >> 10));
    out->units[out->length++] = (uint16_t)(0xDC00u + ((c - 0x10000u) & 0x3FFu));
  } else {
    out->units[out->length++] = (uint16_t)c;
  }
}

/* A sort entry: the code point above its combining class. */
#define NTS_NORM_ENTRY_CLASS(entry) ((entry) & 0xFFu)
#define NTS_NORM_ENTRY_CODE(entry) ((entry) >> 8)

/* Put the run [run, length) in canonical order: stably by class, insertion
 * for a short run and counting for a long one, so the sort is linear in the
 * run's length. */
__attribute__((noinline)) static void nts_norm_sort_run(NtsNormOut *out) {
  out->unsorted = 0;
  const size_t start = out->run;
  const size_t end = out->length;
  /* Room for the entries and, for a long run, a second copy. A run is
   * never longer than the output, and a pending output never outgrows its
   * stack buffer (`NTS_NORM_PENDING_LIMIT`), so only an output already made
   * real sorts on the heap: an input the form keeps allocates nothing. */
  uint32_t stack[2u * NTS_NORM_STACK];
  uint32_t *entries = stack;
  if (end - start > NTS_NORM_STACK) {
    entries = nts_storage_alloc((end - start) * 2u * sizeof(uint32_t));
    if (!entries) {
      nts_norm_out_of_memory();
    }
  }
  size_t count = 0;
  for (size_t at = start; at < end;) {
    uint32_t c = out->units[at++];
    if (c - 0xD800u < 0x400u && at < end && out->units[at] - 0xDC00u < 0x400u) {
      c = 0x10000u + ((c - 0xD800u) << 10) + (out->units[at++] - 0xDC00u);
    }
    entries[count++] = (c << 8) | nts_norm_class(c);
  }
  const uint32_t *sorted = entries;
  if (count <= 32u) {
    for (size_t i = 1; i < count; i++) {
      const uint32_t entry = entries[i];
      size_t j = i;
      while (j > 0 && NTS_NORM_ENTRY_CLASS(entries[j - 1u]) >
                          NTS_NORM_ENTRY_CLASS(entry)) {
        entries[j] = entries[j - 1u];
        j--;
      }
      entries[j] = entry;
    }
  } else {
    /* `entries` holds room for a second copy past its first `count`. */
    uint32_t *into = entries + (end - start);
    size_t first[257] = {0};
    for (size_t i = 0; i < count; i++) {
      first[NTS_NORM_ENTRY_CLASS(entries[i]) + 1u]++;
    }
    for (size_t k = 1; k < 257u; k++) {
      first[k] += first[k - 1u];
    }
    for (size_t i = 0; i < count; i++) {
      into[first[NTS_NORM_ENTRY_CLASS(entries[i])]++] = entries[i];
    }
    sorted = into;
  }
  size_t at = start;
  for (size_t i = 0; i < count; i++) {
    const uint32_t c = NTS_NORM_ENTRY_CODE(sorted[i]);
    if (c >= 0x10000u) {
      out->units[at++] = (uint16_t)(0xD800u + ((c - 0x10000u) >> 10));
      out->units[at++] = (uint16_t)(0xDC00u + ((c - 0x10000u) & 0x3FFu));
    } else {
      out->units[at++] = (uint16_t)c;
    }
  }
  if (entries != stack) {
    nts_storage_free(entries);
  }
}

__attribute__((always_inline)) static inline void
nts_norm_close_run(NtsNormOut *out) {
  if (out->unsorted) {
    nts_norm_sort_run(out);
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

/* Compose the segment [segment, length) in place, in canonical order
 * already: each code point combines with the last starter unless a code
 * point between them blocks it. The write position never passes the read
 * position, so the segment is rewritten where it stands. */
__attribute__((noinline)) static void nts_norm_compose(NtsNormOut *out) {
  uint16_t *units = out->units;
  const size_t end = out->length;
  size_t read = out->segment;
  size_t write = out->segment;
  /* `starter` is a unit index, or `end` for none; 256 marks a segment that
   * opens with a non-starter as blocked. */
  size_t starter = end;
  uint32_t starter_code = 0;
  uint32_t last = 256u;
  while (read < end) {
    uint32_t c = units[read++];
    if (c - 0xD800u < 0x400u && read < end && units[read] - 0xDC00u < 0x400u) {
      c = 0x10000u + ((c - 0xD800u) << 10) + (units[read++] - 0xDC00u);
    }
    const uint32_t class = nts_norm_class(c);
    if (starter != end && (last < class || last == 0)) {
      const uint32_t composite = nts_norm_compose_pair(starter_code, c);
      if (composite != 0) {
        const size_t was = starter_code >= 0x10000u ? 2u : 1u;
        const size_t now = composite >= 0x10000u ? 2u : 1u;
        if (now != was) {
          memmove(&units[starter + now], &units[starter + was],
                  (write - starter - was) * sizeof(uint16_t));
          write = write + now - was;
        }
        if (now == 2u) {
          units[starter] = (uint16_t)(0xD800u + ((composite - 0x10000u) >> 10));
          units[starter + 1u] =
              (uint16_t)(0xDC00u + ((composite - 0x10000u) & 0x3FFu));
        } else {
          units[starter] = (uint16_t)composite;
        }
        starter_code = composite;
        continue;
      }
    }
    if (class == 0) {
      starter = write;
      starter_code = c;
    }
    last = class;
    if (c >= 0x10000u) {
      units[write++] = (uint16_t)(0xD800u + ((c - 0x10000u) >> 10));
      units[write++] = (uint16_t)(0xDC00u + ((c - 0x10000u) & 0x3FFu));
    } else {
      units[write++] = (uint16_t)c;
    }
  }
  out->length = write;
}

/* Make the output real: the input before `base`, then what the output
 * holds, in a buffer with room for the rest of the input. */
__attribute__((noinline)) static void nts_norm_materialize(NtsNormOut *out) {
  const NtsUnits in = out->source;
  const size_t base = out->base;
  size_t wanted = (size_t)in.length + 16u;
  if (wanted < base + out->length + 16u) {
    wanted = base + out->length + 16u;
  }
  uint16_t *units = out->units;
  if (wanted > out->capacity) {
    if (wanted > (size_t)NTS_MAX_LENGTH * 2u) {
      nts_norm_out_of_memory();
    }
    units = nts_storage_alloc(wanted * sizeof(uint16_t));
    if (!units) {
      nts_norm_out_of_memory();
    }
    memcpy(units + base, out->units, out->length * sizeof(uint16_t));
    if (out->units != out->stack) {
      nts_storage_free(out->units);
    }
    out->units = units;
    out->capacity = wanted;
  } else if (base > 0) {
    memmove(units + base, units, out->length * sizeof(uint16_t));
  }
  if (!in.wide) {
    const unsigned char *bytes = (const unsigned char *)in.data;
    for (size_t at = 0; at < base; at++) {
      units[at] = bytes[at];
    }
  } else if (base > 0) {
    memcpy(units, in.data, base * sizeof(uint16_t));
  }
  out->length += base;
  out->run += base;
  out->segment += base;
  out->pending = 0;
}

/* While pending, the segment just composed is the output: drop it when it
 * is the input it came from, [base, here), and make the output real when it
 * is not. */
static void nts_norm_settle(NtsNormOut *out) {
  const NtsUnits in = out->source;
  const uint32_t from = out->base;
  int same = out->length == (size_t)(out->here - from);
  if (same && in.wide) {
    same = memcmp(out->units, (const uint16_t *)in.data + from,
                  out->length * sizeof(uint16_t)) == 0;
  } else if (same) {
    const unsigned char *bytes = (const unsigned char *)in.data + from;
    for (size_t at = 0; same && at < out->length; at++) {
      same = out->units[at] == bytes[at];
    }
  }
  if (!same) {
    nts_norm_materialize(out);
    return;
  }
  out->base = out->here;
  out->length = 0;
  out->run = 0;
}

/* A starter is about to begin a new segment: finish the one before it. A
 * boundary inside a code point's decomposition splits that code point, so
 * the output differs there. */
__attribute__((always_inline)) static inline void
nts_norm_open_segment(NtsNormOut *out) {
  if (out->pending && out->length != out->mark) {
    nts_norm_materialize(out);
  }
  nts_norm_close_run(out);
  if (out->length - out->segment > 1u) {
    nts_norm_compose(out);
  }
  if (out->pending) {
    nts_norm_settle(out);
  }
  out->segment = out->length;
}

/* Write a starter (class 0) and start a new run after it. */
__attribute__((always_inline)) static inline void
nts_norm_starter(NtsNormOut *out, uint32_t c) {
  nts_norm_close_run(out);
  nts_norm_write(out, c);
  out->run = out->length;
  out->last_class = 0;
}

/* Write one fully decomposed code point whose canonical value is `v`. */
__attribute__((always_inline)) static inline void
nts_norm_emit(NtsNormOut *out, uint32_t c, uint16_t v, int form) {
  if (v >= __nts_NORM_MARK && (v & 0xFFu) != 0) {
    const uint32_t class = v & 0xFFu;
    if (class < out->last_class) {
      out->unsorted = 1;
    } else {
      out->last_class = class;
    }
    nts_norm_write(out, c);
    return;
  }
  if (nts_norm_composes(form) && nts_norm_boundary(v)) {
    nts_norm_open_segment(out);
  }
  nts_norm_starter(out, c);
}

/* Write a pool entry's UTF-16 units, each code point by its value. */
static void nts_norm_emit_units(NtsNormOut *out, const uint16_t *units,
                                uint32_t count, int form) {
  for (uint32_t i = 0; i < count; i++) {
    uint32_t c = units[i];
    if (c - 0xD800u < 0x400u && i + 1u < count) {
      c = 0x10000u + ((c - 0xD800u) << 10) + (units[i + 1u] - 0xDC00u);
      i++;
    }
    nts_norm_emit(out, c, nts_norm_canonical(c), form);
  }
}

/* Whether the code point at `at` is a starter nothing before it composes
 * with or reorders across, under any form: then a primary composite before
 * it is already composed and needs no decomposing. The end of the string
 * is one. */
static int nts_norm_closes(NtsUnits in, uint32_t at, int form) {
  if (at >= in.length) {
    return 1;
  }
  uint32_t width;
  const uint32_t c = nts_norm_at(in, at, &width);
#ifdef __nts_NORMALIZE_COMPAT
  if (form >= NTS_NFKC && c >= __nts_NORM_MIN_NFKC && !nts_norm_hangul(c) &&
      nts_norm_compat(c) != 0) {
    return 0;
  }
#else
  (void)form;
#endif
  if (c < __nts_NORM_MIN_NFD || nts_norm_hangul(c)) {
    return 1;
  }
  const uint16_t v = nts_norm_canonical(c);
  return v < __nts_NORM_MIN_MAYBE ||
         (v >= __nts_NORM_MIN_NFC_YES && v < __nts_NORM_MIN_NFC_NO);
}

/* Past this many units, a pending segment is decided against the input
 * rather than built further (`nts_norm_kept`). One code point adds at most
 * its decomposition: under 64 units in every form (the canonical bound is
 * asserted here; the longest compatibility one, U+FDFA's, is 18), so the
 * stack buffer never grows while nothing has differed, and the probe's
 * allocation count would say so if it did. */
#define NTS_NORM_PENDING_LIMIT (NTS_NORM_STACK - 64u)
_Static_assert(__nts_NORM_LENGTH_MASK < 64u,
               "a canonical decomposition past the pending headroom");

/* No code point: what a walk answers at its end. */
#define NTS_NORM_DONE 0x110000u

/* A walk over the decomposition of the input [at, end) under `form`, in
 * input order and before canonical ordering: each code point as
 * `nts_normalize_from` writes it (Hangul by arithmetic, the compatibility
 * pool for NFKC, the canonical pool otherwise). A copy of a walk is a
 * position in it. */
typedef struct NtsNormWalk {
  NtsUnits in;
  uint32_t at;
  uint32_t end;
  int form;
  const uint16_t *units;
  uint32_t count;
  uint16_t jamo[3];
} NtsNormWalk;

static uint32_t nts_norm_walk(NtsNormWalk *walk) {
  if (walk->count == 0) {
    if (walk->at >= walk->end) {
      return NTS_NORM_DONE;
    }
    uint32_t width;
    const uint32_t c = nts_norm_at(walk->in, walk->at, &width);
    walk->at += width;
    if (nts_norm_hangul(c)) {
      const uint32_t index = c - NTS_HANGUL_S;
      walk->jamo[0] = (uint16_t)(NTS_HANGUL_L + index / NTS_HANGUL_N_COUNT);
      walk->jamo[1] = (uint16_t)(NTS_HANGUL_V + (index % NTS_HANGUL_N_COUNT) /
                                                    NTS_HANGUL_T_COUNT);
      walk->jamo[2] = (uint16_t)(NTS_HANGUL_T + index % NTS_HANGUL_T_COUNT);
      walk->units = walk->jamo;
      walk->count = index % NTS_HANGUL_T_COUNT != 0 ? 3u : 2u;
    } else {
#ifdef __nts_NORMALIZE_COMPAT
      const uint16_t k = walk->form >= NTS_NFKC ? nts_norm_compat(c) : 0;
      if (k != 0) {
        walk->units = &__nts_norm_compat_pool[k + 1u];
        walk->count = __nts_norm_compat_pool[k];
      } else
#endif
      {
        const uint16_t v = nts_norm_canonical(c);
        if (v < __nts_NORM_MIN_DECOMPOSITION || v >= __nts_NORM_MARK) {
          return c;
        }
        walk->units = &__nts_norm_canonical_pool[v + 1u];
        walk->count = __nts_norm_canonical_pool[v] & __nts_NORM_LENGTH_MASK;
      }
    }
  }
  uint32_t c = *walk->units++;
  walk->count--;
  if (c - 0xD800u < 0x400u && walk->count > 0) {
    c = 0x10000u + ((c - 0xD800u) << 10) + (*walk->units++ - 0xDC00u);
    walk->count--;
  }
  return c;
}

/* The same decomposition in canonical order, without a buffer: a run of
 * marks is read again once for each combining class in it, lowest first,
 * giving out that class's marks in the order they came. */
typedef struct NtsNormSorted {
  NtsNormWalk walk;
  NtsNormWalk run;
  NtsNormWalk pass;
  uint32_t run_length;
  uint32_t pass_left;
  uint32_t run_left;
  uint32_t class;
  uint32_t next_class;
  /* What ended the last run, a starter or the end, given out after it. */
  uint32_t after;
  int has_after;
} NtsNormSorted;

static uint32_t nts_norm_sorted(NtsNormSorted *sorted) {
  for (;;) {
    if (sorted->run_left > 0) {
      while (sorted->pass_left > 0) {
        const uint32_t c = nts_norm_walk(&sorted->pass);
        sorted->pass_left--;
        const uint32_t class = nts_norm_class(c);
        if (class == sorted->class) {
          sorted->run_left--;
          return c;
        }
        if (class > sorted->class && class < sorted->next_class) {
          sorted->next_class = class;
        }
      }
      sorted->class = sorted->next_class;
      sorted->next_class = 256u;
      sorted->pass = sorted->run;
      sorted->pass_left = sorted->run_length;
      continue;
    }
    if (sorted->has_after) {
      sorted->has_after = 0;
      return sorted->after;
    }
    const NtsNormWalk start = sorted->walk;
    const uint32_t c = nts_norm_walk(&sorted->walk);
    if (c == NTS_NORM_DONE || nts_norm_class(c) == 0) {
      return c;
    }
    /* A run begins: measure it and its lowest class, and keep what ended it
     * (a starter, or the end) for after it. */
    uint32_t length = 1;
    uint32_t lowest = nts_norm_class(c);
    for (;;) {
      const uint32_t next = nts_norm_walk(&sorted->walk);
      const uint32_t class = next == NTS_NORM_DONE ? 0u : nts_norm_class(next);
      if (class == 0) {
        sorted->after = next;
        sorted->has_after = 1;
        break;
      }
      length++;
      if (class < lowest) {
        lowest = class;
      }
    }
    sorted->run = start;
    sorted->pass = start;
    sorted->run_length = length;
    sorted->pass_left = length;
    sorted->run_left = length;
    sorted->class = lowest;
    sorted->next_class = 256u;
  }
}

/* Whether the code point at `at` is `c`. */
static int nts_norm_input_is(NtsUnits in, uint32_t at, uint32_t c) {
  uint32_t width;
  return nts_norm_at(in, at, &width) == c;
}

/* Whether `form` (NFC or NFKC) keeps the input [from, end), which is whole
 * segments: its decomposition in canonical order, composed as
 * `nts_norm_compose` composes, compared with the input code point by code
 * point as the composition gives each out. A starter is compared once
 * nothing later can compose with it; what follows it is compared as it
 * comes. Nothing is buffered, so a segment of any length -- a letter under
 * hundreds of marks -- is decided without allocating. */
__attribute__((noinline)) static int
nts_norm_kept(NtsUnits input, uint32_t from, uint32_t end, int form) {
  NtsNormSorted sorted = {0};
  sorted.walk = (NtsNormWalk){input, from, end, form, NULL, 0, {0, 0, 0}};
  uint32_t in = from;
  int has_starter = 0;
  uint32_t starter = 0;
  uint32_t starter_at = 0;
  uint32_t last = 256u;
  for (;;) {
    const uint32_t c = nts_norm_sorted(&sorted);
    if (c == NTS_NORM_DONE) {
      break;
    }
    const uint32_t class = nts_norm_class(c);
    if (has_starter && (last < class || last == 0)) {
      const uint32_t composite = nts_norm_compose_pair(starter, c);
      if (composite != 0) {
        starter = composite;
        continue;
      }
    }
    if (in >= end) {
      return 0;
    }
    uint32_t width;
    const uint32_t there = nts_norm_at(input, in, &width);
    if (class == 0) {
      if (has_starter && !nts_norm_input_is(input, starter_at, starter)) {
        return 0;
      }
      has_starter = 1;
      starter = c;
      starter_at = in;
    } else if (there != c) {
      return 0;
    }
    in += width;
    last = class;
  }
  return in == end &&
         (!has_starter || nts_norm_input_is(input, starter_at, starter));
}

/* Where the segment holding `at` ends: the next code point at or past `at`
 * that `nts_normalize_from` would open a segment for, or the end. */
static uint32_t nts_norm_segment_end(NtsUnits in, uint32_t at, int form,
                                     uint32_t copy) {
  while (at < in.length) {
    uint32_t width;
    const uint32_t c = nts_norm_at(in, at, &width);
    if (c < copy || nts_norm_hangul(c)) {
      return at;
    }
    const uint16_t *first = NULL;
#ifdef __nts_NORMALIZE_COMPAT
    const uint16_t k = form >= NTS_NFKC ? nts_norm_compat(c) : 0;
    if (k != 0) {
      first = &__nts_norm_compat_pool[k + 1u];
    }
#else
    (void)form;
#endif
    const uint16_t v = nts_norm_canonical(c);
    if (first == NULL && v >= __nts_NORM_MIN_DECOMPOSITION &&
        v < __nts_NORM_MARK) {
      first = &__nts_norm_canonical_pool[v + 1u];
    }
    uint32_t lead = c;
    if (first != NULL) {
      lead = first[0];
      if (lead - 0xD800u < 0x400u) {
        lead = 0x10000u + ((lead - 0xD800u) << 10) + (first[1] - 0xDC00u);
      }
    }
    if (nts_norm_boundary(nts_norm_canonical(lead))) {
      return at;
    }
    at += width;
  }
  return at;
}

/* The answer when nothing would change: the input, retained. Owned (+1)
 * exactly as a fresh answer is. */
static NtsString *nts_norm_unchanged(const NtsString *s) {
  nts_retain((NtsHeader *)s);
  return (NtsString *)s;
}

/* Normalize from the first unit that may change (`span`). Out of line: the
 * quick check is what most calls run, and it is inlined per form.
 *
 * Each code point is decomposed straight into the output (Hangul by
 * arithmetic, the compatibility pool for NFKC and NFKD, the canonical pool
 * otherwise), marks are put in canonical order at the end of their run, and
 * NFC and NFKC compose each segment in place when the next boundary arrives.
 * A starter below `copy` (no decomposition, combines with nothing before it)
 * is copied as it is, and so, for the composing forms, is a primary
 * composite NFC keeps when what follows it closes its segment.
 *
 * The composing forms start pending: a quick-check "maybe" that composes
 * back to itself, as `q` and U+0301 do, answers the input, unallocated. The
 * decomposing forms' quick check stops only where the text changes, so their
 * output is real from the start. */
__attribute__((noinline)) static NtsString *
nts_normalize_from(const NtsString *s, uint32_t span, int form) {
  const NtsUnits in = nts_units(s);
  const uint32_t length = in.length;
  uint32_t start = span;
  while (start > 0) {
    start = nts_norm_back(in, start);
    uint32_t width;
    const uint32_t c = nts_norm_at(in, start, &width);
    if (nts_norm_hangul(c) || nts_norm_boundary(nts_norm_canonical(c))) {
      break;
    }
  }

  const int composes = nts_norm_composes(form);
  uint16_t stack[NTS_NORM_STACK];
  NtsNormOut out = {stack, stack, 0,  NTS_NORM_STACK, 0,     0, 0,
                    0,     1,     in, start,          start, 0};
  if (!composes) {
    nts_norm_materialize(&out);
  }
  const uint32_t floor = nts_norm_floor(form);
  /* Below both the form's floor and the first decomposable code point. */
  const uint32_t copy = floor < __nts_NORM_MIN_NFD ? floor : __nts_NORM_MIN_NFD;
  uint32_t at = start;
  while (at < length) {
    /* A segment outgrowing the stack buffer before anything differed is
     * decided where it stands: kept, it is skipped whole; otherwise the
     * output is made real and the segment built on the heap. */
    if (out.pending && out.length > NTS_NORM_PENDING_LIMIT) {
      const uint32_t end = nts_norm_segment_end(in, at, form, copy);
      if (nts_norm_kept(in, out.base, end, form)) {
        out.base = end;
        out.length = 0;
        out.run = 0;
        out.segment = 0;
        out.last_class = 0;
        out.unsorted = 0;
        at = end;
        continue;
      }
      nts_norm_materialize(&out);
    }
    out.here = at;
    out.mark = out.length;
    uint32_t width;
    const uint32_t c = nts_norm_at(in, at, &width);
    at += width;
    if (c < copy) {
      if (composes) {
        nts_norm_open_segment(&out);
      }
      nts_norm_starter(&out, c);
      continue;
    }
    if (nts_norm_hangul(c)) {
      if (composes && nts_norm_closes(in, at, form)) {
        nts_norm_open_segment(&out);
        nts_norm_starter(&out, c);
        continue;
      }
      const uint32_t index = c - NTS_HANGUL_S;
      const uint32_t l = NTS_HANGUL_L + index / NTS_HANGUL_N_COUNT;
      const uint32_t v =
          NTS_HANGUL_V + (index % NTS_HANGUL_N_COUNT) / NTS_HANGUL_T_COUNT;
      nts_norm_emit(&out, l, nts_norm_canonical(l), form);
      nts_norm_emit(&out, v, nts_norm_canonical(v), form);
      if (index % NTS_HANGUL_T_COUNT != 0) {
        const uint32_t t = NTS_HANGUL_T + index % NTS_HANGUL_T_COUNT;
        nts_norm_emit(&out, t, nts_norm_canonical(t), form);
      }
      continue;
    }
#ifdef __nts_NORMALIZE_COMPAT
    if (form >= NTS_NFKC) {
      const uint16_t k = nts_norm_compat(c);
      if (k != 0) {
        nts_norm_emit_units(&out, &__nts_norm_compat_pool[k + 1u],
                            __nts_norm_compat_pool[k], form);
        continue;
      }
    }
#endif
    const uint16_t v = nts_norm_canonical(c);
    if (v >= __nts_NORM_MIN_DECOMPOSITION && v < __nts_NORM_MARK) {
      if (composes && v >= __nts_NORM_MIN_NFC_YES &&
          v < __nts_NORM_MIN_NFC_NO && nts_norm_closes(in, at, form)) {
        nts_norm_open_segment(&out);
        nts_norm_starter(&out, c);
        continue;
      }
      nts_norm_emit_units(&out, &__nts_norm_canonical_pool[v + 1u],
                          __nts_norm_canonical_pool[v] & __nts_NORM_LENGTH_MASK,
                          form);
      continue;
    }
    nts_norm_emit(&out, c, v, form);
  }
  out.here = length;
  out.mark = out.length;
  if (composes) {
    nts_norm_open_segment(&out);
  } else {
    nts_norm_close_run(&out);
  }
  NtsString *result = out.pending
                          ? nts_norm_unchanged(s)
                          : nts_str_alloc(out.units, (uint32_t)out.length);
  if (out.units != out.stack) {
    nts_storage_free(out.units);
  }
  return result;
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
  NTS_NOT_REFUSED(s);
  return nts_normalize_as(s, NTS_NFC);
}

NtsString *nts_str_normalize_nfd(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_normalize_as(s, NTS_NFD);
}

#ifdef __nts_NORMALIZE_COMPAT
NtsString *nts_str_normalize_nfkc(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_normalize_as(s, NTS_NFKC);
}

NtsString *nts_str_normalize_nfkd(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_normalize_as(s, NTS_NFKD);
}

/* A form chosen at run time, already checked by `nts_str_normalization_form`
 * (the compiler throws the RangeError for -1 before calling this). */
NtsString *nts_str_normalize(const NtsString *s, double form) {
  NTS_NOT_REFUSED(s);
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
  NTS_NOT_REFUSED(name);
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
