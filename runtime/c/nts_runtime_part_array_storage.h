/* Array storage. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Whether a tagged element is a hole: an `undefined` that carries the mark. */
static inline bool nts_array_is_value_hole(NtsValue element) {
  return nts_value_tag(element) == NTS_TAG_UNDEFINED &&
         element.payload == (uintptr_t)&nts_array_hole;
}

NtsValue nts_array_hole_read_value(NtsValue element) {
  return nts_array_is_value_hole(element) ? nts_value_of_undefined() : element;
}

/* A valid array length as a count: refused past it. */
static uint32_t nts_array_count(double length) {
  /* **2^31 - 1, not 2^32 - 1**, and the narrower bound is what makes the
   * compiler's type for a length honest rather than convenient.
   *
   * `NtsHeader.length` is a `uint32_t`, so the storage would hold twice this.
   * What the *compiler* wants is for `array.len` to be an `int32`: an `i64`
   * length makes the loop counter that compares against it an `i64` too, and
   * that is a shape neither backend's optimiser will treat as a counted loop --
   * measured at **13.1x** on `benches/cases/elementwise` against the same loop
   * with an `int` counter, and 32% on `array-predicates`.
   *
   * Signed rather than unsigned because unsigned buys precision about an array
   * no lane can allocate -- 2^31 doubles is 16 GB in one block, and the JVM's
   * own `MAX_ARRAY` is 2^31 - 9 -- and costs an unsigned comparison where a
   * signed one would do.
   *
   * So the type is not a claim about a hypothetical array. It is a consequence
   * of this refusal, which is the same shape as the bigint upper endpoint: a
   * bound the program cannot cross, stated where it is enforced. */
  if (!(length >= 0.0 && length <= NTS_MAX_LENGTH &&
        length == (double)(uint32_t)length)) {
    fprintf(stderr, NTS_REFUSED "%g is not a valid array length\n", length);
    abort();
  }
  return (uint32_t)length;
}

/* `nts_alloc` aligns to 16, so 16 more bytes always hold the step up to the
 * next `NTS_ELEMENT_ALIGN` boundary. */
static size_t nts_array_bytes(const NtsDescriptor *descriptor, uint32_t count) {
  return sizeof(NtsArray) + (NTS_ELEMENT_ALIGN - 16u) +
         (size_t)count * descriptor->size;
}

/* An array's shape in its own block, the header's descriptor and count
 * already set: `count` elements, inline. The caller notes the allocation
 * between the two, where the environment's address is still at hand: noted
 * after these stores, it is loaded again (`sort-objects-shuffled`'s count
 * rose 0.02% with the note moved below them). */
static void nts_array_shape(NtsArray *array, uint32_t count) {
  array->header.flags = 0;
  array->header.length = count;
  array->capacity = count;
  /* Just past the struct, so an array nothing grows keeps its elements next to
   * its header and reads them with the locality inline storage had -- at the
   * first `NTS_ELEMENT_ALIGN` boundary there. */
  array->elements = nts_array_inline_elements(array);
}

/* The shared part: everything but deciding what the elements start as. */
static NtsArray *nts_array_allocate(const NtsDescriptor *descriptor,
                                    double length) {
  uint32_t count = nts_array_count(length);
  NtsArray *array = (NtsArray *)nts_alloc(nts_array_bytes(descriptor, count));
  array->header.descriptor = descriptor;
  array->header.reserved = nts_fresh_count();
  nts_note_allocation();
  nts_array_shape(array, count);
  return array;
}

/* Zeroed rather than left as holes: there is no `undefined` in a double, so a
 * hole has no representation to leave behind. This is what `new Array(n)` gets,
 * and anything else the source can read before it writes. */
/* The same shape `codegen/c` emits for a `double` element type: kind, element
   size, no references, no erased elements, and a name the runtime prints. */
static const NtsDescriptor nts_desc_number_array = {
    .kind = NTS_KIND_ARRAY,
    .size = (uint32_t)sizeof(double),
    .name = "double[]",
    .element = NTS_ARRAY_FLOAT,
    .to_string = nts_array_to_string,
};

NtsArray *nts_array_of_numbers(double length) {
  return nts_array_new(&nts_desc_number_array, length);
}

/* The width of the widest slot, and no slot: see `NTS_ARRAY_UNSET`. */
static const NtsDescriptor nts_desc_array_unset = {
    .kind = NTS_KIND_ARRAY,
    .size = (uint32_t)sizeof(NtsValue),
    .cyclic = 1,
    .name = "[]",
    .element = NTS_ARRAY_UNSET,
    .to_string = nts_array_to_string,
};

NtsArray *nts_array_unset(void) {
  return nts_array_new(&nts_desc_array_unset, 0);
}

/* What `codegen/c` emits for the other arrays a name in a program can read out
 * of an erased value. */
static const NtsDescriptor nts_desc_value_array = {
    .kind = NTS_KIND_ARRAY,
    .size = (uint32_t)sizeof(NtsValue),
    .cyclic = 1,
    .name = "NtsValue[]",
    .erased = 1,
    .element = NTS_ARRAY_VALUE,
    .to_string = nts_array_to_string,
    .release_foreign = nts_release_foreign,
};
static const NtsDescriptor nts_desc_boolean_array = {
    .kind = NTS_KIND_ARRAY,
    .size = (uint32_t)sizeof(bool),
    .name = "bool[]",
    .element = NTS_ARRAY_BOOL,
    .to_string = nts_array_to_string,
};
static const NtsDescriptor nts_desc_bigint_array = {
    .kind = NTS_KIND_ARRAY,
    .size = (uint32_t)sizeof(__int128),
    .name = "__int128[]",
    .element = NTS_ARRAY_BIGINT,
    .to_string = nts_array_to_string,
};
static const NtsDescriptor *const nts_array_descriptors[] = {
    &nts_desc_ref, &nts_desc_value_array, &nts_desc_number_array,
    &nts_desc_boolean_array, &nts_desc_bigint_array};

/* The one whose slots are `element`, `size` bytes each, or NULL. */
static const NtsDescriptor *nts_array_descriptor(uint32_t element,
                                                 uint32_t size) {
  const size_t count =
      sizeof nts_array_descriptors / sizeof *nts_array_descriptors;
  for (size_t at = 0; at < count; at++) {
    const NtsDescriptor *descriptor = nts_array_descriptors[at];
    if (descriptor->element == element && descriptor->size == size) {
      return descriptor;
    }
  }
  return NULL;
}

/* The one empty array of each of those, which nothing writes. */
#define NTS_EMPTY_ARRAY(descriptor)                                            \
  {{(descriptor), NTS_IMMORTAL, NTS_BLACK, 0u}, 0u, &nts_no_slot, {0u, 0u}}
static NtsValue nts_no_slot;
static NtsArray nts_empty_arrays[] = {NTS_EMPTY_ARRAY(&nts_desc_ref),
                                      NTS_EMPTY_ARRAY(&nts_desc_value_array),
                                      NTS_EMPTY_ARRAY(&nts_desc_number_array),
                                      NTS_EMPTY_ARRAY(&nts_desc_boolean_array),
                                      NTS_EMPTY_ARRAY(&nts_desc_bigint_array)};

static NtsArray *nts_array_empty(uint32_t element, uint32_t size) {
  const size_t count = sizeof nts_empty_arrays / sizeof *nts_empty_arrays;
  for (size_t at = 0; at < count; at++) {
    const NtsDescriptor *descriptor = nts_empty_arrays[at].header.descriptor;
    if (descriptor->element == element && descriptor->size == size) {
      return &nts_empty_arrays[at];
    }
  }
  return NULL;
}

uint32_t nts_array_length(NtsValue array) {
  if (!nts_is_array(array)) {
    /* `(v as string[]).length` of a string, whose length is its own. */
    if (nts_value_tag(array) == NTS_TAG_STRING) {
      return nts_value_reference(array)->length;
    }
    fprintf(stderr, NTS_REFUSED "the length of a non-array value\n");
    abort();
  }
  const NtsHeader *object = nts_value_reference(array);
  if (object->descriptor->kind != NTS_KIND_ARRAY) {
    fprintf(stderr,
            NTS_REFUSED "the length of `%s`, a tuple whose indexed storage "
                        "count is not built\n",
            object->descriptor->name ? object->descriptor->name : "?");
    abort();
  }
  return object->length;
}

void nts_array_mark_null_slots(NtsArray *array) {
  if (array != NULL && (array->header.flags & NTS_ARRAY_IMMUTABLE) == 0u) {
    array->header.flags |= NTS_NULL_SLOTS;
  }
}

void nts_array_mark_family(NtsArray *array, uint32_t family) {
  if (array && array->header.descriptor->kind == NTS_KIND_ARRAY &&
      array->header.descriptor->element == NTS_ARRAY_REFERENCE &&
      !(array->header.flags & NTS_ARRAY_KINDLESS)) {
    array->header.flags = (array->header.flags & ~NTS_ARRAY_FAMILY_MASK) |
                          (family << NTS_ARRAY_FAMILY_SHIFT);
  }
}

/* A view needs a dynamic length only on the path for an erased view read. */
static NTS_NOINLINE __attribute__((cold)) NtsValue
nts_array_element_non_array(NtsValue array, double index) {
  const NtsHeader *header = NTS_TAG_IS_MANAGED(nts_value_tag(array))
                                ? nts_value_reference(array)
                                : NULL;
  if (header && header->descriptor &&
      header->descriptor->kind == NTS_KIND_VIEW) {
    const NtsView *view = (const NtsView *)header;
#ifndef NTS_NUMERIC_ERASED_VIEWS
    if (view->kind == NTS_ELEMENT_I64 || view->kind == NTS_ELEMENT_U64) {
      const NtsBigIntViewDescriptor *descriptor =
          (const NtsBigIntViewDescriptor *)header->descriptor;
      return descriptor->element(view, index);
    }
#endif
    return (index >= 0.0 && index < nts_view_length(view) &&
            index == trunc(index))
               ? nts_value_of_number(nts_view_get(view, index))
               : nts_value_of_undefined();
  }
  /* The lowering proved the receiver has indexed storage. */
  fprintf(stderr,
          NTS_REFUSED "element of a %s, which the lowering proved was an "
                      "array\n",
          nts_value_tag(array) == NTS_TAG_UNDEFINED ? "undefined"
                                                    : "non-array");
  abort();
}

/* `xs[i]` where the compiler needs a runtime element tag.
 *
 * A guard is what produces this: `Array.isArray(xs)` proves the value is an
 * array without saying anything about its elements, so the read has a
 * descriptor at run time and no element type at compile time. Every static
 * element read is a load at a known width into a known C type. A read of a
 * numeric view also comes here when its use can observe a missing element.
 *
 * `size` alone cannot answer. Eight bytes is a `double` or an `int64_t`, and
 * both are emitted -- element narrowing picks a signed 64-bit width for an
 * array that leaves the `i32` range and stays inside the safe integers, so the
 * two descriptors differ in `name` and in nothing else a reader can switch on.
 * That is why `element` exists.
 *
 * Out of range is `undefined` rather than the trap `nts_index` takes, and the
 * difference is not an inconsistency: a static read produces a `double`, which
 * has no way to say "absent", while this produces an `NtsValue`, which does.
 * JavaScript says `undefined` and here it can be said.
 *
 * The result is owned -- retained before it is handed back -- because that is
 * what the ownership pass assumes of a runtime call it has not been told
 * otherwise about, and being wrong in that direction leaks rather than
 * double-frees. */
NtsValue nts_array_element(NtsValue array, double index, uint32_t null_slot) {
  if (!nts_is_array(array)) {
    return nts_array_element_non_array(array, index);
  }
  const NtsArray *object = (const NtsArray *)nts_value_reference(array);
  const NtsDescriptor *descriptor = object->header.descriptor;
  /* Array identity includes tuples, but their fields are not array slots and
   * their header length is not an element count. Check that capability before
   * bounds; a zero tuple header must not invent an undefined element. */
  if (descriptor->kind != NTS_KIND_ARRAY) {
    fprintf(stderr,
            NTS_REFUSED "an erased read of `%s`, a tuple whose indexed storage "
                        "contract is not built\n",
            descriptor->name ? descriptor->name : "?");
    abort();
  }
  if (!(index >= 0.0 && index < (double)object->header.length &&
        index == (double)(uint32_t)index)) {
    return nts_value_of_undefined();
  }
  uint32_t at = (uint32_t)index;
  switch (descriptor->element) {
  case NTS_ARRAY_VALUE: {
    /* Handed out owned, a handle included: `nts_value_retain`, not a
     * managed-only retain, or the caller's release is one too many. */
    NtsValue element = nts_value_load(&NTS_ITEMS(object, NtsValue)[at]);
    nts_value_retain(element);
    return nts_array_hole_read_value(element);
  }
  case NTS_ARRAY_REFERENCE: {
    NtsHeader *element = NTS_ITEMS(object, NtsHeader *)[at];
    /* Which absence a null slot is, the element type says and the lowering
     * passes: a `(T | null)[]` holds a null, and answering `undefined` read
     * it wrong wherever the read could also be past the end. */
    if (!element) {
      /* Or the array says so itself, where the read site's type is `any[]`
       * and the erasure recorded it (`nts_array_mark_null_slots`). */
      const bool null = null_slot == NTS_TAG_NULL ||
                        (object->header.flags & NTS_NULL_SLOTS) != 0u;
      return null ? nts_value_of_null() : nts_value_of_undefined();
    }
    nts_retain(element);
    return nts_value_of_reference(element, nts_tag_of_reference(element));
  }
  case NTS_ARRAY_FOREIGN:
    /* No tag holds a foreign object, and the lowering never erases one. */
    fprintf(stderr,
            NTS_REFUSED "an erased read of `%s`, an array of foreign objects\n",
            descriptor->name ? descriptor->name : "?");
    abort();
  case NTS_ARRAY_BOOL:
    return nts_value_of_boolean(NTS_ITEMS(object, bool)[at]);
  case NTS_ARRAY_BIGINT:
    return nts_value_of_reference(
        (NtsHeader *)nts_bigint_box(NTS_ITEMS(object, __int128)[at]),
        NTS_TAG_BIGINT);
  case NTS_ARRAY_FLOAT:
    if (descriptor->size == sizeof(float)) {
      return nts_value_of_number((double)NTS_ITEMS(object, float)[at]);
    }
    return nts_value_of_number(NTS_ITEMS(object, double)[at]);
  case NTS_ARRAY_INT:
    switch (descriptor->size) {
    case 1:
      return nts_value_of_number((double)NTS_ITEMS(object, int8_t)[at]);
    case 2:
      return nts_value_of_number((double)NTS_ITEMS(object, int16_t)[at]);
    case 4:
      return nts_value_of_number((double)NTS_ITEMS(object, int32_t)[at]);
    case 8:
      return nts_value_of_number((double)NTS_ITEMS(object, int64_t)[at]);
    default:
      break;
    }
    break;
  case NTS_ARRAY_UINT:
    switch (descriptor->size) {
    case 1:
      return nts_value_of_number((double)NTS_ITEMS(object, uint8_t)[at]);
    case 2:
      return nts_value_of_number((double)NTS_ITEMS(object, uint16_t)[at]);
    case 4:
      return nts_value_of_number((double)NTS_ITEMS(object, uint32_t)[at]);
    case 8:
      return nts_value_of_number((double)NTS_ITEMS(object, uint64_t)[at]);
    default:
      break;
    }
    break;
  default:
    break;
  }
  /* `NTS_ARRAY_UNKNOWN` is a descriptor written before this field existed --
   * every one in this file and in `codegen/c` is taught, and the hand-written
   * ones in `runtime/node` are built without `-Wextra`, so theirs end early and
   * default to zero. Refusing is the whole point of the value: an element read
   * out of a width with no kind would be a plausible number rather than a wrong
   * one, and nothing downstream could tell. */
  fprintf(stderr,
          NTS_REFUSED "element of `%s`, whose descriptor does not say what its "
                      "elements are (kind %u, size %u)\n",
          descriptor->name ? descriptor->name : "?", descriptor->element,
          descriptor->size);
  abort();
}

NtsArray *nts_array_new(const NtsDescriptor *descriptor, double length) {
  NtsArray *array = nts_array_allocate(descriptor, length);
  memset(array->elements, 0, (size_t)array->header.length * descriptor->size);
  return array;
}

/* Not zeroed, for an allocation the compiler fills completely before anything
 * can read it -- `map`'s result, whose loop runs the length it just allocated.
 *
 * Worth 7% on the `pipeline` benchmark, which it takes to parity with
 * hand-written C++. The compiler emits this one only where it can see every
 * slot being written, because the failure mode here is reading uninitialized
 * memory rather than reading a zero. */
NtsArray *nts_array_new_uninitialized(const NtsDescriptor *descriptor,
                                      double length) {
  NtsArray *array = nts_array_allocate(descriptor, length);
#if NTS_POISON
  /* Fill with something that is *not* zero, so that "every slot is written"
   * stops being an argument and becomes a check: a slot this allocation's
   * caller failed to write reads as -1.4e-130 rather than as 0, and any sum
   * over the array says so immediately.
   *
   * Measured rather than assumed: with `map` sabotaged to store nothing, the
   * unwritten slots read as *exactly zero* -- the allocator hands back zeroed
   * pages -- which is indistinguishable from a slot legitimately holding zero,
   * and is precisely the value the old unconditional `memset` produced. A
   * program whose correct answer contains a zero there would agree by
   * accident. Under `NTS_POISON` it cannot: the same sabotage reads
   * `a5d03c3c3c3c3c3c`.
   *
   * The evidence for the whole optimization is that the example suite agrees
   * with node under this define. */
  memset(array->elements, 0xA5,
         (size_t)array->header.length * descriptor->size);
#endif
  return array;
}

/* `nts_array_new` and `nts_array_new_uninitialized` from a cohort's region:
 * the site names the region's box (`OpKind::ArrayNew`'s `region`). Its
 * appends name the box too (`nts_array_push_in`), so it grows inside the
 * region and never frees a block there. */
#ifdef NTS_PROVIDER_RC
static NtsArray *nts_array_allocate_in(NtsHeader *box,
                                       const NtsDescriptor *descriptor,
                                       double length) {
  NtsRegion *region = nts_region_of_box(box);
  uint32_t count = nts_array_count(length);
  NtsArray *array =
      (NtsArray *)nts_alloc_in(region, nts_array_bytes(descriptor, count));
  array->header.descriptor = descriptor;
  array->header.reserved = (uintptr_t)NTS_IMMORTAL;
  nts_note_allocation_in(region);
  nts_array_shape(array, count);
  return array;
}

NtsArray *nts_array_new_in(NtsHeader *box, const NtsDescriptor *descriptor,
                           double length) {
  NtsArray *array = nts_array_allocate_in(box, descriptor, length);
  memset(array->elements, 0, (size_t)array->header.length * descriptor->size);
  return array;
}

NtsArray *nts_array_new_uninitialized_in(NtsHeader *box,
                                         const NtsDescriptor *descriptor,
                                         double length) {
  NtsArray *array = nts_array_allocate_in(box, descriptor, length);
#if NTS_POISON
  memset(array->elements, 0xA5,
         (size_t)array->header.length * descriptor->size);
#endif
  return array;
}
#else
NtsArray *nts_array_new_in(NtsHeader *box, const NtsDescriptor *descriptor,
                           double length) {
  (void)box;
  return nts_array_new(descriptor, length);
}

NtsArray *nts_array_new_uninitialized_in(NtsHeader *box,
                                         const NtsDescriptor *descriptor,
                                         double length) {
  (void)box;
  return nts_array_new_uninitialized(descriptor, length);
}
#endif

/* Where a relative index lands, or -1 for out of range. Negative counts from
 * the end.
 *
 * A length rather than a container, because `Array.prototype.at` and
 * `String.prototype.at` are one rule over two things -- and a rule written
 * twice is a rule that will disagree with itself once. */
static double nts_relative_offset(double at, uint32_t length) {
  at = nts_to_integer(at);
  if (at < 0) {
    at += (double)length;
  }
  return (at < 0 || at >= (double)length) ? -1.0 : at;
}

/* Where an index lands, or -1 for out of range. Negative counts from the end.
 */
static double nts_array_offset(const NtsArray *a, double at) {
  return nts_relative_offset(at, a->header.length);
}

/* Move the elements to a block of `wanted` slots, `wanted` past the capacity.
 * The first growth moves the elements out of the block the array itself lives
 * in, and every one after reallocates -- but the array object stays where it
 * is, so nothing holding a reference to it notices. That is the whole reason
 * the elements are not inline. */
static void nts_array_grow_to(NtsArray *a, uint32_t wanted) {
  {
    size_t bytes = (size_t)wanted * a->header.descriptor->size;
    /* Aligned as inline elements are (`nts_array_inline_elements`): `malloc`
     * promises 16. */
    size_t block =
        (bytes + (NTS_ELEMENT_ALIGN - 1u)) & ~(size_t)(NTS_ELEMENT_ALIGN - 1u);
    void *moved = nts_elements_alloc(block);
    if (!moved) {
      fprintf(stderr, "nts: out of memory growing an array\n");
      abort();
    }
    memcpy(moved, a->elements,
           (size_t)a->header.length * a->header.descriptor->size);
    /* Counted here rather than left to `nts_alloc`, which never sees this
     * block: an array's elements are `malloc`'d directly, so without these two
     * lines `nts_live_bytes` reports the header and calls the elements
     * nothing. That is how the missing free below stayed invisible -- a
     * program that leaked every element block it ever grew measured as holding
     * exactly what it should. */
    nts_env->bytes_held += bytes;
    /* And counted, which it was not.
     *
     * `nts_note_allocation` says "objects, arrays, strings and maps all come
     * through it". An array's *header* did; the block holding its elements
     * did not, so `tooling/memory`'s allocation column read the same number
     * for an array of four and an array of four thousand, and could not have
     * read otherwise. The bytes above were already right -- the paragraph
     * beside them explains that they were added because a leak was invisible
     * without them -- and the count is the same argument one column over.
     *
     * `nts_map_rehash` had this exact hole and was fixed first; a table
     * reallocates as it grows and so does an array, for the same reason and
     * with the same three lines missing. */
    nts_note_allocation();
    if (!nts_array_is_inline(a)) {
      /* Not the inline block, so it was one of ours to free. */
      nts_env->bytes_held -= (size_t)a->capacity * a->header.descriptor->size;
      /* Paired with the note above, or `nts_live_count` -- which is
       * `allocated - reclaimed` -- reads every grown array as a leak. */
      nts_env->reclaimed++;
      nts_elements_free(a->elements);
    }
    a->elements = moved;
    a->capacity = wanted;
  }
}

static void nts_array_reserve_length(NtsArray *a, uint32_t want) {
  if (want > (uint32_t)NTS_MAX_LENGTH) {
    fprintf(stderr, NTS_REFUSED "an array grown past its storage bound (%u)\n",
            want);
    abort();
  }
  if (want > a->capacity) {
    uint32_t doubled = a->capacity * 2u;
    nts_array_grow_to(a, doubled > want ? doubled : want);
  }
}

static inline NtsValue nts_array_value_hole(void) {
  NtsValue hole = nts_value_of_undefined();
  hole.payload = (uintptr_t)&nts_array_hole;
  return hole;
}

static void nts_array_put_value_holes(NtsArray *a, uint32_t from, uint32_t to) {
  NtsValue hole = nts_array_value_hole();
  for (uint32_t at = from; at < to; at++) {
    NTS_ITEMS(a, NtsValue)[at] = hole;
  }
}

/* Make room for one more element, whatever its width.
 *
 * Split out of `nts_array_push` so that an array of references grows the same
 * way an array of numbers does. Nothing here reads an element: the size comes
 * from the descriptor, which is why the split costs nothing. */
/* Split in two, and the split is the point.
 *
 * The *check* belongs at the call site: `push` is inlined, and asking whether
 * an array is full is a load and a compare that the caller can often fold away
 * entirely. The *growth* does not: it is a `malloc`, a copy of everything and a
 * free, it happens log n times, and inlining it puts the code for the one push
 * that reallocates into all the ones that do not.
 *
 * Marking the whole of `nts_array_reserve` `noinline` was tried first and made
 * `array-predicates` worse than leaving the compiler alone -- because that
 * forced the *check* out of line too, and the check is what runs every time.
 * One call per append, for a comparison.
 *
 * Doubling, so a loop of pushes is linear rather than quadratic. */
static NTS_NOINLINE void nts_array_grow(NtsArray *a) {
  nts_array_grow_to(a, a->capacity ? a->capacity * 2u : 4u);
}

static inline void nts_array_reserve(NtsArray *a) {
  if (a->header.length == a->capacity) {
    nts_array_grow(a);
  }
}

/* `nts_array_grow` for an array a cohort's region made: the new block comes
 * from the region and the old one stays there until the reset, which is the
 * slack the cohort's retention witness counts (doubling: under the final
 * block again). Counted as the heap's growth is, to the region as well. */
#ifdef NTS_PROVIDER_RC
static NTS_NOINLINE void nts_array_grow_in(NtsHeader *box, NtsArray *a) {
  NtsRegion *region = nts_region_of_box(box);
  uint32_t wanted = a->capacity ? a->capacity * 2u : 4u;
  size_t bytes = (size_t)wanted * a->header.descriptor->size;
  size_t block =
      (bytes + (NTS_ELEMENT_ALIGN - 1u)) & ~(size_t)(NTS_ELEMENT_ALIGN - 1u);
  void *moved = nts_elements_alloc_in(region, block);
  memcpy(moved, a->elements,
         (size_t)a->header.length * a->header.descriptor->size);
  nts_env->bytes_held += bytes;
  region->bytes += bytes;
  nts_note_allocation_in(region);
  if (!nts_array_is_inline(a)) {
    size_t old = (size_t)a->capacity * a->header.descriptor->size;
    nts_env->bytes_held -= old;
    region->bytes -= old;
    nts_env->reclaimed++;
    region->reclaimed++;
  }
  a->elements = moved;
  a->capacity = wanted;
}

static inline void nts_array_reserve_in(NtsHeader *box, NtsArray *a) {
  if (a->header.length == a->capacity) {
    nts_array_grow_in(box, a);
  }
}
#else
static inline void nts_array_reserve_in(NtsHeader *box, NtsArray *a) {
  (void)box;
  nts_array_reserve(a);
}
#endif

/* Dense storage has a bounded cost even if a single index is very large.
 * The index has already failed the in-range check. */
static uint32_t nts_array_sparse_index(double index, uint32_t length) {
  const double max_gap = 2097152.0;
  const double max_length = 2147483639.0; /* The JVM array capacity limit. */
  if (!(index > (double)length && index <= 4294967294.0 &&
        index == (double)(uint32_t)index)) {
    nts_bounds(index, length);
  }
  if (index >= max_length || index - (double)length > max_gap) {
    fprintf(stderr,
            NTS_REFUSED "array store at %g leaves too many holes "
                        "at length %u\n",
            index, length);
    abort();
  }
  return (uint32_t)index;
}

static __attribute__((cold, noinline)) uint32_t
nts_array_sparse_slot(NtsArray *a, double index, uint32_t length) {
  if (!a->header.descriptor->erased) {
    nts_bounds(index, length);
  }
  uint32_t slot = nts_array_sparse_index(index, length);
  nts_array_reserve_length(a, slot + 1u);
  nts_array_put_value_holes(a, length, slot);
  /* The counted store can read the previous value before replacing it. */
  NTS_ITEMS(a, NtsValue)[slot] = nts_value_of_undefined();
  a->header.length = slot + 1u;
  return slot;
}

/* The out-of-line half of `nts_slot_or_grow`. A counted store reads the
 * previous contents before replacing them. A fresh counted slot holds a
 * null pointer or an undefined tag, both zero. */
uint32_t nts_append_slot(NtsArray *a, double index) {
  const uint32_t length = a->header.length;
  if (index != (double)length) {
    return nts_array_sparse_slot(a, index, length);
  }
  nts_array_reserve(a);
#ifdef NTS_PROVIDER_RC
  const NtsDescriptor *descriptor = a->header.descriptor;
  if (descriptor->references || descriptor->erased ||
      descriptor->element == NTS_ARRAY_FOREIGN) {
    memset((unsigned char *)a->elements + (size_t)length * descriptor->size, 0,
           descriptor->size);
  }
#endif
  a->header.length++;
  return length;
}

/* Inlined, which is the largest number in `benches/cases/array-predicates`:
 * 3.73us to 2.19us, and past the `std::vector` it is measured against.
 *
 * `filter` appends once per element it keeps, and the whole of an append is a
 * compare, a store and an increment -- so out of line it was 51% of that
 * benchmark's instructions, nearly all of it call overhead. Growing is inside
 * it and stays inside it: marking `nts_array_reserve` `noinline` to keep this
 * one small made the row *worse* than not inlining at all, which is the
 * compiler knowing more about the tradeoff than the attribute does.
 *
 * `nts_array_push_ref` is the same function for a reference element and is not
 * inlined, because nothing here measured it and a number is what ships a
 * change. */
__attribute__((always_inline)) double nts_array_push(NtsArray *a,
                                                     double value) {
  nts_array_reserve(a);
  NTS_ITEMS(a, double)[a->header.length] = value;
  a->header.length++;
  return (double)a->header.length;
}

/* `nts_array_push` on an array a cohort's region made: it grows there. */
__attribute__((always_inline)) double
nts_array_push_in(NtsHeader *box, NtsArray *a, double value) {
  nts_array_reserve_in(box, a);
  NTS_ITEMS(a, double)[a->header.length] = value;
  a->header.length++;
  return (double)a->header.length;
}

/* The same methods on an array of references.
 *
 * `void *` rather than `NtsHeader *` in the argument positions for the reason
 * `nts_array_fill_ref` already uses it: C converts any object pointer to and
 * from `void *` without a cast, so the emitter passes an `NtsString *` or a
 * class pointer straight through and the prototype is the only place the
 * difference would have to be written down.
 *
 * The reference counting is the part worth stating. A parameter is borrowed
 * and a call's result is owned, so `at` retains what it hands back, `pop`
 * retains nothing -- the array is giving up its own count along with the
 * element -- and `slice` retains each element it copies. `reverse` moves
 * pointers within one array and changes no count.
 *
 * `push` is the exception: it *consumes*. The reference it is given moves into
 * the element slot and the array gives it back when it is dropped, so the
 * caller has nothing left to give up. It used to retain, and the caller
 * released its own a moment later -- two operations to move a reference one
 * slot, on every element of every array of objects a program builds.
 *
 * The compiler is the only thing that calls this, from `lower_pushes`, and it
 * knows: `rc::consumes` names this function and the argument it takes. A caller
 * whose value is still live afterwards retains before handing it over, exactly
 * as it would for a store. */
double nts_array_push_ref(NtsArray *a, void *value) {
  nts_array_reserve(a);
  NTS_ITEMS(a, void *)[a->header.length] = value;
  a->header.length++;
  return (double)a->header.length;
}

/* `nts_array_push_ref` on an array a cohort's region made: it grows there,
 * and consumes the reference as the heap's form does. */
double nts_array_push_ref_in(NtsHeader *box, NtsArray *a, void *value) {
  nts_array_reserve_in(box, a);
  NTS_ITEMS(a, void *)[a->header.length] = value;
  a->header.length++;
  return (double)a->header.length;
}

/* `pop` on an array of references.
 *
 * A null is what it answers for an empty array, and it needs no tag to do it:
 * `T | undefined` for a reference *is* the null pointer, which is the whole
 * reason a `string | null` costs nothing. So this returns the element type
 * directly where the numeric `pop` had to return an erased value. */
void *nts_array_pop_ref(NtsArray *a) {
  if (a->header.length == 0) {
    return NULL;
  }
  a->header.length--;
  return NTS_ITEMS(a, void *)[a->header.length];
}

/* How an array of counted elements counts them: a managed reference through
 * the runtime, a foreign object through its family (`NTS_ARRAY_FOREIGN`). The
 * helpers below that duplicate or drop elements are written once over this
 * pair and instantiated for each: `static inline` with a constant argument, so
 * the `_ref` ones compile to what they were before the pair existed. */
static inline void *nts_count_managed(void *element) {
  nts_retain((NtsHeader *)element);
  return element;
}
/* Compiled code counts what it stores in an array only where the program
 * counts at all. Without the counting provider an element was never counted,
 * and giving one up would destroy an object the program still holds. */
static inline void nts_uncount_managed(void *element) {
#ifdef NTS_PROVIDER_RC
  nts_release((NtsHeader *)element);
#else
  (void)element;
#endif
}
static inline void nts_uncount_value(NtsValue element) {
#ifdef NTS_PROVIDER_RC
  nts_value_release(element);
#else
  (void)element;
#endif
}
static inline const NtsFamilyOps *nts_array_family(const NtsArray *a) {
  return a->header.descriptor->foreign_slots[0].ops;
}

static inline void *nts_array_at_counted(const NtsArray *a, double at,
                                         void *(*retain)(void *)) {
  double offset = nts_array_offset(a, at);
  if (offset < 0) {
    return NULL;
  }
  return retain(NTS_ITEMS(a, void *)[(uint32_t)offset]);
}
void *nts_array_at_ref(const NtsArray *a, double at) {
  return nts_array_at_counted(a, at, nts_count_managed);
}
void *nts_array_at_foreign(const NtsArray *a, double at) {
  return nts_array_at_counted(a, at, nts_array_family(a)->retain);
}
NtsValue nts_array_at_element(const NtsArray *a, double at,
                              uint32_t null_slot) {
  double offset = nts_array_offset(a, at);
  if (offset < 0) {
    return nts_value_of_undefined();
  }
  NtsHeader *element = NTS_ITEMS(a, NtsHeader *)[(uint32_t)offset];
  if (!element) {
    return null_slot == NTS_TAG_NULL ? nts_value_of_null()
                                     : nts_value_of_undefined();
  }
  nts_retain(element);
  return nts_value_of_reference(element, nts_tag_of_reference(element));
}

/* `indexOf` and `includes` by identity, which is what `===` is for an object.
 *
 * Two separately made objects with the same contents are not equal and this
 * finds neither in the other's place. There is no NaN case to part them over,
 * so unlike the numeric pair these two agree on everything. */
double nts_array_index_of_ref(const NtsArray *a, const void *needle) {
  void *const *items = NTS_ITEMS(a, void *);
  for (uint32_t at = 0; at < a->header.length; at++) {
    if (items[at] == needle) {
      return (double)at;
    }
  }
  return -1.0;
}

bool nts_array_includes_ref(const NtsArray *a, const void *needle) {
  return nts_array_index_of_ref(a, needle) >= 0.0;
}

/* And by *value*, which is what `===` is for a string.
 *
 * `["a"].indexOf("a")` is 0 in node across two separately built strings, so an
 * identity comparison would answer -1 -- the one cell of this that a shared
 * implementation gets wrong, and the reason strings have their own pair. */
double nts_array_index_of_str(const NtsArray *a, const NtsString *needle) {
  NTS_NOT_REFUSED(needle);
  const NtsString *const *items = NTS_ITEMS(a, const NtsString *);
  for (uint32_t at = 0; at < a->header.length; at++) {
    if (items[at] == needle || nts_string_eq(items[at], needle)) {
      return (double)at;
    }
  }
  return -1.0;
}

bool nts_array_includes_str(const NtsArray *a, const NtsString *needle) {
  NTS_NOT_REFUSED(needle);
  return nts_array_index_of_str(a, needle) >= 0.0;
}

bool nts_array_includes_str_value(const NtsArray *a, NtsValue needle) {
  if (nts_value_tag(needle) != NTS_TAG_STRING)
    return false;
  return nts_array_includes_str(a,
                                (const NtsString *)nts_value_reference(needle));
}

double nts_array_index_of_str_value(const NtsArray *a, NtsValue needle) {
  if (nts_value_tag(needle) != NTS_TAG_STRING)
    return -1.0;
  return nts_array_index_of_str(a,
                                (const NtsString *)nts_value_reference(needle));
}

/* `shift` and `unshift`, which are `pop` and `push` at the other end.
 *
 * The other end costs a `memmove`: an array's elements are contiguous and its
 * length is where they stop, so taking one off the front means moving the rest
 * down. That is O(n) where `pop` is O(1), and it is what the operation *is* --
 * V8 pays the same move for an array in this representation.
 *
 * Seventeen `shift`s and sixteen `unshift`s in `runtime/node`, which is why
 * these are here and `flat`, `flatMap` and `findLast` -- zero uses between them
 * -- are not. */
double nts_array_shift(NtsArray *a) {
  /* Shifting nothing is `undefined`, and this one cannot say so. See
   * `nts_array_pop`, which answers NaN for the same reason. */
  if (a->header.length == 0) {
    return (double)NAN;
  }
  double *items = NTS_ITEMS(a, double);
  double first = items[0];
  a->header.length--;
  memmove(items, items + 1, (size_t)a->header.length * sizeof(double));
  return first;
}

void *nts_array_shift_ref(NtsArray *a) {
  if (a->header.length == 0) {
    return NULL;
  }
  void **items = NTS_ITEMS(a, void *);
  void *first = items[0];
  a->header.length--;
  memmove(items, items + 1, (size_t)a->header.length * sizeof(void *));
  return first;
}

/* Every element one slot up, whatever a slot holds, for `unshift` to store the
 * first and count it. `width` is a constant at each call, so each compiles to
 * its own move. */
static inline void nts_array_open_front(NtsArray *a, size_t width) {
  nts_array_reserve(a);
  unsigned char *items = (unsigned char *)a->elements;
  memmove(items + width, items, (size_t)a->header.length * width);
}

double nts_array_unshift(NtsArray *a, double value) {
  nts_array_open_front(a, sizeof(double));
  NTS_ITEMS(a, double)[0] = value;
  a->header.length++;
  return (double)a->header.length;
}

double nts_array_unshift_bool(NtsArray *a, bool value) {
  nts_array_open_front(a, sizeof(bool));
  NTS_ITEMS(a, bool)[0] = value;
  a->header.length++;
  return (double)a->header.length;
}

/* **Consuming**, like `nts_array_push_ref`: the caller owes a reference and the
 * slot takes it. */
double nts_array_unshift_ref(NtsArray *a, void *value) {
  nts_array_open_front(a, sizeof(void *));
  NTS_ITEMS(a, void *)[0] = value;
  a->header.length++;
  return (double)a->header.length;
}

double nts_array_unshift_value(NtsArray *a, NtsValue value) {
  nts_array_open_front(a, sizeof(NtsValue));
  NTS_ITEMS(a, NtsValue)[0] = value;
  a->header.length++;
  return (double)a->header.length;
}

double nts_array_pop(NtsArray *a) {
  /* Popping nothing is `undefined`. This one cannot say so -- it returns a
   * double -- so it answers NaN, and the compiler calls it only where the
   * checker has narrowed the result back to a number. `nts_array_pop_optional`
   * is the one that can say `undefined`, and it is what an un-narrowed `pop`
   * lowers to. */
  if (a->header.length == 0) {
    return (double)NAN;
  }
  a->header.length--;
  return NTS_ITEMS(a, double)[a->header.length];
}

/* `pop` where the result keeps its `undefined`.
 *
 * `undefined` is not NaN. `String()` spells them differently, `??` takes one
 * and not the other, `=== undefined` separates them, and node answers
 * `String([].pop())` with "undefined" where this answered "NaN" -- a wrong
 * answer, and the comment above it asserted the two were the same rather than
 * checking.
 *
 * The checker already types `pop` as `T | undefined`, and for a number that is
 * an erased value with a tag of its own. So the tag is what says it, and a
 * caller that narrows back to a number pays nothing for this existing. */
/* `undefined`, with NaN where the number would be.
 *
 * The tag is what says `undefined`, and every correct read goes through it.
 * `xs.at(i)!` is the one that does not: the `!` tells the checker the index is
 * in range, so lowering may read the payload straight out, and when the
 * assertion is false that read gets whatever is there. Zero is a plausible
 * number and NaN is not -- and NaN is what `nts_array_at` answers, so a
 * program that lied gets one wrong answer rather than two different ones. */
static NtsValue nts_absent_number(void) {
  NtsValue value = nts_value_of_number((double)NAN);
  value.tag = NTS_TAG_UNDEFINED;
  return value;
}

NtsValue nts_array_pop_optional(NtsArray *a) {
  if (a->header.length == 0) {
    return nts_absent_number();
  }
  a->header.length--;
  return nts_value_of_number(NTS_ITEMS(a, double)[a->header.length]);
}

NtsValue nts_array_shift_optional(NtsArray *a) {
  if (a->header.length == 0) {
    return nts_absent_number();
  }
  return nts_value_of_number(nts_array_shift(a));
}

/* Elements with a tag of their own to say `undefined` with, or, for a boolean,
 * none at all: the answer is an erased value either way. `push` on both is in
 * the header's words **consuming**, and `pop` and `shift` hand the array's own
 * count over with the element. */
double nts_array_push_bool(NtsArray *a, bool value) {
  nts_array_reserve(a);
  NTS_ITEMS(a, bool)[a->header.length] = value;
  a->header.length++;
  return (double)a->header.length;
}

NtsValue nts_array_pop_bool(NtsArray *a) {
  if (a->header.length == 0) {
    return nts_value_of_undefined();
  }
  a->header.length--;
  return nts_value_of_boolean(NTS_ITEMS(a, bool)[a->header.length]);
}

NtsValue nts_array_pop_value(NtsArray *a) {
  if (a->header.length == 0) {
    return nts_value_of_undefined();
  }
  a->header.length--;
  return nts_array_hole_read_value(
      nts_value_load(&NTS_ITEMS(a, NtsValue)[a->header.length]));
}

NtsValue nts_array_shift_bool(NtsArray *a) {
  if (a->header.length == 0) {
    return nts_value_of_undefined();
  }
  bool *items = NTS_ITEMS(a, bool);
  bool first = items[0];
  a->header.length--;
  memmove(items, items + 1, (size_t)a->header.length * sizeof(bool));
  return nts_value_of_boolean(first);
}

NtsValue nts_array_shift_value(NtsArray *a) {
  if (a->header.length == 0) {
    return nts_value_of_undefined();
  }
  NtsValue *items = NTS_ITEMS(a, NtsValue);
  NtsValue first = nts_value_load(items);
  a->header.length--;
  memmove(items, items + 1, (size_t)a->header.length * sizeof(NtsValue));
  return nts_array_hole_read_value(first);
}

NtsValue nts_array_at_bool(const NtsArray *a, double at) {
  double offset = nts_array_offset(a, at);
  return offset < 0
             ? nts_value_of_undefined()
             : nts_value_of_boolean(NTS_ITEMS(a, bool)[(uint32_t)offset]);
}

/* The element, retained, as `nts_array_at_ref`'s is. */
NtsValue nts_array_at_value(const NtsArray *a, double at) {
  double offset = nts_array_offset(a, at);
  if (offset < 0) {
    return nts_value_of_undefined();
  }
  NtsValue element = nts_value_load(&NTS_ITEMS(a, NtsValue)[(uint32_t)offset]);
  nts_value_retain(element);
  return nts_array_hole_read_value(element);
}

/* The searches. A boolean has no NaN and one equality, so its three share a
 * loop. A tagged value is `===` by its tags for `indexOf` and `lastIndexOf`,
 * which do not visit a hole; `includes` is SameValueZero, which finds NaN, and
 * reads a hole as `undefined`. */
double nts_array_index_of_bool(const NtsArray *a, bool needle) {
  const bool *items = NTS_ITEMS(a, bool);
  for (uint32_t at = 0; at < a->header.length; at++) {
    if (items[at] == needle) {
      return (double)at;
    }
  }
  return -1.0;
}

double nts_array_last_index_of_bool(const NtsArray *a, bool needle) {
  const bool *items = NTS_ITEMS(a, bool);
  for (uint32_t at = a->header.length; at > 0; at--) {
    if (items[at - 1u] == needle) {
      return (double)(at - 1u);
    }
  }
  return -1.0;
}

bool nts_array_includes_bool(const NtsArray *a, bool needle) {
  return nts_array_index_of_bool(a, needle) >= 0.0;
}

double nts_array_index_of_value(const NtsArray *a, NtsValue needle) {
  const NtsValue *items = NTS_ITEMS(a, NtsValue);
  for (uint32_t at = 0; at < a->header.length; at++) {
    NtsValue element = nts_value_load(&items[at]);
    if (nts_value_strict_eq(element, needle) &&
        !nts_array_is_value_hole(element)) {
      return (double)at;
    }
  }
  return -1.0;
}

double nts_array_last_index_of_value(const NtsArray *a, NtsValue needle) {
  const NtsValue *items = NTS_ITEMS(a, NtsValue);
  for (uint32_t at = a->header.length; at > 0; at--) {
    NtsValue element = nts_value_load(&items[at - 1u]);
    if (nts_value_strict_eq(element, needle) &&
        !nts_array_is_value_hole(element)) {
      return (double)(at - 1u);
    }
  }
  return -1.0;
}

bool nts_array_includes_value(const NtsArray *a, NtsValue needle) {
  const bool nan = nts_value_tag(needle) == NTS_TAG_NUMBER &&
                   nts_value_number(needle) != nts_value_number(needle);
  const NtsValue *items = NTS_ITEMS(a, NtsValue);
  for (uint32_t at = 0; at < a->header.length; at++) {
    NtsValue element = nts_value_load(&items[at]);
    if (nan ? nts_value_tag(element) == NTS_TAG_NUMBER &&
                  nts_value_number(element) != nts_value_number(element)
            : nts_value_strict_eq(element, needle)) {
      return true;
    }
  }
  return false;
}

double nts_array_last_index_of_ref(const NtsArray *a, const void *needle) {
  void *const *items = NTS_ITEMS(a, void *);
  for (uint32_t at = a->header.length; at > 0; at--) {
    if (items[at - 1u] == needle) {
      return (double)(at - 1u);
    }
  }
  return -1.0;
}

double nts_array_last_index_of_str(const NtsArray *a, const NtsString *needle) {
  NTS_NOT_REFUSED(needle);
  const NtsString *const *items = NTS_ITEMS(a, const NtsString *);
  for (uint32_t at = a->header.length; at > 0; at--) {
    if (items[at - 1u] == needle || nts_string_eq(items[at - 1u], needle)) {
      return (double)(at - 1u);
    }
  }
  return -1.0;
}
