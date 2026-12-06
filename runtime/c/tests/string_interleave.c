/* Appends interleaved with a consumer of the string being appended to.
 *
 * A string's content facts are proved for a prefix (`NTS_STRING_PREFIX`), and
 * an append writes only past it, so neither an append nor a consumer has to
 * do work in proportion to the whole string: the append keeps no fact and
 * the consumer scans only what was appended since the last one, or, once per
 * doubling, the grown copy whole. These checks
 * hold the two halves of that claim on every iteration, for each consumer:
 *
 *   - after the consumer, the whole string is proved, so the next consumer
 *     starts where this one stopped;
 *   - the appends stay in place: one backing per doubling, never a copy per
 *     iteration, which a consumer that settled the string would force.
 *
 * Modes, each N appends of one unit to a growing string:
 *
 *   none    nothing reads it
 *   once    one C borrow at the end
 *   quote   a JSON quote after every append
 *   borrow  a C (UTF-8) borrow after every append
 *   quoted  a C borrow after every append, of a string holding a quote,
 *           which only the NUL-free fact lends in place
 *   formed  `isWellFormed` of a two-byte string after every append, a pair
 *           split across two appends
 *   escape  `firstEscapeIndex` after every append (`nts_json_first_escape`)
 *
 * `string_interleave count <mode> <n>` runs one mode without checking, for an
 * instruction count under `perf stat`: per iteration, the count is flat in n
 * for every mode but `quote`, whose output is a copy of the whole string.
 *
 * Then a settled string, which keeps no prefix: its facts scan reads each unit
 * once however many consumers ask (`nts_counted_fact_units`, so this suite
 * builds with `NTS_COUNT_OPERATIONS`). */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "nts_runtime.h"

#ifndef NTS_COUNT_OPERATIONS
#error "the settled-string checks count the facts scan's units"
#endif

static int failures;
static int checks;

static void check(const char *what, bool ok) {
  checks++;
  if (ok) {
    printf("ok   %s\n", what);
  } else {
    printf("FAIL %s\n", what);
    failures++;
  }
}

typedef enum { NONE, ONCE, QUOTE, BORROW, QUOTED, FORMED, ESCAPE } Mode;

static const char *const names[] = {"none",   "once",   "quote", "borrow",
                                    "quoted", "formed", "escape"};

typedef struct {
  bool proved;       /* the prefix covered the string after every consumer */
  bool answers;      /* every consumer answered what node would */
  uint32_t backings; /* distinct storage the appends wrote into */
  unsigned long sink;
} Run;

static Run run(Mode mode, uint32_t n, bool checked) {
  Run out = {true, true, 1, 0};
  const uint16_t first = mode == FORMED ? 0x3A9u : mode == QUOTED ? '"' : 'a';
  NtsString *s = nts_str_alloc(&first, 1);
  const uint16_t units[] = {'x', 0xD800u, 0xDC00u};
  NtsString *x = nts_str_alloc(units, 1);
  NtsString *lead = nts_str_alloc(units + 1, 1);
  NtsString *trail = nts_str_alloc(units + 2, 1);
  const void *backing = NULL;
  for (uint32_t i = 0; i < n; i++) {
    NtsString *unit = x;
    if (mode == FORMED && i % 4u == 1u) {
      unit = lead;
    } else if (mode == FORMED && i % 4u == 2u) {
      unit = trail;
    }
    s = nts_str_append(s, unit);
    if (NTS_STRING_DATA(s) != backing) {
      backing = NTS_STRING_DATA(s);
      out.backings++;
    }
    switch (mode) {
    case QUOTE: {
      NtsString *quoted = nts_json_quote(s);
      out.sink += quoted->length;
      out.answers &= quoted->length == s->length + 2u;
      nts_release(quoted);
      break;
    }
    case BORROW:
    case QUOTED: {
      const char *c = nts_string_to_cstring(s);
      out.sink += (unsigned char)c[s->length - 1u];
      out.answers &= c == NTS_ELEMENTS(s, const char) && c[s->length] == 0;
      nts_cstring_release(s, c);
      break;
    }
    case FORMED: {
      /* After the lead and before its trail, the string ends unpaired. */
      const bool formed = nts_str_is_well_formed(s);
      out.sink += formed;
      out.answers &= formed == (i % 4u != 1u);
      break;
    }
    case ESCAPE: {
      const double at = nts_json_first_escape(s, 0.0);
      out.sink += at < 0.0;
      out.answers &= at == -1.0;
      break;
    }
    default:
      break;
    }
    if (checked && mode != NONE && mode != ONCE) {
      const uint32_t whole =
          mode == FORMED && i % 4u == 1u ? s->length - 1u : s->length;
      out.proved &=
          (s->flags & NTS_STRING_PREFIX) != 0 && NTS_STRING_PROVED(s) == whole;
    }
  }
  if (mode == ONCE) {
    const char *c = nts_string_to_cstring(s);
    out.sink += strlen(c);
    out.answers &= c == NTS_ELEMENTS(s, const char) && strlen(c) == n + 1u;
    nts_cstring_release(s, c);
  }
  nts_release(trail);
  nts_release(lead);
  nts_release(x);
  nts_release(s);
  return out;
}

/* A settled string -- hashed, a `Map<string, number>` key -- keeps no proved
 * prefix, since its hash word holds the hash, and is never written again, so
 * its facts are kept whole and exact, false ones included
 * (`NTS_STRING_EXACT`). 4,096 double quotes, then `firstEscapeIndex` at each
 * offset: each call needs JSON-clean, which is false, so a string that kept
 * only its true facts scanned the whole of itself on every call. The arms
 * differ in one thing each from the first:
 *
 *   key     hashed before the first call: one scan, kept exact
 *   plain   never hashed: the proved prefix, the control
 *   proved  hashed after the first call: the whole prefix kept as exact
 *
 * Each must read each unit once, 4,096 in all. */
typedef enum { KEY, PLAIN, PROVED } Settled;

static void a_settled_string_is_scanned_once(Settled arm) {
  enum { N = 4096 };
  static char quotes[N];
  memset(quotes, '"', sizeof quotes);
  NtsString *s = nts_string_from_utf8(quotes, N);
  NtsMap *map = nts_map_new_f64(NTS_KEY_STRING);
  const NtsValue key = nts_value_of_reference(s, NTS_TAG_STRING);
  nts_counting_reset();
  bool answers = true;
  for (uint32_t at = 0; at < N; at++) {
    if ((arm == KEY && at == 0u) || (arm == PROVED && at == 1u)) {
      nts_map_set_f64(map, key, 1.0, NTS_KEY_STRING);
    }
    answers &= nts_json_first_escape(s, (double)at) == (double)at;
  }
  const size_t units = nts_counted_fact_units();
  const bool hashed = (s->flags & NTS_HASHED) != 0;
  static const char *const names[] = {"a map key", "an unhashed control",
                                      "a key hashed once proved"};
  char what[160];
  snprintf(what, sizeof what,
           "settled: %s reads each unit once over %d firstEscapeIndex calls "
           "(%zu units)",
           names[arm], N, units);
  check(what, answers && units == N && hashed == (arm != PLAIN));
  nts_release((NtsHeader *)map);
  nts_release(s);
}

int main(int argc, char **argv) {
  if (argc == 4 && strcmp(argv[1], "count") == 0) {
    for (Mode mode = NONE; mode <= ESCAPE; mode++) {
      if (strcmp(argv[2], names[mode]) == 0) {
        const Run counted =
            run(mode, (uint32_t)strtoul(argv[3], NULL, 10), false);
        printf("%lu\n", counted.sink);
        return 0;
      }
    }
    return 2;
  }
  const size_t live = nts_live_count();
  const uint32_t n = 4096;
  for (Mode mode = NONE; mode <= ESCAPE; mode++) {
    const Run checked = run(mode, n, true);
    char what[160];
    snprintf(what, sizeof what, "%s: every consumer answers as node does",
             names[mode]);
    check(what, checked.answers);
    snprintf(what, sizeof what,
             "%s: each consumer leaves the whole string proved", names[mode]);
    check(what, checked.proved);
    /* One backing for the first unit, then one per doubling past the floor:
     * 16, 32, ..., 4096. */
    snprintf(what, sizeof what,
             "%s: the appends write in place, one backing per doubling",
             names[mode]);
    check(what, checked.backings <= 2u + 9u);
  }
  /* `nts_json_first_escape` records the prefix it proved: the flag read
   * after the call is not the one read before it. Declared as reading only,
   * the compiler folded the two reads into one, and this failed. */
  {
    NtsString *fresh = nts_string_from_utf8("abc", 3);
    const uint32_t before = fresh->flags & NTS_STRING_PREFIX;
    const double at = nts_json_first_escape(fresh, 0.0);
    const uint32_t after = fresh->flags & NTS_STRING_PREFIX;
    check("escape: the scan records its proved prefix",
          at == -1.0 && before == 0u && after != 0u);
    nts_release(fresh);
  }
  a_settled_string_is_scanned_once(KEY);
  a_settled_string_is_scanned_once(PLAIN);
  a_settled_string_is_scanned_once(PROVED);
  check("every string is given back", nts_live_count() == live);
  printf("%d check(s), %d failure(s)\n", checks, failures);
  if (failures == 0) {
    printf("string interleave checks passed\n");
  }
  return failures == 0 ? 0 : 1;
}
