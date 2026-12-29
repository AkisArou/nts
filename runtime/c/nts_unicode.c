/* Unicode case conversion: `toLowerCase` and `toUpperCase`.
 *
 * The data is `nts_unicode_tables.h`, generated at emission from the
 * compiler's Unicode model (UCD 17.0, the version the pinned node reports).
 * This file is the algorithm over it. It replaced quickjs-ng's `lre_case_conv`
 * with compiler-owned, deduplicated tables. Ordinary BMP entries combine
 * their XOR delta and mapping facts in the same two-level lookup.
 *
 * # The shapes, fastest first
 *
 * One-byte strings convert one byte at a time (ASCII by arithmetic, Latin-1
 * by a 256-entry table), apart from the three characters whose uppercase
 * leaves one byte. A two-byte string holding only ASCII narrows to one byte.
 * Everything else takes the general path: the two-level tables, with astral
 * characters in constant-delta ranges and the expansions (ß to SS, İ to
 * i + combining dot) in an exception pool directly indexed by the table.
 *
 * # Unchanged text keeps its string
 *
 * Converting text that has nothing to convert is common -- sorting keys,
 * normalising what is already normal -- and node answers it with the same
 * string. So does this: each path first asks whether anything would change,
 * and if not, the input comes back retained, no allocation. The result is
 * owned (+1) either way; the compiler models that as `MakesOrRetains`, and a
 * region clone calls this only on text it made or immortal text, because the
 * retain is a count a count-free clone has no release for. The
 * changed-only entry lets a local native continuation borrow its input
 * when there was no change.
 *
 * Scan to the first change, then determine the result's UTF-16 length and
 * storage width before allocating it. A short changed suffix fits in a
 * bounded temporary and is mapped once. A longer suffix is counted and
 * written directly. The unchanged prefix is copied at the result width. An
 * ordinary change followed by a wide identity span already gives both size
 * facts, so it can copy the source and replace the changed unit.
 *
 * # The languages with rules of their own
 *
 * `toLocaleLowerCase` and `toLocaleUpperCase` differ from the default only for
 * Azerbaijani and Turkish (`i` keeps its dot), Lithuanian (`i` keeps its dot
 * under an accent) and Greek (uppercase drops accents). Text holding nothing
 * such a rule reads takes the paths above. The rest is converted one code
 * point at a time, twice: a count that also notes the storage width and
 * whether anything changed, then a write into the exact allocation.
 *
 * No context but one. The default (locale-insensitive) conversion is
 * per-character except `Final_Sigma`: a capital sigma lowercases to the
 * final form ς when a cased character precedes it and none follows, skipping
 * case-ignorable characters on both sides. The context is read from the
 * *original* string, never from the partially converted output -- that is
 * what the UCD's own header for the condition says, and a sigma after a
 * character this pass changed is still after the character that was there. */

/* Before any system header, which is what a feature-test macro requires.
 * `nts_runtime.c` says the same for its own translation unit; this is a
 * second one and gets no benefit from that. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
/* Darwin: see `nts_runtime.c`, which needs this for the same header. */
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif

#include "nts_unicode.h"
#include "nts_unicode_tables.h"

#include <stdio.h>
#include <stdlib.h>

#if defined(__AVX2__)
#include <immintrin.h>
#endif

/* The product's own from here on (nts_runtime.h's symbol region). */
NTS_RUNTIME_SYMBOLS_BEGIN

/* The compiler emits each direction's Latin-1 table from the same UCD model.
 * Uppercase excludes the three inputs whose result leaves one byte before
 * reading this table. No runtime initialization or mutable table is needed. */

static NtsString *nts_case_unchanged(const NtsString *s, bool changed_only) {
  NTS_NOT_REFUSED(s);
  if (changed_only) {
    return NULL;
  }
  nts_retain((NtsHeader *)s);
  return (NtsString *)s;
}

/* Classify ASCII and conversion changes in one SIMD scan. The final vector
 * overlaps the previous one instead of reading beyond the string; OR reduction
 * makes repeated lanes harmless. Short strings use the same flags scalarly. */
typedef unsigned char NtsAsciiVector __attribute__((vector_size(16)));

static NtsAsciiVector nts_ascii_load(const unsigned char *bytes) {
  NtsAsciiVector value;
  memcpy(&value, bytes, sizeof(value));
  return value;
}

static NtsAsciiVector nts_ascii_letters(NtsAsciiVector bytes,
                                        unsigned char first) {
  return (NtsAsciiVector)((bytes - first) < (unsigned char)26);
}

static NtsAsciiVector nts_ascii_flags(NtsAsciiVector bytes,
                                      unsigned char first) {
  return (bytes & (unsigned char)0x80) |
         (nts_ascii_letters(bytes, first) & (unsigned char)1);
}

static unsigned char nts_ascii_state(const unsigned char *bytes,
                                     uint32_t length, int lower) {
  const unsigned char first = (unsigned char)(lower ? 'A' : 'a');
  if (length >= 16u) {
    NtsAsciiVector state = nts_ascii_flags(nts_ascii_load(bytes), first);
    uint32_t at = 16u;
    while (at + 16u <= length) {
      state |= nts_ascii_flags(nts_ascii_load(bytes + at), first);
      at += 16u;
    }
    if (at < length) {
      state |= nts_ascii_flags(nts_ascii_load(bytes + length - 16u), first);
    }
    uint64_t halves[2];
    memcpy(halves, &state, sizeof(state));
    uint64_t flags = halves[0] | halves[1];
    flags |= flags >> 32;
    flags |= flags >> 16;
    flags |= flags >> 8;
    return (unsigned char)flags;
  }
  unsigned char state = 0;
  for (uint32_t at = 0; at < length; at++) {
    const unsigned char byte = bytes[at];
    const unsigned char delta = (unsigned char)(byte - first);
    state |= (unsigned char)((byte & 0x80u) | (delta < 26u));
  }
  return state;
}

/* The three one-byte characters whose uppercase form is not one byte, asked
 * only of a string with a byte above ASCII (`nts_ascii_state`), where the C
 * library's vectorised search is the right way to ask. */
static int nts_upper_escapes(const unsigned char *bytes, uint32_t length) {
  return memchr(bytes, 0xB5, length) != NULL ||
         memchr(bytes, 0xDF, length) != NULL ||
         memchr(bytes, 0xFF, length) != NULL;
}

/* An ASCII letter's two cases differ in one bit, 0x20, and nothing else in
 * ASCII has a case, so ASCII converts by arithmetic: flip that bit where the
 * byte is a letter of the case being converted from. Clang vectorises it,
 * where the Latin-1 table it would otherwise read is one load per byte. */
static uint32_t nts_ascii_flip(uint32_t unit, int lower) {
  const uint32_t first = lower ? 'A' : 'a';
  return unit ^ ((uint32_t)(unit - first < 26u) << 5);
}

static void nts_ascii_case(unsigned char *restrict into,
                           const unsigned char *restrict from, uint32_t length,
                           int lower) {
  const unsigned char first = (unsigned char)(lower ? 'A' : 'a');
  uint32_t at = 0;
  while (at + 16u <= length) {
    const NtsAsciiVector bytes = nts_ascii_load(from + at);
    const NtsAsciiVector mapped =
        bytes ^ (nts_ascii_letters(bytes, first) & (unsigned char)0x20);
    memcpy(into + at, &mapped, sizeof(mapped));
    at += 16u;
  }
  if (at < length && length >= 16u) {
    const NtsAsciiVector bytes = nts_ascii_load(from + length - 16u);
    const NtsAsciiVector mapped =
        bytes ^ (nts_ascii_letters(bytes, first) & (unsigned char)0x20);
    memcpy(into + length - 16u, &mapped, sizeof(mapped));
  } else {
    for (; at < length; at++) {
      into[at] = (unsigned char)nts_ascii_flip(from[at], lower);
    }
  }
}

static uint32_t nts_latin1_first_change(const unsigned char *bytes,
                                        uint32_t length,
                                        const unsigned char *table) {
  for (uint32_t at = 0; at < length; at++) {
    if (table[bytes[at]] != bytes[at]) {
      return at;
    }
  }
  return length;
}

/* Whether a two-byte string holds only ASCII, and if so whether converting
 * it would change anything: one pass answering both, where the string that
 * is all ASCII and already in the asked case keeps itself (two-byte form
 * and all -- it is the same string value) instead of narrowing a copy. */
static int nts_two_byte_ascii(const NtsString *s, int lower, int *needed) {
  const uint16_t *units = NTS_ELEMENTS(s, uint16_t);
  const uint32_t first = lower ? 'A' : 'a';
  uint32_t any = 0;
  for (uint32_t at = 0; at < s->length; at++) {
    if (units[at] >= 0x80u) {
      return 0;
    }
    any |= (uint32_t)(units[at] - first < 26u);
  }
  *needed = any != 0;
  return 1;
}

/* The code point at `at`, and how many units it took.
 *
 * A high surrogate followed by a low one is one code point of two units. A
 * lone surrogate is left exactly as it is: it is not a character, it has no
 * case, and replacing it here would be this function deciding something
 * `toWellFormed` exists to decide. */
static uint32_t nts_code_point_at(const NtsString *s, uint32_t at,
                                  uint32_t *width) {
  *width = 1;
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    return NTS_ELEMENTS(s, unsigned char)[at];
  }
  const uint16_t *units = NTS_ELEMENTS(s, uint16_t);
  uint32_t unit = units[at];
  if (unit >= 0xD800u && unit <= 0xDBFFu && at + 1u < s->length) {
    uint32_t low = units[at + 1u];
    if (low >= 0xDC00u && low <= 0xDFFFu) {
      *width = 2;
      return 0x10000u + ((unit - 0xD800u) << 10) + (low - 0xDC00u);
    }
  }
  return unit;
}

#if defined(__nts_UNICODE_LOWER) || defined(__nts_UNICODE_LOCALE)
/* The code point ending just before `at`, and where it starts: the backward
 * twin of `nts_code_point_at`, for `Final_Sigma`'s look-behind and the locale
 * rules' (its only callers, hence the guard). A lone low surrogate (or a high
 * one with nothing after it) is its own unit value, as forward. */
static uint32_t nts_code_point_before(const NtsString *s, uint32_t at,
                                      uint32_t *start) {
  *start = at - 1u;
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    return NTS_ELEMENTS(s, unsigned char)[at - 1u];
  }
  const uint16_t *units = NTS_ELEMENTS(s, uint16_t);
  uint32_t unit = units[at - 1u];
  if (unit >= 0xDC00u && unit <= 0xDFFFu && at >= 2u) {
    uint32_t high = units[at - 2u];
    if (high >= 0xD800u && high <= 0xDBFFu) {
      *start = at - 2u;
      return 0x10000u + ((high - 0xD800u) << 10) + (unit - 0xDC00u);
    }
  }
  return unit;
}
#endif

/* The low payload is an XOR delta or a model-proved exception-record index.
 * Stop bits carry context, surrogate and identity-page authority to the hot
 * kernels. The cold lookup ignores those bits after decoding the original
 * code point; a full exception directly selects its record, without a search.
 * Above the BMP the original constant-delta range representation remains. */
static int nts_case_lookup(const __nts_case_tables *tables, uint32_t c,
                           uint32_t out[3]) {
  if (c <= 0xFFFFu) {
    uint32_t x = tables->blocks[tables->block_bases[c >> 8] + (c & 0xFFu)];
    if ((x & __nts_CASE_FULL_EXCEPTION) == 0) {
      out[0] = c ^ (uint16_t)x;
      return 1;
    }
    const __nts_case_exception *record = &tables->exceptions[(uint16_t)x];
    for (uint32_t each = 0; each < record->length; each++) {
      out[each] = tables->exception_pool[record->offset + each];
    }
    return (int)record->length;
  }
  for (uint32_t each = 0; each < tables->range_count; each++) {
    if (c < tables->ranges[each].lo) {
      break;
    }
    if (c <= tables->ranges[each].hi) {
      out[0] = c + (uint32_t)tables->ranges[each].delta;
      return 1;
    }
  }
  out[0] = c;
  return 1;
}

#if defined(__nts_UNICODE_LOWER) || defined(__nts_UNICODE_LOCALE)
/* Membership in a sorted list of inclusive ranges: `Cased` and
 * `Case_Ignorable`, the two properties `Final_Sigma` reads. A surrogate's
 * unit value is in neither (they are not characters), which is what makes a
 * lone surrogate break the context, as it should. */
static int nts_in_property(const __nts_property_range *ranges, uint32_t count,
                           uint32_t c) {
  uint32_t lo = 0;
  uint32_t hi = count;
  while (lo < hi) {
    uint32_t mid = lo + (hi - lo) / 2u;
    if (c < ranges[mid].lo) {
      hi = mid;
    } else if (c > ranges[mid].hi) {
      lo = mid + 1u;
    } else {
      return 1;
    }
  }
  return 0;
}

static int nts_is_cased(uint32_t c) {
  return nts_in_property(__nts_case_cased_ranges, __nts_CASE_CASED_RANGES_COUNT,
                         c);
}

static int nts_is_case_ignorable(uint32_t c) {
  return nts_in_property(__nts_case_ignorable_ranges,
                         __nts_CASE_IGNORABLE_RANGES_COUNT, c);
}

/* Whether the first character from `scan` that is not case-ignorable is a
 * cased one. */
static int nts_cased_follows(const NtsString *s, uint32_t scan) {
  while (scan < s->length) {
    uint32_t width = 1;
    const uint32_t c = nts_code_point_at(s, scan, &width);
    if (!nts_is_case_ignorable(c)) {
      return nts_is_cased(c);
    }
    scan += width;
  }
  return 0;
}
#endif

#ifdef __nts_UNICODE_LOWER
/* `Final_Sigma`: the capital sigma at `at` (of `width` units) takes the
 * final form when a cased character precedes it and none follows, skipping
 * case-ignorable characters on both sides. Read from the original string,
 * never the output being built -- see the file comment. */
static int nts_is_final_sigma(const NtsString *s, uint32_t at, uint32_t width) {
  int before_cased = 0;
  uint32_t scan = at;
  while (scan > 0) {
    uint32_t start = scan;
    uint32_t c = nts_code_point_before(s, scan, &start);
    if (!nts_is_case_ignorable(c)) {
      before_cased = nts_is_cased(c);
      break;
    }
    scan = start;
  }
  if (!before_cased) {
    return 0;
  }
  return !nts_cased_follows(s, at + width);
}
#endif

/* The ordinary kernels have fixed source/output widths and a fixed direction.
 * Only the cold helpers decode code points or materialize an expansion. */
typedef struct NtsCaseCount {
  uint64_t units;
  uint32_t wide;
} NtsCaseCount;

typedef struct NtsCaseMapping {
  uint32_t point;
  uint32_t width;
  uint32_t values[3];
  int count;
} NtsCaseMapping;

static NtsCaseMapping nts_case_cold(const NtsString *s, uint32_t at,
                                    const __nts_case_tables *tables,
                                    int lower) {
#ifndef __nts_UNICODE_LOWER
  (void)lower;
#endif
  NtsCaseMapping mapped;
  mapped.width = 1;
  mapped.point = nts_code_point_at(s, at, &mapped.width);
#ifdef __nts_UNICODE_LOWER
  if (lower && mapped.point == 0x03a3u &&
      nts_is_final_sigma(s, at, mapped.width)) {
    mapped.values[0] = 0x03c2u;
    mapped.count = 1;
  } else
#endif
  {
    mapped.count = nts_case_lookup(tables, mapped.point, mapped.values);
  }
  return mapped;
}

static uint32_t nts_case_count_cold(const NtsString *s, uint32_t at,
                                    const __nts_case_tables *tables,
                                    NtsCaseCount *counted) {
  /* The count table handles Final_Sigma as an ordinary entry. Both of
   * its results have the same unit count and storage width. */
  const NtsCaseMapping mapped = nts_case_cold(s, at, tables, 0);
  for (int each = 0; each < mapped.count; each++) {
    const uint32_t cp = mapped.values[each];
    counted->wide |= cp;
    counted->units += cp > 0xffffu ? 2u : 1u;
  }
  return mapped.width;
}

static uint32_t nts_case_identity_scalar(const uint16_t *source, uint32_t at,
                                         uint32_t length, uint16_t lo,
                                         uint16_t hi, int lower) {
  const uint32_t first = lower ? 'A' : 'a';
  while (at < length) {
    const uint32_t cp = source[at];
    if (!((cp >= lo && cp <= hi) ||
          (cp < 128u && (uint32_t)(cp - first) >= 26u))) {
      break;
    }
    at++;
  }
  return at;
}

/* Clang lowers these operations to the target's vector ISA, including NEON.
 * memcpy permits unaligned input, and the length guard prevents tail loads.
 * The scalar tail is also the complete fallback on other C compilers. */
static uint32_t nts_case_identity_span(const uint16_t *source, uint32_t at,
                                       uint32_t length, uint16_t lo,
                                       uint16_t hi, int lower) {
#if defined(__clang__)
  typedef uint16_t Units __attribute__((vector_size(16)));
  const uint16_t first = lower ? 'A' : 'a';
  const Units starts = {first, first, first, first, first, first, first, first};
  const Units lows = {lo, lo, lo, lo, lo, lo, lo, lo};
  const Units highs = {hi, hi, hi, hi, hi, hi, hi, hi};
  const Units ascii_limit = {128, 128, 128, 128, 128, 128, 128, 128};
  const Units letters = {26, 26, 26, 26, 26, 26, 26, 26};
  while (length - at >= 8u) {
    Units units;
    memcpy(&units, source + at, sizeof(units));
    const Units ascii =
        (Units)(units < ascii_limit) & (Units)((units - starts) >= letters);
    const Units identity = (Units)(units >= lows) & (Units)(units <= highs);
    if (__builtin_reduce_and(ascii | identity) != UINT16_MAX) {
      break;
    }
    at += 8u;
  }
#endif
  return nts_case_identity_scalar(source, at, length, lo, hi, lower);
}

/* Visit blocks of eight BMP units with the scalar kernel's packed entries.
 * The emitter proves that adding any low byte to a page base stays in the
 * table. A stop leaves its entire block for scalar decoding. Identity pages
 * have zero delta and may be handled in either kernel. */
static inline uint32_t nts_case_blocks(const __nts_case_tables *tables,
                                       const uint16_t *source, uint32_t length,
                                       uint16_t *output, uint32_t *wide) {
#if defined(__AVX2__)
  const unsigned lanes = 8;
  const __m256i payload = _mm256_set1_epi32(0xffff);
  const __m256i stop = _mm256_set1_epi32((int)__nts_CASE_WRITE_STOP);
  const __m256i tag =
      _mm256_set1_epi32((int)(__nts_CASE_WRITE_STOP | __nts_CASE_IDENTITY));
  /* A cold character at the start has to go through the scalar path.
   * Check it before an otherwise wasted pair of gathers. */
  if (output != NULL && length >= lanes) {
    const uint32_t cp = source[0];
    const uint32_t entry =
        tables->blocks[tables->block_bases[cp >> 8] | (cp & 255u)];
    if ((entry & (__nts_CASE_WRITE_STOP | __nts_CASE_IDENTITY)) ==
        __nts_CASE_WRITE_STOP)
      return 0;
  }
  __m256i facts = _mm256_setzero_si256();
  uint32_t at = 0;
  while (length - at >= lanes) {
    __m128i units;
    memcpy(&units, source + at, sizeof(units));
    const __m256i cp = _mm256_cvtepu16_epi32(units);
    const __m256i pages = _mm256_srli_epi32(cp, 8);
    const __m256i low = _mm256_and_si256(cp, _mm256_set1_epi32(255));
    const __m256i bases = _mm256_i32gather_epi32(
        (const int *)tables->block_bases, pages, sizeof(uint32_t));
    const __m256i entries =
        _mm256_i32gather_epi32((const int *)tables->blocks,
                               _mm256_or_si256(bases, low), sizeof(uint32_t));
    const __m256i hazards =
        _mm256_cmpeq_epi32(_mm256_and_si256(entries, tag), stop);
    if (!_mm256_testz_si256(hazards, hazards))
      break;
    if (output != NULL) {
      const __m256i mapped =
          _mm256_and_si256(_mm256_xor_si256(cp, entries), payload);
      const __m128i packed = _mm_packus_epi32(
          _mm256_castsi256_si128(mapped), _mm256_extracti128_si256(mapped, 1));
      memcpy(output + at, &packed, sizeof(packed));
    } else if (!_mm256_testz_si256(entries, payload)) {
      break;
    }
    if (wide != NULL)
      facts = _mm256_or_si256(facts, entries);
    at += lanes;
  }
  if (wide != NULL &&
      !_mm256_testz_si256(facts, _mm256_set1_epi32(__nts_CASE_WIDE)))
    *wide |= __nts_CASE_WIDE;
  return at;
#else
  (void)tables;
  (void)source;
  (void)length;
  (void)output;
  (void)wide;
  return 0;
#endif
}

static inline uint32_t
nts_case_unchanged_blocks(const __nts_case_tables *tables,
                          const uint16_t *source, uint32_t length,
                          uint32_t *wide) {
#if defined(__AVX2__)
  /* Start with two ordinary unchanged units. This leaves an early change
   * or a wide identity span to the cheaper scalar probe. */
  if (length < 10u || source[0] <= 255u)
    return 0;
  uint32_t at = 0;
  for (; at < 2u; at++) {
    const uint32_t cp = source[at];
    const uint32_t entry =
        tables->blocks[tables->block_bases[cp >> 8] | (cp & 255u)];
    if (entry & (__nts_CASE_WRITE_STOP | 0xffffu))
      return at;
    *wide |= entry & __nts_CASE_WIDE;
  }
  return at + nts_case_blocks(tables, source + at, length - at, NULL, wide);
#else
  return nts_case_blocks(tables, source, length, NULL, wide);
#endif
}

/* Every ordinary entry carries all count facts and one XOR delta. Per-unit
 * work is independent of how often code points change pages. The single stop
 * test leaves context, expansions, surrogates and whole identity-page scans
 * out of the scalar mapping loop. */
#define NTS_CASE_COUNT_FROM(NAME, TABLE, LOWER, SOURCE, TWO_BYTE)              \
  static NtsCaseCount NAME(const NtsString *s, uint32_t begin) {               \
    const SOURCE *restrict source = NTS_ELEMENTS(s, SOURCE);                   \
    const uint32_t length = s->length;                                         \
    const uint32_t *restrict block_bases = (TABLE).block_bases;                \
    const uint32_t *restrict blocks = (TABLE).blocks;                          \
    NtsCaseCount counted = {0, 0};                                             \
    uint32_t at = begin;                                                       \
    while (at < length) {                                                      \
      const uint32_t start = at;                                               \
      uint32_t facts = 0;                                                      \
      uint32_t entry = 0;                                                      \
      for (; at < length; at++) {                                              \
        const uint32_t cp = source[at];                                        \
        entry = blocks[block_bases[cp >> 8] | (cp & 255u)];                    \
        if (entry & __nts_CASE_COUNT_STOP) {                                   \
          break;                                                               \
        }                                                                      \
        facts |= entry;                                                        \
      }                                                                        \
      counted.units += at - start;                                             \
      counted.wide |= facts & __nts_CASE_WIDE;                                 \
      if (at == length) {                                                      \
        break;                                                                 \
      }                                                                        \
      if ((TWO_BYTE) && (entry & __nts_CASE_IDENTITY)) {                       \
        const uint32_t cp = source[at];                                        \
        const __nts_case_identity run = (TABLE).identity[cp >> 8];             \
        const uint32_t end = nts_case_identity_span(                           \
            (const uint16_t *)source, at, length, run.lo, run.hi, LOWER);      \
        counted.units += end - at;                                             \
        counted.wide |= cp;                                                    \
        at = end;                                                              \
        continue;                                                              \
      }                                                                        \
      at += nts_case_count_cold(s, at, &(TABLE), &counted);                    \
    }                                                                          \
    return counted;                                                            \
  }

/* A full exception has at most three code points (checked by the emitter).
 * Each needs at most two UTF-16 units. Stage up to 64 input units so the
 * temporary stays below a kilobyte regardless of the mapping. */
enum {
  NTS_CASE_STAGE_INPUT = 64,
  NTS_CASE_STAGE_OUTPUT = 6 * NTS_CASE_STAGE_INPUT
};

static NtsString *nts_case_allocate(uint64_t length, int wide) {
  const size_t width = wide ? 2u : 1u;
  const uint64_t required = NTS_STRING_UNITS + (length + 1u) * width;
  if (length > (uint64_t)NTS_MAX_LENGTH || required > SIZE_MAX - 31u) {
    fprintf(stderr, NTS_REFUSED "a case-converted string is too long\n");
    abort();
  }
  return nts_str_raw((uint32_t)length, wide);
}

#define NTS_CASE_WRITE_FROM(NAME, TABLE, LOWER, SOURCE, TWO_BYTE, OUTPUT,      \
                            MEASURE_WIDTH)                                     \
  static NtsCaseCount NAME(const NtsString *s, uint32_t at, OUTPUT *output) {  \
    const SOURCE *restrict source = NTS_ELEMENTS(s, SOURCE);                   \
    const uint32_t length = s->length;                                         \
    const uint32_t *restrict block_bases = (TABLE).block_bases;                \
    const uint32_t *restrict blocks = (TABLE).blocks;                          \
    OUTPUT *next = output;                                                     \
    uint32_t wide = 0;                                                         \
    while (at < length) {                                                      \
      if ((TWO_BYTE) && sizeof(OUTPUT) == 2u) {                                \
        const uint32_t vector_units = nts_case_blocks(                         \
            &(TABLE), (const uint16_t *)source + at, length - at,              \
            (uint16_t *)next, (MEASURE_WIDTH) ? &wide : NULL);                 \
        at += vector_units;                                                    \
        next += vector_units;                                                  \
        if (at == length)                                                      \
          break;                                                               \
      }                                                                        \
      uint32_t facts = 0;                                                      \
      uint32_t entry = 0;                                                      \
      for (; at < length; at++) {                                              \
        const uint32_t cp = source[at];                                        \
        entry = blocks[block_bases[cp >> 8] | (cp & 255u)];                    \
        if (entry & __nts_CASE_WRITE_STOP)                                     \
          break;                                                               \
        *next++ = (OUTPUT)(cp ^ entry);                                        \
        if (MEASURE_WIDTH)                                                     \
          facts |= entry;                                                      \
      }                                                                        \
      if (MEASURE_WIDTH)                                                       \
        wide |= facts & __nts_CASE_WIDE;                                       \
      if (at == length)                                                        \
        break;                                                                 \
      if ((TWO_BYTE) && (entry & __nts_CASE_IDENTITY)) {                       \
        const uint32_t cp = source[at];                                        \
        const __nts_case_identity run = (TABLE).identity[cp >> 8];             \
        const uint32_t end = nts_case_identity_span(                           \
            (const uint16_t *)source, at, length, run.lo, run.hi, LOWER);      \
        const uint32_t span = end - at;                                        \
        if (sizeof(SOURCE) == sizeof(OUTPUT)) {                                \
          memcpy(next, source + at, (size_t)span * sizeof(SOURCE));            \
        } else {                                                               \
          for (uint32_t each = 0; each < span; each++)                         \
            next[each] = (OUTPUT)source[at + each];                            \
        }                                                                      \
        next += span;                                                          \
        at = end;                                                              \
        if (MEASURE_WIDTH)                                                     \
          wide |= __nts_CASE_WIDE;                                             \
        continue;                                                              \
      }                                                                        \
      const NtsCaseMapping mapped = nts_case_cold(s, at, &(TABLE), LOWER);     \
      for (int each = 0; each < mapped.count; each++) {                        \
        const uint32_t cp = mapped.values[each];                               \
        if (MEASURE_WIDTH)                                                     \
          wide |= cp;                                                          \
        if (sizeof(OUTPUT) == 2u && cp > 0xffffu) {                            \
          *next++ = (OUTPUT)(0xd800u + ((cp - 0x10000u) >> 10));               \
          *next++ = (OUTPUT)(0xdc00u + ((cp - 0x10000u) & 0x3ffu));            \
        } else {                                                               \
          *next++ = (OUTPUT)cp;                                                \
        }                                                                      \
      }                                                                        \
      at += mapped.width;                                                      \
    }                                                                          \
    return (NtsCaseCount){(uint64_t)(next - output), wide};                    \
  }

#define NTS_CASE_FINISH(NAME, SOURCE, COUNT, WRITE8, WRITE16, STAGE)           \
  static NtsString *NAME(const NtsString *s, uint32_t at,                      \
                         uint32_t wide_prefix) {                               \
    uint16_t staged[NTS_CASE_STAGE_OUTPUT];                                    \
    const int short_suffix = s->length - at <= NTS_CASE_STAGE_INPUT;           \
    const NtsCaseCount tail =                                                  \
        short_suffix ? STAGE(s, at, staged) : COUNT(s, at);                    \
    const int wide = (wide_prefix | tail.wide) > 255u;                         \
    NtsString *out = nts_case_allocate(at + tail.units, wide);                 \
    const SOURCE *source = NTS_ELEMENTS(s, SOURCE);                            \
    if (wide) {                                                                \
      uint16_t *into = NTS_ELEMENTS(out, uint16_t);                            \
      if (sizeof(SOURCE) == sizeof(*into)) {                                   \
        if (at != 0)                                                           \
          memcpy(into, source, (size_t)at * sizeof(*into));                    \
      } else {                                                                 \
        for (uint32_t i = 0; i < at; i++)                                      \
          into[i] = source[i];                                                 \
      }                                                                        \
      if (short_suffix)                                                        \
        memcpy(into + at, staged, (size_t)tail.units * sizeof(*staged));       \
      else                                                                     \
        WRITE16(s, at, into + at);                                             \
    } else {                                                                   \
      uint8_t *into = NTS_ELEMENTS(out, uint8_t);                              \
      if (sizeof(SOURCE) == sizeof(*into)) {                                   \
        if (at != 0)                                                           \
          memcpy(into, source, at);                                            \
      } else {                                                                 \
        for (uint32_t i = 0; i < at; i++)                                      \
          into[i] = (uint8_t)source[i];                                        \
      }                                                                        \
      if (short_suffix) {                                                      \
        for (uint32_t i = 0; i < tail.units; i++)                              \
          into[at + i] = (uint8_t)staged[i];                                   \
      } else {                                                                 \
        WRITE8(s, at, into + at);                                              \
      }                                                                        \
    }                                                                          \
    return out;                                                                \
  }

/* When only the first changed unit maps and the rest is an identity span,
 * the original length and the first wide unit of the span prove the allocation.
 */
static inline NtsString *nts_case_identity_tail(const NtsString *s,
                                                const uint16_t *source,
                                                uint32_t at, uint32_t mapped,
                                                const __nts_case_tables *tables,
                                                int lower) {
  const uint32_t length = s->length;
  if (at + 1u == length)
    return NULL;
  const uint32_t cp = source[at + 1u];
  const uint32_t entry =
      tables->blocks[tables->block_bases[cp >> 8] | (cp & 255u)];
  if (!(entry & __nts_CASE_IDENTITY) || !(entry & __nts_CASE_WIDE))
    return NULL;
  const __nts_case_identity span = tables->identity[cp >> 8];
  if (nts_case_identity_span(source, at + 1u, length, span.lo, span.hi,
                             lower) != length)
    return NULL;
  NtsString *out = nts_case_allocate(length, 1);
  uint16_t *into = NTS_ELEMENTS(out, uint16_t);
  memcpy(into, source, (size_t)length * sizeof(*into));
  into[at] = (uint16_t)mapped;
  return out;
}

#define NTS_CASE_ROUTE(NAME, TABLE, LOWER, SOURCE, TWO_BYTE, FINISH)           \
  __attribute__((noinline)) static NtsString *NAME(const NtsString *s,         \
                                                   bool changed_only) {        \
    const SOURCE *restrict source = NTS_ELEMENTS(s, SOURCE);                   \
    const uint32_t *restrict block_bases = (TABLE).block_bases;                \
    const uint32_t *restrict blocks = (TABLE).blocks;                          \
    const uint32_t length = s->length;                                         \
    uint32_t wide = 0;                                                         \
    uint32_t at = (TWO_BYTE)                                                   \
                      ? nts_case_unchanged_blocks(                             \
                            &(TABLE), (const uint16_t *)source, length, &wide) \
                      : 0;                                                     \
    while (at < length) {                                                      \
      const uint32_t cp = source[at];                                          \
      const uint32_t entry = blocks[block_bases[cp >> 8] | (cp & 255u)];       \
      if ((entry & __nts_CASE_WRITE_STOP) == 0) {                              \
        if ((entry & 0xffffu) != 0) {                                          \
          if (TWO_BYTE) {                                                      \
            NtsString *out =                                                   \
                nts_case_identity_tail(s, (const uint16_t *)source, at,        \
                                       cp ^ (uint16_t)entry, &(TABLE), LOWER); \
            if (out != NULL)                                                   \
              return out;                                                      \
          }                                                                    \
          break;                                                               \
        }                                                                      \
        wide |= entry;                                                         \
        at++;                                                                  \
        continue;                                                              \
      }                                                                        \
      if ((TWO_BYTE) && (entry & __nts_CASE_IDENTITY)) {                       \
        const __nts_case_identity run = (TABLE).identity[cp >> 8];             \
        at = nts_case_identity_span((const uint16_t *)source, at, length,      \
                                    run.lo, run.hi, LOWER);                    \
        wide |= __nts_CASE_WIDE;                                               \
        continue;                                                              \
      }                                                                        \
      const NtsCaseMapping mapped = nts_case_cold(s, at, &(TABLE), LOWER);     \
      if (mapped.count != 1 || mapped.values[0] != mapped.point)               \
        break;                                                                 \
      wide |= mapped.point;                                                    \
      at += mapped.width;                                                      \
    }                                                                          \
    if (at == length)                                                          \
      return nts_case_unchanged(s, changed_only);                              \
    return FINISH(s, at, wide);                                                \
  }

#define NTS_CASE_SHAPES(NAME, TABLE, LOWER)                                    \
  NTS_CASE_COUNT_FROM(NAME##_count8, TABLE, LOWER, uint8_t, 0)                 \
  NTS_CASE_COUNT_FROM(NAME##_count16, TABLE, LOWER, uint16_t, 1)               \
  NTS_CASE_WRITE_FROM(NAME##_write8_8, TABLE, LOWER, uint8_t, 0, uint8_t, 0)   \
  NTS_CASE_WRITE_FROM(NAME##_write8_16, TABLE, LOWER, uint8_t, 0, uint16_t, 0) \
  NTS_CASE_WRITE_FROM(NAME##_write16_8, TABLE, LOWER, uint16_t, 1, uint8_t, 0) \
  NTS_CASE_WRITE_FROM(NAME##_write16_16, TABLE, LOWER, uint16_t, 1, uint16_t,  \
                      0)                                                       \
  NTS_CASE_WRITE_FROM(NAME##_stage8, TABLE, LOWER, uint8_t, 0, uint16_t, 1)    \
  NTS_CASE_WRITE_FROM(NAME##_stage16, TABLE, LOWER, uint16_t, 1, uint16_t, 1)  \
  NTS_CASE_FINISH(NAME##_finish8, uint8_t, NAME##_count8, NAME##_write8_8,     \
                  NAME##_write8_16, NAME##_stage8)                             \
  NTS_CASE_FINISH(NAME##_finish16, uint16_t, NAME##_count16, NAME##_write16_8, \
                  NAME##_write16_16, NAME##_stage16)                           \
  NTS_CASE_ROUTE(NAME##8, TABLE, LOWER, uint8_t, 0, NAME##_finish8)            \
  NTS_CASE_ROUTE(NAME##16, TABLE, LOWER, uint16_t, 1, NAME##_finish16)

#ifdef __nts_UNICODE_LOWER
NTS_CASE_SHAPES(nts_case_lower, __nts_case_lower_tables, 1)
#endif
#ifdef __nts_UNICODE_UPPER
NTS_CASE_SHAPES(nts_case_upper, __nts_case_upper_tables, 0)
#endif

#undef NTS_CASE_SHAPES
#undef NTS_CASE_ROUTE
#undef NTS_CASE_FINISH
#undef NTS_CASE_WRITE_FROM
#undef NTS_CASE_COUNT_FROM

/* Aligned, which is not a style choice. This function's predecessor compiled
 * to byte-identical code on two backends and ran 28% slower on one of them
 * purely from where it landed in a cache line -- branch-predictor aliasing,
 * unstable luck that flipped a published benchmark row 35% between runs with
 * no relevant change between them. Pinning the alignment took the luck out.
 * Only this one: the same attribute on `nts_release` measured nothing. */
__attribute__((aligned(64))) static NtsString *
nts_str_case_convert(const NtsString *s, const __nts_case_tables *tables,
                     int lower, bool changed_only) {
  const uint32_t length = s->length;
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    const unsigned char *restrict bytes = NTS_ELEMENTS(s, unsigned char);
    const unsigned char state = nts_ascii_state(bytes, length, lower);
    if ((state & 0x80u) == 0) {
      if ((state & 1u) == 0) {
        return nts_case_unchanged(s, changed_only);
      }
      NtsString *out = nts_str_raw(length, 0);
      unsigned char *restrict into = NTS_ELEMENTS(out, unsigned char);
      nts_ascii_case(into, bytes, length, lower);
      return out;
    }
    if (lower || !nts_upper_escapes(bytes, length)) {
      const unsigned char *table = tables->latin1;
      const uint32_t first = nts_latin1_first_change(bytes, length, table);
      if (first == length) {
        return nts_case_unchanged(s, changed_only);
      }
      NtsString *out = nts_str_raw(length, 0);
      unsigned char *restrict into = NTS_ELEMENTS(out, unsigned char);
      if (first > 0) {
        memcpy(into, bytes, first);
      }
      for (uint32_t at = first; at < length; at++) {
        into[at] = table[bytes[at]];
      }
      return out;
    }
    /* An uppercase that escapes one byte falls to the general path. */
  } else {
    int needed = 0;
    if (nts_two_byte_ascii(s, lower, &needed)) {
      if (!needed) {
        return nts_case_unchanged(s, changed_only);
      }
      /* A two-byte string holding only ASCII, whose result is one byte. */
      const uint16_t *restrict units = NTS_ELEMENTS(s, uint16_t);
      NtsString *out = nts_str_raw(length, 0);
      unsigned char *restrict into = NTS_ELEMENTS(out, unsigned char);
      for (uint32_t at = 0; at < length; at++) {
        into[at] = (unsigned char)nts_ascii_flip(units[at], lower);
      }
      return out;
    }
  }

#if defined(__nts_UNICODE_LOWER) && defined(__nts_UNICODE_UPPER)
  if (lower) {
    return (s->flags & NTS_TWO_BYTE) ? nts_case_lower16(s, changed_only)
                                     : nts_case_lower8(s, changed_only);
  }
  return (s->flags & NTS_TWO_BYTE) ? nts_case_upper16(s, changed_only)
                                   : nts_case_upper8(s, changed_only);
#elif defined(__nts_UNICODE_LOWER)
  return (s->flags & NTS_TWO_BYTE) ? nts_case_lower16(s, changed_only)
                                   : nts_case_lower8(s, changed_only);
#else
  return (s->flags & NTS_TWO_BYTE) ? nts_case_upper16(s, changed_only)
                                   : nts_case_upper8(s, changed_only);
#endif
}

#ifdef __nts_UNICODE_LOWER
NtsString *nts_str_to_lower_case(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_case_convert(s, &__nts_case_lower_tables, 1, false);
}

NtsString *nts_str_to_lower_case_changed(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_case_convert(s, &__nts_case_lower_tables, 1, true);
}
#endif

#ifdef __nts_UNICODE_UPPER
NtsString *nts_str_to_upper_case(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_case_convert(s, &__nts_case_upper_tables, 0, false);
}

NtsString *nts_str_to_upper_case_changed(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_case_convert(s, &__nts_case_upper_tables, 0, true);
}
#endif

#ifdef __nts_UNICODE_LOCALE
/* Where the walks below send each code point they produce. The count notes
 * the length and the bits that decide the storage width, and compares the
 * result with the input as it goes, so an unchanged text is found before
 * anything is allocated. The write fills that allocation. */
typedef struct NtsCaseSink {
  const NtsString *source;
  unsigned char *narrow;
  uint16_t *units;
  uint64_t length;
  uint32_t wide;
  int changed;
} NtsCaseSink;

static void nts_sink_unit(NtsCaseSink *sink, uint32_t unit) {
  const uint64_t at = sink->length++;
  if (sink->units != NULL) {
    sink->units[at] = (uint16_t)unit;
  } else if (sink->narrow != NULL) {
    sink->narrow[at] = (unsigned char)unit;
  } else {
    sink->wide |= unit;
    sink->changed |= at >= sink->source->length ||
                     nts_unit(sink->source, (uint32_t)at) != unit;
  }
}

static void nts_sink_point(NtsCaseSink *sink, uint32_t cp) {
  if (cp > 0xffffu) {
    nts_sink_unit(sink, 0xd800u + ((cp - 0x10000u) >> 10));
    nts_sink_unit(sink, 0xdc00u + ((cp - 0x10000u) & 0x3ffu));
  } else {
    nts_sink_unit(sink, cp);
  }
}

/* What a mark is to the contexts of SpecialCasing.txt: a scan passes over
 * MARK_OTHER, and stops at a base character or a mark above. */
enum { NTS_MARK_NONE, NTS_MARK_ABOVE, NTS_MARK_OTHER };

static int nts_mark(uint32_t c) {
  if (c < 0x0300u) {
    return NTS_MARK_NONE;
  }
  if (nts_in_property(__nts_case_above_ranges, __nts_CASE_ABOVE_RANGES_COUNT,
                      c)) {
    return NTS_MARK_ABOVE;
  }
  return nts_in_property(__nts_case_other_mark_ranges,
                         __nts_CASE_OTHER_MARK_RANGES_COUNT, c)
             ? NTS_MARK_OTHER
             : NTS_MARK_NONE;
}

enum { NTS_COMBINING_DOT = 0x0307 };

#ifdef __nts_UNICODE_LOWER
/* The mark above that applies to the character ending at `scan`, or 0:
 * `More_Above` asks whether there is one, `Before_Dot` whether it is a dot. */
static uint32_t nts_mark_above_after(const NtsString *s, uint32_t scan) {
  while (scan < s->length) {
    uint32_t width = 1;
    const uint32_t c = nts_code_point_at(s, scan, &width);
    const int mark = nts_mark(c);
    if (mark != NTS_MARK_OTHER) {
      return mark == NTS_MARK_ABOVE ? c : 0u;
    }
    scan += width;
  }
  return 0;
}
#endif

/* The character a combining dot at `at` is on, or 0 where another mark above
 * comes between: `After_I` and `After_Soft_Dotted` ask what it is. */
static uint32_t nts_dotted_base(const NtsString *s, uint32_t at) {
  while (at > 0) {
    uint32_t start = at;
    const uint32_t c = nts_code_point_before(s, at, &start);
    const int mark = nts_mark(c);
    if (mark != NTS_MARK_OTHER) {
      return mark == NTS_MARK_NONE ? c : 0u;
    }
    at = start;
  }
  return 0;
}

/* The conditional mappings of `az`/`tr` and `lt` for the character at `at`,
 * whose end is `after`: how many code points it becomes, or -1 where the
 * default mapping holds. */
static int nts_case_tailored(const NtsString *s, uint32_t at, uint32_t after,
                             uint32_t c, int casing, int lower,
                             uint32_t out[3]) {
#ifdef __nts_UNICODE_UPPER
  if (!lower) {
    if (casing == NTS_CASING_TURKIC && c == 'i') {
      out[0] = 0x0130u;
      return 1;
    }
    if (casing == NTS_CASING_LITHUANIAN && c == NTS_COMBINING_DOT &&
        nts_in_property(__nts_case_soft_dotted_ranges,
                        __nts_CASE_SOFT_DOTTED_RANGES_COUNT,
                        nts_dotted_base(s, at))) {
      return 0;
    }
    return -1;
  }
#endif
#ifdef __nts_UNICODE_LOWER
  if (casing == NTS_CASING_TURKIC) {
    if (c == 0x0130u) {
      out[0] = 'i';
      return 1;
    }
    if (c == 'I' && nts_mark_above_after(s, after) != NTS_COMBINING_DOT) {
      out[0] = 0x0131u;
      return 1;
    }
    return c == NTS_COMBINING_DOT && nts_dotted_base(s, at) == 'I' ? 0 : -1;
  }
  out[1] = NTS_COMBINING_DOT;
  switch (c) {
  case 'I':
  case 'J':
  case 0x012eu: /* I with ogonek */
    if (nts_mark_above_after(s, after) == 0) {
      return -1;
    }
    out[0] = c == 0x012eu ? 0x012fu : c + 0x20u;
    return 2;
  case 0x00ccu: /* I with grave, acute, tilde: the accent moves off */
  case 0x00cdu:
  case 0x0128u:
    out[0] = 'i';
    out[2] = c == 0x00ccu ? 0x0300u : c == 0x00cdu ? 0x0301u : 0x0303u;
    return 3;
  default:
    return -1;
  }
#else
  (void)after;
  (void)lower;
  return -1;
#endif
}

static void nts_case_tailored_walk(const NtsString *s,
                                   const __nts_case_tables *tables, int casing,
                                   int lower, NtsCaseSink *sink) {
  uint32_t at = 0;
  while (at < s->length) {
    NtsCaseMapping mapped = nts_case_cold(s, at, tables, lower);
    uint32_t tailored[3];
    const int count = nts_case_tailored(s, at, at + mapped.width, mapped.point,
                                        casing, lower, tailored);
    const uint32_t *values = count < 0 ? mapped.values : tailored;
    const int length = count < 0 ? mapped.count : count;
    for (int each = 0; each < length; each++) {
      nts_sink_point(sink, values[each]);
    }
    at += mapped.width;
  }
}

#ifdef __nts_UNICODE_UPPER
/* Greek uppercase: CLDR's `el-Upper` as ICU applies it. Accents and breathings
 * go; a dialytika stays, and is added to an iota or upsilon whose separation
 * from the vowel before it an accent showed; an iota subscript becomes a
 * capital iota; and a lone eta with an accent, the word "or", keeps it. */
static uint32_t nts_greek_letter(uint32_t c) {
  if (c >= __nts_GREEK_FIRST_LO && c <= __nts_GREEK_FIRST_HI) {
    return __nts_case_greek[c - __nts_GREEK_FIRST_LO];
  }
  if (c >= __nts_GREEK_SECOND_LO && c <= __nts_GREEK_SECOND_HI) {
    return __nts_case_greek[c - __nts_GREEK_SECOND_LO + __nts_GREEK_FIRST_HI -
                            __nts_GREEK_FIRST_LO + 1u];
  }
  /* OHM SIGN, which is a capital omega. */
  return c == 0x2126u ? nts_greek_letter(0x03a9u) : 0u;
}

/* A dialytika written as its own mark, which stays one unless the letter has a
 * precomposed form to take it. Apart from the letter table's sixteen bits. */
#define NTS_GREEK_COMBINING_DIALYTIKA 0x10000u
/* A mark that is dropped and says nothing about the letter. */
#define NTS_GREEK_DROPPED 0x20000u

static uint32_t nts_greek_mark(uint32_t c) {
  switch (c) {
  case 0x0300: /* varia */
  case 0x0301: /* tonos */
  case 0x0342: /* perispomeni, and three marks written for it */
  case 0x0302:
  case 0x0303:
  case 0x0311:
    return __nts_GREEK_ACCENT;
  case 0x0308: /* dialytika */
    return NTS_GREEK_COMBINING_DIALYTIKA;
  case 0x0344: /* dialytika and tonos */
    return NTS_GREEK_COMBINING_DIALYTIKA | __nts_GREEK_ACCENT;
  case 0x0345: /* iota subscript */
    return __nts_GREEK_YPOGEGRAMMENI;
  case 0x0304: /* macron, breve, breathings, koronis */
  case 0x0306:
  case 0x0313:
  case 0x0314:
  case 0x0343:
    return NTS_GREEK_DROPPED;
  default:
    return 0;
  }
}

static void nts_case_greek_walk(const NtsString *s, NtsCaseSink *sink) {
  enum { ETA = 0x0397, IOTA = 0x0399, UPSILON = 0x03a5 };
  int after_cased = 0;
  /* The dialytika an iota or upsilon owes the accented vowel before it: the
   * precomposed flag where that accent was, the combining one otherwise. */
  uint32_t owed = 0;
  uint32_t at = 0;
  while (at < s->length) {
    const NtsCaseMapping mapped =
        nts_case_cold(s, at, &__nts_case_upper_tables, 0);
    const uint32_t c = mapped.point;
    const int cased = nts_is_case_ignorable(c) ? after_cased : nts_is_cased(c);
    uint32_t facts = nts_greek_letter(c);
    uint32_t next_owed = 0;
    at += mapped.width;
    if (facts == 0) {
      for (int each = 0; each < mapped.count; each++) {
        nts_sink_point(sink, mapped.values[each]);
      }
    } else {
      uint32_t capital = facts & __nts_GREEK_CAPITAL;
      const int dialytic = capital == IOTA || capital == UPSILON;
      const uint32_t precomposed = facts & __nts_GREEK_ACCENT;
      uint32_t iotas = (facts & __nts_GREEK_YPOGEGRAMMENI) != 0;
      facts |= dialytic ? owed : 0u;
      while (at < s->length) {
        const uint32_t mark = nts_greek_mark(nts_unit(s, at));
        if (mark == 0) {
          break;
        }
        facts |= mark;
        iotas += (mark & __nts_GREEK_YPOGEGRAMMENI) != 0;
        at++;
      }
      if ((facts &
           (__nts_GREEK_VOWEL | __nts_GREEK_ACCENT | __nts_GREEK_DIALYTIKA)) ==
          (__nts_GREEK_VOWEL | __nts_GREEK_ACCENT)) {
        next_owed =
            precomposed ? __nts_GREEK_DIALYTIKA : NTS_GREEK_COMBINING_DIALYTIKA;
      }
      int tonos = 0;
      if (capital == ETA && (facts & __nts_GREEK_ACCENT) != 0 && iotas == 0 &&
          !after_cased && !nts_cased_follows(s, at)) {
        capital = precomposed ? 0x0389u : capital;
        tonos = !precomposed;
      } else if ((facts & __nts_GREEK_DIALYTIKA) != 0 && dialytic) {
        capital = capital == IOTA ? 0x03aau : 0x03abu;
        facts &= ~(__nts_GREEK_DIALYTIKA | NTS_GREEK_COMBINING_DIALYTIKA);
      }
      nts_sink_unit(sink, capital);
      if ((facts & (__nts_GREEK_DIALYTIKA | NTS_GREEK_COMBINING_DIALYTIKA)) !=
          0) {
        nts_sink_unit(sink, 0x0308u);
      }
      if (tonos) {
        nts_sink_unit(sink, 0x0301u);
      }
      for (; iotas > 0; iotas--) {
        nts_sink_unit(sink, IOTA);
      }
    }
    after_cased = cased;
    owed = next_owed;
  }
}
#endif

/* Whether a language's rules read anything in the text. Every other text has
 * the default conversion's answer. */
static int nts_case_is_tailored(const NtsString *s, int casing, int lower) {
  if (casing == NTS_CASING_ROOT) {
    return 0;
  }
  for (uint32_t at = 0; at < s->length; at++) {
    const uint32_t c = nts_unit(s, at);
    int read = 0;
    if (casing == NTS_CASING_GREEK) {
#ifdef __nts_UNICODE_UPPER
      read = !lower && nts_greek_letter(c) != 0;
#endif
    } else if (!lower) {
      read = c == (casing == NTS_CASING_TURKIC ? 'i' : NTS_COMBINING_DOT);
    } else if (casing == NTS_CASING_TURKIC) {
      read = c == 'I' || c == 0x0130u;
    } else {
      read = c == 'I' || c == 'J' || c == 0x00ccu || c == 0x00cdu ||
             c == 0x0128u || c == 0x012eu;
    }
    if (read) {
      return 1;
    }
  }
  return 0;
}

static void nts_case_locale_walk(const NtsString *s,
                                 const __nts_case_tables *tables, int casing,
                                 int lower, NtsCaseSink *sink) {
#ifdef __nts_UNICODE_UPPER
  if (casing == NTS_CASING_GREEK) {
    nts_case_greek_walk(s, sink);
    return;
  }
#endif
  nts_case_tailored_walk(s, tables, casing, lower, sink);
}

static NtsString *nts_str_locale_case(const NtsString *s,
                                      const __nts_case_tables *tables,
                                      int casing, int lower) {
  NTS_NOT_REFUSED(s);
  if (!nts_case_is_tailored(s, casing, lower)) {
    return nts_str_case_convert(s, tables, lower, false);
  }
  NtsCaseSink sink = {.source = s};
  nts_case_locale_walk(s, tables, casing, lower, &sink);
  if (!sink.changed && sink.length == s->length) {
    return nts_case_unchanged(s, false);
  }
  NtsString *out = nts_case_allocate(sink.length, sink.wide > 0xffu);
  if (sink.wide > 0xffu) {
    sink.units = NTS_ELEMENTS(out, uint16_t);
  } else {
    sink.narrow = NTS_ELEMENTS(out, unsigned char);
  }
  sink.length = 0;
  nts_case_locale_walk(s, tables, casing, lower, &sink);
  return out;
}

#ifdef __nts_UNICODE_LOWER
NtsString *nts_str_to_locale_lower_case(const NtsString *s, double casing) {
  return nts_str_locale_case(s, &__nts_case_lower_tables, (int)casing, 1);
}
#endif

#ifdef __nts_UNICODE_UPPER
NtsString *nts_str_to_locale_upper_case(const NtsString *s, double casing) {
  return nts_str_locale_case(s, &__nts_case_upper_tables, (int)casing, 0);
}
#endif
#endif

NTS_RUNTIME_SYMBOLS_END
