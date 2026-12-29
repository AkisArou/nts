/* Array join. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Copy one string's code units into another at an offset, at its width. */
static void nts_copy_units(NtsString *out, uint32_t offset,
                           const NtsString *from, int wide) {
  if (wide) {
    nts_widen(NTS_ELEMENTS(out, uint16_t) + offset, from);
  } else {
    memcpy(NTS_ELEMENTS(out, unsigned char) + offset,
           NTS_ELEMENTS(from, unsigned char), from->length);
  }
}

/* `join`, on an array whose elements are strings.
 *
 * Two passes, because a string is one allocation of a known length rather than
 * a builder: the first adds up the code units and asks whether any of them
 * needs two bytes, the second writes. Repeated `nts_concat` would reach the
 * same answer in quadratic time, leaving every intermediate behind.
 *
 * node writes an empty string for a `null` or `undefined` element, which a
 * `string[]` cannot hold -- and the compiler calls this only where the element
 * type says as much, so there is no absence to spell here. */
/* Defined with the number formatter further down, and used here: `join` is a
 * string operation and belongs beside the other one, while the digit loop
 * belongs beside `nts_number_to_string`. Moving either to satisfy C's ordering
 * would put one of them in the wrong chapter. */
__attribute__((always_inline)) static inline int nts_u32toa(char *buf,
                                                            uint32_t n);
static uint32_t nts_number_format(char *out, double x);

/* One element of a numeric `join`, formatted into `out` and its length
 * returned.
 *
 * `out` needs 32 bytes: the widest answer `nts_number_format` writes is 25
 * characters (`-0.000001` and seventeen digits). It is the formatter every
 * number sink shares, so a fraction is written in place here too, with no
 * string made and freed for it. */
static uint32_t nts_join_one(char *out, double x) {
  return nts_number_format(out, x);
}

/* Write `length` ASCII characters at `offset`, into either storage. */
static void nts_join_put(NtsString *out, uint32_t offset, const char *from,
                         uint32_t length, int wide) {
  if (wide) {
    uint16_t *into = NTS_ELEMENTS(out, uint16_t) + offset;
    for (uint32_t at = 0; at < length; at++) {
      into[at] = (uint16_t)(unsigned char)from[at];
    }
  } else {
    memcpy(NTS_ELEMENTS(out, unsigned char) + offset, from, length);
  }
}

/* Descriptor printing uses the storage check. A source join supplies its own
 * semantic limit, past which it answers the refused string, which the program
 * turns into a catchable RangeError. */
static inline NtsString *nts_str_join_allocation(uint64_t total, int wide,
                                                 uint32_t limit) {
  if (limit != UINT32_MAX && total > limit) {
    return NULL;
  }
  return nts_str_allocate_total(total, wide);
}

/* `join`, on an array of numbers.
 *
 * The same two passes `nts_array_join_str` takes and one difference that
 * decides the shape: an element has no length until it is formatted, so the
 * first pass formats to measure and the second formats again to write. Storing
 * the first pass's answers would be an allocation per element or a second
 * buffer as large as the result, and formatting an integer twice is a digit
 * loop twice.
 *
 * Narrow unless the *separator* is wide, because every character a number
 * formats to is ASCII. */
NtsString *nts_array_join_num_bounded(const NtsArray *a, const NtsString *sep,
                                      uint32_t limit) {
  NTS_NOT_REFUSED(sep);
  const double *items = NTS_ITEMS(a, const double);
  uint32_t count = a->header.length;
  char scratch[32];
  uint64_t total = count > 1u ? (uint64_t)sep->length * (count - 1u) : 0u;
  for (uint32_t at = 0; at < count; at++) {
    total += nts_join_one(scratch, items[at]);
  }
  int wide = count > 1u && (sep->flags & NTS_TWO_BYTE) != 0;
  NtsString *out = nts_str_join_allocation(total, wide, limit);
  if (!out) {
    return NTS_REFUSED_STRING;
  }
  uint32_t written = 0;
  for (uint32_t at = 0; at < count; at++) {
    if (at != 0) {
      nts_copy_units(out, written, sep, wide);
      written += sep->length;
    }
    uint32_t length = nts_join_one(scratch, items[at]);
    nts_join_put(out, written, scratch, length, wide);
    written += length;
  }
  return out;
}

NtsString *nts_array_join_num(const NtsArray *a, const NtsString *sep) {
  NTS_NOT_REFUSED(sep);
  return nts_array_join_num_bounded(a, sep, UINT32_MAX);
}

/* The same over a view, which differs only in how an element is read: a view
 * has an element width and an offset into a buffer, so `nts_view_get` is the
 * one place that knows how to fetch one. */
NtsString *nts_view_join_bounded(const NtsView *view, const NtsString *sep,
                                 uint32_t limit) {
  NTS_NOT_REFUSED(sep);
  uint32_t count = (uint32_t)nts_view_length(view);
  char scratch[32];
  uint64_t total = count > 1u ? (uint64_t)sep->length * (count - 1u) : 0u;
  for (uint32_t at = 0; at < count; at++) {
    total += nts_join_one(scratch, nts_view_get(view, (double)at));
  }
  int wide = count > 1u && (sep->flags & NTS_TWO_BYTE) != 0;
  NtsString *out = nts_str_join_allocation(total, wide, limit);
  if (!out) {
    return NTS_REFUSED_STRING;
  }
  uint32_t written = 0;
  for (uint32_t at = 0; at < count; at++) {
    if (at != 0) {
      nts_copy_units(out, written, sep, wide);
      written += sep->length;
    }
    uint32_t length = nts_join_one(scratch, nts_view_get(view, (double)at));
    nts_join_put(out, written, scratch, length, wide);
    written += length;
  }
  return out;
}

NtsString *nts_view_join(const NtsView *view, const NtsString *sep) {
  NTS_NOT_REFUSED(sep);
  return nts_view_join_bounded(view, sep, UINT32_MAX);
}

/* Advance a cursor in a fresh string of the chosen width. */
__attribute__((always_inline)) static inline unsigned char *
nts_join_copy_part(unsigned char *out, NtsUnits part, bool wide) {
  if (wide) {
    nts_widen_units((uint16_t *)out, part);
    return out + (size_t)part.length * 2u;
  }
  nts_copy_narrow_units(out, part.data, part.length);
  return out + part.length;
}

/* Instantiate one loop per output width, chosen before copying any part. */
__attribute__((always_inline)) static inline void
nts_array_join_str_fill(unsigned char *out, const NtsString *const *items,
                        uint32_t count, NtsUnits separator, bool wide) {
  for (uint32_t at = 0; at < count; at++) {
    if (at != 0) {
      out = nts_join_copy_part(out, separator, wide);
    }
    const NtsString *item = items[at];
    if (item != NULL) {
      out = nts_join_copy_part(out, nts_units(item), wide);
    }
  }
}

NtsString *nts_array_join_str_bounded(const NtsArray *a, const NtsString *sep,
                                      uint32_t limit) {
  NTS_NOT_REFUSED(sep);
  const NtsString *const *items = NTS_ITEMS(a, const NtsString *);
  const uint32_t count = a->header.length;
  const NtsUnits separator = count > 1u ? nts_units(sep) : (NtsUnits){0};
  uint64_t total = count > 1u ? (uint64_t)separator.length * (count - 1u) : 0u;
  bool wide = separator.wide;
  /* Holes, undefined and null contribute no units. Their separator positions
   * are still counted, so the fill emits one between every pair of slots. */
  for (uint32_t at = 0; at < count; at++) {
    const NtsString *item = items[at];
    if (item != NULL) {
      total += item->length;
      wide |= (item->flags & NTS_TWO_BYTE) != 0;
    }
  }
  NtsString *out = nts_str_join_allocation(total, wide, limit);
  if (!out) {
    return NTS_REFUSED_STRING;
  }
  unsigned char *units = (unsigned char *)out + NTS_STRING_UNITS;
  if (wide) {
    nts_array_join_str_fill(units, items, count, separator, true);
  } else {
    nts_array_join_str_fill(units, items, count, separator, false);
  }
  return out;
}

NtsString *nts_array_join_str(const NtsArray *a, const NtsString *sep) {
  NTS_NOT_REFUSED(sep);
  return nts_array_join_str_bounded(a, sep, UINT32_MAX);
}

/* `Array.prototype.join` over elements of any kind, `toString`'s comma being
 * one separator: `null` and
 * `undefined` contributing nothing and everything else its own text, so an
 * array inside an array is joined in turn. Each element is read as an erased
 * value (`nts_array_element`), the one reader that knows every element kind
 * and refuses one it does not.
 *
 * **A text past the limit is the refused string** (`NTS_STRING_LIMIT`), which
 * the conversion that asked for it throws on, and nothing is copied before
 * the total is known to fit. The total is counted in 64 bits, so no number of
 * long parts wraps it. Node tests it where it adds a part with text, its
 * separators included, and once at the end: a part with no text defers the
 * test, so the next element's printer still runs. An element's own refused
 * text (its printer's past the limit) refuses the array's at once.
 *
 * **An array that contains itself prints the inner occurrence as empty**, as
 * node does: its join keeps the arrays it is inside of on a stack, and this
 * one does the same rather than recursing until the stack runs out. */
#define NTS_JOIN_DEPTH 64u
static _Thread_local const NtsHeader *nts_joining[NTS_JOIN_DEPTH];
static _Thread_local uint32_t nts_joining_depth;

/* Give back the texts of the first `done` parts and leave the join. */
static void nts_array_text_abandon(NtsString **parts, uint32_t done) {
  for (uint32_t at = 0; at < done; at++) {
    nts_release((NtsHeader *)parts[at]);
  }
  nts_heap_free(parts);
  nts_joining[--nts_joining_depth] = NULL;
}

NtsString *nts_array_join_any(NtsHeader *object, const NtsString *separator) {
  NTS_NOT_REFUSED(separator);
  for (uint32_t at = 0; at < nts_joining_depth; at++) {
    if (nts_joining[at] == object) {
      return NTS_TEXT("");
    }
  }
  if (nts_joining_depth == NTS_JOIN_DEPTH) {
    fprintf(stderr,
            NTS_REFUSED "the text of an array nested more than %u "
                        "deep\n",
            NTS_JOIN_DEPTH);
    abort();
  }
  nts_joining[nts_joining_depth++] = object;
  uint32_t count = object->length;
  NtsValue array = nts_value_of_reference((NtsHeader *)object, NTS_TAG_OBJECT);
  NtsString **parts =
      count ? nts_side_heap_alloc(sizeof(NtsString *) * count) : NULL;
  if (count && !parts) {
    fprintf(stderr, NTS_REFUSED "out of memory joining an array\n");
    abort();
  }
  /* The parts' units so far; the separators are counted where tested. */
  uint64_t units = 0u;
  uint64_t between = separator->length;
  int wide = count > 1u && (separator->flags & NTS_TWO_BYTE) != 0;
  for (uint32_t at = 0; at < count; at++) {
    /* Either absence joins as nothing, so which one a null slot is does not
     * matter here. */
    NtsValue element = nts_array_element(array, (double)at, NTS_TAG_UNDEFINED);
    uint32_t tag = nts_value_tag(element);
    parts[at] = tag == NTS_TAG_UNDEFINED || tag == NTS_TAG_NULL
                    ? NTS_TEXT("")
                    : nts_value_to_string(element);
    nts_value_release(element);
    if (nts_raising()) {
      /* Only completed strings belong to this prefix. The failed call's
       * placeholder must never be read, and the outer language boundary owns
       * the pending payload. A foreign release during cleanup has its own
       * pending state through nts_call_foreign_release. */
      nts_array_text_abandon(parts, at);
      return NULL;
    }
    /* The refused string's length is one past the limit, so an element's
     * refusal passes it here too; it is immortal, and giving it back is
     * nothing. */
    units += parts[at]->length;
    if (parts[at]->length != 0u && units + at * between > NTS_STRING_LIMIT) {
      nts_array_text_abandon(parts, at + 1u);
      return NTS_REFUSED_STRING;
    }
    wide |= (parts[at]->flags & NTS_TWO_BYTE) != 0;
  }
  /* The separators after the last part with text, which node adds last. */
  uint64_t total = units + (count > 1u ? (count - 1u) * between : 0u);
  if (total > NTS_STRING_LIMIT) {
    nts_array_text_abandon(parts, count);
    return NTS_REFUSED_STRING;
  }
  /* One part is the whole text, owned already: no copy. */
  if (count == 1u) {
    NtsString *only = parts[0];
    nts_heap_free(parts);
    nts_joining[--nts_joining_depth] = NULL;
    return only;
  }
  NtsString *out = nts_str_build(NULL, (uint32_t)total, wide);
  uint32_t written = 0;
  for (uint32_t at = 0; at < count; at++) {
    if (at != 0) {
      nts_copy_units(out, written, separator, wide);
      written += separator->length;
    }
    nts_copy_units(out, written, parts[at], wide);
    written += parts[at]->length;
    nts_release(parts[at]);
  }
  nts_heap_free(parts);
  nts_joining[--nts_joining_depth] = NULL;
  return out;
}

NtsString *nts_array_to_string(NtsHeader *object) {
  NtsString *comma = NTS_TEXT(",");
  NtsString *text = nts_array_join_any(object, comma);
  nts_release((NtsHeader *)comma);
  return text;
}
