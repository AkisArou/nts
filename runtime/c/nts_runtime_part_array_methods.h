/* Array methods. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Shorten an array to its first `count` elements.
 *
 * What `filter` does *before* it writes any: it allocates the longest result it
 * could need -- one element per element of the input -- and then says the array
 * is empty, so the room is there and the length is nothing. `push` maintains
 * the length from then on and never reallocates, and the collector never sees a
 * slot the loop has not written.
 *
 * **Not a general `truncate`.** One of those would have to release what it
 * drops, and this releases nothing. It does not have to: the slots past `count`
 * hold what the allocation started with, and `filter` asks for a zeroed one
 * precisely so that this is true. The name says which of the two it is, because
 * the other one is what a caller reaching for a `truncate` would expect.
 *
 * One allocation for the whole method, and no reallocation. Growing from empty
 * is the other way to write it, and it is what a hand-written loop does, but it
 * pays a fresh block every time it doubles.
 *
 * Returns nothing, which is not an oversight. Handing the array back made the
 * result a value the caller had to decide the ownership of, and where the
 * borrow could not be proved safe -- across the loop that follows, it cannot --
 * that was a retain and a release for an array the function already owned. */
void nts_array_keep_first(NtsArray *a, double count) {
  uint32_t keep = count > 0.0 ? (uint32_t)count : 0u;
  if (keep < a->header.length) {
    a->header.length = keep;
  }
}

/* One merge pass over `[from, mid)` and `[mid, to)`, writing into `into`.
 *
 * `<=` on the left-hand element rather than `<`, which is the whole of what
 * makes this stable: where two compare equal the earlier one is taken first.
 * A null slot compares as `absent`, the text a `null` element sorts by. */
static void nts_merge_strings(NtsString **items, NtsString **into,
                              uint32_t from, uint32_t mid, uint32_t to,
                              NtsString *absent) {
  uint32_t left = from;
  uint32_t right = mid;
  for (uint32_t at = from; at < to; at++) {
    if (left < mid &&
        (right >= to ||
         nts_string_cmp(items[left] ? items[left] : absent,
                        items[right] ? items[right] : absent) <= 0)) {
      into[at] = items[left++];
    } else {
      into[at] = items[right++];
    }
  }
}

/* The default `sort` of an array of strings, where a null slot is the absence
 * `null_slot` names -- what the element type admits, which the lowering knows
 * and a null pointer does not say. `undefined` goes last, in order, without
 * being compared, as `SortCompare` is never called for it; `null` is compared
 * as the string "null", as `String(null)` is. Both were a dereference of the
 * null pointer here. */
NtsArray *nts_array_sort_str(NtsArray *a, uint32_t null_slot) {
  uint32_t length = a->header.length;
  NtsString **items = NTS_ITEMS(a, NtsString *);
  if (null_slot != NTS_TAG_NULL) {
    uint32_t present = 0;
    for (uint32_t at = 0; at < length; at++) {
      if (items[at]) {
        items[present++] = items[at];
      }
    }
    for (uint32_t at = present; at < length; at++) {
      items[at] = NULL;
    }
    length = present;
  }
  if (length < 2u) {
    return nts_array_same(a);
  }
  NtsString *absent = null_slot == NTS_TAG_NULL ? NTS_TEXT("null") : NULL;
  /* Aborts on failure, the way every other allocation here does. Returning the
   * array unsorted would be the permissive direction: a silent wrong answer in
   * the one situation where the program cannot notice. */
  NtsString **scratch =
      (NtsString **)nts_side_heap_alloc((size_t)length * sizeof(NtsString *));
  if (!scratch) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  /* Bottom-up, so there is no recursion and no stack depth to bound: widths
   * double until one run covers the array, and the two buffers swap roles each
   * pass. An odd number of passes would leave the answer in `scratch`, so the
   * result is copied back when it does. */
  NtsString **from = items;
  NtsString **into = scratch;
  for (uint32_t width = 1u; width < length; width *= 2u) {
    for (uint32_t at = 0; at < length; at += width * 2u) {
      uint32_t mid = at + width < length ? at + width : length;
      uint32_t end = at + width * 2u < length ? at + width * 2u : length;
      nts_merge_strings(from, into, at, mid, end, absent);
    }
    NtsString **swap = from;
    from = into;
    into = swap;
  }
  if (from != items) {
    for (uint32_t at = 0; at < length; at++) {
      items[at] = from[at];
    }
  }
  nts_heap_free(scratch);
  if (absent) {
    nts_release((NtsHeader *)absent);
  }
  return nts_array_same(a);
}

/* `reverse` moves elements within one array, so no count changes and only the
 * slot's type is a question: one loop, written per type. */
#define NTS_ARRAY_REVERSE(name, type)                                          \
  NtsArray *name(NtsArray *a) {                                                \
    type *items = NTS_ITEMS(a, type);                                          \
    for (uint32_t at = 0; at * 2u + 1u < a->header.length; at++) {             \
      type swap = items[at];                                                   \
      items[at] = items[a->header.length - 1u - at];                           \
      items[a->header.length - 1u - at] = swap;                                \
    }                                                                          \
    return nts_array_same(a);                                                  \
  }
NTS_ARRAY_REVERSE(nts_array_reverse_ref, void *)
NTS_ARRAY_REVERSE(nts_array_reverse_bool, bool)
NTS_ARRAY_REVERSE(nts_array_reverse_value, NtsValue)
NTS_ARRAY_REVERSE(nts_array_reverse, double)

/* `xs.splice(start, count)`: remove a run and hand it back.
 *
 * Two arguments only. The insert form takes as many more as it is given, and is
 * a different signature rather than a longer one; ten of the twelve `splice`
 * calls in `runtime/node` are this shape.
 *
 * The removed elements *move*. For an array of references the new array holds
 * them and the old one no longer does, so the count is unchanged either way and
 * nothing here retains or releases -- the same reason `nts_array_push_ref` is
 * consuming.
 *
 * Every one of those twelve calls throws the result away, which this cannot see
 * and so still allocates for. A `_void` form chosen where the result is dead
 * would be the fix, and it is a question about the caller rather than about
 * this.
 *
 * Inlined into each width's helper, so a slot kind more leaves the others'
 * code as it was. */
static inline __attribute__((always_inline)) NtsArray *
nts_array_splice_at(NtsArray *a, double start, double count, size_t width) {
  uint32_t length = a->header.length;
  uint32_t from = nts_str_clamp(start, length, 1);
  uint32_t take = nts_str_clamp(count, length - from, 0);
  NtsArray *out =
      nts_array_new_uninitialized(a->header.descriptor, (double)take);
  unsigned char *items = (unsigned char *)a->elements;
  if (take != 0) {
    memcpy(out->elements, items + (size_t)from * width, (size_t)take * width);
  }
  memmove(items + (size_t)from * width, items + (size_t)(from + take) * width,
          (size_t)(length - from - take) * width);
  a->header.length = length - take;
  return out;
}

/* `a.length = n` -- truncation, which JavaScript does in place.
 *
 * `splice` is the only other helper that shortens an array, and it gets away
 * without releasing anything because it **moves** the dropped run into the
 * array it hands back: ownership transfers, the counts are unchanged. Here
 * nothing is handed back, so an array of references has to give up the counts
 * it holds on the elements it forgets, or they are leaked by a length store.
 *
 * The JVM lane does the same job with the opposite instruction. It has no
 * retains -- the platform collector owns everything -- so its equivalent is a
 * `fill(items, want, length, null)`: a stale reference left in the backing
 * array keeps its object alive for as long as the array does. The shared fact
 * is that **the dropped elements stop being reachable**, not that either lane
 * calls release, and reading it the other way makes that row look like it is
 * skipping a step.
 *
 * # What refuses, and the two reasons are not the same
 *
 * A non-integral or negative length is a `RangeError` in JavaScript, so this
 * refuses the way `nts_bigint_from_number` refuses a non-integer: there is no
 * `throw` to raise from here.
 *
 * **Growing does not throw in JavaScript** -- `xs.length = 10` on three
 * elements is legal and produces seven holes. An array of references or of
 * tagged values marks them (`nts_array_set_length_ref`, `_value`). Every other
 * element kind refuses here: a double or a boolean has no hole in its
 * representation yet, so the honest answer is a refusal rather than seven
 * zeroes that read as elements. That is our limitation rather than the
 * language's, and it is worth the two being told apart. */
static void nts_array_set_length_at(NtsArray *a, double n, size_t width) {
  /* The bound is `ToUint32`, not whatever the cast below happens to saturate
   * at. `4294967295` is a length JavaScript accepts; `4294967296` is a
   * `RangeError`. Getting this from the cast instead would be the right outcome
   * by the wrong rule at one end and a **wrong answer** at the other:
   * `(uint32_t)4294967296` is 0, so the growth check would see a shrink to
   * empty and truncate the array silently. Caught because the JVM lane asked
   * node rather than asserting, and found its own bound was
   * `Integer.MAX_VALUE`. */
  if (!(n == nts_to_integer(n)) || n < 0 || n > 4294967295.0) {
    fprintf(stderr, NTS_REFUSED "%g is not a valid array length\n", n);
    abort();
  }
  uint32_t want = (uint32_t)n;
  uint32_t length = a->header.length;
  if (want > length) {
    fprintf(stderr,
            NTS_REFUSED
            "growing an array by its length would leave holes, which have no "
            "representation here (%u to %u)\n",
            length, want);
    abort();
  }
  (void)width;
  a->header.length = want;
}

/* Growing an array of references: the new slots are holes. Capacity first, at
 * least doubled so that growing one at a time stays linear, then every new
 * slot is the sentinel. The array's storage bound is the allocator's, which
 * refuses past `NTS_MAX_LENGTH` by name. */
static void nts_array_reserve_length(NtsArray *a, uint32_t want) {
  if (!(want <= (uint32_t)NTS_MAX_LENGTH)) {
    fprintf(stderr, NTS_REFUSED "an array grown past its storage bound (%u)\n",
            want);
    abort();
  }
  if (want > a->capacity) {
    uint32_t doubled = a->capacity * 2u;
    nts_array_grow_to(a, doubled > want ? doubled : want);
  }
}
static void nts_array_grow_holes(NtsArray *a, uint32_t want) {
  nts_array_reserve_length(a, want);
  void **items = NTS_ITEMS(a, void *);
  for (uint32_t at = a->header.length; at < want; at++) {
    items[at] = NTS_ARRAY_HOLE;
  }
  a->header.length = want;
  a->header.flags |= NTS_ARRAY_HOLEY;
}

void nts_array_set_length(NtsArray *a, double n) {
  nts_array_set_length_at(a, n, sizeof(double));
}

/* The reference case, which is the one the comment above is about. */
static inline void nts_array_set_length_counted(NtsArray *a, double n,
                                                void (*release)(void *),
                                                bool foreign) {
  uint32_t length = a->header.length;
  nts_array_set_length_at(a, n, sizeof(void *));
  for (uint32_t at = a->header.length; at < length; at++) {
    if (foreign) {
      nts_call_foreign_release(release, NTS_ITEMS(a, void *)[at]);
    } else {
      release(NTS_ITEMS(a, void *)[at]);
    }
  }
}
void nts_array_set_length_ref(NtsArray *a, double n) {
  if (n > (double)a->header.length && n == nts_to_integer(n) &&
      n <= 4294967295.0) {
    nts_array_grow_holes(a, (uint32_t)n);
    return;
  }
  nts_array_set_length_counted(a, n, nts_uncount_managed, false);
}

/* The immortal sentinel a hole in an array of references holds, and the three
 * questions compiled code asks of an element read from a holey array. Not
 * allocated, counted or a collector candidate: its black color is fixed, as
 * `nts_undefined_reference`'s is. */
static const NtsDescriptor nts_desc_array_hole = {
    .kind = NTS_KIND_OBJECT, .size = sizeof(NtsHeader), .name = "array-hole"};
const NtsHeader nts_array_hole = {&nts_desc_array_hole, NTS_IMMORTAL, NTS_BLACK,
                                  0u};

bool nts_array_hole_is(const void *element) {
  return element == (const void *)&nts_array_hole;
}

void *nts_array_hole_read(void *element) {
  return element == (void *)&nts_array_hole ? NULL : element;
}

/* A read whose type excludes `undefined` found a hole. The compiler folded
 * that read's uses on the type's word, so answering `undefined` here would
 * reach a test already decided false or a field read through nothing: stopped
 * by name instead, as a read out of range is. */
void *nts_array_hole_checked(void *element) {
  if (element == (void *)&nts_array_hole) {
    fprintf(stderr, NTS_REFUSED "a read of an array hole where the element "
                                "type excludes `undefined`\n");
    abort();
  }
  return element;
}

void nts_array_dense(const NtsArray *array) {
  if (array != NULL && (array->header.flags & NTS_ARRAY_HOLEY) != 0u) {
    fprintf(stderr, NTS_REFUSED "an array with holes reaching an operation "
                                "that does not know them\n");
    abort();
  }
}

void nts_array_holes_carried(NtsArray *to, const NtsArray *from) {
  if (to != NULL && from != NULL) {
    to->header.flags |= from->header.flags & NTS_ARRAY_HOLEY;
  }
}

/* A copy made by iterating (a spread, `Array.from`, a rest element) reads each
 * hole as `undefined`, which an element type that admits it holds as the null
 * pointer: the copy's holes become nulls, and the copy is packed. */
void nts_array_holes_filled(NtsArray *array) {
  if (array == NULL || (array->header.flags & NTS_ARRAY_HOLEY) == 0u) {
    return;
  }
  void **items = NTS_ITEMS(array, void *);
  for (uint32_t at = 0; at < array->header.length; at++) {
    if (items[at] == NTS_ARRAY_HOLE) {
      items[at] = NULL;
    }
  }
  array->header.flags &= ~NTS_ARRAY_HOLEY;
}

/* The same of a tagged value (`nts_array_is_value_hole`), whose hole is an
 * `undefined` with a mark in the payload `undefined` leaves zero. */
static void nts_array_put_holes(NtsArray *a, uint32_t from) {
  NtsValue hole = nts_value_of_undefined();
  hole.payload = (uintptr_t)&nts_array_hole;
  for (uint32_t at = from; at < a->header.length; at++) {
    NTS_ITEMS(a, NtsValue)[at] = hole;
  }
}

void nts_array_holes_made_value(NtsArray *array) {
  nts_array_put_holes(array, 0u);
}

void nts_array_hole_put_value(NtsArray *array, double index) {
  NtsValue hole = nts_value_of_undefined();
  hole.payload = (uintptr_t)&nts_array_hole;
  NTS_ITEMS(array, NtsValue)[(uint32_t)index] = hole;
}

bool nts_array_hole_at_value(const NtsArray *array, double index) {
  return index >= (double)array->header.length ||
         nts_array_is_value_hole(
             nts_value_load(&NTS_ITEMS(array, NtsValue)[(uint32_t)index]));
}

double nts_array_present_from_value(const NtsArray *array, double index,
                                    double step) {
  double length = (double)array->header.length;
  while (index >= 0.0 && index < length) {
    if (!nts_array_hole_at_value(array, index)) {
      return index;
    }
    index += step;
  }
  return length;
}

/* An operation reached a missing element that its result has no slot for: `map`
 * into an array of references, or into one a host reads. */
void nts_array_hole_checked_value(const NtsArray *array, double index) {
  if (nts_array_hole_at_value(array, index)) {
    fprintf(stderr,
            NTS_REFUSED "no element at %u, which this operation has "
                        "no answer for\n",
            (uint32_t)index);
    abort();
  }
}

void nts_array_dense_value(const NtsArray *array) {
  for (uint32_t at = 0; at < array->header.length; at++) {
    nts_array_hole_checked_value(array, (double)at);
  }
}

void nts_array_holes_filled_value(NtsArray *array) {
  NtsValue *items = NTS_ITEMS(array, NtsValue);
  for (uint32_t at = 0; at < array->header.length; at++) {
    items[at] = nts_array_hole_read_value(nts_value_load(&items[at]));
  }
}

bool nts_array_has_index_value(const NtsArray *array, double index) {
  return index >= 0.0 && index < (double)array->header.length &&
         index == (double)(uint32_t)index &&
         !nts_array_hole_at_value(array, index);
}

void nts_array_set_length_foreign(NtsArray *a, double n) {
  nts_array_set_length_counted(a, n, nts_array_family(a)->release, true);
}

/* And the tagged case, where only some of the dropped slots hold a reference
 * and the tag is what says which. */
void nts_array_set_length_value(NtsArray *a, double n) {
  uint32_t length = a->header.length;
  if (n > (double)length && n == nts_to_integer(n) && n <= 4294967295.0) {
    nts_array_reserve_length(a, (uint32_t)n);
    a->header.length = (uint32_t)n;
    nts_array_put_holes(a, length);
    return;
  }
  nts_array_set_length_at(a, n, sizeof(NtsValue));
  for (uint32_t at = a->header.length; at < length; at++) {
    nts_value_release(nts_value_load(&NTS_ITEMS(a, NtsValue)[at]));
  }
}

NtsArray *nts_array_splice(NtsArray *a, double start, double count) {
  return nts_array_splice_at(a, start, count, sizeof(double));
}

NtsArray *nts_array_splice_bool(NtsArray *a, double start, double count) {
  return nts_array_splice_at(a, start, count, sizeof(bool));
}

NtsArray *nts_array_splice_ref(NtsArray *a, double start, double count) {
  return nts_array_splice_at(a, start, count, sizeof(void *));
}

NtsArray *nts_array_splice_value(NtsArray *a, double start, double count) {
  return nts_array_splice_at(a, start, count, sizeof(NtsValue));
}

/* A run of `count` empty slots at `at`, which clamps as `splice`'s start does.
 * The slots are zeroed: a null reference, an `undefined`. So a store into one
 * gives nothing up, and a walk that met one would read no stale element. */
static double nts_array_open_at(NtsArray *a, double at, double count,
                                size_t width) {
  uint32_t length = a->header.length;
  uint32_t from = nts_str_clamp(at, length, 1);
  uint32_t room = (uint32_t)count;
  nts_array_reserve_length(a, length + room);
  unsigned char *slot = (unsigned char *)a->elements + (size_t)from * width;
  memmove(slot + (size_t)room * width, slot, (size_t)(length - from) * width);
  memset(slot, 0, (size_t)room * width);
  a->header.length = length + room;
  return (double)from;
}

double nts_array_open(NtsArray *a, double at, double count) {
  return nts_array_open_at(a, at, count, sizeof(double));
}

double nts_array_open_bool(NtsArray *a, double at, double count) {
  return nts_array_open_at(a, at, count, sizeof(bool));
}

double nts_array_open_ref(NtsArray *a, double at, double count) {
  return nts_array_open_at(a, at, count, sizeof(void *));
}

double nts_array_open_value(NtsArray *a, double at, double count) {
  return nts_array_open_at(a, at, count, sizeof(NtsValue));
}

/* `push` on an array whose elements are erased. See the header for what
 * `_value` means here, and for the three members of this family that are named
 * for their result instead. */
double nts_array_push_value(NtsArray *a, NtsValue value) {
  nts_array_reserve(a);
  NTS_ITEMS(a, NtsValue)[a->header.length] = value;
  a->header.length++;
  return (double)a->header.length;
}

/* `nts_array_push_value` on an array a cohort's region made: it grows
 * there. */
double nts_array_push_value_in(NtsHeader *box, NtsArray *a, NtsValue value) {
  nts_array_reserve_in(box, a);
  NTS_ITEMS(a, NtsValue)[a->header.length] = value;
  a->header.length++;
  return (double)a->header.length;
}

/* `xs.concat(ys)`, one argument.
 *
 * Uninitialized, like `slice` and `splice` beside it: every slot of the result
 * is written by the copies below, so zeroing it first is a `memset` of the
 * whole answer thrown away. That claim is checked rather than argued --
 * `NTS_POISON` fills an uninitialized allocation with a pattern that is not
 * zero, and the example suite agrees with node under it.
 *
 * JavaScript's `concat` takes any number of them and *spreads* the ones that
 * are arrays while appending the ones that are not, which is two questions --
 * how many, and is each one an array -- that the checker can answer and this
 * cannot. One array argument is the shape worth having a helper for; the rest
 * is refused by name rather than answered wrongly. */
/* Append every element of `src` to `dst`, which is what a spread inside a
 * larger array literal does.
 *
 * `[...a, x, ...b]` sums the lengths before it allocates, so `dst` already has
 * the room and `nts_array_push` never reallocates -- the same shape `filter`
 * uses. The reference form retains, because both arrays hold the element
 * afterwards, and then pushes through the consuming helper. */
void nts_array_extend(NtsArray *dst, const NtsArray *src) {
  const double *items = nts_numbers(src);
  for (uint32_t at = 0; at < src->header.length; at++) {
    nts_array_push(dst, items[at]);
  }
}

void nts_array_extend_bool(NtsArray *dst, const NtsArray *src) {
  const bool *items = NTS_ITEMS(src, bool);
  for (uint32_t at = 0; at < src->header.length; at++) {
    nts_array_push_bool(dst, items[at]);
  }
}

void nts_array_extend_value(NtsArray *dst, const NtsArray *src) {
  const NtsValue *items = NTS_ITEMS(src, NtsValue);
  for (uint32_t at = 0; at < src->header.length; at++) {
    NtsValue element = nts_value_load(&items[at]);
    nts_value_retain(element);
    nts_array_push_value(dst, element);
  }
}

static inline void nts_array_extend_counted(NtsArray *dst, const NtsArray *src,
                                            void *(*retain)(void *)) {
  void *const *items = NTS_ITEMS(src, void *);
  for (uint32_t at = 0; at < src->header.length; at++) {
    nts_array_push_ref(dst, retain(items[at]));
  }
}
void nts_array_extend_ref(NtsArray *dst, const NtsArray *src) {
  nts_array_extend_counted(dst, src, nts_count_managed);
}
void nts_array_extend_foreign(NtsArray *dst, const NtsArray *src) {
  nts_array_extend_counted(dst, src, nts_array_family(src)->retain);
}

/* Uncounted elements, whatever their width: bytes. Inlined into each width's
 * helper, as `nts_array_splice_at` is. */
static inline __attribute__((always_inline)) NtsArray *
nts_array_concat_plain(const NtsArray *a, const NtsArray *b, size_t width) {
  uint32_t total = a->header.length + b->header.length;
  NtsArray *out =
      nts_array_new_uninitialized(a->header.descriptor, (double)total);
  unsigned char *into = (unsigned char *)out->elements;
  memcpy(into, a->elements, (size_t)a->header.length * width);
  memcpy(into + (size_t)a->header.length * width, b->elements,
         (size_t)b->header.length * width);
  return out;
}
NtsArray *nts_array_concat(const NtsArray *a, const NtsArray *b) {
  return nts_array_concat_plain(a, b, sizeof(double));
}
NtsArray *nts_array_concat_bool(const NtsArray *a, const NtsArray *b) {
  return nts_array_concat_plain(a, b, sizeof(bool));
}

/* The same, and each element is a reference the new array now holds too -- so
 * unlike `splice`, which *moves* them, this one retains. */
static inline NtsArray *nts_array_concat_counted(const NtsArray *a,
                                                 const NtsArray *b,
                                                 void *(*retain)(void *)) {
  uint32_t total = a->header.length + b->header.length;
  NtsArray *out =
      nts_array_new_uninitialized(a->header.descriptor, (double)total);
  void **into = NTS_ITEMS(out, void *);
  void *const *first = NTS_ITEMS(a, void *);
  void *const *second = NTS_ITEMS(b, void *);
  for (uint32_t at = 0; at < a->header.length; at++) {
    into[at] = retain(first[at]);
  }
  for (uint32_t at = 0; at < b->header.length; at++) {
    into[a->header.length + at] = retain(second[at]);
  }
  return out;
}
NtsArray *nts_array_concat_ref(const NtsArray *a, const NtsArray *b) {
  return nts_array_concat_counted(a, b, nts_count_managed);
}
NtsArray *nts_array_concat_foreign(const NtsArray *a, const NtsArray *b) {
  return nts_array_concat_counted(a, b, nts_array_family(a)->retain);
}

/* The same again, for an array whose elements carry their own tag.
 *
 * `NtsValue` is sixteen bytes and only *sometimes* a reference, so neither of
 * the two above can copy one: the double form reads eight and the reference
 * form retains a payload that may be a number. This retains exactly the
 * elements whose tag says they are references, which is the rule
 * `nts_array_element` already follows for reading one.
 *
 * Reached by a spread into a rest parameter of `unknown[]` --
 * `this.emit(EventEmitter.errorMonitor, ...args)` is the one in `runtime/node`,
 * and it is under `EventEmitter#on` and therefore under `http.createServer`. */
NtsArray *nts_array_concat_value(const NtsArray *a, const NtsArray *b) {
  uint32_t total = a->header.length + b->header.length;
  NtsArray *out =
      nts_array_new_uninitialized(a->header.descriptor, (double)total);
  NtsValue *into = NTS_ITEMS(out, NtsValue);
  const NtsValue *first = NTS_ITEMS(a, NtsValue);
  const NtsValue *second = NTS_ITEMS(b, NtsValue);
  for (uint32_t at = 0; at < a->header.length; at++) {
    into[at] = first[at];
  }
  for (uint32_t at = 0; at < b->header.length; at++) {
    into[a->header.length + at] = second[at];
  }
  /* Each copy owns what it holds, a handle included: the result's death
   * gives each one back (`nts_release_foreign`). Only one lane finds this
   * function's bugs: on 2026-09-26 lowering refused `xs.concat(ys)` on an
   * `unknown[]` for the C product (NTS1001) while the LLVM product of the same
   * program reached here. */
  for (uint32_t at = 0; at < total; at++) {
    nts_value_retain(nts_value_load(&into[at]));
  }
  return out;
}

/* `[first, ...rest] = xs` over an `unknown[]` -- a rest element is a slice --
 * and the `_value` width of the family above. `nts_array_slice` copied eight
 * bytes an element at eight-byte offsets, so `rest` held halves of sixteen-byte
 * values: tags read from payloads, and payloads a later release would follow
 * (the Wasm lane's test262 parity run found it, and declined the same call by
 * name). Each copy owns what it holds, as `nts_array_concat_value`'s do. */
NtsArray *nts_array_slice_value(const NtsArray *a, double from, double to) {
  uint32_t start = nts_str_clamp(from, a->header.length, 1);
  uint32_t end = nts_str_clamp(to, a->header.length, 1);
  uint32_t count = end > start ? end - start : 0u;
  NtsArray *out =
      nts_array_new_uninitialized(a->header.descriptor, (double)count);
  const NtsValue *items = NTS_ITEMS(a, NtsValue);
  NtsValue *into = NTS_ITEMS(out, NtsValue);
  for (uint32_t at = 0; at < count; at++) {
    NtsValue value = nts_value_load(&items[start + at]);
    into[at] = value;
    nts_value_retain(value);
  }
  return out;
}

static inline __attribute__((always_inline)) NtsArray *
nts_array_slice_plain(const NtsArray *a, double from, double to, size_t width) {
  /* Negative counts from the end, as `String.prototype.slice` does. */
  uint32_t start = nts_str_clamp(from, a->header.length, 1);
  uint32_t end = nts_str_clamp(to, a->header.length, 1);
  uint32_t count = end > start ? end - start : 0u;
  NtsArray *out =
      nts_array_new_uninitialized(a->header.descriptor, (double)count);
  if (count != 0) {
    memcpy(out->elements,
           (const unsigned char *)a->elements + (size_t)start * width,
           (size_t)count * width);
  }
  return out;
}
NtsArray *nts_array_slice(const NtsArray *a, double from, double to) {
  return nts_array_slice_plain(a, from, to, sizeof(double));
}
NtsArray *nts_array_slice_bool(const NtsArray *a, double from, double to) {
  return nts_array_slice_plain(a, from, to, sizeof(bool));
}
