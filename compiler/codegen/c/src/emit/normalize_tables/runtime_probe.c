/* The run-time normalization against the compiler's reference.
 *
 * Generated inputs (every code point alone, between a base letter and two
 * marks, and in runs of 32) are normalized here and folded into one digest
 * per block of 4096 code points and form; the Rust driver computes the same
 * digests from `nts_unicode::normalization::normalize` and compares the
 * printed lines. NormalizationTest.txt's strings, with the reference's
 * answers, arrive in `cases.bin` and are compared exactly. Every call must
 * leave the live count where it was once its result is released, and a
 * result equal to its input must be the input itself, not a fresh copy, and
 * allocate nothing on the way: the driver links with `--wrap` for malloc,
 * calloc and realloc, so every allocation the runtime makes is counted.
 * The framed inputs run again behind 300 alphas, past the output's stack
 * buffer, and must answer the alphas and then what they answered alone.
 * Every generated input runs again as a range of a larger string, which a
 * range past its allocation class retains rather than copies: the units are
 * then read through the slice's data pointer, at either width, and must
 * answer what the input answered, the slice itself when that is unchanged. */
#include "nts_unicode.h"
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>

#ifdef PROBE_COMPAT
#define FORMS 4
#else
#define FORMS 2
#endif

static NtsString *normalize(const NtsString *s, int form) {
  switch (form) {
  case 0:
    return nts_str_normalize_nfc(s);
  case 1:
    return nts_str_normalize_nfd(s);
#ifdef PROBE_COMPAT
  case 2:
    return nts_str_normalize_nfkc(s);
  default:
    return nts_str_normalize_nfkd(s);
#else
  default:
    abort();
#endif
  }
}

static uint32_t encode(uint16_t *out, uint32_t at, uint32_t cp) {
  if (cp >= 0x10000u) {
    out[at] = (uint16_t)(0xD800u + ((cp - 0x10000u) >> 10));
    out[at + 1] = (uint16_t)(0xDC00u + ((cp - 0x10000u) & 0x3FFu));
    return 2;
  }
  out[at] = (uint16_t)cp;
  return 1;
}

/* A string of these units: canonical width, or forced two-byte. */
static NtsString *make(const uint16_t *units, uint32_t length, int wide) {
  if (!wide) {
    return nts_str_alloc(units, length);
  }
  NtsString *s = nts_str_raw(length, 1);
  for (uint32_t i = 0; i < length; i++) {
    NTS_ELEMENTS(s, uint16_t)[i] = units[i];
  }
  return s;
}

static uint16_t unit_at(const NtsString *s, uint32_t i) {
  return (s->flags & NTS_TWO_BYTE) ? NTS_ELEMENTS(s, uint16_t)[i]
                                   : NTS_ELEMENTS(s, uint8_t)[i];
}

/* Every allocation the runtime makes, by the link's `--wrap`. */
static size_t allocations;
void *__real_malloc(size_t bytes);
void *__real_calloc(size_t count, size_t bytes);
void *__real_realloc(void *storage, size_t bytes);
void *__wrap_malloc(size_t bytes) {
  allocations++;
  return __real_malloc(bytes);
}
void *__wrap_calloc(size_t count, size_t bytes) {
  allocations++;
  return __real_calloc(count, bytes);
}
void *__wrap_realloc(void *storage, size_t bytes) {
  allocations++;
  return __real_realloc(storage, bytes);
}

static uint32_t digests[4];
/* Results equal to their input that were nevertheless a fresh string, and
 * unchanged answers that allocated on the way. */
static uint32_t copies;
static uint32_t allocating;
/* Long inputs whose answer is not the alphas and then the short answer. */
static uint32_t long_disagreements;
/* Inputs read through a retained slice, and those whose answer differed
 * from the same units' own. */
static uint32_t slices;
static uint32_t slice_disagreements;

static int equal(const NtsString *a, const NtsString *b) {
  if (a->length != b->length) {
    return 0;
  }
  for (uint32_t i = 0; i < a->length; i++) {
    if (unit_at(a, i) != unit_at(b, i)) {
      return 0;
    }
  }
  return 1;
}

static void fold(uint32_t *h, const NtsString *s) {
  for (uint32_t i = 0; i < s->length; i++) {
    *h = (*h ^ unit_at(s, i)) * 0x01000193u;
  }
  *h = (*h ^ (0x10000u + s->length)) * 0x01000193u;
}

/* Normalize, counting an unchanged answer that allocated on the way. */
static NtsString *checked(const NtsString *source, int form) {
  const size_t before = allocations;
  NtsString *result = normalize(source, form);
  if (result == source && allocations != before) {
    allocating++;
  }
  return result;
}

#define ALPHAS 300u

/* `units` behind ALPHAS alphas must answer the alphas, then `alone`. */
static void run_long(const uint16_t *units, uint32_t length, int form,
                     const NtsString *alone) {
  static uint16_t wide[ALPHAS + 80u];
  for (uint32_t i = 0; i < ALPHAS; i++) {
    wide[i] = 0x03B1;
  }
  for (uint32_t i = 0; i < length; i++) {
    wide[ALPHAS + i] = units[i];
  }
  NtsString *source = make(wide, ALPHAS + length, 1);
  NtsString *result = checked(source, form);
  int same = result->length == ALPHAS + alone->length;
  for (uint32_t i = 0; same && i < ALPHAS; i++) {
    same = unit_at(result, i) == 0x03B1;
  }
  for (uint32_t i = 0; same && i < alone->length; i++) {
    same = unit_at(result, ALPHAS + i) == unit_at(alone, i);
  }
  if (!same) {
    long_disagreements++;
  }
  if (result != source && equal(result, source)) {
    copies++;
  }
  nts_release(result);
  nts_release(source);
}

/* Padding on each side of an input sliced out of a larger string. */
#define MARGIN 16u

/* `units` as the middle of a larger string of the same width: a retained
 * slice when the range is past its allocation class, else a copy. */
static NtsString *slice_of(const uint16_t *units, uint32_t length, int wide) {
  static uint16_t padded[MARGIN + 80u + MARGIN];
  for (uint32_t i = 0; i < MARGIN; i++) {
    padded[i] = 'x';
    padded[MARGIN + length + i] = 'y';
  }
  for (uint32_t i = 0; i < length; i++) {
    padded[MARGIN + i] = units[i];
  }
  NtsString *backing = make(padded, MARGIN + length + MARGIN, wide);
  NtsString *range =
      nts_str_slice(backing, (double)MARGIN, (double)(MARGIN + length));
  nts_release(backing);
  if ((range->flags & NTS_STRING_SLICE) != 0) {
    slices++;
  }
  return range;
}

static void run(const uint16_t *units, uint32_t length, int wide, int framed) {
  NtsString *source = make(units, length, wide);
  NtsString *range = slice_of(units, length, wide);
  for (int form = 0; form < FORMS; form++) {
    const size_t before = nts_live_count();
    NtsString *result = checked(source, form);
    fold(&digests[form], result);
    if (result != source && equal(result, source)) {
      copies++;
    }
    if (framed) {
      run_long(units, length, form, result);
    }
    NtsString *ranged = checked(range, form);
    if (!equal(ranged, result)) {
      slice_disagreements++;
    }
    if (ranged != range && equal(ranged, range)) {
      copies++;
    }
    nts_release(ranged);
    nts_release(result);
    assert(nts_live_count() == before);
  }
  nts_release(range);
  /* A missing retain on an unchanged return is a use-after-free here. */
  for (uint32_t i = 0; i < length; i++) {
    assert(unit_at(source, i) == units[i]);
  }
  nts_release(source);
}

/* `q` and every code point behind ALPHAS alphas, under the composing forms:
 * where the answer is the input (a mark `q` does not compose with, say), it
 * must be the input itself, unallocated. */
static void maybes(void) {
  static uint16_t units[ALPHAS + 3u];
  for (uint32_t i = 0; i < ALPHAS; i++) {
    units[i] = 0x03B1;
  }
  units[ALPHAS] = 'q';
  for (uint32_t cp = 0; cp < 0x110000u; cp++) {
    NtsString *source =
        make(units, ALPHAS + 1u + encode(units, ALPHAS + 1u, cp), 1);
    for (int form = 0; form < FORMS; form += 2) {
      NtsString *result = checked(source, form);
      if (result != source && equal(result, source)) {
        copies++;
      }
      nts_release(result);
    }
    nts_release(source);
  }
}

static void flush(const char *group, uint32_t block) {
  for (int form = 0; form < FORMS; form++) {
    printf("%s %u %d %08x\n", group, block, form, digests[form]);
    digests[form] = 0x811c9dc5u;
  }
}

static void generated(void) {
  uint16_t units[80];
  for (int form = 0; form < 4; form++) {
    digests[form] = 0x811c9dc5u;
  }
  for (uint32_t cp = 0; cp < 0x110000u; cp++) {
    run(units, encode(units, 0, cp), (int)(cp & 1u), 0);
    if ((cp & 4095u) == 4095u) {
      flush("alone", cp >> 12);
    }
  }
  for (uint32_t cp = 0; cp < 0x110000u; cp++) {
    uint32_t n = 0;
    units[n++] = 'a';
    n += encode(units, n, cp);
    units[n++] = 0x0301;
    units[n++] = 0x0323;
    run(units, n, 0, 1);
    if ((cp & 4095u) == 4095u) {
      flush("framed", cp >> 12);
    }
  }
  for (uint32_t start = 0; start < 0x110000u; start += 32u) {
    uint32_t n = 0;
    for (uint32_t cp = start; cp < start + 32u; cp++) {
      n += encode(units, n, cp);
    }
    run(units, n, 0, 0);
    if (((start + 32u) & 4095u) == 0) {
      flush("runs", start >> 12);
    }
  }
}

/* cases.bin: records of u32 count, units, then per form u32 count, units,
 * little-endian (`agreement::cases`), which is every host this probe runs on.
 */
static uint32_t read32(FILE *in) {
  uint32_t v;
  if (fread(&v, sizeof v, 1, in) != 1) {
    abort();
  }
  return v;
}

static void cases(const char *path) {
  FILE *in = fopen(path, "rb");
  assert(in);
  static uint16_t units[1024];
  static uint16_t expected[1024];
  uint32_t count = 0;
  for (;;) {
    uint32_t length;
    if (fread(&length, sizeof length, 1, in) != 1) {
      break;
    }
    assert(length <= 1024u);
    assert(fread(units, 2, length, in) == length);
    NtsString *source = make(units, length, (int)(count & 1u));
    for (int form = 0; form < 4; form++) {
      const uint32_t want = read32(in);
      assert(want <= 1024u);
      assert(fread(expected, 2, want, in) == want);
      if (form >= FORMS) {
        continue;
      }
      const size_t before = allocations;
      NtsString *result = normalize(source, form);
      int same = result->length == want;
      for (uint32_t i = 0; same && i < want; i++) {
        same = unit_at(result, i) == expected[i];
      }
      if (!same) {
        printf("case %u form %d disagrees\n", count, form);
      } else if (result != source && equal(result, source)) {
        printf("case %u form %d copies an unchanged input\n", count, form);
      } else if (result == source && allocations != before) {
        printf("case %u form %d allocates for an unchanged input\n", count,
               form);
      }
      nts_release(result);
    }
    nts_release(source);
    count++;
  }
  fclose(in);
  printf("cases %u\n", count);
}

int main(int argc, char **argv) {
  assert(argc == 2);
  NtsString *name = nts_str_alloc((const uint16_t[]){'N', 'F', 'K', 'D'}, 4);
  assert(nts_str_normalization_form(name) == 3.0);
  nts_release(name);
  name = nts_str_alloc((const uint16_t[]){'N', 'F', 'C', '1'}, 4);
  assert(nts_str_normalization_form(name) == -1.0);
  nts_release(name);
  cases(argv[1]);
  generated();
  maybes();
  if (copies != 0) {
    printf("copies %u\n", copies);
  }
  if (allocating != 0) {
    printf("allocates %u\n", allocating);
  }
  if (long_disagreements != 0) {
    printf("long inputs disagree %u\n", long_disagreements);
  }
  if (slice_disagreements != 0) {
    printf("sliced inputs disagree %u\n", slice_disagreements);
  }
  /* Both widths of the runs of 32 are past their slice class. */
  assert(slices >= 0x110000u / 32u);
  assert(nts_live_count() == 0);
  return 0;
}
