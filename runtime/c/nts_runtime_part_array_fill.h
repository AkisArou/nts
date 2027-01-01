/* Array fill. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* The elements of an array of numbers. */
static double *nts_numbers(const NtsArray *a) { return NTS_ITEMS(a, double); }

double nts_array_index_of(const NtsArray *a, double needle) {
  /* Strict equality, so a NaN is never found -- `[NaN].indexOf(NaN)` is -1.
   * `includes` differs here, deliberately. */
  const double *items = nts_numbers(a);
  for (uint32_t at = 0; at < a->header.length; at++) {
    if (items[at] == needle) {
      return (double)at;
    }
  }
  return -1.0;
}

double nts_array_last_index_of(const NtsArray *a, double needle) {
  const double *items = nts_numbers(a);
  for (uint32_t step = 0; step < a->header.length; step++) {
    uint32_t at = a->header.length - 1u - step;
    if (items[at] == needle) {
      return (double)at;
    }
  }
  return -1.0;
}

bool nts_array_includes(const NtsArray *a, double needle) {
  /* SameValueZero, which is `===` except that it finds a NaN. That one
   * difference is the thing an implementation is most likely to get wrong. */
  const double *items = nts_numbers(a);
  const int wanted_nan = needle != needle;
  for (uint32_t at = 0; at < a->header.length; at++) {
    if (wanted_nan ? items[at] != items[at] : items[at] == needle) {
      return true;
    }
  }
  return false;
}

double nts_array_at(const NtsArray *a, double at) {
  /* Out of range is `undefined`, and NaN is what a double has to say it with.
   * See `nts_array_pop` -- the compiler calls this one only where the result
   * was narrowed to a number. */
  double offset = nts_array_offset(a, at);
  return offset < 0 ? (double)NAN : nts_numbers(a)[(uint32_t)offset];
}

/* `at` where the result keeps its `undefined`. See `nts_array_pop_optional`. */
NtsValue nts_array_at_optional(const NtsArray *a, double at) {
  double offset = nts_array_offset(a, at);
  return offset < 0 ? nts_absent_number()
                    : nts_value_of_number(nts_numbers(a)[(uint32_t)offset]);
}

/* Hand back the array that was passed in, *borrowed*.
 *
 * `fill` and `reverse` work in place and return their receiver, which is what
 * makes `xs.fill(0).length` mean something. The receiver is a parameter, and
 * this function holds it only because its caller does.
 *
 * There was a retain here, and it was right for as long as a call's result was
 * unconditionally owned: without it the caller released its own reference *and*
 * this one, and the array was freed while still in use -- a live count that
 * went negative and elements that came back as whatever was allocated over
 * them, found by giving `examples/arrays` a `slice` and a `reverse` in one
 * expression. Invisible under NoGC, which frees nothing.
 *
 * What changed is the caller, not the argument. `own::RUNTIME_HANDS_BACK` names
 * these functions, so the result is recognized as one of the arguments and
 * borrowed -- and where the borrow cannot be proved safe the caller takes a
 * reference of its own rather than assuming this one. Retaining here as well
 * would be the same bug pointing the other way. */
static NtsArray *nts_array_same(NtsArray *a) { return a; }

NtsArray *nts_array_fill(NtsArray *a, double value) {
  double *items = nts_numbers(a);
  for (uint32_t at = 0; at < a->header.length; at++) {
    items[at] = value;
  }
  /* In place, returning what it was given -- which is what makes
   * `xs.fill(0).length` mean something. */
  return nts_array_same(a);
}

NtsArray *nts_array_fill_bool(NtsArray *a, bool value) {
  bool *items = NTS_ITEMS(a, bool);
  for (uint32_t at = 0; at < a->header.length; at++) {
    items[at] = value;
  }
  return nts_array_same(a);
}

NtsArray *nts_array_fill_value(NtsArray *a, NtsValue value) {
  NtsValue *items = NTS_ITEMS(a, NtsValue);
  for (uint32_t at = 0; at < a->header.length; at++) {
    /* Stored before the old element goes: its release can run a platform's
     * code, which may look at this array. */
    NtsValue old = nts_value_load(&items[at]);
    nts_value_retain(value);
    items[at] = value;
    nts_value_release(old);
  }
  return nts_array_same(a);
}

static inline NtsArray *nts_array_fill_counted(NtsArray *a, void *value,
                                               void *(*retain)(void *),
                                               void (*release)(void *),
                                               bool foreign) {
  void **items = NTS_ITEMS(a, void *);
  for (uint32_t at = 0; at < a->header.length; at++) {
    retain(value);
    void *old = items[at];
    if (foreign) {
      nts_call_foreign_release(release, old);
      items[at] = value;
    } else {
      /* Publish the counted replacement before a release can trace the array.
       */
      items[at] = value;
      release(old);
    }
  }
  return nts_array_same(a);
}
NtsArray *nts_array_fill_ref(NtsArray *a, void *value) {
  return nts_array_fill_counted(a, value, nts_count_managed,
                                nts_uncount_managed, false);
}
NtsArray *nts_array_fill_foreign(NtsArray *a, void *value) {
  const NtsFamilyOps *ops = nts_array_family(a);
  return nts_array_fill_counted(a, value, ops->retain, ops->release, true);
}

NtsArray *nts_array_fill_ref_fresh(NtsArray *a, void *value) {
  if (!value) {
    return nts_array_same(a);
  }
  void **items = NTS_ITEMS(a, void *);
  for (uint32_t at = 0; at < a->header.length; at++) {
    nts_count_managed(value);
    items[at] = value;
  }
  return nts_array_same(a);
}

NtsArray *nts_array_fill_value_fresh(NtsArray *a, NtsValue value) {
  NtsValue *items = NTS_ITEMS(a, NtsValue);
  for (uint32_t at = 0; at < a->header.length; at++) {
    nts_value_retain(value);
    items[at] = value;
  }
  return nts_array_same(a);
}
