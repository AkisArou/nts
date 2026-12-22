/* Buffers. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* `ArrayBuffer`.
 *
 * No references, so nothing to trace and no cycle to take part in -- the same
 * shape as a date, over bytes instead of a double. Its own kind so that
 * `nts_free_storage` gives the block back; an object's kind would have leaked
 * every byte, which is precisely the bug `nts_free_storage` exists because of.
 *
 * `size` is the struct alone. The block is counted separately, where it is
 * taken and where it is given back, for the same reason a grown array's is. */
static const NtsDescriptor nts_desc_buffer = {
    .kind = NTS_KIND_BUFFER,
    .size = (uint32_t)sizeof(NtsBuffer),
    .name = "ArrayBuffer",
    .element = NTS_ARRAY_UNKNOWN,
    .to_string = nts_buffer_to_string,
};

/* A byte count, from a double the lowering has already made legal.
 *
 * `(size_t)value` is undefined for a negative, a NaN, or anything past the
 * type's range, and undefined here is not academic: `new ArrayBuffer(-0.5)` is
 * a legal empty buffer in the language, and casting it directly asked for
 * 9,223,372,036,854,775,808 bytes and aborted. The lowering guards what the
 * language *refuses* -- `-1.5` is a `RangeError` -- and what is left for this
 * to do is make the conversion of everything it allows defined.
 *
 * `!(value >= 1.0)` rather than `value < 1.0` so that NaN takes the zero
 * branch instead of falling through it. */
double nts_to_index(double value) {
  /* `!(value >= 1.0)` rather than `value < 1.0` so that NaN takes the zero
     branch instead of falling through it. Everything in `(-1, 1)` is zero
     after truncation, including `-0.5` and `-0.0`. */
  if (!(value >= 1.0)) {
    return 0.0;
  }
  return trunc(value);
}

static size_t nts_buffer_index(double value) {
  /* One rule, one place: the size and the comparison must agree about what a
     length *is*, and they disagreed once already. */
  return (size_t)nts_to_index(value);
}

/* One place, so the two constructors cannot disagree about what a buffer is.
 *
 * `reserved` is what the block holds and `length` is what the buffer says it
 * has; they differ only for a resizable buffer that has not been grown to its
 * maximum. Zeroed, because a fresh `ArrayBuffer` reads as zeroes and a caller
 * must never see what the allocator last put there. */
static NtsBuffer *nts_buffer_make(size_t length, size_t reserved,
                                  bool resizable) {
  /* The bytes first, so that a failure has nothing to undo. Allocating the
     struct first and bailing out afterwards leaks it and leaves `bytes_held`
     counting a buffer nobody can reach -- and `nts_live_bytes` reporting a
     program that failed cleanly as one that leaked.

     One byte for an empty buffer, so that the bytes pointer is null if and
     only if the buffer is detached. A zero-length `calloc` may return null,
     and a `new ArrayBuffer(0)` that reported itself detached would be wrong
     about the one state every accessor branches on. */
  unsigned char *bytes =
      (unsigned char *)nts_side_zeroed(reserved ? reserved : 1u);
  if (!bytes) {
    /* Null rather than abort, because node answers this with a `RangeError`
       and the lowering turns the null into one. A length the *language*
       refuses never arrives here; this is a length the language allows and
       the machine does not, which node reports as "Array buffer allocation
       failed" -- a different sentence from "Invalid array buffer length", on
       purpose. */
    return 0;
  }
  NtsBuffer *buffer = (NtsBuffer *)nts_alloc(sizeof(NtsBuffer));
  buffer->header.descriptor = &nts_desc_buffer;
  buffer->header.reserved = nts_fresh_count();
  buffer->header.flags = 0;
  buffer->header.length = 0;
  buffer->length = length;
  buffer->reserved_bytes = reserved;
  buffer->resizable = resizable;
  buffer->marked_as_untransferable = false;
  buffer->lent_to_c = false;
  buffer->bytes = bytes;
  nts_env->bytes_held += reserved;
  nts_note_allocation();
  /* The block, counted the way a grown array's is: taken here, given back in
   * `nts_free_storage`. */
  nts_note_allocation();
  return buffer;
}

NtsBuffer *nts_buffer_new(double byte_length) {
  size_t length = nts_buffer_index(byte_length);
  return nts_buffer_make(length, length, false);
}

NtsBuffer *nts_buffer_new_resizable(double byte_length,
                                    double max_byte_length) {
  /* The maximum is reserved now. See the note on `NtsBuffer`: it is what makes
   * the block's address stable, so a view never re-reads where the bytes are
   * and `resize` is an assignment. */
  return nts_buffer_make(nts_buffer_index(byte_length),
                         nts_buffer_index(max_byte_length), true);
}

double nts_buffer_byte_length(const NtsBuffer *buffer) {
  if (!buffer || !buffer->bytes) {
    return 0;
  }
  return (double)buffer->length;
}

double nts_buffer_max_byte_length(const NtsBuffer *buffer) {
  if (!buffer || !buffer->bytes) {
    return 0;
  }
  /* A fixed buffer answers with its own length, which is what the
   * specification says rather than a convenience: `maxByteLength` on a
   * non-resizable buffer is its `byteLength`. */
  return (double)buffer->reserved_bytes;
}

bool nts_buffer_resizable(const NtsBuffer *buffer) {
  return buffer && buffer->bytes && buffer->resizable;
}

bool nts_buffer_detached(const NtsBuffer *buffer) {
  return !buffer || !buffer->bytes;
}

void nts_buffer_mark_as_untransferable(NtsBuffer *buffer) {
  buffer->marked_as_untransferable = true;
}

bool nts_buffer_is_marked_as_untransferable(const NtsBuffer *buffer) {
  return buffer && buffer->marked_as_untransferable;
}

bool nts_buffer_has_detach_key(const NtsBuffer *buffer) {
  return buffer && (buffer->marked_as_untransferable || buffer->lent_to_c);
}

bool nts_buffer_is_lent_to_c(const NtsBuffer *buffer) {
  return buffer && buffer->lent_to_c;
}

NtsBuffer *nts_buffer_slice(const NtsBuffer *buffer, double from, double to) {
  /* `nts_str_clamp` is what every relative-index endpoint in this file uses,
     and a buffer's are the same rule: negative counts from the end. */
  uint32_t length = (uint32_t)nts_buffer_byte_length(buffer);
  uint32_t start = nts_str_clamp(from, length, 1);
  uint32_t end = nts_str_clamp(to, length, 1);
  size_t count = end > start ? (size_t)(end - start) : 0u;
  NtsBuffer *slice = nts_buffer_make(count, count, false);
  if (slice && count && buffer && buffer->bytes) {
    memcpy(slice->bytes, buffer->bytes + (size_t)start, count);
  }
  return slice;
}

void nts_buffer_resize(NtsBuffer *buffer, double byte_length) {
  if (!buffer || !buffer->bytes) {
    return;
  }
  size_t length = nts_buffer_index(byte_length);
  if (nts_buffer_is_lent_to_c(buffer) && length < buffer->length) {
    fprintf(stderr, "nts: cannot shrink an ArrayBuffer lent to C\n");
    abort();
  }
  /* Growth exposes bytes nobody wrote, and the specification says they are
   * zero. They were zero when the block was reserved, but a previous `resize`
   * down and up again would otherwise show what the shrunk region held. */
  if (length > buffer->length) {
    memset(buffer->bytes + buffer->length, 0, length - buffer->length);
  }
  buffer->length = length;
}

/* `DataView`.
 *
 * One reference -- the buffer -- so unlike `ArrayBuffer` this has an offset
 * table and takes part in reference counting. Not cyclic: a buffer holds no
 * references at all, so a view can never lead back to itself.
 *
 * `NTS_KIND_OBJECT` rather than a kind of its own, because a view owns no
 * separate block: the bytes belong to the buffer, and freeing a view frees the
 * struct and releases its reference. That is exactly what an object does. */
static const uint32_t nts_dataview_offsets[] = {
    (uint32_t)offsetof(NtsDataView, buffer),
};

static const NtsDescriptor nts_desc_dataview = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsDataView),
    .references = 1u,
    .offsets = nts_dataview_offsets,
    .name = "DataView",
    .element = NTS_ARRAY_UNKNOWN,
    .to_string = nts_dataview_to_string,
};

static NtsDataView *nts_dataview_make(NtsBuffer *buffer, double byte_offset,
                                      double byte_length, bool tracks) {
  NtsDataView *view = (NtsDataView *)nts_object_new(&nts_desc_dataview);
  if (!view) {
    return 0;
  }
  view->buffer = buffer;
  nts_retain((NtsHeader *)buffer);
  view->offset = nts_buffer_index(byte_offset);
  view->length = tracks ? 0u : nts_buffer_index(byte_length);
  view->tracks = tracks;
  return view;
}

NtsDataView *nts_dataview_over(NtsBuffer *buffer, double byte_offset) {
  return nts_dataview_make(buffer, byte_offset, 0.0, true);
}

NtsDataView *nts_dataview_part(NtsBuffer *buffer, double byte_offset,
                               double byte_length) {
  return nts_dataview_make(buffer, byte_offset, byte_length, false);
}

NtsBuffer *nts_dataview_buffer(const NtsDataView *view) {
  nts_retain((NtsHeader *)view->buffer);
  return view->buffer;
}

double nts_dataview_byte_offset(const NtsDataView *view) {
  return (double)view->offset;
}

bool nts_dataview_out_of_bounds(const NtsDataView *view) {
  const NtsBuffer *buffer = view->buffer;
  if (!buffer->bytes) {
    return true;
  }
  /* A fixed view needs its whole extent; a tracking one only its start. The
     two differ at offset 2 of a 3-byte buffer with length 2, which is out of
     bounds fixed and one byte long tracking. */
  size_t needed = view->offset + (view->tracks ? 0u : view->length);
  return needed > buffer->length;
}

/* Computed rather than stored.
 *
 * A tracking view over a buffer that has shrunk is shorter than it was -- a
 * stored length would be right until the first `resize` and wrong afterwards,
 * which a program without resizable buffers never reaches. A view out of
 * bounds is a `TypeError` the lowering raised before asking, so its answer
 * here is only defined, never observed: zero. */
double nts_dataview_byte_length(const NtsDataView *view) {
  if (nts_dataview_out_of_bounds(view)) {
    return 0.0;
  }
  if (!view->tracks) {
    return (double)view->length;
  }
  return (double)(view->buffer->length - view->offset);
}

/* One access, at an offset the lowering has already bounds-checked.
 *
 * Null for a detached buffer rather than a fault: the lowering checks the
 * *length*, which is zero once detached, so an access to a detached view is a
 * `RangeError` before it arrives here. This is the second answer to the same
 * question and it is here because the first one being wrong should not be
 * undefined behaviour. */
static unsigned char *nts_dataview_at(const NtsDataView *view, double at) {
  const NtsBuffer *buffer = view->buffer;
  if (!buffer->bytes) {
    return 0;
  }
  return buffer->bytes + view->offset + nts_buffer_index(at);
}

/* Assembled a byte at a time rather than by casting a pointer.
 *
 * A `DataView` access is legal at any offset -- `getFloat64(1)` is an ordinary
 * read in the language -- and a cast to `double *` at an odd address is
 * undefined in C and a fault on some machines. Byte assembly is correct at
 * every alignment and is what makes the unaligned case not a special case. */
static uint64_t nts_dataview_read(const unsigned char *from, unsigned width,
                                  bool little_endian) {
  uint64_t value = 0;
  unsigned i;
  for (i = 0; i < width; i++) {
    unsigned shift = little_endian ? i : (width - 1u - i);
    value |= (uint64_t)from[i] << (shift * 8u);
  }
  return value;
}

static void nts_dataview_write(unsigned char *into, unsigned width,
                               uint64_t value, bool little_endian) {
  unsigned i;
  for (i = 0; i < width; i++) {
    unsigned shift = little_endian ? i : (width - 1u - i);
    into[i] = (unsigned char)((value >> (shift * 8u)) & 0xffu);
  }
}

/* The one-byte pair, spelled out rather than macro-generated, because their
 * signatures differ: no byte order for a single byte. */
#define NTS_DATAVIEW_GET1(NAME, TYPE)                                          \
  double nts_dataview_get_##NAME(const NtsDataView *view, double at) {         \
    const unsigned char *from = nts_dataview_at(view, at);                     \
    return from ? (double)(TYPE) * from : 0.0;                                 \
  }

#define NTS_DATAVIEW_SET1(NAME)                                                \
  void nts_dataview_set_##NAME(NtsDataView *view, double at, double value) {   \
    unsigned char *into = nts_dataview_at(view, at);                           \
    if (into) {                                                                \
      *into = (unsigned char)nts_to_int32(value);                              \
    }                                                                          \
  }

NTS_DATAVIEW_GET1(int8, int8_t)
NTS_DATAVIEW_GET1(uint8, uint8_t)
NTS_DATAVIEW_SET1(int8)
NTS_DATAVIEW_SET1(uint8)

#define NTS_DATAVIEW_GET(NAME, WIDTH, TYPE)                                    \
  double nts_dataview_get_##NAME(const NtsDataView *view, double at,           \
                                 bool little_endian) {                         \
    const unsigned char *from = nts_dataview_at(view, at);                     \
    if (!from) {                                                               \
      return 0.0;                                                              \
    }                                                                          \
    return (double)(TYPE)nts_dataview_read(from, WIDTH, little_endian);        \
  }

NTS_DATAVIEW_GET(int16, 2u, int16_t)
NTS_DATAVIEW_GET(uint16, 2u, uint16_t)
NTS_DATAVIEW_GET(int32, 4u, int32_t)
NTS_DATAVIEW_GET(uint32, 4u, uint32_t)

/* The floats are not casts. The bits *are* the value, so they are copied
 * through `memcpy` -- type punning through a union or a pointer cast is
 * undefined, and a NaN read out of four bytes has a payload that a conversion
 * would canonicalise away. */
double nts_dataview_get_float32(const NtsDataView *view, double at,
                                bool little_endian) {
  const unsigned char *from = nts_dataview_at(view, at);
  float value;
  uint32_t bits;
  if (!from) {
    return 0.0;
  }
  bits = (uint32_t)nts_dataview_read(from, 4u, little_endian);
  memcpy(&value, &bits, sizeof value);
  return (double)value;
}

double nts_dataview_get_float64(const NtsDataView *view, double at,
                                bool little_endian) {
  const unsigned char *from = nts_dataview_at(view, at);
  double value;
  uint64_t bits;
  if (!from) {
    return 0.0;
  }
  bits = nts_dataview_read(from, 8u, little_endian);
  memcpy(&value, &bits, sizeof value);
  return value;
}

#define NTS_DATAVIEW_SET(NAME, WIDTH)                                          \
  void nts_dataview_set_##NAME(NtsDataView *view, double at, double value,     \
                               bool little_endian) {                           \
    unsigned char *into = nts_dataview_at(view, at);                           \
    if (!into) {                                                               \
      return;                                                                  \
    }                                                                          \
    nts_dataview_write(into, WIDTH, (uint64_t)(uint32_t)nts_to_int32(value),   \
                       little_endian);                                         \
  }

NTS_DATAVIEW_SET(int16, 2u)
NTS_DATAVIEW_SET(uint16, 2u)
NTS_DATAVIEW_SET(int32, 4u)
NTS_DATAVIEW_SET(uint32, 4u)

void nts_dataview_set_float32(NtsDataView *view, double at, double value,
                              bool little_endian) {
  unsigned char *into = nts_dataview_at(view, at);
  float narrowed = (float)value;
  uint32_t bits;
  if (!into) {
    return;
  }
  memcpy(&bits, &narrowed, sizeof bits);
  nts_dataview_write(into, 4u, bits, little_endian);
}

void nts_dataview_set_float64(NtsDataView *view, double at, double value,
                              bool little_endian) {
  unsigned char *into = nts_dataview_at(view, at);
  uint64_t bits;
  if (!into) {
    return;
  }
  memcpy(&bits, &value, sizeof bits);
  nts_dataview_write(into, 8u, bits, little_endian);
}

__int128 nts_dataview_get_bigint64(const NtsDataView *view, double at,
                                   bool little_endian) {
  const unsigned char *from = nts_dataview_at(view, at);
  if (!from) {
    return 0;
  }
  /* Through `int64_t` so the sign extends into the high half; the unsigned
     read below goes through `uint64_t` so it does not. That cast is the whole
     of the difference between the two accessors. */
  return (__int128)(int64_t)nts_dataview_read(from, 8u, little_endian);
}

__int128 nts_dataview_get_biguint64(const NtsDataView *view, double at,
                                    bool little_endian) {
  const unsigned char *from = nts_dataview_at(view, at);
  if (!from) {
    return 0;
  }
  return (__int128)(unsigned __int128)nts_dataview_read(from, 8u,
                                                        little_endian);
}

void nts_dataview_set_bigint64(NtsDataView *view, double at, __int128 value,
                               bool little_endian) {
  unsigned char *into = nts_dataview_at(view, at);
  if (into) {
    /* The low 64 bits, which is `BigInt.asIntN(64, v)` for the signed view and
       `asUintN` for the unsigned one -- the same bits either way. */
    nts_dataview_write(into, 8u, (uint64_t)value, little_endian);
  }
}

void nts_dataview_set_biguint64(NtsDataView *view, double at, __int128 value,
                                bool little_endian) {
  unsigned char *into = nts_dataview_at(view, at);
  if (into) {
    nts_dataview_write(into, 8u, (uint64_t)value, little_endian);
  }
}

NtsBuffer *nts_buffer_transfer(NtsBuffer *buffer, double byte_length,
                               bool fixed) {
  /* The language guard raises the catchable TypeError. A direct native
   * caller that violates its precondition must never detach a pooled slab,
   * nor return null and let the caller misreport an allocation RangeError. */
  if (nts_buffer_has_detach_key(buffer)) {
    fprintf(stderr, "nts: cannot transfer an ArrayBuffer %s\n",
            buffer->marked_as_untransferable ? "marked as untransferable"
                                             : "lent to C");
    abort();
  }
  size_t length = nts_buffer_index(byte_length);
  /* The old maximum carries over only from a resizable buffer to a resizable
   * one. A fixed buffer's reserved bytes are its length, and `transfer(n)` of
   * one is a fixed buffer of n bytes: reserving the old length there gave a
   * buffer reporting n bytes over a smaller block. */
  const bool resizable = !fixed && buffer && buffer->resizable;
  /* Past the maximum a resizable buffer keeps: null, which the caller raises
   * as the `RangeError` the language gives. */
  if (resizable && length > buffer->reserved_bytes) {
    return 0;
  }
  NtsBuffer *moved = nts_buffer_make(
      length, resizable ? buffer->reserved_bytes : length, resizable);
  if (moved && buffer && buffer->bytes) {
    size_t carried = buffer->length < length ? buffer->length : length;
    memcpy(moved->bytes, buffer->bytes, carried);
    /* Detached, which is the observable point of a transfer. The block goes
     * back now rather than at death: a transferred buffer may be held for a
     * long time by something that only ever asks whether it is detached. */
    nts_env->bytes_held -= buffer->reserved_bytes;
    nts_env->reclaimed++;
    nts_side_free(buffer->bytes, "a buffer's bytes");
    buffer->bytes = 0;
    buffer->length = 0;
    buffer->reserved_bytes = 0;
    buffer->resizable = false;
  }
  return moved;
}
