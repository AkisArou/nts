/* The table behind `Map` and `Set`.
 *
 * Every expected answer here was transcribed from node -- the program that
 * produced them is `oracle.mjs` in the comment beside each group -- rather
 * than from what this implementation happens to do. That is not ceremony: the
 * first version of `set` stored the key it was given, and node says
 * `m.set(-0, 1)` stores `+0`, because the spec normalizes at insertion and not
 * at comparison. Every lookup would still have found it, so nothing but the
 * oracle would have caught it.
 *
 * Reference counting, because half of this is about what the table retains and
 * gives back. Under NoGC nothing is released and those checks measure nothing.
 */
#include <math.h>
#include <signal.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include "nts_test_host.h"

static int failures;

static void check(const char *what, bool ok) {
  if (ok) {
    printf("ok   %s\n", what);
  } else {
    printf("FAIL %s\n", what);
    failures++;
  }
}

/* Strings this file makes, so it can give them back.
 *
 * A fresh string arrives with a count of one, and putting it in a map makes it
 * two -- the map's and the caller's. Compiled code releases the caller's when
 * the temporary dies; nothing here does, so they are collected and released
 * together before the closing measurement. Without this the suite leaked its
 * own strings and reported the table for it. */
static NtsString *temporaries[512];
static size_t temporary_count;

static NtsValue keep(NtsString *text) {
  temporaries[temporary_count++] = text;
  return nts_value_of_reference((NtsHeader *)text, NTS_TAG_STRING);
}

static void drop_temporaries(void) {
  while (temporary_count) {
    nts_release(temporaries[--temporary_count]);
  }
}

static NtsValue str(const char *text) {
  return keep(nts_string_from_utf8(text, (uint32_t)strlen(text)));
}

static NtsValue num(double d) { return nts_value_of_number(d); }

/* `set` and `add` return the table *borrowed*: it is the receiver, which the
 * caller is already holding, so there is nothing here to give back.
 *
 * These wrappers are what the compiler emits, written out, and they used to
 * release -- a call's result was owned whatever it was, and `set` retained on
 * the way out to pay for it. Both halves went together:
 * `own::RUNTIME_HANDS_BACK` names these functions now, the caller borrows, and
 * `nts_map_same` stops retaining. Releasing here as well would take the table's
 * last count while the test still holds it.
 *
 * The convention this replaced was not wrong, only expensive. It cost a retain
 * and a release per `set`, which on `benches/cases/map-and-set` was 436,590
 * trips through `nts_release` -- an eighth of the benchmark -- for a table that
 * was never going anywhere. */
static void put(NtsMap *m, NtsValue key, NtsValue value) {
  nts_map_set(m, key, value, m->kind);
}

static void add(NtsMap *m, NtsValue key) { nts_set_add(m, key, m->kind); }

static NtsValue probe_key(uint32_t kind, unsigned number) {
  if (kind == NTS_KEY_NUMBER) {
    return num(number);
  }
  if (kind == NTS_KEY_SYMBOL) {
    /* Supply a fixed cached hash so the probe wraps in both index sizes and
     * every symbol remains a distinct key. */
    NtsSymbol *symbol = nts_symbol_new(NULL);
    symbol->hash = UINT32_C(0x8000007e);
    return nts_value_of_reference(&symbol->header, NTS_TAG_SYMBOL);
  }
  char text[24];
  int length = snprintf(text, sizeof text, "probe%u", number);
  return nts_value_of_reference(
      (NtsHeader *)nts_string_from_utf8(text, (uint32_t)length),
      NTS_TAG_STRING);
}

static void insert_probe_key(NtsMap *table, NtsValue key, unsigned value) {
  if (table->layout == NTS_SET_TAGGED) {
    add(table, key);
  } else {
    put(table, key, num(value));
  }
}

enum { PROBE_KEYS = 16, PROBE_FIRST_CAPACITY = 8 };

static uint32_t narrow_key_slot(const NtsMap *table, NtsValue key) {
  const uint32_t id = (uint32_t)nts_map_entry(table, key, table->kind) + 1u;
  const uint16_t *index = table->index;
  for (uint32_t slot = 0; slot < table->slots; slot++) {
    if (index[slot] == id) {
      return slot;
    }
  }
  abort();
}

static void probe_through_tombstones(NtsMap *table, const NtsValue *keys) {
  uint32_t kind = table->kind;
  for (unsigned at = 0; at < 5; at++) {
    insert_probe_key(table, keys[at], at);
  }
  const uint32_t slots = table->slots;
  const uint32_t mask = slots - 1u;
  if (kind == NTS_KEY_SYMBOL) {
    check("the synthetic chain wraps around the end of the index",
          narrow_key_slot(table, keys[0]) == mask - 1u &&
              narrow_key_slot(table, keys[2]) == 0);
  }
  const uint32_t first_deleted = narrow_key_slot(table, keys[1]);
  nts_map_delete(table, keys[1], kind);
  nts_map_delete(table, keys[3], kind);
  for (unsigned at = 5; at < 7; at++) {
    insert_probe_key(table, keys[at], at);
    nts_map_delete(table, keys[at], kind);
  }
  check("churn fills insertion positions without growing",
        table->capacity == PROBE_FIRST_CAPACITY && table->slots == slots &&
            table->used == table->capacity - 1u &&
            ((const uint16_t *)table->index)[first_deleted] == UINT16_MAX);
  check("misses terminate and live keys survive tombstones",
        !nts_map_has(table, keys[7], kind) &&
            !nts_map_has(table, keys[3], kind) &&
            nts_map_has(table, keys[4], kind));

  int32_t cursor = nts_map_next(table, 0);
  nts_map_clear(table);
  check("clear empties the index and preserves insertion positions",
        cursor == 0 && table->used == 7 &&
            nts_map_next(table, cursor + 1) < 0 &&
            !nts_map_has(table, keys[0], kind));
  insert_probe_key(table, keys[7], 7);
  check("the last free insertion position is used before growth",
        table->slots == slots && table->used == table->capacity &&
            nts_map_next(table, cursor + 1) == 7);
  insert_probe_key(table, keys[8], 8);
  cursor = nts_map_next(table, cursor + 1);
  check("growth keeps the live cursor and appends the new position",
        table->slots == slots * 2u && cursor == 7 &&
            nts_map_next(table, cursor + 1) == 8);

  for (unsigned at = 9; at < PROBE_KEYS - 1; at++) {
    insert_probe_key(table, keys[at], at);
    if (at % 2u == 1u) {
      nts_map_delete(table, keys[at], kind);
    }
  }
  const uint32_t last_deleted = narrow_key_slot(table, keys[PROBE_KEYS - 2]);
  nts_map_delete(table, keys[PROBE_KEYS - 2], kind);
  check("probes still find their keys after growth and deletion",
        table->used == table->capacity - 1u &&
            ((const uint16_t *)table->index)[last_deleted] == UINT16_MAX &&
            !nts_map_has(table, keys[PROBE_KEYS - 1], kind) &&
            nts_map_has(table, keys[8], kind) &&
            nts_map_next(table, cursor + 1) == 8 &&
            nts_map_next(table, 9) == 10);
  if (table->layout != NTS_SET_TAGGED) {
    NtsValue kept = nts_map_get(table, keys[7], kind);
    check("growth preserves the value at the cursor",
          nts_value_tag(kept) == NTS_TAG_NUMBER && nts_value_number(kept) == 7);
    nts_value_release(kept);
  }
}

static void probes_after_delete_and_clear(uint32_t kind) {
  NtsValue keys[PROBE_KEYS];
  for (unsigned at = 0; at < PROBE_KEYS; at++) {
    keys[at] = probe_key(kind, at);
  }
  NtsMap *map = nts_map_new(kind);
  NtsMap *set = nts_set_new(kind);
  probe_through_tombstones(map, keys);
  probe_through_tombstones(set, keys);
  nts_release(&map->header);
  nts_release(&set->header);
  for (unsigned at = 0; at < PROBE_KEYS; at++) {
    nts_value_release(keys[at]);
  }
}

/* A `set` through a view that promises nothing about the key, as a
 * `Map<unknown, unknown>` parameter's does. */
static void put_wide(NtsMap *m, NtsValue key, NtsValue value) {
  nts_map_set(m, key, value, NTS_KEY_ERASED);
}

/* The insertion order of the live keys, as a comma-joined ASCII string, so it
 * can be compared against what `[...m.keys()].join(",")` printed. */
static void order_of(const NtsMap *map, char *out, size_t cap) {
  out[0] = 0;
  for (uint32_t at = 0; at < map->used; at++) {
    NtsValue key = map->keys[at];
    if (nts_value_tag(key) != NTS_TAG_STRING) {
      continue; /* a hole, or a key this helper does not print */
    }
    const NtsString *s = (const NtsString *)nts_value_reference(key);
    size_t len = strlen(out);
    if (len && len + 1 < cap) {
      out[len++] = ',';
      out[len] = 0;
    }
    for (uint32_t i = 0; i < s->length && len + 1 < cap; i++) {
      out[len++] = (char)NTS_ELEMENTS(s, unsigned char)[i];
      out[len] = 0;
    }
  }
}

static void raw_numbers(void) {
  size_t before = nts_live_bytes();
  uint64_t live = nts_live_count();
  NtsMap *map = nts_map_new_f64(NTS_KEY_STRING);
  NtsValue first = str("first");
  NtsValue second = str("second");
  NtsValue last = str("last");
  uint64_t entry = nts_map_entry(map, first, NTS_KEY_STRING);
  check("empty raw entry is undefined",
        !nts_map_entry_get_f64(map, entry, first, NTS_KEY_STRING).defined);
  nts_map_entry_set_f64(map, entry, first, NAN, NTS_KEY_STRING);
  NtsOptionalF64 nan = nts_map_get_f64(map, first, NTS_KEY_STRING);
  check("the number column distinguishes stored NaN from absence",
        nan.defined && isnan(nan.payload) &&
            !nts_map_get_f64(map, last, NTS_KEY_STRING).defined);
  entry = nts_map_entry(map, first, NTS_KEY_STRING);
  nts_map_entry_set_f64(map, entry, first, -0.0, NTS_KEY_STRING);
  NtsOptionalF64 zero =
      nts_map_entry_get_f64(map, entry, first, NTS_KEY_STRING);
  check("overwriting a number preserves negative zero",
        zero.defined && zero.payload == 0 && signbit(zero.payload));

  nts_map_set_f64(map, second, 17.0, NTS_KEY_STRING);
  int32_t cursor = nts_map_next(map, 1);
  nts_map_delete(map, first, NTS_KEY_STRING);
  uint32_t capacity = map->capacity;
  for (unsigned i = 0; i < 34; i++) {
    char key[24];
    snprintf(key, sizeof key, "key%u", i);
    nts_map_set_f64(map, str(key), i, NTS_KEY_STRING);
  }
  check("growth preserves a live cursor past a hole and its raw value",
        map->capacity > capacity && cursor == 1 &&
            nts_map_next(map, cursor + 1) == 2 &&
            nts_map_value_at_f64(map, cursor) == 17.0);
  check("only key storage and a raw double lie before the index",
        (const char *)map->index - (const char *)map->values ==
            (ptrdiff_t)(map->capacity * sizeof(double)));
  check("raw values never enter the erased ownership walk",
        (map->holds & NTS_MAP_HOLDS_VALUES) == 0);
  nts_map_delete(map, str("key0"), NTS_KEY_STRING);
  check("deleting the next entry leaves its cursor position unused",
        nts_map_next(map, cursor + 1) == 3);
  nts_map_clear(map);
  nts_map_set_f64(map, last, 19, NTS_KEY_STRING);
  int32_t rest = nts_map_next(map, cursor + 1);
  check("a live cursor reaches new entries after clear",
        rest >= 0 && nts_map_value_at_f64(map, rest) == 19.0 &&
            nts_map_next(map, rest + 1) < 0);
  nts_release(&map->header);
  drop_temporaries();
  check("raw map and keys leave no live allocations",
        nts_live_count() == live && nts_live_bytes() == before);
}

/* One value column per map, its layout fixed at allocation: tagged
 * `NtsValue`s for a Map, raw doubles for a proved number Map
 * (`nts_map_number_values`), none for a Set. Clear and growth keep it. */
static bool keeps_layout(const NtsMap *map, uint8_t layout) {
  return map->layout == layout &&
         (map->values != NULL) == (layout != NTS_SET_TAGGED);
}

#if NTS_POISON
/* A tagged helper handed a raw map stops by name rather than reading its
 * doubles as `NtsValue`s. In a child, because stopping is the answer. */
static bool tagged_read_of_raw_map_stops(void) {
  int err[2];
  if (pipe(err) != 0) {
    return false;
  }
  fflush(NULL);
  pid_t child = fork();
  if (child == 0) {
    dup2(err[1], 2);
    NtsMap *raw = nts_map_new_f64(NTS_KEY_STRING);
    nts_map_set_f64(raw, str("present"), 0.1, NTS_KEY_STRING);
    nts_map_get(raw, str("present"), NTS_KEY_STRING);
    _exit(0);
  }
  close(err[1]);
  char said[256] = {0};
  size_t length = 0;
  ssize_t got;
  while (length + 1 < sizeof said &&
         (got = read(err[0], said + length, sizeof said - 1 - length)) > 0) {
    length += (size_t)got;
  }
  close(err[0]);
  int status = 0;
  return waitpid(child, &status, 0) == child && WIFSIGNALED(status) &&
         WTERMSIG(status) == SIGABRT &&
         strstr(said, "nts_map_get reached a raw number map") != NULL;
}
#endif

static void value_columns(void) {
  size_t before = nts_live_bytes();
  uint64_t live = nts_live_count();
  NtsMap *raw = nts_map_new_f64(NTS_KEY_STRING);
  NtsMap *tagged = nts_map_new(NTS_KEY_STRING);
  NtsMap *set = nts_set_new(NTS_KEY_STRING);
  check("a fresh map allocates no column",
        raw->values == NULL && tagged->values == NULL && set->values == NULL);
  for (unsigned i = 0; i < 40; i++) {
    char key[24];
    snprintf(key, sizeof key, "column%u", i);
    nts_map_set_f64(raw, str(key), i + 0.1, NTS_KEY_STRING);
    put(tagged, str(key), num(i));
    add(set, str(key));
  }
  check("growth keeps the raw layout and its doubles",
        keeps_layout(raw, NTS_MAP_F64_VALUES) &&
            nts_map_get_f64(raw, str("column39"), NTS_KEY_STRING).payload ==
                39.1);
  check("growth keeps the tagged layout", keeps_layout(tagged, NTS_MAP_TAGGED));
  check("a set grows no value column", keeps_layout(set, NTS_SET_TAGGED));
  nts_map_clear(raw);
  nts_map_clear(tagged);
  nts_map_clear(set);
  nts_map_set_f64(raw, str("again"), 2.5, NTS_KEY_STRING);
  check("clear keeps the raw layout, and it takes doubles again",
        keeps_layout(raw, NTS_MAP_F64_VALUES) &&
            nts_map_get_f64(raw, str("again"), NTS_KEY_STRING).payload == 2.5);
  check("clear keeps the tagged layout", keeps_layout(tagged, NTS_MAP_TAGGED));
  check("clear keeps a set without a value column",
        keeps_layout(set, NTS_SET_TAGGED));
#if NTS_POISON
  check("a tagged read of a raw map stops by name",
        tagged_read_of_raw_map_stops());
#endif
  nts_release(&raw->header);
  nts_release(&tagged->header);
  nts_release(&set->header);
  drop_temporaries();
  check("column maps leave no live allocations",
        nts_live_count() == live && nts_live_bytes() == before);
}

#if NTS_POISON
/* Stops by name, in a child, because stopping is the answer: a raw Set handed
 * to a tagged key helper, or a tagged Set handed to a raw one. */
static bool stops_with(bool raw_set, const char *message) {
  int err[2];
  if (pipe(err) != 0) {
    return false;
  }
  fflush(NULL);
  pid_t child = fork();
  if (child == 0) {
    dup2(err[1], 2);
    if (raw_set) {
      NtsMap *set = nts_set_new_f64(NTS_KEY_NUMBER);
      nts_set_add_f64(set, 1.0);
      if (nts_map_has(set, num(1), NTS_KEY_NUMBER)) {
        _exit(1);
      }
    } else {
      NtsMap *set = nts_set_new(NTS_KEY_NUMBER);
      add(set, num(1));
      if (nts_set_has_f64(set, 1.0)) {
        _exit(1);
      }
    }
    _exit(0);
  }
  close(err[1]);
  char said[256] = {0};
  size_t length = 0;
  ssize_t got;
  while (length + 1 < sizeof said &&
         (got = read(err[0], said + length, sizeof said - 1 - length)) > 0) {
    length += (size_t)got;
  }
  close(err[0]);
  int status = 0;
  return waitpid(child, &status, 0) == child && WIFSIGNALED(status) &&
         WTERMSIG(status) == SIGABRT && strstr(said, message) != NULL;
}
#endif

/* A Set of raw doubles (`NTS_SET_F64`). node:
 *
 *     s = new Set(); s.add(-0); s.add(0); s.add(NaN); s.add(NaN); s.add(1.5)
 *     s.size => 3   [...s] => 0,NaN,1.5   Object.is([...s][0], -0) => false
 *     s.has(-0) && s.has(0) && s.has(NaN) => true   s.has(2) => false
 *     s.delete(-0) => true   s.has(0) => false   s.size => 2
 *     s.add(-0); [...s] => NaN,1.5,0
 *
 *     t = new Set([1, 2, 3]); out = []
 *     for (const v of t) { out.push(v); if (v === 1) { t.delete(2);
 *       for (let i = 10; i < 50; i++) t.add(i) } }
 *     out.length => 42, out[1] => 3, out[2] => 10, out[41] => 49  */
static void raw_number_set(void) {
  size_t before = nts_live_bytes();
  uint64_t live = nts_live_count();
  NtsMap *s = nts_set_new_f64(NTS_KEY_NUMBER);
  check("a fresh raw set has no columns", s->keys == NULL && s->values == NULL);
  nts_set_add_f64(s, -0.0);
  nts_set_add_f64(s, 0.0);
  nts_set_add_f64(s, NAN);
  nts_set_add_f64(s, NAN);
  check("add answers the set", nts_set_add_f64(s, 1.5) == s);
  check("SameValueZero makes -0 and +0 one element and NaN one element",
        s->header.length == 3);
  int32_t first = nts_map_next(s, 0);
  int32_t second = nts_map_next(s, first + 1);
  int32_t third = nts_map_next(s, second + 1);
  check("a stored -0 iterates as +0, then NaN and 1.5",
        nts_set_key_at_f64(s, first) == 0.0 &&
            !signbit(nts_set_key_at_f64(s, first)) &&
            isnan(nts_set_key_at_f64(s, second)) &&
            nts_set_key_at_f64(s, third) == 1.5 &&
            nts_map_next(s, third + 1) < 0);
  check("membership by SameValueZero",
        nts_set_has_f64(s, -0.0) && nts_set_has_f64(s, 0.0) &&
            nts_set_has_f64(s, NAN) && !nts_set_has_f64(s, 2.0));
  check("delete -0 removes +0",
        nts_set_delete_f64(s, -0.0) && !nts_set_has_f64(s, 0.0) &&
            !nts_set_delete_f64(s, 0.0) && s->header.length == 2);
  nts_set_add_f64(s, -0.0);
  int32_t last = nts_map_next(s, third + 1);
  check("a re-added element goes last, as +0",
        last > (int32_t)third && nts_set_key_at_f64(s, last) == 0.0 &&
            !signbit(nts_set_key_at_f64(s, last)) &&
            nts_map_next(s, first) == second);
  nts_release(&s->header);

  NtsMap *t = nts_set_new_f64(NTS_KEY_NUMBER);
  for (int i = 1; i <= 3; i++) {
    nts_set_add_f64(t, i);
  }
  double out[64];
  uint32_t seen = 0;
  uint32_t capacity = t->capacity;
  for (int32_t at = nts_map_next(t, 0); at >= 0 && seen < 64;
       at = nts_map_next(t, at + 1)) {
    double v = nts_set_key_at_f64(t, at);
    out[seen++] = v;
    if (v == 1.0) {
      nts_set_delete_f64(t, 2.0);
      for (int i = 10; i < 50; i++) {
        nts_set_add_f64(t, i);
      }
    }
  }
  check("a live walk skips an element deleted ahead and visits growth",
        t->capacity > capacity && seen == 42 && out[1] == 3.0 &&
            out[2] == 10.0 && out[41] == 49.0);
  check("a raw key column holds doubles only, and no value column",
        t->values == NULL &&
            (const char *)t->index - (const char *)t->keys ==
                (ptrdiff_t)(t->capacity * sizeof(double)) &&
            (t->holds & NTS_MAP_HOLDS_KEYS) == 0);
  NtsArray *numbers = nts_array_of_numbers((double)t->header.length);
  nts_map_keys_into(t, numbers);
  NtsArray *values = nts_array_of_numbers((double)t->header.length);
  nts_map_values_into(t, values);
  check("bulk copies read the live raw keys in order",
        NTS_ITEMS(numbers, double)[0] == 1.0 &&
            NTS_ITEMS(numbers, double)[1] == 3.0 &&
            NTS_ITEMS(numbers, double)[41] == 49.0 &&
            NTS_ITEMS(values, double)[41] == 49.0);
  nts_release(&numbers->header);
  nts_release(&values->header);
  int32_t cursor = nts_map_next(t, 0);
  nts_map_clear(t);
  check("clear empties a raw set and keeps its layout",
        t->header.length == 0 && t->layout == NTS_SET_F64 &&
            !nts_set_has_f64(t, 1.0) && nts_map_next(t, 0) < 0);
  nts_set_add_f64(t, 7.0);
  int32_t rest = nts_map_next(t, cursor + 1);
  check("a live cursor reaches an element added after clear",
        rest >= 0 && nts_set_key_at_f64(t, rest) == 7.0 &&
            nts_map_next(t, rest + 1) < 0 && nts_set_has_f64(t, 7.0));
  NtsString *text = t->header.descriptor->to_string(&t->header);
  check(
      "a raw set is still a Set",
      nts_is_set(nts_value_of_reference((NtsHeader *)t, NTS_TAG_OBJECT)) &&
          !nts_is_map(nts_value_of_reference((NtsHeader *)t, NTS_TAG_OBJECT)) &&
          text->length == 12);
  nts_release((NtsHeader *)text);
#if NTS_POISON
  check("a tagged key helper handed a raw set stops by name",
        stops_with(true, "a tagged key lookup reached a raw number set"));
  check("a raw set helper handed a tagged set stops by name",
        stops_with(false, "nts_set_has_f64 reached a tagged table"));
#endif
  nts_release(&t->header);
  drop_temporaries();
  check("raw sets leave no live allocations",
        nts_live_count() == live && nts_live_bytes() == before);
}

static void raw_number_copies(void) {
  size_t before = nts_live_bytes();
  uint64_t live = nts_live_count();
  NtsValue fraction = str("fraction");
  NtsValue zero = str("zero");
  NtsValue nan = str("nan");
  NtsMap *raw = nts_map_new_f64(NTS_KEY_STRING);
  nts_map_set_f64(raw, fraction, 1.5, NTS_KEY_STRING);
  nts_map_set_f64(raw, zero, -0.0, NTS_KEY_STRING);
  nts_map_set_f64(raw, nan, NAN, NTS_KEY_STRING);

  NtsMap *extended = nts_map_new(NTS_KEY_STRING);
  put(extended, fraction, str("old value"));
  NtsMap *copy = nts_map_copy(raw);
  check("extending returns the target",
        nts_map_extend(extended, raw) == extended);
  NtsMap *outputs[] = {copy, extended};
  for (size_t i = 0; i < sizeof outputs / sizeof outputs[0]; i++) {
    NtsMap *output = outputs[i];
    check("copy and extend use a tagged column",
          output->layout == NTS_MAP_TAGGED);
    NtsValue a = nts_map_get(output, fraction, NTS_KEY_STRING);
    NtsValue b = nts_map_get(output, zero, NTS_KEY_STRING);
    NtsValue c = nts_map_get(output, nan, NTS_KEY_STRING);
    check("copy and extend preserve the fraction, signed zero and NaN",
          nts_value_tag(a) == NTS_TAG_NUMBER && nts_value_number(a) == 1.5 &&
              nts_value_tag(b) == NTS_TAG_NUMBER && nts_value_number(b) == 0 &&
              signbit(nts_value_number(b)) &&
              nts_value_tag(c) == NTS_TAG_NUMBER && isnan(nts_value_number(c)));
    nts_value_release(a);
    nts_value_release(b);
    nts_value_release(c);
    char order[32];
    order_of(output, order, sizeof order);
    check("copy and extend preserve insertion order",
          strcmp(order, "fraction,zero,nan") == 0);
    nts_release(&output->header);
  }
  nts_release(&raw->header);
  drop_temporaries();
  check("raw copy and extend leave no live allocations",
        nts_live_count() == live && nts_live_bytes() == before);
}

int main(void) {
  raw_numbers();
  raw_number_set();
  value_columns();
  raw_number_copies();
  size_t base = nts_live_bytes();

  probes_after_delete_and_clear(NTS_KEY_NUMBER);
  probes_after_delete_and_clear(NTS_KEY_STRING);
  probes_after_delete_and_clear(NTS_KEY_SYMBOL);

  /* --- order survives deletion and reinsertion -------------------------
   * node: for (const k of ["a".."e"]) m.set(k, ...); delete b, d;
   *       set("b"); set("f")  =>  a,c,e,b,f   size 5                    */
  {
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    const char *keys[] = {"a", "b", "c", "d", "e"};
    for (int i = 0; i < 5; i++) {
      put(m, str(keys[i]), num(i));
    }
    check("size counts what was inserted", m->header.length == 5);
    nts_map_delete(m, str("b"), m->kind);
    nts_map_delete(m, str("d"), m->kind);
    check("size falls with deletion", m->header.length == 3);
    put(m, str("b"), num(9));
    put(m, str("f"), num(10));

    char order[64];
    order_of(m, order, sizeof order);
    check("reinsertion appends rather than restoring the old position",
          strcmp(order, "a,c,e,b,f") == 0);
    check("size after delete and reinsert", m->header.length == 5);
    check("a reinserted key reads back",
          nts_value_number(nts_map_get(m, str("b"), m->kind)) == 9.0);
    check("a deleted key is gone", !nts_map_has(m, str("d"), m->kind));
    nts_release(&m->header);
  }

  /* --- SameValueZero ----------------------------------------------------
   * node: s.set(NaN,"nan"); s.set(-0,"zero")
   *       s.get(NaN) => "nan";  s.get(0) === "zero" => true;  size 2
   *       z.set(-0,1); z.set(0,2);  Object.is(keys[0], -0) => false      */
  {
    NtsMap *m = nts_map_new(NTS_KEY_NUMBER);
    put(m, num(0.0 / 0.0), num(1));
    put(m, num(-0.0), num(2));
    check("NaN is a key and finds itself",
          nts_value_number(nts_map_get(m, num(0.0 / 0.0), m->kind)) == 1.0);
    check("-0 and +0 are one key",
          nts_value_number(nts_map_get(m, num(0.0), m->kind)) == 2.0);
    check("and count as one entry", m->header.length == 2);

    put(m, num(0.0), num(3));
    check("setting through the other zero replaces the value",
          nts_value_number(nts_map_get(m, num(-0.0), m->kind)) == 3.0);
    check("and does not add an entry", m->header.length == 2);
    /* The stored key is +0, not the -0 that created the entry. */
    bool positive = false;
    for (uint32_t at = 0; at < m->used; at++) {
      double d = nts_value_number(m->keys[at]);
      if (d == 0.0) {
        positive = !signbit(d);
      }
    }
    check("the stored zero key is +0, as node reports", positive);
    nts_release(&m->header);
  }

  /* --- strings are keys by value ----------------------------------------
   * node: t.set("ab", 1); t.get("a" + "b") => 1                          */
  {
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    put(m, str("ab"), num(1));
    NtsValue joined =
        keep(nts_concat((const NtsString *)nts_value_reference(str("a")),
                        (const NtsString *)nts_value_reference(str("b"))));
    check("a concatenation finds the key it equals",
          nts_value_number(nts_map_get(m, joined, m->kind)) == 1.0);
    check("a different string does not", !nts_map_has(m, str("ac"), m->kind));
    nts_release(&m->header);
  }

  /* --- a string keeps its hash only once its text is settled ------------
   * node: t.set("ab", 1); t.set("abc", 2); let k = "a"; k += "b";
   *       t.get(k) => 1; k += "c"; t.get(k) => 2                          */
  {
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    NtsValue settled = str("ab");
    put(m, settled, num(1));
    put(m, str("abc"), num(2));
    check("a string that cannot change keeps the hash it was stored by",
          (((const NtsString *)nts_value_reference(settled))->flags &
           NTS_HASHED) != 0);
    /* Grown by the first append, so the second has room to write in place,
     * and held only here, so it may. */
    NtsString *k =
        nts_str_append(nts_string_from_utf8("a", 1),
                       (const NtsString *)nts_value_reference(str("b")));
    check("a grown string finds the key it equals",
          nts_value_number(nts_map_get(
              m, nts_value_of_reference((NtsHeader *)k, NTS_TAG_STRING),
              m->kind)) == 1.0);
    check("and is settled by being hashed: its hash kept, its room given up",
          (k->flags & NTS_HASHED) != 0 && (k->flags & NTS_GROWN) == 0);
    NtsString *grown =
        nts_str_append(k, (const NtsString *)nts_value_reference(str("c")));
    /* `k` is held only here, so the append consumes it: this asks whether
     * settling, and not sharing, is what keeps it from being written. */
    check("so appending to it makes a new string, not a write into it",
          grown != k);
    check("which finds the key its new text equals",
          nts_value_number(nts_map_get(m, keep(grown), m->kind)) == 2.0);
    nts_release(&m->header);
  }

  /* --- undefined is an ordinary key -------------------------------------
   * node: u.set(undefined, undefined) => has(undefined) true, size 1
   *       get is undefined for both absent and present-undefined         */
  {
    NtsMap *m = nts_map_new(NTS_KEY_ERASED);
    put(m, nts_value_of_undefined(), nts_value_of_undefined());
    check("undefined is a key",
          nts_map_has(m, nts_value_of_undefined(), m->kind));
    check("and counts", m->header.length == 1);
    check("get cannot tell it from absent, and neither can node's",
          nts_value_tag(nts_map_get(m, nts_value_of_undefined(), m->kind)) ==
              NTS_TAG_UNDEFINED);
    check("an absent key is still absent", !nts_map_has(m, num(1), m->kind));
    /* A heterogeneous table: the number 3 and the string "3" are two keys. */
    put(m, num(3), num(100));
    put(m, str("3"), num(200));
    check("a number and its spelling are different keys",
          m->header.length == 3 &&
              nts_value_number(nts_map_get(m, num(3), m->kind)) == 100.0 &&
              nts_value_number(nts_map_get(m, str("3"), m->kind)) == 200.0);
    nts_release(&m->header);
  }

  /* --- Set ---------------------------------------------------------------
   * node: [3,1,3,2,1].forEach(add) => 3,1,2  size 3
   *       delete(3) => true; delete(3) again => false; size 2            */
  {
    NtsMap *s = nts_set_new(NTS_KEY_NUMBER);
    const double vs[] = {3, 1, 3, 2, 1};
    for (int i = 0; i < 5; i++) {
      add(s, num(vs[i]));
    }
    check("adding a present value does not add an entry",
          s->header.length == 3);
    check("nor does it reorder", nts_value_number(s->keys[0]) == 3.0 &&
                                     nts_value_number(s->keys[1]) == 1.0 &&
                                     nts_value_number(s->keys[2]) == 2.0);
    check("a set stores no values at all", s->values == 0);
    check("delete reports whether it removed",
          nts_map_delete(s, num(3), s->kind));
    check("and reports false the second time",
          !nts_map_delete(s, num(3), s->kind));
    check("size after delete", s->header.length == 2);
    nts_release(&s->header);
  }

  /* --- growth ------------------------------------------------------------
   * Past every doubling, with the order checked after, because a rehash
   * that rebuilt the index from the entries in slot order rather than in
   * entry order would pass every lookup and lose the order.              */
  {
    NtsMap *m = nts_map_new(NTS_KEY_NUMBER);
    for (int i = 0; i < 1000; i++) {
      put(m, num(i), num(i * 2));
    }
    check("1,000 insertions all present", m->header.length == 1000);
    bool ordered = true, found = true;
    for (int i = 0; i < 1000; i++) {
      if (nts_value_number(m->keys[i]) != (double)i)
        ordered = false;
      if (nts_value_number(nts_map_get(m, num(i), m->kind)) != (double)(i * 2))
        found = false;
    }
    check("every one reads back", found);
    check("insertion order survives every rehash", ordered);

    /* Deleting most of them and reinserting must not grow without bound:
     * the compaction on rehash is what reclaims the holes. */
    for (int i = 0; i < 900; i++) {
      nts_map_delete(m, num(i), m->kind);
    }
    check("size after deleting 900", m->header.length == 100);
    for (int i = 0; i < 900; i++) {
      put(m, num(i), num(i));
    }
    check("reinserting 900 restores the size", m->header.length == 1000);
    check("and the table did not grow unboundedly", m->capacity <= 4096u);
    nts_release(&m->header);
  }

  /* --- what it holds and gives back -------------------------------------- */
  {
    NtsString *shared = nts_string_from_utf8("shared", 6);
    uintptr_t before = shared->reserved;
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    put(m, nts_value_of_reference((NtsHeader *)shared, NTS_TAG_STRING),
        nts_value_of_reference((NtsHeader *)shared, NTS_TAG_STRING));
    check("a map retains its key and its value",
          shared->reserved == before + 2);
    nts_map_delete(m,
                   nts_value_of_reference((NtsHeader *)shared, NTS_TAG_STRING),
                   m->kind);
    check("and releases both on delete", shared->reserved == before);
    nts_release(&m->header);
    nts_release(shared);
  }
  {
    NtsString *held = nts_string_from_utf8("held", 4);
    uintptr_t before = held->reserved;
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    put(m, str("k"), nts_value_of_reference((NtsHeader *)held, NTS_TAG_STRING));
    check("a value is retained while the map lives",
          held->reserved == before + 1);
    nts_release(&m->header);
    /* Collected, not merely released. A table that can hold references is a
     * cycle candidate, so a release that leaves it above zero buffers it -- and
     * `nts_release` says what happens next: an object that reaches zero while
     * buffered is left for the collector, because freeing it would leave the
     * buffer pointing at memory that is gone. Compiled code reaches the same
     * point at its checkpoint, and a test that measures without collecting is
     * measuring the buffer rather than the program. */
    nts_collect_cycles();
    check("and released when the map dies", held->reserved == before);
    nts_release(held);
  }

  /* --- what a reader hands back ------------------------------------------
   *
   * A parameter is borrowed and a call's result is owned, so a reference
   * coming *out* of the table is the caller's and the table's both. Returning
   * the slot unchanged handed out a count nobody had taken, and compiled code
   * released it: reading one key five times released the value five times
   * while the table still held it. Under NoGC nothing is freed, so the whole
   * of it was invisible until the differential ran a `Map<string, string>`. */
  {
    NtsString *value = nts_string_from_utf8("read-back", 9);
    uintptr_t before = value->reserved;
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    put(m, str("r"),
        nts_value_of_reference((NtsHeader *)value, NTS_TAG_STRING));
    check("a stored value is the table's", value->reserved == before + 1);

    NtsValue got = nts_map_get(m, str("r"), m->kind);
    check("and `get` hands out one of the caller's",
          value->reserved == before + 2);
    nts_release(nts_value_reference(got));

    NtsValue walked = nts_map_value_at(m, 0);
    check("as does a cursor read", value->reserved == before + 2);
    nts_release(nts_value_reference(walked));

    check("an absent key hands back nothing to give up",
          nts_value_tag(nts_map_get(m, str("nope"), m->kind)) ==
              NTS_TAG_UNDEFINED);

    /* And `set` returns the table borrowed: the same pointer, and not a count
     * more than the caller walked in with. `reserved == 2` here for as long as
     * the result was owned, and the test asserting it is how the convention
     * stays honest -- change one end and this says so. */
    NtsMap *again = nts_map_set(m, str("s"), nts_value_of_number(1), m->kind);
    check("`set` hands back the table borrowed",
          again == m && m->header.reserved == 1);

    nts_release(&m->header);
    nts_collect_cycles();
    check("and the value is given up with the table",
          value->reserved == before);
    nts_release(value);
  }

  /* --- copied into an array in one call ----------------------------------
   * node: m = new Map([[1,10],[2,20],[3,30],[4,40],[5,50]]);
   *       m.delete(1); m.delete(5); m.delete(3); m.set(2, 21); m.set(1, 11)
   *       [...m.keys()] => 2,4,1   [...m.values()] => 21,40,11
   *       s = new Set([7,8,9]); s.delete(8); [...s.values()] => 7,9
   *       [...new Map().keys()] => (empty)                                  */
  {
    NtsMap *m = nts_map_new(NTS_KEY_NUMBER);
    for (int i = 1; i <= 5; i++) {
      put(m, num(i), num(i * 10));
    }
    nts_map_delete(m, num(1), m->kind);
    nts_map_delete(m, num(5), m->kind);
    nts_map_delete(m, num(3), m->kind);
    put(m, num(2), num(21));
    put(m, num(1), num(11));
    NtsArray *keys = nts_array_of_numbers((double)m->header.length);
    NtsArray *values = nts_array_of_numbers((double)m->header.length);
    nts_map_keys_into(m, keys);
    nts_map_values_into(m, values);
    const double *k = NTS_ITEMS(keys, double);
    const double *v = NTS_ITEMS(values, double);
    check("keys come out live, in entry order, holes at both ends skipped",
          keys->header.length == 3 && k[0] == 2.0 && k[1] == 4.0 &&
              k[2] == 1.0);
    check("values come out beside them, a replaced value as replaced",
          v[0] == 21.0 && v[1] == 40.0 && v[2] == 11.0);
    nts_release(&keys->header);
    nts_release(&values->header);
    nts_release(&m->header);

    NtsMap *s = nts_set_new(NTS_KEY_NUMBER);
    add(s, num(7));
    add(s, num(8));
    add(s, num(9));
    nts_map_delete(s, num(8), s->kind);
    NtsArray *members = nts_array_of_numbers((double)s->header.length);
    nts_map_values_into(s, members);
    check("a set's values are its keys",
          members->header.length == 2 && NTS_ITEMS(members, double)[0] == 7.0 &&
              NTS_ITEMS(members, double)[1] == 9.0);
    nts_release(&members->header);
    nts_release(&s->header);

    NtsMap *none = nts_map_new(NTS_KEY_NUMBER);
    NtsArray *empty = nts_array_of_numbers(0);
    nts_map_keys_into(none, empty);
    check("an empty table fills an empty array", empty->header.length == 0);
    nts_release(&empty->header);
    nts_release(&none->header);
  }
  /* A reference key copied out is the array's as well as the table's. */
  {
    NtsString *shared = nts_string_from_utf8("copied", 6);
    uintptr_t before = shared->reserved;
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    put(m, nts_value_of_reference((NtsHeader *)shared, NTS_TAG_STRING), num(1));
    NtsArray *keys = nts_array_new(&nts_desc_ref, (double)m->header.length);
    nts_map_keys_into(m, keys);
    check("a copied reference key is retained for the array",
          NTS_ITEMS(keys, NtsHeader *)[0] == (NtsHeader *)shared &&
              shared->reserved == before + 2);
    nts_release(&keys->header);
    nts_release(&m->header);
    nts_collect_cycles();
    check("and given back with the array and the table",
          shared->reserved == before);
    nts_release(shared);
  }

  /* --- an entry is a hint, never a promise ------------------------------
   * `hir::entries` reads and writes one key through one lookup. An entry the
   * table has moved past -- grown by other keys, a key deleted -- must still
   * answer exactly as `get` and `set` do.
   * node: m.set("k", 1); for (i < 40) m.set("x" + i, i); m.set("k", 2);
   *       m.set("fresh", 3)  =>  m.get("k") 2, m.get("fresh") 3, size 42   */
  {
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    put(m, str("k"), num(1));
    uint64_t hit = nts_map_entry(m, str("k"), m->kind);
    check("a current entry reads what `get` reads",
          nts_value_number(nts_map_entry_get(m, hit, str("k"), m->kind)) ==
              1.0);
    uint64_t miss = nts_map_entry(m, str("fresh"), m->kind);
    for (int i = 0; i < 40; i++) {
      char name[8];
      snprintf(name, sizeof name, "x%d", i);
      put(m, str(name), num(i));
    }
    nts_map_entry_set(m, hit, str("k"), num(2), m->kind);
    check("an entry taken before the table grew still sets its own key",
          nts_value_number(nts_map_get(m, str("k"), m->kind)) == 2.0 &&
              m->header.length == 41);
    nts_map_entry_set(m, miss, str("fresh"), num(3), m->kind);
    check("a stale entry for an absent key inserts as `set` does",
          nts_value_number(nts_map_get(m, str("fresh"), m->kind)) == 3.0 &&
              m->header.length == 42);
    check("a stale entry reads as `get` does",
          nts_value_number(nts_map_entry_get(m, hit, str("k"), m->kind)) ==
              2.0);

    uint64_t absent = nts_map_entry(m, str("new"), m->kind);
    check("a current entry for an absent key reads undefined",
          nts_value_tag(nts_map_entry_get(m, absent, str("new"), m->kind)) ==
              NTS_TAG_UNDEFINED);
    nts_map_entry_set(m, absent, str("new"), num(4), m->kind);
    check("and its set stores the key at the slot the lookup found",
          nts_value_number(nts_map_get(m, str("new"), m->kind)) == 4.0 &&
              m->header.length == 43);

    uint64_t gone = nts_map_entry(m, str("k"), m->kind);
    nts_map_delete(m, str("k"), m->kind);
    nts_map_entry_set(m, gone, str("k"), num(6), m->kind);
    check("a delete between moves the generation, and the set reinserts",
          nts_value_number(nts_map_get(m, str("k"), m->kind)) == 6.0 &&
              m->header.length == 43);

    /* node: const e = new Map(); e.set("a", 5)  =>  e.get("a") 5 */
    NtsMap *empty = nts_map_new(NTS_KEY_STRING);
    uint64_t none = nts_map_entry(empty, str("a"), empty->kind);
    check("an empty table's entry names no slot and reads undefined",
          nts_value_tag(nts_map_entry_get(empty, none, str("a"),
                                          empty->kind)) == NTS_TAG_UNDEFINED);
    nts_map_entry_set(empty, none, str("a"), num(5), empty->kind);
    check("and its set grows the table as `set` does",
          nts_value_number(nts_map_get(empty, str("a"), empty->kind)) == 5.0 &&
              empty->header.length == 1);
    nts_release(&empty->header);
    nts_release(&m->header);
  }

  /* --- a key of another sort -------------------------------------------
   * A table built for one sort of key, reached through a view whose key type
   * is wider (`Map<string, number>` as `Map<unknown, unknown>`). node:
   *   const m = new Map([["a", 1]]) as Map<unknown, unknown>;
   *   m.get(1) undefined; m.has(1) false; m.delete(1) false
   *   m.set(1, "one"); m.set("k", 2); m.set(-0, 3)
   *   => size 4, keys a,1,k,0 (Object.is(keys[3], -0) false);
   *      m.get("a") 1, m.get(1) "one", m.get(0) 3, m.get("1") undefined
   * Each call passes the kind its view would: `NTS_KEY_ERASED` through the
   * wide one, the key type's own through the typed one -- which, once the
   * table is widened, is a call whose kind is no longer the table's.       */
  {
    NtsMap *m = nts_map_new(NTS_KEY_STRING);
    put(m, str("a"), num(1));
    check("a number is absent from a string table",
          nts_value_tag(nts_map_get(m, num(1), NTS_KEY_ERASED)) ==
                  NTS_TAG_UNDEFINED &&
              !nts_map_has(m, num(1), NTS_KEY_ERASED) &&
              !nts_map_delete(m, num(1), NTS_KEY_ERASED));
    uint64_t entry = nts_map_entry(m, num(1), NTS_KEY_ERASED);
    check("its entry names no slot, and reads undefined",
          nts_value_tag(nts_map_entry_get(m, entry, num(1), NTS_KEY_ERASED)) ==
              NTS_TAG_UNDEFINED);
    check("asking leaves the table as it was",
          m->kind == NTS_KEY_STRING && m->header.length == 1);
    put_wide(m, num(1), str("one"));
    put_wide(m, str("k"), num(2));
    put_wide(m, num(-0.0), num(3));
    check("writing one widens the table",
          m->kind == NTS_KEY_ERASED && m->header.length == 4);
    NtsValue one = nts_map_get(m, num(1), NTS_KEY_ERASED);
    check(
        "and every key is found by its own sort",
        nts_value_number(nts_map_get(m, str("a"), NTS_KEY_STRING)) == 1.0 &&
            nts_value_tag(one) == NTS_TAG_STRING &&
            nts_value_number(nts_map_get(m, str("k"), NTS_KEY_STRING)) == 2.0 &&
            nts_value_number(nts_map_get(m, num(0.0), NTS_KEY_ERASED)) == 3.0 &&
            !nts_map_has(m, str("1"), NTS_KEY_STRING));
    nts_value_release(one);
    check("in the order it arrived, -0 stored as +0",
          nts_value_tag(m->keys[0]) == NTS_TAG_STRING &&
              nts_value_number(m->keys[1]) == 1.0 &&
              nts_value_tag(m->keys[2]) == NTS_TAG_STRING &&
              nts_value_tag(m->keys[3]) == NTS_TAG_NUMBER &&
              !signbit(nts_value_number(m->keys[3])));
    for (int i = 0; i < 40; i++) {
      put_wide(m, num(100 + i), num(i));
    }
    bool all =
        nts_value_number(nts_map_get(m, str("a"), NTS_KEY_STRING)) == 1.0;
    for (int i = 0; i < 40; i++) {
      all = all &&
            nts_value_number(nts_map_get(m, num(100 + i), NTS_KEY_ERASED)) == i;
    }
    check("a widened table grows and still finds every key",
          all && m->header.length == 44);
    nts_release(&m->header);

    /* node: const t = new Map<string, number>() as Map<unknown, unknown>;
     *       t.set(5, 6) through an update  =>  t.get(5) 6, size 1 */
    NtsMap *t = nts_map_new(NTS_KEY_STRING);
    put(t, str("x"), num(0));
    uint64_t misfit = nts_map_entry(t, num(5), NTS_KEY_ERASED);
    nts_map_entry_set(t, misfit, num(5), num(6), NTS_KEY_ERASED);
    check("a write through a misfit's entry widens as `set` does",
          t->kind == NTS_KEY_ERASED &&
              nts_value_number(nts_map_get(t, num(5), NTS_KEY_ERASED)) == 6.0 &&
              nts_value_number(nts_map_get(t, str("x"), NTS_KEY_STRING)) ==
                  0.0 &&
              t->header.length == 2);
    nts_release(&t->header);

    /* node: const n = new Map([[1, "n"]]) as Map<unknown, unknown>;
     *       n.has("1") false; n.set("1", "s")  =>  n.get(1) "n",
     *       n.get("1") "s", size 2 */
    NtsMap *n = nts_map_new(NTS_KEY_NUMBER);
    put(n, num(1), num(10));
    check("a string is absent from a number table",
          !nts_map_has(n, str("1"), NTS_KEY_ERASED));
    put_wide(n, str("1"), num(20));
    check(
        "and 1 and \"1\" stay two keys once it is widened",
        n->kind == NTS_KEY_ERASED && n->header.length == 2 &&
            nts_value_number(nts_map_get(n, num(1), NTS_KEY_NUMBER)) == 10.0 &&
            nts_value_number(nts_map_get(n, str("1"), NTS_KEY_ERASED)) == 20.0);
    nts_release(&n->header);

    /* node: const o = {}; const r = new Map([[o, 1]]) as Map<unknown,
     *       unknown>; r.get("o") undefined; r.set("o", 2)  =>  r.get(o) 1,
     *       r.get("o") 2 */
    NtsMap *object = nts_map_new(NTS_KEY_NUMBER);
    NtsValue o = nts_value_of_reference(&object->header, NTS_TAG_OBJECT);
    NtsMap *r = nts_map_new(NTS_KEY_REFERENCE);
    put(r, o, num(1));
    check("a closure's tag fits an object table as an object's does",
          nts_value_number(nts_map_get(
              r, nts_value_of_reference(&object->header, NTS_TAG_FUNCTION),
              r->kind)) == 1.0);
    check("a string is absent from an object table",
          nts_value_tag(nts_map_get(r, str("o"), NTS_KEY_ERASED)) ==
              NTS_TAG_UNDEFINED);
    put_wide(r, str("o"), num(2));
    check("and both are found once it is widened",
          r->kind == NTS_KEY_ERASED &&
              nts_value_number(nts_map_get(r, o, NTS_KEY_REFERENCE)) == 1.0 &&
              nts_value_number(nts_map_get(r, str("o"), NTS_KEY_ERASED)) ==
                  2.0);
    nts_release(&r->header);
    nts_release(&object->header);
    /* The key table was buffered as a possible cycle root when `r` gave it
     * back; nothing else here would collect it. */
    nts_collect_cycles();
  }

  /* --- what a table holds -------------------------------------------
   * A table's death walks only a column that was ever given a pointer
   * (`NtsMap.holds`). A table of numbers holds none; a string key marks the
   * keys; a reference stored by an overwrite, not an insertion, still marks
   * the values -- and is given back when the table dies, which the closing
   * baseline below checks. */
  {
    NtsMap *numbers = nts_map_new(NTS_KEY_NUMBER);
    for (int i = 0; i < 20; i++) {
      put(numbers, num(i), num(i * 2));
    }
    check("a table of numbers holds no pointer", numbers->holds == 0);
    put(numbers, num(3), str("three"));
    check("a reference stored over a number marks the values",
          numbers->holds == NTS_MAP_HOLDS_VALUES);
    nts_release(&numbers->header);

    NtsMap *words = nts_map_new(NTS_KEY_STRING);
    put(words, str("w"), num(1));
    check("a string key marks the keys", words->holds == NTS_MAP_HOLDS_KEYS);
    nts_release(&words->header);

    NtsMap *set = nts_set_new(NTS_KEY_NUMBER);
    add(set, num(1));
    check("a set of numbers holds none either", set->holds == 0);
    nts_release(&set->header);
  }

  /* Every allocation above is gone, including the three side arrays each
   * table owns -- which is the leak `storage.c` covers for arrays, asked of
   * the type that has three of them. */
  drop_temporaries();
  check("the whole suite returns to its baseline", nts_live_bytes() == base);

  printf("%s\n", failures ? "FAILURES" : "all map checks passed");
  return failures ? 1 : 0;
}
