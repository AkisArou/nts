/* The appends that write a number, a unit or a slice into the string they
 * extend (`nts_str_append_number`, `_at`, `_char_at`, `_char_code`,
 * `_slice`), each against what the string it replaces would have read.
 *
 * Every consuming helper is run on five receivers, because each is a
 * different promise about whether the append may write where it is:
 *
 *   - a grown string with room, one reference: written in place, the same
 *     pointer back;
 *   - an exact-sized string, one reference: no room, so a grown copy;
 *   - a grown string somebody else also holds (count two): a copy, and the
 *     string the other holder sees unchanged;
 *   - a grown string a table lookup has hashed, one reference: hashing settles
 *     a string and gives up its room, so a copy, never a write under a kept
 *     hash;
 *   - a table's key, hashed and held twice: a copy, and the key still found.
 *
 * Each non-consuming twin (`nts_str_concat_*`) leaves even a unique string
 * with room as it was. Then each helper's own rules: a number's text as
 * `String(n)` writes it, the index rules of `s[i]` and `charAt`,
 * `fromCharCode`'s conversion, `slice`'s bounds, a wide unit or slice widening
 * a narrow string and an all-narrow slice of a wide one keeping it narrow, and
 * a slice of the string being appended to, in place and through a copy. */
#include <math.h>
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

#include "nts_runtime.h"

static int failures;

static void check(const char *what, bool ok) {
  if (ok) {
    printf("ok   %s\n", what);
  } else {
    printf("FAIL %s\n", what);
    failures++;
  }
}

/* Whether `s` holds exactly these code units. */
static bool holds(const NtsString *s, const uint16_t *units, uint32_t length) {
  if (s->length != length) {
    return false;
  }
  for (uint32_t i = 0; i < length; i++) {
    if (nts_unit(s, i) != units[i]) {
      return false;
    }
  }
  return true;
}

/* Whether `s` holds this ASCII text. */
static bool says(const NtsString *s, const char *text) {
  const uint32_t length = (uint32_t)strlen(text);
  if (s->length != length) {
    return false;
  }
  for (uint32_t i = 0; i < length; i++) {
    if (nts_unit(s, i) != (unsigned char)text[i]) {
      return false;
    }
  }
  return true;
}

static NtsString *exact(const char *text) {
  return nts_string_from_utf8(text, strlen(text));
}

/* A grown string holding `text` (at least one character), with room. */
static NtsString *grown(const char *text) {
  const size_t length = strlen(text);
  NtsString *s = nts_string_from_utf8(text, length - 1u);
  return nts_str_append_char_code(s, (double)(unsigned char)text[length - 1u]);
}

static NtsValue as_key(NtsString *s) {
  return nts_value_of_reference((NtsHeader *)s, NTS_TAG_STRING);
}

/* One helper, applied to a receiver and what it should then hold. */
typedef NtsString *(*Append)(NtsString *a);

/* The five receivers, for one helper that appends `tail` onto `"abc"`. */
static void receivers(const char *name, Append append, const char *tail) {
  char what[160];
  char expected[64];
  snprintf(expected, sizeof expected, "abc%s", tail);

  NtsString *room = grown("abc");
  NtsString *in_place = append(room);
  snprintf(what, sizeof what,
           "%s: a grown string with room is written in place", name);
  check(what, in_place == room && says(in_place, expected));
  nts_release(in_place);

  NtsString *tight = exact("abc");
  NtsString *copied = append(tight);
  snprintf(what, sizeof what, "%s: an exact-sized string grows into a copy",
           name);
  check(what, says(copied, expected) && (copied->flags & NTS_GROWN) != 0);
  nts_release(copied);

  NtsString *shared = grown("abc");
  nts_retain(shared);
  NtsString *apart = append(shared);
  snprintf(what, sizeof what,
           "%s: a string held twice is copied and the other holder's is "
           "unchanged",
           name);
  check(what, apart != shared && says(apart, expected) && says(shared, "abc"));
  nts_release(apart);
  nts_release(shared);

  NtsMap *table = nts_map_new(NTS_KEY_STRING);
  NtsString *key = exact("abc");
  nts_map_set(table, as_key(key), nts_value_of_number(1), table->kind);
  NtsString *probe = grown("abc");
  bool found = nts_map_has(table, as_key(probe), table->kind);
  NtsString *after_hash = append(probe);
  snprintf(what, sizeof what,
           "%s: a string a lookup hashed is copied, not written under its hash",
           name);
  check(what, found && says(after_hash, expected));
  nts_release(after_hash);

  NtsString *held_key = grown("abc");
  NtsMap *keyed = nts_map_new(NTS_KEY_STRING);
  nts_map_set(keyed, as_key(held_key), nts_value_of_number(2), keyed->kind);
  NtsString *from_key = append(held_key);
  NtsString *again = exact("abc");
  snprintf(what, sizeof what,
           "%s: a table's key is copied and the key is still found", name);
  check(what, from_key != held_key && says(from_key, expected) &&
                  nts_map_has(keyed, as_key(again), keyed->kind));
  nts_release(from_key);
  nts_release(again);
  nts_release(key);
  nts_release(&table->header);
  nts_release(&keyed->header);
}

/* The non-consuming twin of one helper, on two receivers that the consuming
 * one would write or replace: a grown string with room and one reference, and
 * an exact-sized one. Each is left as it was, and the answer is a string of
 * its own. */
static void twin_receivers(const char *name, Append twin, const char *tail) {
  char what[160];
  char expected[64];
  snprintf(expected, sizeof expected, "abc%s", tail);

  NtsString *room = grown("abc");
  NtsString *fresh = twin(room);
  snprintf(what, sizeof what,
           "%s twin: a grown string with room is left as it was", name);
  check(what, fresh != room && says(fresh, expected) && says(room, "abc"));
  nts_release(fresh);
  nts_release(room);

  NtsString *tight = exact("abc");
  NtsString *copy = twin(tight);
  snprintf(what, sizeof what,
           "%s twin: an exact-sized string is left as it was", name);
  check(what, copy != tight && says(copy, expected) && says(tight, "abc"));
  nts_release(copy);
  nts_release(tight);
}

static NtsString *append_number(NtsString *a) {
  return nts_str_append_number(a, 1.5);
}

static NtsString *text_xyz;

static NtsString *append_at(NtsString *a) {
  return nts_str_append_at(a, text_xyz, 1);
}

static NtsString *append_char_at(NtsString *a) {
  return nts_str_append_char_at(a, text_xyz, 2);
}

static NtsString *append_char_code(NtsString *a) {
  return nts_str_append_char_code(a, 'q');
}

static NtsString *append_slice(NtsString *a) {
  return nts_str_append_slice(a, text_xyz, -2, 3);
}

static NtsString *concat_number(NtsString *a) {
  return nts_str_concat_number(a, 1.5);
}

static NtsString *concat_at(NtsString *a) {
  return nts_str_concat_at(a, text_xyz, 1);
}

static NtsString *concat_char_at(NtsString *a) {
  return nts_str_concat_char_at(a, text_xyz, 2);
}

static NtsString *concat_char_code(NtsString *a) {
  return nts_str_concat_char_code(a, 'q');
}

static NtsString *concat_slice(NtsString *a) {
  return nts_str_concat_slice(a, text_xyz, -2, 3);
}

/* `"<"` with `append` applied once, as text. */
static bool appends(NtsString *(*apply)(NtsString *), const char *text) {
  NtsString *out = apply(grown("<"));
  bool ok = says(out, text);
  nts_release(out);
  return ok;
}

static double number_case;
static NtsString *with_number(NtsString *a) {
  return nts_str_append_number(a, number_case);
}

static bool number_reads(double n, const char *text) {
  number_case = n;
  char expected[64];
  snprintf(expected, sizeof expected, "<%s", text);
  return appends(with_number, expected);
}

static double index_case;
static NtsString *with_char_at(NtsString *a) {
  return nts_str_append_char_at(a, text_xyz, index_case);
}

static bool char_at_reads(double at, const char *text) {
  index_case = at;
  char expected[16];
  snprintf(expected, sizeof expected, "<%s", text);
  return appends(with_char_at, expected);
}

static double from_case;
static double to_case;
static NtsString *with_slice(NtsString *a) {
  return nts_str_append_slice(a, text_xyz, from_case, to_case);
}

static bool slice_reads(double from, double to, const char *text) {
  from_case = from;
  to_case = to;
  char expected[16];
  snprintf(expected, sizeof expected, "<%s", text);
  return appends(with_slice, expected);
}

/* A pending collector must not make a leaf decrement reentrant. The foreign
 * family uses the same erased-handle release path as a GObject finalizer,
 * without a GUI dependency. Its last release overwrites a program field and
 * frees the value borrowed from it. */
typedef struct PendingCycle {
  NtsHeader header;
  struct PendingCycle *next;
  NtsValue foreign;
} PendingCycle;

static const uint32_t cycle_refs[] = {offsetof(PendingCycle, next)};
static const uint32_t cycle_erased[] = {offsetof(PendingCycle, foreign)};
static const NtsDescriptor pending_cycle = {
    .kind = NTS_KIND_OBJECT,
    .size = sizeof(PendingCycle),
    .references = 1,
    .offsets = cycle_refs,
    .cyclic = 1,
    .name = "PendingAppendCycle",
    .erased = 1,
    .erased_offsets = cycle_erased,
    .release_foreign = nts_release_foreign,
};
static struct {
  NtsString *field;
} holder;
static int foreign_refs;
static unsigned finalized;

static void foreign_retain(void *p) { ++*(int *)p; }

static void foreign_release(void *p) {
  if (--*(int *)p == 0) {
    NtsString *old = holder.field;
    holder.field = NULL;
    nts_release(old);
    ++finalized;
  }
}

/* Allocate before the region, then make 10,000 distinct candidates while
 * collection is forbidden. Suspending the region does not service them. */
static NtsRegion *collection_due(void) {
  PendingCycle *roots[10000];
  for (size_t i = 0; i < 10000; ++i) {
    roots[i] = (PendingCycle *)nts_object_new(&pending_cycle);
    roots[i]->next = roots[i];
    nts_retain(&roots[i]->header);
    roots[i]->foreign = nts_value_of_undefined();
  }
  foreign_refs = 1;
  roots[0]->foreign =
      nts_value_of_handle(&foreign_refs, NTS_TAG_HANDLE_GOBJECT);
  NtsRegion *region = nts_region_open();
  for (size_t i = 0; i < 10000; ++i) {
    nts_release(&roots[i]->header);
  }
  nts_region_suspend(region);
  return region;
}

static NtsString *append_string(NtsString *a) {
  return nts_str_append(a, text_xyz);
}

static NtsString *append_quoted(NtsString *a) {
  return nts_str_append_json_quoted(a, text_xyz);
}

static void pending_append(const char *name, Append append, const char *tail) {
  const size_t live = nts_live_count();
  holder.field = exact("borrowed field");
  const NtsString *borrowed = holder.field;
  NtsString *shared = grown("abc");
  nts_retain(shared);
  const uint64_t epoch = nts_collection_epoch();
  const size_t candidates = nts_cycle_candidates();
  const unsigned done = finalized;
  NtsRegion *region = collection_due();
  char what[160], expected[64];
  snprintf(what, sizeof what, "%s: 10000 candidates remain due after a region",
           name);
  check(what, nts_collection_epoch() == epoch && finalized == done &&
                  nts_cycle_candidates() >= candidates + 10000);
  NtsString *result = append(shared);
  snprintf(expected, sizeof expected, "abc%s", tail);
  snprintf(what, sizeof what, "%s: a shared append cannot run a finalizer",
           name);
  /* Check finalization first: the old runtime fails without dereferencing the
   * dangling borrow. Poison and sanitizers still cover every valid read. */
  check(what, finalized == done && nts_collection_epoch() == epoch &&
                  holder.field == borrowed &&
                  says(borrowed, "borrowed field") && says(shared, "abc") &&
                  says(result, expected));
  nts_checkpoint();
  snprintf(what, sizeof what, "%s: the checkpoint twin runs that finalizer",
           name);
  check(what, finalized == done + 1 && holder.field == NULL &&
                  foreign_refs == 0 && nts_collection_epoch() > epoch);
  nts_release(result);
  nts_release(shared);
  nts_region_reset(region);
  snprintf(what, sizeof what, "%s: the deferred cycles leave nothing live",
           name);
  check(what, nts_live_count() == live);
}

static void pending_through_a_leaf_loop(void) {
  const size_t live = nts_live_count();
  holder.field = exact("borrowed field");
  NtsString *shared = grown("abc");
  PendingCycle *next = (PendingCycle *)nts_object_new(&pending_cycle);
  next->next = next;
  nts_retain(&next->header);
  next->foreign = nts_value_of_undefined();
  const uint64_t epoch = nts_collection_epoch();
  const unsigned done = finalized;
  const size_t candidates = nts_cycle_candidates();
  NtsRegion *region = collection_due();
  check("leaf loop: collection is due after the region",
        finalized == done && nts_collection_epoch() == epoch &&
            nts_cycle_candidates() >= candidates + 10000);
  for (size_t i = 0; i < 20000; ++i) {
    nts_retain(shared);
    NtsString *copy = append_number(shared);
    nts_release(copy);
  }
  check(
      "leaf loop: 20000 surviving string decrements add no roots or callbacks",
      finalized == done && nts_collection_epoch() == epoch &&
          nts_cycle_candidates() == candidates + 10000 && says(shared, "abc"));
  nts_release(&next->header);
  check("leaf loop: one new cyclic release services the pending collection",
        finalized == done + 1 && holder.field == NULL && foreign_refs == 0 &&
            nts_collection_epoch() > epoch);
  nts_release(shared);
  nts_region_reset(region);
  check("leaf loop: all pending cycles were reclaimed",
        nts_live_count() == live);
}

/* Exercise the scalar runtime entry points with the widths and lengths
 * known to each control. This is the generated copy with explicit parts. */
static NtsString *copy_parts(const NtsConcatPart *parts, size_t count,
                             uint64_t length, int wide) {
  NtsString *out = nts_str_concat_alloc(length, wide);
  uint32_t offset = 0;
  for (size_t i = 0; i < count; i++) {
    NtsConcatPart part = parts[i];
    nts_str_concat_write_part(out, offset, part.data, part.length, part.kind,
                              wide);
    offset += part.length;
  }
  return out;
}

/* `nts_concat` of two strings whose lengths sum to `length`, each with one
 * real unit behind it: the answer must come from the lengths alone. */
static bool concat_refuses(uint64_t length) {
  const char byte = 'x';
  NtsInlineString left = {.header = {.length = (uint32_t)(length / 2u)},
                          .data = &byte};
  NtsInlineString right = {.header = {.length = (uint32_t)((length + 1u) / 2u)},
                           .data = &byte};
  return nts_concat((const NtsString *)&left, (const NtsString *)&right) ==
         NTS_REFUSED_STRING;
}

/* A refusal carries through every string-building helper it reaches: each
 * answers the refused string again, allocating nothing, and a consuming
 * helper still gives back the string it was handed, once. */
static void refusal_carries(void) {
  const size_t live = nts_live_count();
  NtsString *refused = NTS_REFUSED_STRING;
  NtsString *text = exact("xyz");
  NtsString *empty = exact("");
  check("the refused string is one past the language's limit, and immortal",
        refused->length == NTS_STRING_LIMIT + 1u &&
            refused->reserved == NTS_IMMORTAL &&
            (refused->flags & NTS_GROWN) == 0u);
  check("a concatenation with a refusal on either side is refused",
        nts_concat(refused, text) == refused &&
            nts_concat(text, refused) == refused &&
            nts_concat(refused, refused) == refused);
  check("each append onto a refusal is refused",
        nts_str_append(refused, text) == refused &&
            nts_str_append(refused, empty) == refused &&
            nts_str_append_number(refused, 1.5) == refused &&
            nts_str_append_char_code(refused, 65.0) == refused &&
            nts_str_append_char_at(refused, text, 1.0) == refused &&
            nts_str_append_at(refused, text, 1.0) == refused &&
            nts_str_append_slice(refused, text, 0.0, 2.0) == refused &&
            nts_str_append_slice(refused, text, 1.0, 1.0) == refused &&
            nts_str_append_json_quoted(refused, text) == refused);
  check("each non-consuming append onto a refusal is refused",
        nts_str_concat_grown(refused, text) == refused &&
            nts_str_concat_number(refused, 1.5) == refused &&
            nts_str_concat_char_code(refused, 65.0) == refused &&
            nts_str_concat_char_at(refused, text, 1.0) == refused &&
            nts_str_concat_at(refused, text, 1.0) == refused &&
            nts_str_concat_slice(refused, text, 0.0, 2.0) == refused &&
            nts_str_concat_slice(refused, text, 1.0, 1.0) == refused &&
            nts_str_concat_json_quoted(refused, text) == refused);
  NtsString *held = grown("abc");
  check("a refusal appended onto a string is refused, and gives the string "
        "back",
        nts_str_append(held, refused) == refused);
  nts_release((NtsHeader *)text);
  nts_release((NtsHeader *)empty);
  check("a refusal leaves nothing alive", nts_live_count() == live);
}

/* An array's text (`nts_array_to_string`) past the limit is refused from the
 * lengths alone, where node throws, and never wraps a total. Its parts claim
 * half the limit each with one real unit behind them, so the sanitizer reports
 * any copy. `printed` counts the element printers that ran: node tests the
 * total where it adds a part with text, so an empty part defers the test past
 * the next element's printer. */
static const char claimed_unit = 'x';
static unsigned printed;

static NtsString *print_nothing(NtsHeader *object) {
  (void)object;
  printed++;
  return exact("");
}

static const NtsDescriptor printing_nothing = {
    .kind = NTS_KIND_OBJECT,
    .size = sizeof(NtsHeader),
    .name = "PrintsNothing",
    .to_string = print_nothing,
};

/* An array of erased values, for elements whose text is computed. */
static const NtsDescriptor value_array = {
    .kind = NTS_KIND_ARRAY,
    .size = sizeof(NtsValue),
    .name = "any[]",
    .erased = 1,
    .element = NTS_ARRAY_VALUE,
    .to_string = nts_array_to_string,
    .release_foreign = nts_release_foreign,
};

static NtsInlineString claiming(uint32_t length) {
  return (NtsInlineString){
      {&nts_desc_string1, NTS_IMMORTAL, NTS_STRING_STATIC, length},
      &claimed_unit,
      0u};
}

/* The text of an array of `count` references: `parts[i]`, or a null slot. */
static NtsString *array_text(NtsHeader *const *parts, uint32_t count) {
  NtsArray *array = nts_array_new(&nts_desc_ref, count);
  for (uint32_t at = 0; at < count; at++) {
    if (parts[at]) {
      nts_retain(parts[at]);
    }
    NTS_ITEMS(array, NtsHeader *)[at] = parts[at];
  }
  printed = 0;
  NtsString *text = nts_array_to_string((NtsHeader *)array);
  nts_release((NtsHeader *)array);
  return text;
}

static void array_text_past_the_limit(void) {
  const size_t live = nts_live_count();
  const uint32_t half = NTS_STRING_LIMIT / 2u;
  NtsInlineString half_text = claiming(half);
  NtsInlineString shorter_text = claiming(half - 2u);
  NtsHeader *h = &half_text.header;
  NtsHeader *shorter = &shorter_text.header;
  NtsHeader *nothing = nts_object_new(&printing_nothing);

  NtsHeader *wraps[17];
  for (uint32_t at = 0; at < 17u; at++) {
    wraps[at] = h;
  }
  check("seventeen half-limit parts, whose 32-bit total wraps, are refused",
        array_text(wraps, 17u) == NTS_REFUSED_STRING);
  NtsHeader *const pair[] = {h, h};
  check("two half-limit parts and a separator, one past the limit, are "
        "refused",
        array_text(pair, 2u) == NTS_REFUSED_STRING);
  NtsHeader *const then_printer[] = {h, h, nothing};
  check("no element after the part that passes the limit is printed",
        array_text(then_printer, 3u) == NTS_REFUSED_STRING && printed == 0u);
  NtsHeader *const deferred[] = {h, shorter, NULL, NULL, nothing};
  check("separators before empty parts are tested after the next element "
        "prints, as node tests them",
        array_text(deferred, 5u) == NTS_REFUSED_STRING && printed == 1u);
  NtsHeader *const alone[] = {h};
  check("one part is the array's text itself, uncopied",
        array_text(alone, 1u) == (NtsString *)h);
  NtsHeader *const trailing[] = {h, shorter, NULL, NULL};
  check("trailing separators that pass the limit refuse at the end",
        array_text(trailing, 4u) == NTS_REFUSED_STRING);
  NtsHeader *const refused_element[] = {(NtsHeader *)NTS_REFUSED_STRING,
                                        nothing};
  check("an element's refused text refuses the array's before the next "
        "element prints",
        array_text(refused_element, 2u) == NTS_REFUSED_STRING && printed == 0u);

  NtsString *ab = exact("ab");
  NtsString *c = exact("c");
  NtsHeader *const small[] = {(NtsHeader *)ab, NULL, nothing, (NtsHeader *)c};
  NtsString *text = array_text(small, 4u);
  check("an array within the limit prints every part and separator",
        says(text, "ab,,,c") && printed == 1u);
  nts_release((NtsHeader *)text);

  /* One element's text is the array's: a string element's own, retained for
   * the caller, and a computed one built as before. */
  NtsHeader *const one_string[] = {(NtsHeader *)ab};
  text = array_text(one_string, 1u);
  check("a one-string array's text is that string, retained for the caller",
        text == ab && ((NtsHeader *)ab)->reserved == 2u);
  nts_release((NtsHeader *)text);
  NtsArray *numbers = nts_array_new(&value_array, 1);
  NTS_ITEMS(numbers, NtsValue)[0] = nts_value_of_number(1.5);
  text = nts_array_to_string((NtsHeader *)numbers);
  check("a one-number array's text is the number's", says(text, "1.5"));
  nts_release((NtsHeader *)text);
  nts_release((NtsHeader *)numbers);
  NtsHeader *const pair_of_texts[] = {(NtsHeader *)ab, (NtsHeader *)c};
  NtsArray *inner = nts_array_new(&nts_desc_ref, 2);
  for (uint32_t at = 0; at < 2u; at++) {
    nts_retain(pair_of_texts[at]);
    NTS_ITEMS(inner, NtsHeader *)[at] = pair_of_texts[at];
  }
  NtsHeader *const nested[] = {(NtsHeader *)inner};
  text = array_text(nested, 1u);
  check("a one-array array's text is the inner array's, built",
        says(text, "ab,c") && text != ab && text != c);
  nts_release((NtsHeader *)text);
  nts_release((NtsHeader *)inner);
  nts_release((NtsHeader *)ab);
  nts_release((NtsHeader *)c);
  nts_release(nothing);
  check("an array's text, refused or not, leaves nothing alive",
        nts_live_count() == live);
}

static bool concat_stops_at_bound(uint64_t length) {
  int err[2];
  if (pipe(err) != 0) {
    return false;
  }
  fflush(NULL);
  pid_t child = fork();
  if (child == 0) {
    struct rlimit no_core = {0, 0};
    if (setrlimit(RLIMIT_CORE, &no_core) != 0 || dup2(err[1], 2) < 0) {
      _exit(2);
    }
    close(err[0]);
    close(err[1]);
    (void)nts_str_concat_alloc(length, 0);
    _exit(0);
  }
  close(err[1]);
  char message[128] = {0};
  size_t end = 0;
  ssize_t size;
  while (end + 1u < sizeof message &&
         (size = read(err[0], message + end, sizeof message - 1u - end)) > 0) {
    end += (size_t)size;
  }
  close(err[0]);
  int status = 0;
  char want[96];
  (void)snprintf(want, sizeof want, "a string of %llu code units is too long",
                 (unsigned long long)length);
  return child > 0 && waitpid(child, &status, 0) == child &&
         WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT &&
         strstr(message, want) != NULL;
}

static void exact_concat_parts(void) {
  const size_t live = nts_live_count();
  NtsString *owner = exact("0123456789abcdefghijklmnop");
  NtsString *slice = nts_str_slice(owner, 5, 23);
  const uint16_t wide_units[] = {0xd800u, 0x03a9u, 0xdc00u};
  NtsString *wide = nts_str_alloc(wide_units, 3);
  NtsStringFragment number;
  const size_t before = nts_counted_allocations();
  nts_str_number_fragment(&number, -1.25);
  const NtsConcatPart parts[] = {
      nts_concat_part(owner), nts_concat_part(slice), number.part,
      nts_concat_part(wide),  nts_concat_part(owner),
  };
  check("concat parts: slice actually borrows the owner",
        (slice->flags & NTS_STRING_SLICE) != 0 &&
            nts_units(slice).data == (const char *)nts_units(owner).data + 5);
  bool matches = true;
  for (size_t i = 0; i < 128; i++) {
    NtsString *result = copy_parts(parts, 5, 78, 1);
    bool same = result->length == 78 && (result->flags & NTS_TWO_BYTE) != 0 &&
                (result->flags & (NTS_GROWN | NTS_STRING_SLICE)) == 0;
    uint32_t offset = 0;
    for (size_t j = 0; j < 5; j++) {
      for (uint32_t k = 0; k < parts[j].length; k++, offset++) {
        const NtsUnits span = {parts[j].data, parts[j].length,
                               (parts[j].kind & NTS_CONCAT_WIDE) != 0};
        same = same && nts_unit(result, offset) == nts_units_at(span, k);
      }
    }
    matches &= same;
    nts_release(result);
  }
  check("concat parts: exact widened copy including an aliased slice", matches);
#ifdef NTS_COUNT_OPERATIONS
  check("concat parts: exactly one allocation per call including the number",
        nts_counted_allocations() - before == 128);
#else
  (void)before;
#endif
  const size_t integer_before = nts_counted_allocations();
  nts_str_number_fragment(&number, (double)INT32_MIN);
  const NtsConcatPart narrow_parts[] = {number.part, nts_concat_part(owner)};
  const NtsConcatPart wide_parts[] = {number.part, nts_concat_part(wide)};
  NtsString *narrow_result = copy_parts(narrow_parts, 2, 37, 0);
  NtsString *wide_result = copy_parts(wide_parts, 2, 14, 1);
  check("concat parts: a signed integer keeps magnitude and length",
        number.part.kind == (NTS_CONCAT_INTEGER | NTS_CONCAT_NEGATIVE) &&
            number.storage.magnitude == 2147483648u &&
            number.part.length == 11u);
  bool integer_matches = narrow_result->length == 37u &&
                         wide_result->length == 14u &&
                         (narrow_result->flags & NTS_TWO_BYTE) == 0 &&
                         (wide_result->flags & NTS_TWO_BYTE) != 0;
  const char *integer = "-2147483648";
  for (uint32_t i = 0; i < 11u; i++) {
    integer_matches &=
        nts_unit(narrow_result, i) == (unsigned char)integer[i] &&
        nts_unit(wide_result, i) == (unsigned char)integer[i];
  }
  check("concat parts: the same integer writes directly at each width",
        integer_matches);
#ifdef NTS_COUNT_OPERATIONS
  check("concat parts: integer fragments allocate only the final strings",
        nts_counted_allocations() - integer_before == 2);
#else
  (void)integer_before;
#endif
  nts_release(wide_result);
  nts_release(narrow_result);
  nts_release(wide);
  nts_release(slice);
  nts_release(owner);
  check("concat parts: borrowed inputs and result are all reclaimed",
        nts_live_count() == live);
}

/* `hir::string_width` proves every number, boolean and bigint fragment
 * narrow, so a copy of them alone allocates narrow and reads no width: each
 * text must be ASCII and carry no width bit, the extremes included. */
static bool ascii_part(NtsConcatPart part) {
  if ((part.kind & NTS_CONCAT_WIDE) != 0u) {
    return false;
  }
  if ((part.kind & NTS_CONCAT_INTEGER) != 0u) {
    return true; /* Digits and a sign, written by nts_write_u32_digits. */
  }
  bool ascii = true;
  for (uint32_t i = 0; i < part.length; i++) {
    ascii &= ((const unsigned char *)part.data)[i] < 0x80u;
  }
  return ascii;
}

static void fragments_are_ascii(void) {
  const double numbers[] = {
      NAN,           INFINITY,    -INFINITY, 1e21,
      -1e-7,         -0.0,        5e-324,    -1.7976931348623157e308,
      -2147483648.0, 4294967296.0};
  bool ascii = true;
  for (size_t i = 0; i < sizeof numbers / sizeof numbers[0]; i++) {
    NtsStringFragment fragment;
    nts_str_number_fragment(&fragment, numbers[i]);
    ascii &= ascii_part(fragment.part);
  }
  check("fragments: number text is ASCII and narrow", ascii);
  NtsStringFragment truth;
  NtsStringFragment falsity;
  nts_str_bool_fragment(&truth, true);
  nts_str_bool_fragment(&falsity, false);
  check("fragments: boolean text is ASCII and narrow",
        ascii_part(truth.part) && ascii_part(falsity.part));
  NtsStringFragment big;
  nts_str_bigint_fragment(&big, 0u, UINT64_C(0x8000000000000000));
  check("fragments: bigint text is ASCII and narrow",
        ascii_part(big.part) && big.part.length == 40u);
}

static uint32_t digits10(uint32_t n) {
  uint32_t digits = 1;
  for (; n >= 10u; n /= 10u) {
    digits++;
  }
  return digits;
}

/* An int32 at a copy: its digit count under each bound the compiler can
 * prove, and its sign and digits at both widths. */
static void int32_parts(void) {
  bool lengths = true;
  for (uint32_t n = 0; n < 100u; n++) {
    lengths &= nts_str_u32_length(n, 1, n < 10u ? 1u : 2u) == digits10(n);
    lengths &= nts_str_u32_length(n, 1, 2) == digits10(n);
    lengths &= nts_str_u32_length(n, 1, 10) == digits10(n);
  }
  /* Each side of every power of ten and of every power of two, under every
   * range that holds its digit count. */
  uint32_t edges[3u * 10u + 3u * 32u];
  size_t count = 0;
  for (uint64_t power = 1u; power <= UINT32_MAX; power *= 10u) {
    edges[count++] = (uint32_t)power - 1u;
    edges[count++] = (uint32_t)power;
    edges[count++] = (uint32_t)power + 1u;
  }
  for (uint32_t bit = 0; bit < 32u; bit++) {
    edges[count++] = (UINT32_C(1) << bit) - 1u;
    edges[count++] = UINT32_C(1) << bit;
    edges[count++] = (UINT32_C(1) << bit) + 1u;
  }
  for (size_t i = 0; i < count; i++) {
    const uint32_t digits = digits10(edges[i]);
    for (uint32_t min = 1; min <= digits; min++) {
      for (uint32_t max = digits; max <= 10u; max++) {
        lengths &= nts_str_u32_length(edges[i], min, max) == digits;
      }
    }
  }
  check("int32 parts: a bounded digit count is the digit count", lengths);
  NtsString *owner = exact("ab");
  bool written = true;
  for (int wide = 0; wide < 2; wide++) {
    NtsString *out = nts_str_concat_alloc(2u + 11u, wide);
    nts_str_concat_write_part(out, 0, nts_units(owner).data, 2, 0, wide);
    nts_str_concat_write_u32(out, 2, 2147483648u, 11u, 1u, wide);
    const char *want = "ab-2147483648";
    for (uint32_t i = 0; i < 13u; i++) {
      written &= nts_unit(out, i) == (unsigned char)want[i];
    }
    nts_release(out);
    NtsString *small = nts_str_concat_alloc(1u, wide);
    nts_str_concat_write_u32(small, 0, 7u, 1u, 0u, wide);
    written &= nts_unit(small, 0) == '7';
    nts_release(small);
  }
  nts_release(owner);
  check("int32 parts: sign and digits at both widths", written);
}

int main(void) {
  nts_handle_family_register(NTS_TAG_HANDLE_GOBJECT, foreign_retain,
                             foreign_release, "append finalizer control");
  text_xyz = exact("xyz");

  receivers("number", append_number, "1.5");
  receivers("s[i]", append_at, "y");
  receivers("charAt", append_char_at, "z");
  receivers("fromCharCode", append_char_code, "q");
  receivers("slice", append_slice, "yz");

  twin_receivers("number", concat_number, "1.5");
  twin_receivers("s[i]", concat_at, "y");
  twin_receivers("charAt", concat_char_at, "z");
  twin_receivers("fromCharCode", concat_char_code, "q");
  twin_receivers("slice", concat_slice, "yz");
  {
    NtsString *room = grown("abc");
    NtsString *outside = nts_str_concat_char_at(room, text_xyz, 9);
    NtsString *empty = nts_str_concat_slice(room, text_xyz, 2, 1);
    check("twins: appending nothing answers a copy of its own",
          outside != room && empty != room && says(outside, "abc") &&
              says(empty, "abc") && says(room, "abc"));
    nts_release(outside);
    nts_release(empty);
    nts_release(room);
  }

  /* A number's text, as `String(n)` writes it. */
  check("number: NaN, Infinity and -Infinity",
        number_reads(NAN, "NaN") && number_reads(INFINITY, "Infinity") &&
            number_reads(-INFINITY, "-Infinity"));
  check("number: -0 is 0, and whole numbers are their digits",
        number_reads(-0.0, "0") && number_reads(42, "42") &&
            number_reads(-7, "-7") &&
            number_reads(9007199254740991.0, "9007199254740991") &&
            number_reads(-2147483648.0, "-2147483648") &&
            number_reads(2147483647.0, "2147483647") &&
            number_reads(2147483648.0, "2147483648"));
  check("number: fractions, exponents and the 1e21 switch",
        number_reads(0.1, "0.1") && number_reads(1e21, "1e+21") &&
            number_reads(1e-7, "1e-7") && number_reads(123.456, "123.456") &&
            number_reads(5e-324, "5e-324"));

  /* `charAt`'s index: converted, and nothing appended outside the string. */
  check("charAt: -1, the length and beyond append nothing",
        char_at_reads(-1, "") && char_at_reads(3, "") &&
            char_at_reads(1e9, ""));
  check("charAt: 1.7 reads 1 and NaN reads 0",
        char_at_reads(1.7, "y") && char_at_reads(NAN, "x"));

  /* `fromCharCode`'s conversion to a code unit. */
  {
    NtsString *wrapped = nts_str_append_char_code(grown("<"), 65536.0 + 65);
    NtsString *negative = nts_str_append_char_code(grown("<"), -1);
    NtsString *nan = nts_str_append_char_code(grown("<"), NAN);
    const uint16_t ffff[] = {'<', 0xFFFFu};
    const uint16_t zero[] = {'<', 0};
    check("fromCharCode: 65601 wraps to A, -1 to U+FFFF, NaN to U+0000",
          says(wrapped, "<A") && holds(negative, ffff, 2) &&
              holds(nan, zero, 2));
    nts_release(wrapped);
    nts_release(negative);
    nts_release(nan);
  }

  /* `slice`'s bounds. */
  check("slice: negative counts from the end, and out of order is empty",
        slice_reads(-2, 3, "yz") && slice_reads(2, 1, "") &&
            slice_reads(-1, -2, ""));
  check("slice: NaN reads 0, and an end past the string stops at it",
        slice_reads(NAN, 1, "x") && slice_reads(1, 99, "yz"));

  /* Width. */
  {
    const uint16_t wide_units[] = {'a', 0x263Au, 'b'};
    NtsString *wide = nts_str_alloc(wide_units, 3);
    NtsString *widened = nts_str_append_at(grown("<"), wide, 1);
    const uint16_t smile[] = {'<', 0x263Au};
    check("s[i]: a wide unit widens a narrow string",
          holds(widened, smile, 2) && (widened->flags & NTS_TWO_BYTE) != 0);
    NtsString *narrow = nts_str_append_slice(grown("<"), wide, 2, 3);
    check("slice: an all-narrow slice of a wide string keeps it narrow",
          says(narrow, "<b") && (narrow->flags & NTS_TWO_BYTE) == 0);
    NtsString *wider = nts_str_append_slice(grown("<"), wide, 0, 2);
    const uint16_t pair[] = {'<', 'a', 0x263Au};
    check("slice: a slice holding a wide unit widens it",
          holds(wider, pair, 3) && (wider->flags & NTS_TWO_BYTE) != 0);
    NtsString *onto_wide =
        nts_str_append_number(nts_str_append_at(grown("<"), wide, 1), 7);
    const uint16_t seven[] = {'<', 0x263Au, '7'};
    check("number: digits appended onto a wide string are wide units",
          holds(onto_wide, seven, 3));
    nts_release(widened);
    nts_release(narrow);
    nts_release(wider);
    nts_release(onto_wide);
    nts_release(wide);
  }

  /* A slice of the string being appended to. */
  {
    NtsString *self = grown("abcd");
    NtsString *same = nts_str_append_slice(self, self, 1, 3);
    check("slice: of itself, in place", same == self && says(same, "abcdbc"));
    nts_release(same);
    NtsString *tight = exact("abcd");
    NtsString *copy = nts_str_append_slice(tight, tight, 0, 4);
    check("slice: of itself, through a copy", says(copy, "abcdabcd"));
    nts_release(copy);
  }

  pending_append("append", append_string, "xyz");
  pending_append("at", append_at, "y");
  pending_append("char_at", append_char_at, "z");
  pending_append("char_code", append_char_code, "q");
  pending_append("json_quoted", append_quoted, "\"xyz\"");
  pending_append("number", append_number, "1.5");
  pending_append("slice", append_slice, "yz");
  pending_through_a_leaf_loop();
  exact_concat_parts();
  fragments_are_ascii();
  int32_parts();
  refusal_carries();
  array_text_past_the_limit();
  check("a pair past the language's limit is refused, reading no unit",
        concat_refuses(NTS_STRING_LIMIT + 1u) &&
            concat_refuses((uint64_t)NTS_MAX_LENGTH + 1u) &&
            concat_refuses(2u * (uint64_t)NTS_MAX_LENGTH));
  check("concat's scalar allocation stops past the storage bound",
        concat_stops_at_bound((uint64_t)NTS_MAX_LENGTH + 1u));
  check("concat's scalar allocation checks the whole u64 length",
        concat_stops_at_bound(UINT64_C(0x100000001)));

  nts_release(text_xyz);
  printf("%s\n", failures ? "FAILED" : "string append checks passed");
  return failures ? 1 : 0;
}
