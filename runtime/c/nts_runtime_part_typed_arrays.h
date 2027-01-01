/* Typed arrays. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Typed-array views.
 *
 * A view holds its *buffer* rather than a raw pointer, and reads the bytes
 * through it on every access. That costs one load and buys the two things a
 * raw pointer cannot have: detachment is observable, because `transfer` frees
 * the block and leaves null; and a tracking view follows `resize`, because the
 * length is computed from the buffer it can still see.
 *
 * One reference each way is enough. The view owns the buffer; the buffer knows
 * nothing about its views, which is why a buffer can be viewed at several
 * widths at once without keeping a list. */
static const NtsViewDescriptor nts_desc_view = {
    .descriptor =
        {
            .kind = NTS_KIND_VIEW,
            .size = (uint32_t)sizeof(NtsView),
            .references = 1u,
            .cyclic = 1u,
            /* One reference, at offset zero: the buffer. Cyclic because a view
             * is an ordinary managed object and a program may put one in a
             * cycle. */
            .offsets = (const uint32_t[]){(uint32_t)offsetof(NtsView, buffer)},
            .name = "TypedArray",
            .element = NTS_ARRAY_UNKNOWN,
            .to_string = nts_view_to_string,
        },
    /* A builtin typed array's species is its own kind: the same view. */
    .species = NULL,
};

static const NtsBigIntViewDescriptor nts_desc_bigint_view = {
    .view.descriptor =
        {
            .kind = NTS_KIND_VIEW,
            .size = (uint32_t)sizeof(NtsView),
            .references = 1u,
            .cyclic = 1u,
            .offsets = (const uint32_t[]){(uint32_t)offsetof(NtsView, buffer)},
            .name = "TypedArray",
            .element = NTS_ARRAY_UNKNOWN,
            .to_string = nts_bigint_view_to_string,
        },
    .element = nts_bigint_view_element,
};

NtsView *nts_bigint_view_new(NtsBuffer *buffer, double byte_offset,
                             double length, double kind, bool tracking) {
  NtsView *view = nts_view_new(buffer, byte_offset, length, kind, tracking);
  if (view) {
    view->header.descriptor = &nts_desc_bigint_view.view.descriptor;
  }
  return view;
}

NtsString *nts_bigint_view_to_string(NtsHeader *object) {
  NtsString *separator = nts_string_from_utf8(",", 1);
  NtsString *result = nts_bigint_view_join_bounded((const NtsView *)object,
                                                   separator, NTS_STRING_LIMIT);
  nts_release(separator);
  return result;
}

/* Beside the descriptor it compares against, rather than with the other
 * `nts_is_*` helpers: a file-scope `static const` has no forward declaration
 * here, so the test has to sit below the thing it tests for. */
/* `ArrayBuffer.isView(x)`.
 *
 * True for every typed array *and* for a `DataView`, which is the one place
 * those two are one answer -- `instanceof` separates them and this does not.
 * So it is the descriptor's kind or one comparison: `NTS_KIND_VIEW` covers the
 * typed arrays, which share a struct and differ in how their bytes are
 * read, and every class extending one, whose descriptor is the program's; and
 * `nts_desc_dataview` is the separate descriptor for `DataView`.
 *
 * Not `nts_is_view_kind` with a wildcard, because there is no element kind
 * that means "any" and inventing one would put a value in the view's `kind`
 * field that no view has. */
bool nts_value_is_view(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  if (object == NULL) {
    return false;
  }
  return object->descriptor->kind == NTS_KIND_VIEW ||
         object->descriptor == &nts_desc_dataview;
}

/* `value instanceof DataView`.
 *
 * A `DataView` is not a class here for the reason a typed array is not: it has
 * one struct and one descriptor, so there is no per-class layout for the class
 * search to find, and the runtime answers it instead. Unlike a view it needs no
 * kind beside the descriptor -- there is only one `DataView`. */
/* `value instanceof Date`.
 *
 * The same descriptor comparison, and a `Date` is a class here no more than a
 * `DataView` is: one struct, one descriptor, and its whole contents are the
 * time value the specification names. */
/* `value instanceof Map` and `instanceof Set`.
 *
 * One struct serves both -- a Set is a Map that holds no values -- so the
 * descriptor alone cannot tell them apart and a value column is the whole of
 * the difference. Written as one predicate and its negation rather than two
 * independent tests, because two could drift into both answering true, which is
 * a wrong answer rather than a refusal.
 *
 * The JVM lane's `NtsMap` had exactly that bug until tonight: `newMap` and
 * `newSet` both returned a bare `NtsMap` and dropped the kind they were handed,
 * so a Set was a Map and nothing had ever asked which. */
static bool nts_is_map_like(NtsValue value, bool holds_values) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  /* The map's own descriptor and not the kind: a table (`nts_desc_table`)
   * shares a map's storage and kind and is not one, so `Object.create(null)
   * instanceof Map` is false. */
  if (!object || object->descriptor != &nts_desc_map) {
    return false;
  }
  return !nts_map_is_set((const NtsMap *)object) == holds_values;
}

bool nts_is_map(NtsValue value) { return nts_is_map_like(value, true); }

bool nts_is_set(NtsValue value) { return nts_is_map_like(value, false); }

bool nts_is_table(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  return object && object->descriptor == &nts_desc_table;
}

bool nts_is_tagged_array(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  if (!object || object->descriptor->kind != NTS_KIND_ARRAY ||
      !object->descriptor->erased || !object->length) {
    return false;
  }
  uint32_t tag;
  memcpy(&tag, ((const NtsArray *)object)->elements, sizeof tag);
  return tag != NTS_TAG_UNDEFINED && tag <= NTS_TAG_NULL;
}

bool nts_is_date(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  return object && object->descriptor == &nts_desc_date;
}

bool nts_is_regexp(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value)))
    return false;
  const NtsHeader *object = nts_value_reference(value);
  return object && object->descriptor == &nts_desc_regexp;
}

bool nts_is_data_view(NtsValue value) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  return object && object->descriptor == &nts_desc_dataview;
}

bool nts_is_view_kind(NtsValue value, double kind) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  if (!object || object->descriptor->kind != NTS_KIND_VIEW) {
    return false;
  }
  return ((const NtsView *)object)->kind == (uint8_t)kind;
}

bool nts_is_bigint_view_kind(NtsValue value, double kind) {
  return nts_is_view_kind(value, kind);
}

/* Bytes per element, from the kind. One place, so a width and a kind cannot
 * disagree about the same view. */
static uint8_t nts_element_width(uint8_t kind) {
  switch (kind) {
  case NTS_ELEMENT_I8:
  case NTS_ELEMENT_U8:
  case NTS_ELEMENT_U8_CLAMPED:
    return 1u;
  case NTS_ELEMENT_I16:
  case NTS_ELEMENT_U16:
    return 2u;
  case NTS_ELEMENT_I32:
  case NTS_ELEMENT_U32:
  case NTS_ELEMENT_F32:
    return 4u;
  default:
    return 8u;
  }
}

NtsView *nts_view_new(NtsBuffer *buffer, double byte_offset, double length,
                      double kind, bool tracking) {
  NtsView *view = (NtsView *)nts_alloc(sizeof(NtsView));
  view->header.descriptor = &nts_desc_view.descriptor;
  view->header.reserved = nts_fresh_count();
  view->header.flags = 0;
  view->header.length = 0;
  view->buffer = buffer;
  nts_retain((NtsHeader *)buffer);
  view->byte_offset = nts_buffer_index(byte_offset);
  view->length_ = nts_buffer_index(length);
  view->kind = (uint8_t)nts_buffer_index(kind);
  view->width = nts_element_width(view->kind);
  view->tracking = tracking;
  nts_note_allocation();
  return view;
}

double nts_view_get(const NtsView *view, double index) {
  const unsigned char *bytes = nts_view_bytes(view);
  if (!bytes || !(index >= 0) || index >= nts_view_length(view)) {
    /* Out of range is `undefined` in the language, which a `double` cannot
       carry -- the lowering answers that where it has an absence to put it.
       NaN here is the arithmetic identity of "no element", and every caller
       inside this file has already bounded its index. */
    return (double)NAN;
  }
  const unsigned char *at = bytes + (size_t)index * view->width;
  switch (view->kind) {
  case NTS_ELEMENT_I8: {
    int8_t value;
    memcpy(&value, at, 1);
    return value;
  }
  case NTS_ELEMENT_U8:
  case NTS_ELEMENT_U8_CLAMPED:
    return *at;
  case NTS_ELEMENT_I16: {
    int16_t value;
    memcpy(&value, at, 2);
    return value;
  }
  case NTS_ELEMENT_U16: {
    uint16_t value;
    memcpy(&value, at, 2);
    return value;
  }
  case NTS_ELEMENT_I32: {
    int32_t value;
    memcpy(&value, at, 4);
    return value;
  }
  case NTS_ELEMENT_U32: {
    uint32_t value;
    memcpy(&value, at, 4);
    return value;
  }
  case NTS_ELEMENT_F32: {
    float value;
    memcpy(&value, at, 4);
    return value;
  }
  default: {
    double value;
    memcpy(&value, at, 8);
    return value;
  }
  }
}

static inline uint8_t view_clamped_byte(double value) {
  /* Clamping, and the rounding is half-to-even rather than half-up: 0.5 is
     0 and 1.5 is 2. `Math.round` agrees with this on every input except the
     exact halves, which is why a pool without halves in it cannot tell the
     two rules apart. */
  uint8_t narrowed;
  if (!(value > 0)) {
    narrowed = 0u; /* NaN and everything at or below zero. */
  } else if (value >= 255.0) {
    narrowed = 255u;
  } else {
    /* Written out rather than `nearbyint`, which rounds by the *current*
       floating-point mode -- correct today and silently wrong for anyone
       who changes it. The rule is fixed by the language, so it is spelled
       here. */
    double below = floor(value);
    double fraction = value - below;
    double whole;
    if (fraction < 0.5) {
      whole = below;
    } else if (fraction > 0.5) {
      whole = below + 1.0;
    } else {
      whole = fmod(below, 2.0) == 0.0 ? below : below + 1.0;
    }
    narrowed = (uint8_t)whole;
  }
  return narrowed;
}

void nts_view_put(NtsView *view, double index, double value) {
  unsigned char *bytes = nts_view_bytes(view);
  if (!bytes || !(index >= 0) || index >= nts_view_length(view)) {
    return;
  }
  unsigned char *at = bytes + (size_t)index * view->width;
  switch (view->kind) {
  case NTS_ELEMENT_I8: {
    int8_t narrowed = nts_to_int8(value);
    memcpy(at, &narrowed, 1);
    return;
  }
  case NTS_ELEMENT_U8: {
    uint8_t narrowed = nts_to_uint8(value);
    memcpy(at, &narrowed, 1);
    return;
  }
  case NTS_ELEMENT_U8_CLAMPED: {
    uint8_t narrowed = view_clamped_byte(value);
    memcpy(at, &narrowed, 1);
    return;
  }
  case NTS_ELEMENT_I16: {
    int16_t narrowed = nts_to_int16(value);
    memcpy(at, &narrowed, 2);
    return;
  }
  case NTS_ELEMENT_U16: {
    uint16_t narrowed = nts_to_uint16(value);
    memcpy(at, &narrowed, 2);
    return;
  }
  case NTS_ELEMENT_I32: {
    int32_t narrowed = nts_to_int32(value);
    memcpy(at, &narrowed, 4);
    return;
  }
  case NTS_ELEMENT_U32: {
    uint32_t narrowed = nts_to_uint32(value);
    memcpy(at, &narrowed, 4);
    return;
  }
  case NTS_ELEMENT_F32: {
    float narrowed = (float)value;
    memcpy(at, &narrowed, 4);
    return;
  }
  default:
    memcpy(at, &value, 8);
    return;
  }
}

bool nts_view_out_of_bounds(const NtsView *view) {
  if (!view || !view->buffer || !view->buffer->bytes) {
    return true;
  }
  size_t bytes = view->buffer->length;
  return view->byte_offset > bytes ||
         (!view->tracking &&
          view->length_ * (size_t)view->width > bytes - view->byte_offset);
}

double nts_view_length(const NtsView *view) {
  if (!view || !view->buffer || !view->buffer->bytes) {
    return 0;
  }
  if (!view->tracking) {
    /* **A fixed-length view can go out of bounds, and an out-of-bounds view has
       length 0.** The stored length is what the view was cut to; whether it can
       still be read is a question about the buffer *now*.

       `new Uint8Array(buffer, 2, 2)` over a buffer shrunk to 3 bytes needs 4
       and has 3, so node answers 0 for its length and `undefined` for every
       element. Returning the stored length instead is the same failure the
       tracking branch below was written to avoid, on the other side of this
       `if`: right until the first resize and silently wrong afterwards.

       It is a **test, not a latch**. Grow the buffer back and the view is in
       bounds again -- measured in node, `cut.length` going 2, 0, 2 across
       `resize(0)` and `resize(8)` -- so this is computed on every read rather
       than recorded when the buffer shrinks. */
    size_t extent = view->byte_offset + view->length_ * (size_t)view->width;
    if (extent > view->buffer->length) {
      return 0;
    }
    return (double)view->length_;
  }
  /* Computed, so a view built without a length follows its buffer through
     `resize`. A stored length is right until the first resize and silently
     wrong afterwards, which is the failure a corpus finds twelve lines of. */
  size_t bytes = view->buffer->length;
  if (bytes <= view->byte_offset) {
    return 0;
  }
  return (double)((bytes - view->byte_offset) / view->width);
}

double nts_view_byte_length(const NtsView *view) {
  return nts_view_length(view) * (view ? (double)view->width : 0.0);
}

double nts_view_byte_offset(const NtsView *view) {
  return nts_view_out_of_bounds(view) ? 0.0 : (double)view->byte_offset;
}

NtsBuffer *nts_view_buffer(const NtsView *view) {
  if (!view) {
    return 0;
  }
  nts_retain((NtsHeader *)view->buffer);
  return view->buffer;
}

unsigned char *nts_view_bytes(const NtsView *view) {
  if (!view || !view->buffer || !view->buffer->bytes) {
    return 0;
  }
  return view->buffer->bytes + view->byte_offset;
}

unsigned char *nts_view_lend_bytes(const NtsView *view) {
  unsigned char *bytes = nts_view_bytes(view);
  if (bytes) {
    view->buffer->lent_to_c = true;
  }
  return bytes;
}

void nts_view_make_instance(NtsView *view, const NtsDescriptor *descriptor) {
  if (view) {
    view->header.descriptor = descriptor;
  }
}

NtsView *nts_view_subarray(const NtsView *view, double from, double to) {
  uint32_t length = (uint32_t)nts_view_length(view);
  uint32_t start = nts_str_clamp(from, length, 1);
  uint32_t end = nts_str_clamp(to, length, 1);
  uint32_t count = end > start ? end - start : 0u;
  /* The same buffer, offset further in. No copy, and no tracking: a subarray
     has the length it was cut to, which is why `new Uint8Array(buffer)` and
     `view.subarray(0)` behave differently on a later `resize`. */
  /* The KIND, not the width. `nts_view_new` derives the width from the kind
     and the two agree only for a one-byte element, so passing the width made a
     `Uint16Array`'s subarray claim to be a `Uint8ClampedArray`.

     Narrower than it looks, which is why it hid: indexed access is emitted
     from the *HIR* element type, so `window[0]` still reads two bytes at the
     right offset. What the runtime kind decides is `byteLength`, and the
     element conversions `set` and `copyWithin` go through -- so a wrong kind
     is a wrong byte length and a wrong cross-width `set`, and every read looks
     fine. It survived because the only subarray anything took was of a
     `Uint8Array`, where 1 and 1 are the same number. */
  NtsView *out = nts_view_new(
      view->buffer, (double)(view->byte_offset + (size_t)start * view->width),
      (double)count, (double)view->kind, false);
  /* Of the receiver's class: a class extending a typed array is its own
     species unless it says otherwise, and one that runs code for it is
     constructed by `nts_view_subarray_species` instead. */
  if (out) {
    out->header.descriptor = view->header.descriptor;
  }
  return out;
}

NtsView *nts_view_like(const NtsView *view, double count) {
  NtsBuffer *buffer = nts_buffer_new(count * (double)view->width);
  if (!buffer) {
    return 0;
  }
  NtsView *out = nts_view_new(buffer, 0.0, count, (double)view->kind, false);
  /* `nts_view_new` retained it, and this function is the only other owner. */
  nts_release((NtsHeader *)buffer);
  /* Of the receiver's class, as `nts_view_subarray`'s result is. */
  if (out) {
    out->header.descriptor = view->header.descriptor;
  }
  return out;
}

NtsView *nts_view_slice(const NtsView *view, double from, double to) {
  uint32_t length = (uint32_t)nts_view_length(view);
  uint32_t start = nts_str_clamp(from, length, 1);
  uint32_t end = nts_str_clamp(to, length, 1);
  uint32_t count = end > start ? end - start : 0u;
  NtsView *out = nts_view_like(view, (double)count);
  const unsigned char *source = nts_view_bytes(view);
  if (out && source && count) {
    memcpy(out->buffer->bytes, source + (size_t)start * view->width,
           (size_t)count * view->width);
  }
  return out;
}

/* # Sorting by value
 *
 * Each element becomes an unsigned key whose order is the element's, the keys
 * are sorted, and each becomes its element again. A signed integer's key is its
 * bits with the sign flipped. A float's is that too for a positive one, and all
 * its bits flipped for a negative one, so a larger magnitude sorts lower: this
 * puts `-0` before `+0`. NaNs go after the sortable keys, in their original
 * order and with their original bits. Another view can read those bits.
 *
 * The keys are sorted a byte at a time from the lowest, each pass stable, in
 * time proportional to the count. A byte every key agrees on is no pass. Each
 * byte of a key has 256 counters to sum whatever the count is, so the wider the
 * key, the longer the run that is cheaper to sort by insertion, which allocates
 * nothing. */
#define NTS_SORT_SHORT(type) (16u * sizeof(type))

typedef enum NtsSortOrder {
  NTS_SORT_UNSIGNED,
  NTS_SORT_SIGNED,
  NTS_SORT_FLOATING
} NtsSortOrder;

#define NTS_DEFINE_KEY_SORT(suffix, type, infinity)                            \
  static inline bool nts_sort_nan_##suffix(type bits) {                        \
    const type sign = (type)((type)1 << (sizeof(type) * 8u - 1u));             \
    return (type)(bits & (type)~sign) > (type)(infinity);                      \
  }                                                                            \
  static inline type nts_sort_key_##suffix(type bits, NtsSortOrder order) {    \
    const type sign = (type)((type)1 << (sizeof(type) * 8u - 1u));             \
    if (order == NTS_SORT_UNSIGNED) {                                          \
      return bits;                                                             \
    }                                                                          \
    if (order == NTS_SORT_SIGNED) {                                            \
      return (type)(bits ^ sign);                                              \
    }                                                                          \
    return (bits & sign) ? (type)~bits : (type)(bits ^ sign);                  \
  }                                                                            \
  static inline type nts_sort_element_##suffix(type key, NtsSortOrder order) { \
    const type sign = (type)((type)1 << (sizeof(type) * 8u - 1u));             \
    if (order == NTS_SORT_UNSIGNED) {                                          \
      return key;                                                              \
    }                                                                          \
    if (order == NTS_SORT_SIGNED || (key & sign)) {                            \
      return (type)(key ^ sign);                                               \
    }                                                                          \
    return (type)~key;                                                         \
  }                                                                            \
  static void nts_sort_insertion_##suffix(type *keys, size_t count) {          \
    for (size_t at = 1; at < count; at++) {                                    \
      type key = keys[at];                                                     \
      size_t hole = at;                                                        \
      while (hole > 0 && keys[hole - 1] > key) {                               \
        keys[hole] = keys[hole - 1];                                           \
        hole--;                                                                \
      }                                                                        \
      keys[hole] = key;                                                        \
    }                                                                          \
  }                                                                            \
  /* The sorted keys: in `keys` or in `spare`, whichever the last pass wrote.  \
   */                                                                          \
  static type *nts_sort_radix_##suffix(type *keys, type *spare,                \
                                       size_t count) {                         \
    uint32_t starts[sizeof(type)][256];                                        \
    memset(starts, 0, sizeof(starts));                                         \
    for (size_t at = 0; at < count; at++) {                                    \
      for (size_t byte = 0; byte < sizeof(type); byte++) {                     \
        starts[byte][(keys[at] >> (byte * 8u)) & 255u]++;                      \
      }                                                                        \
    }                                                                          \
    for (size_t byte = 0; byte < sizeof(type); byte++) {                       \
      uint32_t *start = starts[byte];                                          \
      if (start[(keys[0] >> (byte * 8u)) & 255u] == count) {                   \
        continue;                                                              \
      }                                                                        \
      uint32_t before = 0;                                                     \
      for (size_t digit = 0; digit < 256u; digit++) {                          \
        uint32_t here = start[digit];                                          \
        start[digit] = before;                                                 \
        before += here;                                                        \
      }                                                                        \
      for (size_t at = 0; at < count; at++) {                                  \
        spare[start[(keys[at] >> (byte * 8u)) & 255u]++] = keys[at];           \
      }                                                                        \
      type *sorted = spare;                                                    \
      spare = keys;                                                            \
      keys = sorted;                                                           \
    }                                                                          \
    return keys;                                                               \
  }                                                                            \
  /* False where the scratch could not be had, with the elements untouched. */ \
  static bool nts_sort_elements_##suffix(unsigned char *bytes, size_t count,   \
                                         NtsSortOrder order) {                 \
    type small[NTS_SORT_SHORT(type)];                                          \
    type *block = 0;                                                           \
    type *keys = small;                                                        \
    if (count > NTS_SORT_SHORT(type)) {                                        \
      block = (type *)nts_storage_alloc(count * 2u * sizeof(type));            \
      if (!block) {                                                            \
        return false;                                                          \
      }                                                                        \
      keys = block;                                                            \
    }                                                                          \
    size_t numeric = 0u;                                                       \
    size_t nan_start = count;                                                  \
    for (size_t at = 0; at < count; at++) {                                    \
      type bits;                                                               \
      memcpy(&bits, bytes + at * sizeof(type), sizeof(type));                  \
      if (order == NTS_SORT_FLOATING && nts_sort_nan_##suffix(bits)) {         \
        keys[--nan_start] = bits;                                              \
      } else {                                                                 \
        keys[numeric++] = nts_sort_key_##suffix(bits, order);                  \
      }                                                                        \
    }                                                                          \
    type *sorted = keys;                                                       \
    if (block) {                                                               \
      if (numeric > 1u) {                                                      \
        sorted = nts_sort_radix_##suffix(block, block + count, numeric);       \
      }                                                                        \
    } else {                                                                   \
      nts_sort_insertion_##suffix(keys, numeric);                              \
    }                                                                          \
    for (size_t at = 0; at < numeric; at++) {                                  \
      type bits = nts_sort_element_##suffix(sorted[at], order);                \
      memcpy(bytes + at * sizeof(type), &bits, sizeof(type));                  \
    }                                                                          \
    for (size_t at = numeric, source = count; at < count; at++) {              \
      type bits = keys[--source];                                              \
      memcpy(bytes + at * sizeof(type), &bits, sizeof(type));                  \
    }                                                                          \
    if (block) {                                                               \
      nts_storage_free(block);                                                 \
    }                                                                          \
    return true;                                                               \
  }

NTS_DEFINE_KEY_SORT(u16, uint16_t, UINT16_MAX)
NTS_DEFINE_KEY_SORT(u32, uint32_t, UINT32_C(0x7f800000))
NTS_DEFINE_KEY_SORT(u64, uint64_t, UINT64_C(0x7ff0000000000000))

/* One byte has 256 values, so counting them is the whole sort. `flip` is the
 * sign bit for the signed kind and nothing for the others. */
static void nts_sort_bytes(unsigned char *bytes, size_t count,
                           unsigned char flip) {
  size_t counts[256] = {0};
  for (size_t at = 0; at < count; at++) {
    counts[bytes[at] ^ flip]++;
  }
  for (size_t key = 0; key < 256u; key++) {
    memset(bytes, (int)(key ^ flip), counts[key]);
    bytes += counts[key];
  }
}

void nts_view_sort(NtsView *view) {
  size_t count = (size_t)nts_view_length(view);
  if (count < 2u) {
    return;
  }
  unsigned char *bytes = nts_view_bytes(view);
  bool sorted = true;
  switch (view->kind) {
  case NTS_ELEMENT_I8:
    nts_sort_bytes(bytes, count, 0x80u);
    break;
  case NTS_ELEMENT_U8:
  case NTS_ELEMENT_U8_CLAMPED:
    nts_sort_bytes(bytes, count, 0u);
    break;
  case NTS_ELEMENT_I16:
    sorted = nts_sort_elements_u16(bytes, count, NTS_SORT_SIGNED);
    break;
  case NTS_ELEMENT_U16:
    sorted = nts_sort_elements_u16(bytes, count, NTS_SORT_UNSIGNED);
    break;
  case NTS_ELEMENT_I32:
    sorted = nts_sort_elements_u32(bytes, count, NTS_SORT_SIGNED);
    break;
  case NTS_ELEMENT_U32:
    sorted = nts_sort_elements_u32(bytes, count, NTS_SORT_UNSIGNED);
    break;
  case NTS_ELEMENT_F32:
    sorted = nts_sort_elements_u32(bytes, count, NTS_SORT_FLOATING);
    break;
  default:
    sorted = nts_sort_elements_u64(bytes, count, NTS_SORT_FLOATING);
    break;
  }
  if (!sorted) {
    /* `sort` has no failure to answer with, and elements left in the order
       they were in would be a wrong answer. */
    fprintf(stderr, "nts: out of memory sorting a typed array\n");
    abort();
  }
}

NtsView *nts_view_from_bytes(const void *bytes, double length) {
  size_t count = (size_t)nts_buffer_index(length);
  if (bytes == NULL && count != 0) {
    fprintf(stderr,
            "nts: bytesFrom was given NULL and a length of %zu; "
            "a length with no bytes behind it is not an empty array\n",
            count);
    abort();
  }
  NtsBuffer *copy = nts_buffer_new((double)count);
  if (!copy) {
    return 0;
  }
  if (count) {
    memcpy(copy->bytes, bytes, count);
  }
  NtsView *out =
      nts_view_new(copy, 0.0, (double)count, (double)NTS_ELEMENT_U8, false);
  /* `nts_view_new` retained it, and this function is the only other owner. */
  nts_release((NtsHeader *)copy);
  return out;
}

NtsView *nts_view_from_elements(const void *elements, double count,
                                double kind) {
  size_t length = (size_t)nts_buffer_index(count);
  uint8_t element = (uint8_t)nts_buffer_index(kind);
  size_t bytes = length * nts_element_width(element);
  if (elements == NULL && length != 0) {
    fprintf(stderr,
            "nts: %zu elements were handed back at NULL; a count with no "
            "elements behind it is not an empty array\n",
            length);
    abort();
  }
  NtsBuffer *copy = nts_buffer_new((double)bytes);
  if (!copy) {
    return 0;
  }
  if (bytes) {
    memcpy(copy->bytes, elements, bytes);
  }
#ifdef NTS_NUMERIC_ERASED_VIEWS
  NtsView *out = nts_view_new(copy, 0.0, (double)length, kind, false);
#else
  NtsView *out =
      element == NTS_ELEMENT_I64 || element == NTS_ELEMENT_U64
          ? nts_bigint_view_new(copy, 0.0, (double)length, kind, false)
          : nts_view_new(copy, 0.0, (double)length, kind, false);
#endif
  /* The view retained the buffer, and this function is the only other owner. */
  nts_release((NtsHeader *)copy);
  return out;
}

void nts_view_copy_within(NtsView *view, double target, double from,
                          double to) {
  unsigned char *bytes = nts_view_bytes(view);
  if (!bytes) {
    return;
  }
  uint32_t length = (uint32_t)nts_view_length(view);
  uint32_t at = nts_str_clamp(target, length, 1);
  uint32_t start = nts_str_clamp(from, length, 1);
  uint32_t end = nts_str_clamp(to, length, 1);
  uint32_t count = end > start ? end - start : 0u;
  if (count > length - at) {
    count = length - at;
  }
  /* `memmove`, not a loop. `copyWithin(2, 0, 5)` reads bytes it has already
     written, and a forward loop is right on every non-overlapping range --
     which is every range a test contains unless someone wrote the overlapping
     one down. */
  memmove(bytes + (size_t)at * view->width, bytes + (size_t)start * view->width,
          (size_t)count * view->width);
}

double nts_value_number_or(NtsValue value, double fallback) {
  switch (nts_value_tag(value)) {
  case NTS_TAG_UNDEFINED:
  case NTS_TAG_NULL:
    return fallback;
  case NTS_TAG_NUMBER:
    return nts_value_number(value);
  case NTS_TAG_BOOLEAN:
    return nts_value_boolean(value) ? 1.0 : 0.0;
  default:
    return (double)NAN;
  }
}

void nts_view_fill(NtsView *view, double value, double from, double to) {
  if (!nts_view_bytes(view)) {
    return;
  }
  uint32_t length = (uint32_t)nts_view_length(view);
  uint32_t start = nts_str_clamp(from, length, 1);
  uint32_t end = nts_str_clamp(to, length, 1);
  for (uint32_t at = start; at < end; at++) {
    nts_view_put(view, (double)at, value);
  }
}

void nts_view_set(NtsView *view, const NtsView *source, double offset) {
  unsigned char *bytes = nts_view_bytes(view);
  const unsigned char *from = nts_view_bytes(source);
  if (!bytes || !from) {
    return;
  }
  size_t at = nts_buffer_index(offset);
  size_t count = (size_t)nts_view_length(source);
  size_t room = (size_t)nts_view_length(view);
  if (at >= room) {
    return;
  }
  if (count > room - at) {
    count = room - at;
  }
  if (view->kind == source->kind) {
    /* The same kind is byte-identical, so this is a move -- and `memmove`
       rather than `memcpy` for the reason `copyWithin` needs it: two views of
       one kind over one buffer can overlap. */
    memmove(bytes + at * view->width, from, count * source->width);
    return;
  }
  /* Different kinds convert *values*: `u16.set(u8Of([9, 10]))` writes the
     numbers 9 and 10 as sixteen-bit elements, and `f32.set(i32Of([3, 4]))`
     writes 3.0 and 4.0 rather than reinterpreting four bytes. A byte copy is
     right only when the kinds are identical, and wrong invisibly when the
     widths happen to match.

     Over one buffer the source has to be snapshotted, because a wider
     destination overwrites elements the loop has not read yet -- the case a
     same-width test cannot construct at all. */
  const NtsView *reading = source;
  NtsView *snapshot = 0;
  if (view->buffer == source->buffer) {
    snapshot = nts_view_slice(source, 0.0, (double)count);
    if (!snapshot) {
      return;
    }
    reading = snapshot;
  }
  for (size_t index = 0; index < count; index++) {
    nts_view_put(view, (double)(at + index),
                 nts_view_get(reading, (double)index));
  }
  if (snapshot) {
    nts_release((NtsHeader *)snapshot);
  }
}

/* Signed and unsigned bigint views share the same 64-bit slot. Signedness
 * matters only when interpreting a value, never when copying or storing it. */
static inline __int128 nts_bigint_view_slot(const unsigned char *at,
                                            bool signed_view) {
  uint64_t bits;
  memcpy(&bits, at, sizeof bits);
  return signed_view ? (__int128)(int64_t)bits : (__int128)bits;
}

NtsValue nts_bigint_view_element(const NtsView *view, double index) {
  if (!(index >= 0.0 && index < nts_view_length(view) &&
        index == trunc(index))) {
    return nts_value_of_undefined();
  }
  __int128 value = nts_bigint_view_slot(
      nts_view_bytes(view) + (size_t)index * 8u, view->kind == NTS_ELEMENT_I64);
  return nts_value_of_reference((NtsHeader *)nts_bigint_box(value),
                                NTS_TAG_BIGINT);
}

void nts_bigint_view_fill(NtsView *view, uint64_t bits, double from,
                          double to) {
  uint32_t length = (uint32_t)nts_view_length(view);
  if (length == 0) {
    return;
  }
  uint32_t start = nts_str_clamp(from, length, 1);
  uint32_t end = nts_str_clamp(to, length, 1);
  unsigned char *bytes = nts_view_bytes(view);
  for (uint32_t i = start; i < end; i++) {
    memcpy(bytes + (size_t)i * 8u, &bits, sizeof bits);
  }
}

void nts_bigint_view_copy(NtsView *view, const NtsView *source, double offset) {
  size_t count = (size_t)nts_view_length(source);
  if (count != 0) {
    /* Lowering has checked that the whole source fits. The two kinds'
       conversions are identical modulo 2^64, even if the windows overlap. */
    memmove(nts_view_bytes(view) + nts_buffer_index(offset) * 8u,
            nts_view_bytes(source), count * 8u);
  }
}

static inline void nts_sort_bigint_view(NtsView *view, NtsSortOrder order) {
  size_t count = (size_t)nts_view_length(view);
  if (count > 1u &&
      !nts_sort_elements_u64(nts_view_bytes(view), count, order)) {
    fprintf(stderr, "nts: out of memory sorting a typed array\n");
    abort();
  }
}

void nts_bigint_view_sort_signed(NtsView *view) {
  nts_sort_bigint_view(view, NTS_SORT_SIGNED);
}

void nts_bigint_view_sort_unsigned(NtsView *view) {
  nts_sort_bigint_view(view, NTS_SORT_UNSIGNED);
}

NtsString *nts_bigint_view_join_bounded(const NtsView *view,
                                        const NtsString *sep, uint32_t limit) {
  NTS_NOT_REFUSED(sep);
  const uint32_t count = (uint32_t)nts_view_length(view);
  const unsigned char *bytes = nts_view_bytes(view);
  const bool signed_view = view->kind == NTS_ELEMENT_I64;
  const bool wide = count > 1u && (sep->flags & NTS_TWO_BYTE) != 0;
  char digits[21];
  char *end = digits + sizeof digits;
  uint64_t total = count > 1u ? (uint64_t)sep->length * (count - 1u) : 0u;
  for (uint32_t i = 0; i < count && total <= limit; i++) {
    const char *start = nts_bigint_digits(
        end, nts_bigint_view_slot(bytes + (size_t)i * 8u, signed_view));
    total += (uint64_t)(end - start);
  }
  NtsString *result = nts_str_join_allocation(total, wide, limit);
  if (!result) {
    return NTS_REFUSED_STRING;
  }
  uint32_t offset = 0;
  for (uint32_t i = 0; i < count; i++) {
    if (i != 0) {
      nts_copy_units(result, offset, sep, wide);
      offset += sep->length;
    }
    const char *start = nts_bigint_digits(
        end, nts_bigint_view_slot(bytes + (size_t)i * 8u, signed_view));
    const uint32_t length = (uint32_t)(end - start);
    nts_join_put(result, offset, start, length, wide);
    offset += length;
  }
  return result;
}

uint8_t nts_to_uint8_clamped(double value) { return view_clamped_byte(value); }
