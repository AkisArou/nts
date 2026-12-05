/* Runtime storage and representation contracts.
 *
 * The original controls cover defects an external audit found at
 * `ce2b57a` and this file reproduced against the real runtime before the
 * repair. They are grouped because they share a shape rather than a subject:
 * each is a promise the header or a comment makes, kept by a line somewhere
 * else, with nothing asking whether the two still agree.
 *
 * Four of the six are *undefined behaviour* rather than wrong answers, which is
 * why the suite is built with UndefinedBehaviorSanitizer and why a machine that
 * happens to print the right characters is not evidence. A sweep of every power
 * of two through the formatter against node found no wrong digits at all while
 * `nts_number_to_string` was converting NaN to `int32_t` on the way in.
 *
 * Refusals run separately. The `abort` mode asks for the one bigint value
 * that must be refused, and a refusal is a
 * message and a call to `abort`, not a return. The NUL modes exercise both
 * C string encodings and both inline and slice storage.
 */
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "nts_runtime.h"

static int failures;
static int checks;

static void ok(const char *what, int holds) {
  checks++;
  if (holds) {
    printf("ok %s\n", what);
    return;
  }
  printf("FAIL %s\n", what);
  failures++;
}

static NtsValue string_value(NtsString *s) {
  NtsValue v;
  v.tag = NTS_TAG_STRING;
  v.as.reference = (NtsHeader *)s;
  return v;
}

/* A retain must not change what a string *is*.
 *
 * `NtsString` is a typedef of `NtsHeader`, so a string's representation flags
 * and the collector's colour live in the same word. They used to live in the
 * same two *bits*: `nts_retain` blackens by clearing `NTS_COLOR_MASK`, which
 * cleared `NTS_TWO_BYTE`, and a retained wide string read back as the low byte
 * of each of its units. `"Ω"` became `"©"`. */
static void representation_survives_a_retain(void) {
  const uint16_t units[] = {0x03a9};
  NtsString *s = nts_str_alloc(units, 1);
  ok("a wide string is wide", (s->flags & NTS_TWO_BYTE) != 0);
  nts_retain((NtsHeader *)s);
  ok("and is still wide after a retain", (s->flags & NTS_TWO_BYTE) != 0);
  ok("and still reads its own code unit",
     NTS_ELEMENTS(s, uint16_t)[0] == 0x03a9);
  nts_release((NtsHeader *)s);
  nts_release((NtsHeader *)s);
}

static void nested_slices_own_the_backing_storage(void) {
  const size_t count = nts_live_count();
  NtsString *owner =
      nts_string_from_utf8("a sorted set of slices kept as views", 36);
  const unsigned char *units = NTS_ELEMENTS(owner, const unsigned char);
  NtsString *first = nts_str_slice(owner, 2, 30);
  NtsString *next = nts_str_slice(first, 7, 21);
  ok("an interior slice points into its source",
     NTS_ELEMENTS(first, const unsigned char) == units + 2);
  ok("nested slices point into the same allocation",
     NTS_ELEMENTS(next, const unsigned char) == units + 9);
  ok("each slice independently retains the ultimate owner",
     owner->reserved == 3 && first->reserved == 1);
  nts_release(first);
  nts_release(owner);
  ok("only the nested slice and the ultimate owner are live",
     nts_live_count() == count + 2);
  ok("the final slice reads after both source references go",
     next->length == 14 && nts_unit(next, 0) == 's' &&
         nts_unit(next, 12) == 's');
  nts_release(next);
  ok("the final slice gives back the ultimate owner",
     nts_live_count() == count);
}

static void slice_owners_and_destinations_are_safe(void) {
  NtsString *prefix = nts_string_from_utf8("abcdefghijkl", 12);
  NtsString *suffix = nts_string_from_utf8("de", 2);
  NtsString *owner = nts_str_append(prefix, suffix);
  NtsString *slice = nts_str_slice(owner, 1, 13);
  const uintptr_t backing = (uintptr_t)NTS_ELEMENTS(owner, const unsigned char);
  NtsString *grown = nts_str_append(owner, suffix);
  ok("an append cannot reuse an allocation with a live slice",
     (uintptr_t)NTS_ELEMENTS(grown, const unsigned char) != backing);
  ok("the slice is unchanged after append",
     slice->length == 12 && nts_unit(slice, 11) == 'd');
  nts_release(grown);
  nts_release(slice);
  nts_release(suffix);

  _Alignas(NtsHeader) unsigned char storage[80];
  NtsString *half = nts_string_from_utf8("frame-held text!", 16);
  NtsString *frame = nts_concat_into((NtsHeader *)storage, half, half);
  NtsString *escaped = nts_str_slice(frame, 1, 15);
  ok("an escaping slice copies frame storage",
     NTS_ELEMENTS(escaped, const unsigned char) !=
         NTS_ELEMENTS(frame, const unsigned char) + 1);
  NtsStringView frame_view = nts_string_view((const NtsBorrowedString *)frame);
  ok("foreign code cannot cache a frame string",
     (frame_view.flags & NTS_STRING_VIEW_IMMORTAL) == 0);
  memset(storage, 0, sizeof storage);
  ok("a copied slice survives reuse of frame storage",
     nts_unit(escaped, 0) == 'r' && nts_unit(escaped, 1) == 'a');
  nts_release(escaped);
  nts_release(half);

  NtsRegion *region = nts_region_open();
  owner = nts_string_from_utf8("regional storage text", 21);
  slice = nts_str_slice(owner, 1, 16);
  ok("a region can share storage allocated in the same region",
     NTS_ELEMENTS(slice, const unsigned char) ==
         NTS_ELEMENTS(owner, const unsigned char) + 1);
  nts_region_suspend(region);
  escaped = nts_str_slice(slice, 1, 14);
  ok("a slice crossing a region boundary copies its units",
     NTS_ELEMENTS(escaped, const unsigned char) !=
         NTS_ELEMENTS(slice, const unsigned char) + 1);
  nts_region_reset(region);
  ok("the boundary copy survives region reset",
     nts_unit(escaped, 0) == 'g' && nts_unit(escaped, 2) == 'o');
  nts_release(escaped);

  region = nts_region_open();
  owner = nts_str_raw(65536, 0);
  memset(NTS_ELEMENTS(owner, unsigned char), 'a', owner->length);
  slice = nts_str_slice(owner, 1, 17);
  ok("sharing a large region allocation costs no extended lifetime",
     NTS_ELEMENTS(slice, const unsigned char) ==
         NTS_ELEMENTS(owner, const unsigned char) + 1);
  nts_region_suspend(region);
  nts_region_reset(region);
}

static void slice_retention_rule(void) {
  const struct {
    uint32_t length;
    uint32_t kept;
    bool copies;
  } cases[] = {{65528, 16, false},
               {65536, 16, true},
               {65536, 8193, true},
               {65536, 8194, false}};
  const size_t baseline = nts_live_bytes();
  for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
    NtsString *owner = nts_str_raw(cases[i].length, 0);
    memset(NTS_ELEMENTS(owner, unsigned char), 'a', owner->length);
    NtsString *slice = nts_str_slice(owner, 1, cases[i].kept + 1);
    const bool copied = NTS_ELEMENTS(slice, const unsigned char) !=
                        NTS_ELEMENTS(owner, const unsigned char) + 1;
    nts_release(owner);
    const size_t retained = nts_live_bytes() - baseline;
    ok("slice sharing follows the ultimate backing size and kept fraction",
       copied == cases[i].copies);
    ok("copied ranges give back the original backing allocation",
       copied ? retained < 16384u : retained >= 65536u);
    nts_release(slice);
    ok("no backing bytes stay live", nts_live_bytes() == baseline);
  }

  NtsString *owner = nts_str_raw(40000, 0);
  memset(NTS_ELEMENTS(owner, unsigned char), 'a', owner->length);
  NtsString *tail = nts_string_from_utf8("b", 1);
  owner = nts_str_append(owner, tail);
  nts_release(tail);
  NtsMap *set = nts_set_new(NTS_KEY_STRING);
  nts_set_add(set, string_value(owner), set->kind);
  nts_release(&set->header);
  ok("hashing settles a grown string",
     (owner->flags & NTS_HASHED) != 0 && (owner->flags & NTS_GROWN) == 0);
  NtsString *slice = nts_str_slice(owner, 1, 17);
  ok("the threshold still sees a settled owner's spare backing storage",
     NTS_ELEMENTS(slice, const unsigned char) !=
         NTS_ELEMENTS(owner, const unsigned char) + 1);
  nts_release(owner);
  nts_release(slice);
  ok("the settled owner and its copy are reclaimed",
     nts_live_bytes() == baseline);
}

static void c_conversions_bound_the_slice(void) {
  NtsString *inline_text = nts_string_from_utf8("the slice for C", 15);
  NtsString *owner = nts_string_from_utf8("<the slice for C>", 17);
  NtsString *slice = nts_str_slice(owner, 1, 16);
  const char *inline_c = nts_string_to_cstring(inline_text);
  const char *slice_c = nts_string_to_cstring(slice);
  char *owned = nts_string_to_owned_cstring(slice);
  ok("terminated ASCII can be lent to C",
     inline_c == NTS_ELEMENTS(inline_text, const char));
  ok("an interior byte slice is copied and terminated for C",
     slice_c != NTS_ELEMENTS(slice, const char) &&
         strcmp(slice_c, inline_c) == 0);
  ok("an owned C copy terminates at the slice length",
     strcmp(owned, "the slice for C") == 0);
  nts_cstring_release(inline_text, inline_c);
  nts_cstring_release(slice, slice_c);
  free(owned);
  nts_release(slice);
  nts_release(owner);
  nts_release(inline_text);

  const uint16_t wide_units[] = {0x3A9, 'a',    'b',    'c', 'd',
                                 'e',   0xD800, 0xDC00, 'x'};
  owner = nts_str_alloc(wide_units, 9);
  inline_text = nts_str_alloc(wide_units, 7);
  slice = nts_str_slice(owner, 0, 7);
  const uint16_t *inline_w = nts_string_to_utf16(inline_text);
  const uint16_t *slice_w = nts_string_to_utf16(slice);
  ok("terminated UTF-16 can be lent to C",
     inline_w == NTS_ELEMENTS(inline_text, const uint16_t));
  ok("an interior wide slice is copied, preserving a lone surrogate",
     slice_w != NTS_ELEMENTS(slice, const uint16_t) &&
         memcmp(inline_w, slice_w, 8 * sizeof(uint16_t)) == 0);
  slice_c = nts_string_to_cstring(slice);
  ok("UTF-8 replaces the dangling surrogate, even beside its former partner",
     strcmp(slice_c, "\xCE\xA9"
                     "abcde\xEF\xBF\xBD") == 0);
  nts_cstring_release(slice, slice_c);
  nts_utf16_release(slice, slice_w);
  nts_utf16_release(inline_text, inline_w);
  nts_release(slice);
  nts_release(inline_text);
  nts_release(owner);
}

static void foreign_views_keep_only_stable_data(void) {
  static const unsigned char stable[] = {'s', 'p', 'a', 'n'};
  const NtsStringView static_view = {stable, 4, NTS_STRING_VIEW_IMMORTAL};
  NtsString *adopted = nts_string_from_view(&static_view);
  ok("a process-lifetime view supplies the string's units",
     NTS_ELEMENTS(adopted, const unsigned char) == stable);
  const char *converted = nts_string_to_cstring(adopted);
  ok("a static foreign span still needs termination",
     converted != (const char *)stable && strcmp(converted, "span") == 0);
  nts_cstring_release(adopted, converted);
  nts_release(adopted);

  unsigned char temporary[] = {'s', 'p', 'a', 'n'};
  const NtsStringView borrowed_view = {temporary, 4, 0};
  NtsString *copied = nts_string_from_view(&borrowed_view);
  temporary[0] = 'x';
  ok("a call-lifetime view is copied before foreign storage changes",
     NTS_ELEMENTS(copied, const unsigned char) != temporary &&
         nts_unit(copied, 0) == 's');
  nts_release(copied);
}

static void json_facts_survive_only_whole_utf16_pairs(void) {
  NtsString *whole = nts_string_from_utf8("abcdefgh\xF0\x90\x80\x80"
                                          "ijklmnop",
                                          20);
  NtsString *pair = nts_str_slice(whole, 2, 10);
  NtsString *left = nts_str_slice(whole, 0, 9);
  NtsString *right = nts_str_slice(whole, 9, 17);
  ok("cuts of a wide string are views",
     (pair->flags & left->flags & right->flags & NTS_STRING_SLICE) != 0);
  ok("a complete supplementary code point is JSON-clean",
     nts_json_first_escape(pair, 0) == -1);
  ok("starting an escape scan at the lead consumes the complete pair",
     nts_json_first_escape(whole, 8) == -1);
  ok("starting an escape scan at the trail exposes it as unpaired",
     nts_json_first_escape(whole, 9) == 9);
  ok("the left cut leaves a lead surrogate requiring an escape",
     nts_json_first_escape(left, 0) == 8);
  ok("the right cut leaves a trail surrogate requiring an escape",
     nts_json_first_escape(right, 0) == 0);
  NtsString *quote = nts_string_from_char_code('"');
  NtsString *grown = nts_str_append(whole, quote);
  ok("appending a quote clears the JSON-clean fact",
     nts_json_first_escape(grown, 0) == 18);
  nts_release(grown);
  nts_release(quote);
  nts_release(right);
  nts_release(left);
  nts_release(pair);
}

/* A walk sees entries appended after it started, and `clear` is an append
 * point like any other.
 *
 * `nts_map_clear` used to reset `used` to zero, which puts the next insertion
 * at a slot a cursor already past it can never reach. Walking `[1, 2]`,
 * clearing after the first element and adding `3` must yield `[1, 3]`. */
static void a_cursor_survives_a_clear(void) {
  NtsMap *set = nts_set_new(NTS_KEY_NUMBER);
  nts_set_add(set, nts_value_of_number(1), set->kind);
  nts_set_add(set, nts_value_of_number(2), set->kind);

  int32_t first = nts_map_next(set, 0);
  NtsValue seen = nts_map_key_at(set, first);
  ok("the walk starts at the first entry", nts_value_number(seen) == 1);
  nts_value_release(seen);

  nts_map_clear(set);
  nts_set_add(set, nts_value_of_number(3), set->kind);

  int32_t second = nts_map_next(set, first + 1);
  ok("an entry appended after a clear is reachable", second >= 0);
  seen = nts_map_key_at(set, second);
  ok("and it is the one that was appended", nts_value_number(seen) == 3);
  nts_value_release(seen);
  ok("and the walk then ends", nts_map_next(set, second + 1) == -1);
  /* The int32 contract made total: a negative start is no entry, not a
   * clamp to the first -- every runtime answers it the same way. */
  ok("a negative start answers -1", nts_map_next(set, -5) == -1);
  nts_release((NtsHeader *)set);
}

/* Keeping `used` means the slots stay in the collector's way, so `clear` has
 * to empty them rather than only release them. A slot still naming a released
 * object is a reference a trace would follow into freed memory. */
static void a_clear_empties_the_slots_it_keeps(void) {
  const uint16_t units[] = {'x'};
  NtsString *s = nts_str_alloc(units, 1);
  NtsMap *map = nts_map_new(NTS_KEY_NUMBER);
  nts_map_set(map, nts_value_of_number(1), string_value(s), map->kind);
  ok("the map holds the value", s->reserved == 2);

  nts_map_clear(map);
  ok("a clear gives it back", s->reserved == 1);

  int stale = 0;
  for (uint32_t at = 0; at < map->used; at++) {
    if (NTS_TAG_IS_MANAGED(nts_value_tag(map->keys[at])) ||
        (map->values && NTS_TAG_IS_MANAGED(nts_value_tag(map->values[at])))) {
      stale = 1;
    }
  }
  ok("and leaves no slot naming a released object", !stale);

  nts_collect_cycles();
  nts_map_clear(map);
  ok("and clearing an empty map gives nothing back twice", s->reserved == 1);
  nts_release((NtsHeader *)map);
  nts_release((NtsHeader *)s);
}

/* A read that retains is not a read.
 *
 * `nts_map_get`, `nts_map_key_at` and `nts_map_value_at` return an owned
 * reference, and all three were declared `pure`. `pure` licenses the optimizer
 * to keep one result and drop the other call -- so two owned reads became one
 * retain, and releasing both credits ended one below where it started. Clang at
 * -O2 does exactly that across translation units. */
static void two_owned_reads_take_two_credits(void) {
  const uint16_t units[] = {'x'};
  NtsString *s = nts_str_alloc(units, 1);
  NtsMap *map = nts_map_new(NTS_KEY_NUMBER);
  NtsValue key = nts_value_of_number(7);
  nts_map_set(map, key, string_value(s), map->kind);
  ok("the map holds the value", s->reserved == 2);

  NtsValue a = nts_map_get(map, key, map->kind);
  NtsValue b = nts_map_get(map, key, map->kind);
  ok("both reads find it", nts_value_reference(a) == (NtsHeader *)s &&
                               nts_value_reference(b) == (NtsHeader *)s);
  ok("and both took a credit", s->reserved == 4);
  nts_value_release(a);
  nts_value_release(b);
  ok("which giving both back returns exactly", s->reserved == 2);

  nts_release((NtsHeader *)map);
  nts_release((NtsHeader *)s);
}

/* `BigInt.asIntN(0.5, v)` is a width of zero after `ToIndex` truncates, and
 * the signed path shifts by `width - 1`. Zero bits of anything is zero. */
static void a_fractional_width_below_one_is_zero(void) {
  volatile double bits = 0.5;
  ok("half a bit is no bits", nts_bigint_as_intn(bits, 1) == 0);
}

/* The bigint interval is closed on the left and open on the right, because
 * two's complement is asymmetric: `-2^127` is the least signed 128-bit integer
 * and `+2^127` is one past the greatest. The endpoint used to be accepted and
 * then converted, which is undefined. */
static void the_bigint_boundary_is_asymmetric(void) {
  volatile double low = -0x1p127;
  volatile double high = nextafter(0x1p127, 0.0);
  ok("the negative endpoint converts", nts_bigint_from_number(low) < 0);
  ok("the last double below 2^127 converts", nts_bigint_from_number(high) > 0);
  int all = 1;
  for (unsigned width = 1; width < 128; width++) {
    if (nts_bigint_as_intn(width, -1) != -1) {
      all = 0;
    }
  }
  ok("and every width reads -1 back as -1", all);
}

/* The formatter's integer fast path tested its candidate *after* converting to
 * `int32_t`. Its own comment says NaN and the infinities are expected to arrive
 * and fall through -- and converting either is undefined before the test that
 * would reject it runs. */
static void the_formatter_never_converts_what_it_cannot(void) {
  volatile double cases[] = {NAN,   INFINITY, -INFINITY,
                             1e100, -1e100,   2147483648.0};
  int all = 1;
  for (unsigned at = 0; at < sizeof(cases) / sizeof(cases[0]); at++) {
    NtsString *s = nts_number_to_string(cases[at]);
    if (!s || s->length == 0) {
      all = 0;
    }
    if (s) {
      nts_release((NtsHeader *)s);
    }
  }
  ok("every number outside int32 still formats", all);
}

/* Whether `s` holds exactly the code units of `text`. */
static bool same_text(const NtsString *s, const char *text) {
  const size_t length = strlen(text);
  if (s->length != length) {
    return false;
  }
  for (size_t at = 0; at < length; at++) {
    if (nts_unit(s, (uint32_t)at) != (unsigned char)text[at]) {
      return false;
    }
  }
  return true;
}

/* `text` built by an append, so the next append can extend it in place, with
 * every unit past its length up to the reserved one after its capacity
 * (`NTS_STRING_FLOOR`) set to 'x': nothing there reads as a terminator. */
static NtsString *growing(const char *text) {
  NtsString *head = nts_string_from_utf8(text, 1);
  NtsString *rest = nts_string_from_utf8(text + 1, strlen(text) - 1);
  NtsString *s = nts_str_append(head, rest);
  nts_release(rest);
  memset(NTS_ELEMENTS(s, unsigned char) + s->length, 'x',
         NTS_STRING_FLOOR + 1u - s->length);
  return s;
}

/* Appends while a consumer reads: the consumer proves a prefix, the appends
 * extend past it without touching a fact, and the next consumer scans only
 * what they added. */
static void a_proved_prefix_survives_appends(void) {
  NtsString *s = growing("abcdef");
  const uintptr_t backing = (uintptr_t)NTS_STRING_DATA(s);
  ok("a grown copy proves only that its one-byte units are well-formed",
     (s->flags & (NTS_GROWN | NTS_STRING_PREFIX)) == NTS_GROWN &&
         nts_str_facts(s) == NTS_STRING_WELL_FORMED);
  NtsString *quoted = nts_json_quote(s);
  ok("quoting proves the rest and keeps it growing",
     same_text(quoted, "\"abcdef\"") && NTS_STRING_PROVED(s) == 6u &&
         (s->flags & NTS_GROWN) != 0 &&
         (nts_str_facts(s) & NTS_STRING_JSON_CLEAN) != 0);
  nts_release(quoted);
  NtsString *quote = nts_string_from_char_code('"');
  s = nts_str_append(s, quote);
  nts_release(quote);
  ok("the append writes in place and leaves the prefix as it was",
     (uintptr_t)NTS_STRING_DATA(s) == backing && NTS_STRING_PROVED(s) == 6u &&
         (nts_str_facts(s) & NTS_STRING_JSON_CLEAN) == 0);
  quoted = nts_json_quote(s);
  ok("the next quote escapes what the append added",
     same_text(quoted, "\"abcdef\\\"\""));
  nts_release(quoted);
  ok("and proves that the whole string is not clean, exactly",
     NTS_STRING_PROVED(s) == 7u &&
         (s->flags & (NTS_STRING_PREFIX | NTS_STRING_ASCII |
                      NTS_STRING_JSON_CLEAN | NTS_STRING_NUL_FREE)) ==
             (NTS_STRING_PREFIX | NTS_STRING_ASCII | NTS_STRING_NUL_FREE));
  NtsString *more = nts_string_from_utf8("gh", 2);
  s = nts_str_append(s, more);
  const char *lent = nts_string_to_cstring(s);
  ok("a string holding a quote is lent from its proved facts",
     lent == NTS_ELEMENTS(s, const char) && strcmp(lent, "abcdef\"gh") == 0 &&
         NTS_STRING_PROVED(s) == 9u && (s->flags & NTS_STRING_JSON_CLEAN) == 0);
  nts_cstring_release(s, lent);

  /* A grown copy of a string whose facts are not all proved claims none. */
  NtsString *dirty = nts_string_from_utf8("\"", 1);
  NtsString *grown = nts_str_append(dirty, more);
  quoted = nts_json_quote(grown);
  ok("a grown copy proves nothing its source did not",
     same_text(quoted, "\"\\\"gh\""));
  nts_release(quoted);
  nts_release(grown);

  /* Hashing takes the word: the facts stay only where they covered it all. */
  s = nts_str_append(s, more);
  NtsMap *set = nts_set_new(NTS_KEY_STRING);
  nts_set_add(set, string_value(s), set->kind);
  ok("hashing settles the string and drops an unfinished prefix",
     (s->flags & (NTS_HASHED | NTS_GROWN | NTS_STRING_PREFIX)) == NTS_HASHED &&
         (s->flags & NTS_STRING_ASCII) == 0 &&
         nts_map_has(set, string_value(s), set->kind));
  nts_release(&set->header);
  nts_release(more);
  nts_release(s);
}

/* A wide prefix stops before a lead surrogate an append may yet pair. */
static void a_split_pair_is_proved_when_whole(void) {
  const uint16_t start[] = {0x3A9, 'a'};
  const uint16_t lead[] = {0xD800};
  const uint16_t trail[] = {0xDC00};
  NtsString *head = nts_str_alloc(start, 1);
  NtsString *rest = nts_str_alloc(start + 1, 1);
  NtsString *s = nts_str_append(head, rest);
  NtsString *half = nts_str_alloc(lead, 1);
  s = nts_str_append(s, half);
  const bool before = nts_str_is_well_formed(s);
  NtsString *quoted = nts_json_quote(s);
  ok("a lone lead at the end is not well-formed and is escaped",
     !before && quoted->length == 10u && nts_unit(quoted, 3) == '\\' &&
         NTS_STRING_PROVED(s) == 2u);
  nts_release(quoted);
  NtsString *other = nts_str_alloc(trail, 1);
  s = nts_str_append(s, other);
  quoted = nts_json_quote(s);
  ok("its trail, appended after, makes the pair and the string well-formed",
     nts_str_is_well_formed(s) && quoted->length == 6u &&
         NTS_STRING_PROVED(s) == 4u);
  nts_release(quoted);
  nts_release(other);
  nts_release(half);
  nts_release(rest);
  nts_release(s);
}

/* A C borrow terminates a growing string in place each time, without a
 * fact the next append would falsify. */
static void a_c_borrow_terminates_a_growing_string(void) {
  NtsString *s = growing("abcdef");
  const uintptr_t backing = (uintptr_t)NTS_STRING_DATA(s);
  const char *lent = nts_string_to_cstring(s);
  ok("a growing ASCII string is lent to C in place",
     lent == NTS_ELEMENTS(s, const char) && strcmp(lent, "abcdef") == 0);
  ok("its termination is not kept, and it keeps growing",
     (s->flags & (NTS_STRING_TERMINATED | NTS_GROWN)) == NTS_GROWN);
  nts_cstring_release(s, lent);
  NtsString *more = nts_string_from_utf8("gh", 2);
  s = nts_str_append(s, more);
  lent = nts_string_to_cstring(s);
  ok("the next borrow, after an append in place, ends at the new length",
     (uintptr_t)NTS_STRING_DATA(s) == backing && strcmp(lent, "abcdefgh") == 0);
  nts_cstring_release(s, lent);

  /* A borrow that outlives an append of its string's other reference. */
  NtsString *kept = growing("abcdef");
  lent = nts_string_to_cstring(kept);
  nts_retain(kept);
  NtsString *grown = nts_str_append(kept, more);
  ok("the first borrow still ends at its own length",
     strcmp(lent, "abcdef") == 0 && same_text(grown, "abcdefgh"));
  nts_cstring_release(kept, lent);
  nts_release(kept);
  nts_release(grown);
  nts_release(more);
  nts_release(s);

  const uint16_t wide[] = {0x3A9, 'a', 'b'};
  NtsString *head = nts_str_alloc(wide, 1);
  NtsString *rest = nts_str_alloc(wide + 1, 2);
  NtsString *w = nts_str_append(head, rest);
  NTS_ELEMENTS(w, uint16_t)[w->length] = 'x';
  const uint16_t *units = nts_string_to_utf16(w);
  ok("a growing wide string is lent to C in place, terminated",
     units == NTS_ELEMENTS(w, const uint16_t) && units[3] == 0 &&
         (w->flags & (NTS_STRING_TERMINATED | NTS_GROWN)) == NTS_GROWN);
  nts_utf16_release(w, units);
  nts_release(rest);
  nts_release(w);
}

/* Read-only strings, emitted with their exact facts as the compiler emits a
 * literal's: a consumer reads them and never writes, which in read-only
 * storage would fault. */
#define READ_ONLY_TEXT(name, text, facts)                                      \
  static const struct {                                                        \
    NtsHeader header;                                                          \
    const void *data;                                                          \
    uint32_t hash;                                                             \
    unsigned char units[sizeof(text)];                                         \
  } name = {{&nts_desc_string1, NTS_IMMORTAL,                                  \
             NTS_STRING_STATIC | NTS_STRING_TERMINATED | (facts),              \
             sizeof(text) - 1u},                                               \
            name.units,                                                        \
            0u,                                                                \
            text}
READ_ONLY_TEXT(read_only_plain, "plain", NTS_STRING_CONTENT_FACTS);
READ_ONLY_TEXT(read_only_quote, "a\"b c",
               NTS_STRING_ASCII | NTS_STRING_NUL_FREE | NTS_STRING_WELL_FORMED);

static void static_strings_are_never_written(void) {
  const NtsString *strings[] = {&read_only_plain.header,
                                &read_only_quote.header,
                                nts_str_slice(&read_only_plain.header, 0, 1),
                                nts_str_slice(&read_only_plain.header, 0, 0)};
  const char *quoted_text[] = {"\"plain\"", "\"a\\\"b c\"", "\"p\"", "\"\""};
  const char *plain_text[] = {"plain", "a\"b c", "p", ""};
  for (size_t i = 0; i < sizeof strings / sizeof strings[0]; i++) {
    const uint32_t flags = strings[i]->flags;
    NtsString *quoted = nts_json_quote(strings[i]);
    const char *lent = nts_string_to_cstring(strings[i]);
    ok("a static string is quoted and lent without a write",
       same_text(quoted, quoted_text[i]) && strcmp(lent, plain_text[i]) == 0 &&
           lent == NTS_ELEMENTS(strings[i], const char) &&
           strings[i]->flags == flags);
    nts_cstring_release(strings[i], lent);
    nts_release(quoted);
  }
}

/* The cutoff below which a range is copied: the copy takes the slice
 * object's own allocation class (`NTS_STRING_SLICE_CLASS`). */
/* A one-byte comparison reads a word of each side at a time. Over storage
 * exactly as long as each text (ASan bounds both heap buffers), a difference
 * at every position, of either sign, and a high byte, answers what comparing
 * unit by unit does, and so does a prefix against its extension. */
static int unit_order(const unsigned char *a, uint32_t a_length,
                      const unsigned char *b, uint32_t b_length) {
  const uint32_t shared = a_length < b_length ? a_length : b_length;
  for (uint32_t i = 0; i < shared; i++) {
    if (a[i] != b[i]) {
      return a[i] < b[i] ? -1 : 1;
    }
  }
  return a_length == b_length ? 0 : a_length < b_length ? -1 : 1;
}

static void one_byte_comparison_reads_words(void) {
  enum { LONGEST = 20 };
  bool agrees = true;
  for (uint32_t length = 0; length <= LONGEST; length++) {
    for (uint32_t other = length; other <= length + 1u; other++) {
      for (uint32_t at = 0; at <= length; at++) {
        for (unsigned delta = 0; delta < 3; delta++) {
          unsigned char *a = malloc(length);
          unsigned char *b = malloc(other);
          for (uint32_t i = 0; i < other; i++) {
            const unsigned char unit = (unsigned char)('a' + i % 26u);
            if (i < length) {
              a[i] = unit;
            }
            b[i] = unit;
          }
          if (at < length && at < other) {
            /* After `at`, the sides keep agreeing, so only the first
             * difference may decide. */
            b[at] = delta == 0   ? (unsigned char)(a[at] + 1u)
                    : delta == 1 ? (unsigned char)(a[at] - 1u)
                                 : 0xE9u;
          }
          const NtsStringView left = {a, length, NTS_STRING_VIEW_IMMORTAL};
          const NtsStringView right = {b, other, NTS_STRING_VIEW_IMMORTAL};
          NtsString *x = nts_string_from_view(&left);
          NtsString *y = nts_string_from_view(&right);
          agrees &= nts_string_cmp(x, y) == unit_order(a, length, b, other) &&
                    nts_string_cmp(y, x) == unit_order(b, other, a, length);
          nts_release(x);
          nts_release(y);
          free(a);
          free(b);
        }
      }
    }
  }
  ok("a one-byte comparison by words answers as unit by unit does", agrees);
}

static void small_ranges_copy_into_the_slice_class(void) {
  NtsString *owner = nts_string_from_utf8("0123456789abcdefghij", 20);
  NtsString *eleven = nts_str_slice(owner, 1, 12);
  NtsString *twelve = nts_str_slice(owner, 1, 13);
  ok("an 11-byte range is an inline copy",
     nts_str_is_inline(eleven) && (eleven->flags & NTS_STRING_SLICE) == 0 &&
         same_text(eleven, "123456789ab"));
  ok("a 12-byte range is a view into its owner",
     (twelve->flags & NTS_STRING_SLICE) != 0 &&
         NTS_ELEMENTS(twelve, const unsigned char) ==
             NTS_ELEMENTS(owner, const unsigned char) + 1);
  nts_release(eleven);
  nts_release(twelve);
  nts_release(owner);

  uint16_t units[20];
  for (uint16_t i = 0; i < 20; i++) {
    units[i] = (uint16_t)(0x3A0u + i);
  }
  owner = nts_str_alloc(units, 20);
  NtsString *five = nts_str_slice(owner, 1, 6);
  NtsString *six = nts_str_slice(owner, 1, 7);
  ok("a 5-unit wide range is an inline copy",
     nts_str_is_inline(five) && (five->flags & NTS_STRING_SLICE) == 0 &&
         nts_unit(five, 4) == 0x3A5u);
  ok("a 6-unit wide range is a view into its owner",
     (six->flags & NTS_STRING_SLICE) != 0 &&
         NTS_ELEMENTS(six, const uint16_t) ==
             NTS_ELEMENTS(owner, const uint16_t) + 1);
  nts_release(five);
  nts_release(six);
  nts_release(owner);

  /* The short copy loads in overlapping words: over storage exactly as long
   * as its text (ASan bounds the heap buffer), every range of every short
   * length copies its own units and reads none past them. */
  enum { SPAN = 16 };
  unsigned char *exact = malloc(SPAN);
  for (unsigned i = 0; i < SPAN; i++) {
    exact[i] = (unsigned char)('A' + i);
  }
  const NtsStringView view = {exact, SPAN, NTS_STRING_VIEW_IMMORTAL};
  owner = nts_string_from_view(&view);
  bool copied = true;
  for (uint32_t length = 2; length <= 11; length++) {
    for (uint32_t from = 0; from + length <= SPAN; from++) {
      NtsString *range = nts_str_slice(owner, from, from + length);
      copied &= nts_str_is_inline(range) && range->length == length &&
                memcmp(NTS_ELEMENTS(range, const unsigned char), exact + from,
                       length) == 0 &&
                NTS_ELEMENTS(range, const unsigned char)[length] == 0;
      nts_release(range);
    }
  }
  ok("every short range copies exactly its own units, terminated", copied);
  nts_release(owner);
  free(exact);
}

/* Lend `s`, full to its inline capacity, to C after forgetting that it was
 * terminated: the borrow writes the unit every inline allocator reserves
 * after the text, which the sanitizer bounds. */
static bool terminates_in_place(NtsString *s, const char *what) {
  s->flags &= ~NTS_STRING_TERMINATED;
  bool lent;
  if ((s->flags & NTS_TWO_BYTE) != 0) {
    const uint16_t *units = nts_string_to_utf16(s);
    lent = units == NTS_ELEMENTS(s, const uint16_t) && units[s->length] == 0;
    nts_utf16_release(s, units);
  } else {
    const char *bytes = nts_string_to_cstring(s);
    lent = bytes == NTS_ELEMENTS(s, const char) && bytes[s->length] == 0;
    nts_cstring_release(s, bytes);
  }
  ok(what, lent && ((s->flags & NTS_STRING_TERMINATED) != 0) ==
                       ((s->flags & NTS_GROWN) == 0));
  return lent;
}

static NtsString *filled_raw(uint32_t length, int wide) {
  NtsString *s = nts_str_raw(length, wide);
  for (uint32_t at = 0; at < length; at++) {
    if (wide) {
      NTS_ELEMENTS(s, uint16_t)[at] = (uint16_t)(0x3A0u + (at & 7u));
    } else {
      NTS_ELEMENTS(s, unsigned char)[at] = (unsigned char)('a' + (at & 7u));
    }
  }
  return s;
}

static void every_inline_allocator_reserves_a_terminator(void) {
  for (int wide = 0; wide < 2; wide++) {
    NtsString *raw = filled_raw(NTS_STRING_FLOOR, wide);
    terminates_in_place(raw, "a raw string has a unit after its text");

    /* Grown to exactly its capacity, in place. */
    NtsString *tail = filled_raw(5, 0);
    NtsString *grown = nts_str_append(filled_raw(3, wide), tail);
    NtsString *rest = filled_raw(NTS_STRING_FLOOR - grown->length, 0);
    const uintptr_t backing = (uintptr_t)NTS_STRING_DATA(grown);
    grown = nts_str_append(grown, rest);
    ok("a grown string fills its capacity in place",
       grown->length == NTS_STRING_FLOOR &&
           (uintptr_t)NTS_STRING_DATA(grown) == backing);
    terminates_in_place(grown, "a full grown string has a unit after its text");
    nts_release(tail);

    NtsString *resized = nts_str_resize_owned(filled_raw(4, 0), 4, 40, wide);
    for (uint32_t at = 4; at < resized->length; at++) {
      if (wide) {
        NTS_ELEMENTS(resized, uint16_t)[at] = 0x3A9u;
      } else {
        NTS_ELEMENTS(resized, unsigned char)[at] = 'r';
      }
    }
    terminates_in_place(resized, "a resized string has a unit after its text");

    NTS_FRAME_STRING(12) frame;
    NtsString *half = filled_raw(6, wide);
    NtsString *placed = nts_concat_into(&frame.header, half, half);
    terminates_in_place(placed, "a frame string has a unit after its text");
    NtsString *sub = filled_raw(20, wide);
    NTS_FRAME_STRING(12) sub_frame;
    NtsString *substring =
        nts_str_substring_into(&sub_frame.header, sub, 4, 16);
    terminates_in_place(substring,
                        "a frame substring has a unit after its text");
    nts_release(sub);
    nts_release(half);
    nts_release(resized);
    nts_release(rest);
    nts_release(grown);
    nts_release(raw);
  }
}

static void embedded_zero_c_conversion(bool utf16, bool sliced) {
  const uint16_t units[] = {'x', utf16 ? 0x3A9 : 'w',
                            0,   'y',
                            'z', 'a',
                            'b', 'c',
                            'd', 'e',
                            'f', 'g',
                            'h', 'i'};
  NtsString *owner = nts_str_alloc(units + (sliced ? 0 : 1), sliced ? 14 : 3);
  /* Twelve units, past the copy cutoff, so the slice is a view whose
   * backing units extend beyond it. */
  NtsString *text = sliced ? nts_str_slice(owner, 1, 13) : owner;
  if (utf16) {
    (void)nts_string_to_utf16(text);
  } else {
    (void)nts_string_to_cstring(text);
  }
}

int main(int argc, char **argv) {
  /* Its own mode, because it is expected to abort. */
  if (argc == 2 && strcmp(argv[1], "abort") == 0) {
    volatile double past = 0x1p127;
    (void)nts_bigint_from_number(past);
    fputs("FAIL 2^127 was converted rather than refused\n", stderr);
    return 1;
  }
  if (argc == 2 && strncmp(argv[1], "nul", 3) == 0) {
    embedded_zero_c_conversion(strstr(argv[1], "utf16") != NULL,
                               strstr(argv[1], "slice") != NULL);
    fputs("FAIL embedded zero was passed across the C boundary\n", stderr);
    return 1;
  }

  representation_survives_a_retain();
  nested_slices_own_the_backing_storage();
  slice_owners_and_destinations_are_safe();
  slice_retention_rule();
  c_conversions_bound_the_slice();
  foreign_views_keep_only_stable_data();
  json_facts_survive_only_whole_utf16_pairs();
  a_proved_prefix_survives_appends();
  a_split_pair_is_proved_when_whole();
  a_c_borrow_terminates_a_growing_string();
  static_strings_are_never_written();
  small_ranges_copy_into_the_slice_class();
  one_byte_comparison_reads_words();
  every_inline_allocator_reserves_a_terminator();
  a_cursor_survives_a_clear();
  a_clear_empties_the_slots_it_keeps();
  two_owned_reads_take_two_credits();
  a_fractional_width_below_one_is_zero();
  the_bigint_boundary_is_asymmetric();
  the_formatter_never_converts_what_it_cannot();

  printf("%d check(s), %d failure(s)\n", checks, failures);
  return failures == 0 ? 0 : 1;
}
