/* Native bridge. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Whether a one-byte string's storage is already its C string: ASCII with
 * no zero, which its facts answer, scanning only what they do not cover. */
static bool nts_is_cstring_ascii(const NtsString *s) {
  const uint32_t lendable = NTS_STRING_ASCII | NTS_STRING_NUL_FREE;
  return (s->flags & NTS_TWO_BYTE) == 0 &&
         (nts_str_proved(s, lendable) & lendable) == lendable;
}

/* `s` as a fresh `malloc`ed C string: the conversion both of the functions
 * below share. */
static char *nts_cstring_copy(const NtsString *s, bool ascii) {
  /* Three bytes per unit is the most any unit needs: a BMP code point is at
   * most three, and a supplementary one is four bytes for two units. */
  if ((size_t)s->length > (SIZE_MAX - 1u) / 3u) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  char *out =
      (char *)nts_side_heap_alloc((size_t)s->length * (ascii ? 1u : 3u) + 1u);
  if (!out) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  if (ascii) {
    memcpy(out, NTS_ELEMENTS(s, const unsigned char), s->length);
    out[s->length] = 0;
  } else {
    nts_write_cstring(s, out);
  }
  return out;
}

const char *nts_string_to_cstring(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  if (s == NULL) {
    return NULL;
  }
  const bool ascii = nts_is_cstring_ascii(s);
  if (ascii && nts_str_terminate(s)) {
    return NTS_ELEMENTS(s, const char);
  }
  return nts_cstring_copy(s, ascii);
}

static inline void nts_cstring_handoff(char *copy) {
#ifdef NTS_MEMORY_CENSUS
  /* The caller receives a libc allocation and can free it without calling
   * into the runtime. Only the time before the transfer belongs to nts. */
  census_give(copy, false);
#else
  (void)copy;
#endif
}

char *nts_string_to_owned_cstring(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  if (s == NULL) {
    return NULL;
  }
  char *out = nts_cstring_copy(s, nts_is_cstring_ascii(s));
  nts_cstring_handoff(out);
  return out;
}

char **nts_strings_to_cstrings(const NtsArray *array) {
  if (array == NULL) {
    return NULL;
  }
  uint32_t count = array->header.length;
  NtsString *const *items = NTS_ITEMS(array, NtsString *);
  /* One block: the table, its terminator, then every string's bytes. The
   * bound per string is the one `nts_string_to_cstring` allocates. */
  size_t table = ((size_t)count + 1u) * sizeof(char *);
  size_t bytes = table;
  for (uint32_t at = 0; at < count; at++) {
    const NtsString *s = items[at];
    if (s == NULL) {
      fprintf(stderr,
              "nts: a string array with a hole at index %u cannot cross to C "
              "as a NULL-terminated `char **`, which would end it there\n",
              (unsigned)at);
      abort();
    }
    size_t most = (size_t)s->length * 3u + 1u;
    if ((size_t)s->length > (SIZE_MAX - 1u) / 3u || bytes > SIZE_MAX - most) {
      fprintf(stderr, "nts: out of memory\n");
      abort();
    }
    bytes += most;
  }
  char *block = (char *)nts_side_heap_alloc(bytes);
  if (!block) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  char **out = (char **)(void *)block;
  char *cursor = block + table;
  for (uint32_t at = 0; at < count; at++) {
    out[at] = cursor;
    cursor += nts_write_cstring(items[at], cursor) + 1u;
  }
  out[count] = NULL;
  return out;
}

void nts_cstrings_release(char **c) { nts_heap_free(c); }

void nts_view_unlend(const NtsView *view) { (void)view; }
void nts_string_unlend(const NtsString *string) { (void)string; }

void *nts_array_handles(const NtsArray *array) {
  if (array == NULL) {
    return NULL;
  }
  void **items = NTS_ITEMS(array, void *);
  for (uint32_t at = 0; at < array->header.length; at++) {
    if (items[at] == NULL) {
      fprintf(stderr,
              "nts: an array of objects with nothing at index %u cannot cross "
              "to C, which would read the NULL as an object\n",
              (unsigned)at);
      abort();
    }
  }
  return items;
}

void nts_array_unlend(const NtsArray *array) { (void)array; }

NtsArray *nts_array_from_handles(void *const *items, uint32_t count,
                                 const NtsDescriptor *descriptor) {
  if (items == NULL && count > 0) {
    fprintf(stderr,
            "nts: the platform passed no array where it said there were %u "
            "objects\n",
            (unsigned)count);
    abort();
  }
  NtsArray *out = nts_array_allocate(descriptor, count);
  void *(*retain)(void *) = descriptor->foreign_slots[0].ops->retain;
  void **into = NTS_ITEMS(out, void *);
  for (uint32_t at = 0; at < count; at++) {
    if (items[at] == NULL) {
      fprintf(stderr,
              "nts: the platform passed a null element at index %u in an "
              "array of objects\n",
              (unsigned)at);
      abort();
    }
    into[at] = retain(items[at]);
  }
  return out;
}

void nts_boxed_unlend(const void *box) { (void)box; }

/* One descriptor for every boxed record: the box holds no reference -- a
 * GLib boxed record is plain C data, and a record whose fields held a
 * `GObject *` would be the first reason to revisit this `cyclic` of 0 -- so
 * the collector never looks inside one, and `nts_free_storage` gives the
 * record back through the box's own `free`. */
static const NtsDescriptor nts_desc_boxed = {
    .kind = NTS_KIND_BOXED,
    .size = (uint32_t)sizeof(NtsBoxed),
    .name = "boxed record",
    .element = NTS_ARRAY_UNKNOWN,
};

NtsHeader *nts_boxed_new(void *boxed, void (*free)(void *boxed, size_t data),
                         size_t data) {
  if (free == NULL) {
    fprintf(stderr, "nts: a boxed record with no function to free it\n");
    abort();
  }
  if (boxed == NULL) {
    return NULL;
  }
  NtsBoxed *box = (NtsBoxed *)nts_object_new(&nts_desc_boxed);
  box->boxed = boxed;
  box->free = free;
  box->data = data;
  return (NtsHeader *)box;
}

/* # A region's handle: what compiled code holds
 *
 * A counted box on the heap holding one region, so that reference counting
 * places the reset: the compiler holds the box wherever something read out of
 * the call's result is still used (`nts_region_hold`), and the release after
 * the last hold -- on every path, an exit or a raise included -- is the box's
 * death, which resets the region. */
#ifdef NTS_PROVIDER_RC
static void nts_region_box_free(void *boxed, size_t data) {
  (void)data;
  nts_region_reset((NtsRegion *)boxed);
}

NtsHeader *nts_region_begin(void) {
  /* Never inside another region's call. The box would be made, and later die,
   * in that region's accounting window; the compiler opens no region inside a
   * region's clone, whose allocations go to the outer region already. */
  if (nts_env->region) {
    fprintf(stderr, "nts: a region's handle was begun inside another "
                    "region's call\n");
    abort();
  }
  NtsBoxed *box = (NtsBoxed *)nts_object_new(&nts_desc_boxed);
  box->boxed = nts_region_open();
  box->free = nts_region_box_free;
  box->data = 0;
  return (NtsHeader *)box;
}

void nts_region_end_call(NtsHeader *box) {
  nts_region_suspend((NtsRegion *)((NtsBoxed *)box)->boxed);
}

void nts_region_keep(NtsHeader *box, NtsHeader *value) {
  if (!value) {
    return;
  }
  NtsRegion *region = (NtsRegion *)((NtsBoxed *)box)->boxed;
  if (region->kept_len == region->kept_cap) {
    uint32_t grown = region->kept_cap ? region->kept_cap * 2u : 4u;
    NtsHeader **moved = (NtsHeader **)nts_heap_resize(
        region->kept, grown * sizeof(NtsHeader *), 0);
    if (!moved) {
      fprintf(stderr, "nts: out of memory keeping a region's argument\n");
      abort();
    }
    region->kept = moved;
    region->kept_cap = grown;
  }
  nts_retain(value);
  region->kept[region->kept_len++] = value;
}

/* # A cohort's handle: one region per proved activation
 *
 * The compiler proves that every object a set of allocation sites makes in
 * one activation (one iteration of a loop) dies together, and that nothing
 * outlives the activation's end that could reach one (`hir::memory`'s cohort
 * plan). It makes this box where the activation begins, brackets each
 * selected allocation (and each growth of a selected array's elements) with
 * `nts_region_enter` and `nts_region_leave`, and holds the box after every
 * use of what the cohort made; the box's death resets the region, once per
 * activation, on every path. Only the bracketed operations allocate here:
 * every other allocation in the activation keeps its own home. */
NtsHeader *nts_region_cohort(void) {
  /* The box is a heap object: made in an active region it would be immortal
   * and never reset. The compiler brackets only allocations, never this. */
  if (nts_env->region) {
    fprintf(stderr, "nts: a cohort's handle was made inside an active "
                    "region\n");
    abort();
  }
  NtsBoxed *box = (NtsBoxed *)nts_object_new(&nts_desc_boxed);
  box->boxed = nts_region_new();
  box->free = nts_region_box_free;
  box->data = 0;
  return (NtsHeader *)box;
}

void nts_region_enter(NtsHeader *box) {
  nts_region_activate((NtsRegion *)((NtsBoxed *)box)->boxed);
}

void nts_region_leave(NtsHeader *box) {
  nts_region_suspend((NtsRegion *)((NtsBoxed *)box)->boxed);
}

#if NTS_POISON
static const NtsRegion *nts_region_audited;

static void nts_region_audit_child(NtsHeader *child) {
  if (child != NULL && nts_region_owns(nts_region_audited, child)) {
    fprintf(stderr, "nts: a region was reset while a buffered cycle "
                    "candidate still points into it\n");
    abort();
  }
}

static void nts_region_audit_collector(const NtsRegion *region) {
  nts_region_audited = region;
  for (size_t index = 0; index < nts_env->roots_len; index++) {
    NtsHeader *root = nts_env->roots[index];
    if (nts_region_owns(region, root)) {
      fprintf(stderr, "nts: a region was reset while one of its objects is a "
                      "buffered cycle candidate\n");
      abort();
    }
    if ((root->flags & NTS_DYING) == 0) {
      nts_each_reference(root, nts_region_audit_child, NTS_EDGES_TRACED);
    }
  }
  nts_region_audited = NULL;
}
#endif
#else
NtsHeader *nts_region_begin(void) { return NULL; }
void nts_region_end_call(NtsHeader *box) { (void)box; }
void nts_region_keep(NtsHeader *box, NtsHeader *value) {
  (void)box;
  (void)value;
}
NtsHeader *nts_region_cohort(void) { return NULL; }
void nts_region_enter(NtsHeader *box) { (void)box; }
void nts_region_leave(NtsHeader *box) { (void)box; }
#endif

/* Nothing, and that is the point: a use of the box that the backends render as
 * nothing, so its release cannot come before it. */
void nts_region_hold(const NtsHeader *box) { (void)box; }

NtsArray *nts_strings_from_cstrings(const char *const *c, bool required) {
  if (c == NULL) {
    if (required) {
      fprintf(stderr, "nts: a C function declared to return an array of "
                      "strings returned NULL\n");
      abort();
    }
    return NULL;
  }
  uint32_t count = 0;
  while (c[count] != NULL) {
    if (count == UINT32_MAX) {
      fprintf(stderr, "nts: out of memory\n");
      abort();
    }
    count++;
  }
  NtsArray *array = nts_array_new(&nts_desc_ref_acyclic, count);
  for (uint32_t at = 0; at < count; at++) {
    NTS_ITEMS(array, NtsString *)[at] = nts_string_from_cstring(c[at]);
  }
  return array;
}

/* A lent answer is the string's own storage, and anything else was
 * allocated: the source is what tells the two apart. */
void nts_cstring_release(const NtsString *s, const char *c) {
  if (s != NULL && c == (const char *)NTS_ELEMENTS(s, unsigned char)) {
    return;
  }
  nts_heap_free((void *)c);
}

/* The index of the first zero unit, or `length` when there is none. */
static uint32_t nts_first_zero_unit(const NtsString *s) {
  for (uint32_t at = 0; at < s->length; at++) {
    if (nts_unit(s, at) == 0u) {
      return at;
    }
  }
  return s->length;
}

const uint16_t *nts_string_to_utf16(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  if (s == NULL) {
    return NULL;
  }
  uint32_t zero =
      (nts_str_proved(s, NTS_STRING_NUL_FREE) & NTS_STRING_NUL_FREE) != 0
          ? s->length
          : nts_first_zero_unit(s);
  if (zero != s->length) {
    fprintf(stderr,
            "nts: a string containing U+0000 at index %u cannot cross to C "
            "as a NUL-terminated UTF-16 string\n",
            (unsigned)zero);
    abort();
  }
  if ((s->flags & NTS_TWO_BYTE) != 0 && nts_str_terminate(s)) {
    return NTS_ELEMENTS(s, uint16_t);
  }
  uint16_t *out =
      (uint16_t *)nts_side_heap_alloc(((size_t)s->length + 1u) * 2u);
  if (!out) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  nts_widen(out, s);
  out[s->length] = 0;
  return out;
}

void nts_utf16_release(const NtsString *s, const uint16_t *units) {
  if (s != NULL && units == NTS_ELEMENTS(s, uint16_t)) {
    return;
  }
  nts_heap_free((void *)units);
}

/* A `StringView` parameter: the string the compiled program lent, read where
 * it is stored. No copy and no scan, so it is exact by construction -- the
 * units are the string's, whatever they hold. */
NtsStringView nts_string_view(const NtsBorrowedString *string) {
  const NtsString *s = (const NtsString *)string;
  if (s == NULL) {
    return (NtsStringView){NULL, 0, 0};
  }
  uint32_t flags = 0;
  if (s->flags & NTS_TWO_BYTE) {
    flags |= NTS_STRING_VIEW_WIDE;
  }
  if ((s->flags & NTS_STRING_STATIC) != 0) {
    flags |= NTS_STRING_VIEW_IMMORTAL;
  }
  return (NtsStringView){NTS_ELEMENTS(s, const unsigned char), s->length,
                         flags};
}

NtsString *nts_string_from_cstring(const char *c) {
  if (c == NULL) {
    return NULL;
  }
  return nts_string_from_utf8(c, strlen(c));
}

NtsString *nts_string_from_required_cstring(const char *c) {
  if (c == NULL) {
    fprintf(stderr, "nts: a native function declared to return a `string` "
                    "returned NULL; declare it `string | null`\n");
    abort();
  }
  return nts_string_from_utf8(c, strlen(c));
}

NtsString *nts_string_from_view(const NtsStringView *view) {
  if (view == NULL) {
    return NULL;
  }
  if (view->length > (uint32_t)NTS_MAX_LENGTH) {
    fprintf(stderr, NTS_REFUSED "a string of %u code units is too long\n",
            view->length);
    abort();
  }
  const bool wide = (view->flags & NTS_STRING_VIEW_WIDE) != 0;
  /* Every answer is a string of its own, the empty one included: both
   * entries are declared `NTS_ALLOCATES`, so two results are never one
   * object (`nts_empty_string` is shared, and an empty view lends nothing). */
  if ((view->flags & NTS_STRING_VIEW_IMMORTAL) != 0 && view->length != 0u) {
    /* The foreign view guarantees process-lifetime storage. Its span has
     * no termination guarantee, even when the data happens to be a literal. */
    NtsInlineString *out =
        (NtsInlineString *)nts_alloc(sizeof(NtsInlineString));
    out->header =
        (NtsHeader){wide ? &nts_desc_string2 : &nts_desc_string1,
                    nts_fresh_count(), wide ? NTS_TWO_BYTE : 0u, view->length};
    out->data = view->units;
    nts_note_allocation();
    return &out->header;
  }
  if (wide) {
    return nts_str_alloc((const uint16_t *)view->units, view->length);
  }
  NtsString *out = nts_str_raw(view->length, 0);
  if (view->length != 0u) {
    memcpy(NTS_ELEMENTS(out, unsigned char), view->units, view->length);
  }
  return out;
}

NtsString *nts_string_from_required_view(const NtsStringView *view) {
  if (view == NULL) {
    fprintf(stderr, "nts: a native function declared to return a "
                    "`StringView` returned NULL; declare it `StringView | "
                    "null`\n");
    abort();
  }
  return nts_string_from_view(view);
}

void *nts_closure_lend(NtsHeader *closure) {
  nts_retain(closure);
  return closure;
}

void nts_closure_unlend(void *context) { nts_release((NtsHeader *)context); }

/* Owner thread only, as the pair above: a bridge runs where C calls it, and
 * the library calling it back is on the loop that lent it. */
static size_t nts_owed_callbacks;

void *nts_closure_lend_once(NtsHeader *closure) {
  nts_owed_callbacks++;
  return nts_closure_lend(closure);
}

void nts_closure_unlend_once(void *context) {
  nts_owed_callbacks--;
  nts_closure_unlend(context);
}

size_t nts_closures_owed(void) { return nts_owed_callbacks; }

void (*nts_closure_notify(void))(void *) { return nts_closure_unlend; }
