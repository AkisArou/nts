/* Value equality. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* The out-of-line half of erased strict equality. Declared beside the inline
 * scalar forms in the header; here because they call through pointers. */
bool nts_value_eq_string(NtsValue value, const NtsString *text) {
  NTS_NOT_REFUSED(text);
  return value.tag == NTS_TAG_STRING &&
         nts_string_eq((const NtsString *)nts_value_reference(value), text);
}

bool nts_value_eq_reference(NtsValue value, const NtsHeader *reference) {
  return value.tag != NTS_TAG_BIGINT && NTS_TAG_IS_POINTER(value.tag) &&
         nts_value_reference(value) == reference;
}

/* Both sides erased. Different tags are unequal without further question --
 * `1 === "1"` is false -- and the same tag defers to the rule for that kind.
 *
 * `NaN === NaN` is false here and true in `nts_key_eq`, which is the whole
 * difference between strict equality and SameValueZero and the reason these
 * are two functions. */
bool nts_value_strict_eq(NtsValue a, NtsValue b) {
  if (a.tag != b.tag) {
    return false;
  }
  switch (a.tag) {
  case NTS_TAG_UNDEFINED:
    return true;
  case NTS_TAG_BOOLEAN:
    return nts_value_boolean(a) == nts_value_boolean(b);
  case NTS_TAG_NUMBER:
    return nts_value_number(a) == nts_value_number(b);
  case NTS_TAG_BIGINT:
    return nts_bigint_unbox((const NtsBigIntBox *)nts_value_reference(a)) ==
           nts_bigint_unbox((const NtsBigIntBox *)nts_value_reference(b));
  case NTS_TAG_STRING:
    return nts_string_eq((const NtsString *)nts_value_reference(a),
                         (const NtsString *)nts_value_reference(b));
  /* One C object is itself: the same tag, so the same family, and the same
   * address. */
  case NTS_TAG_HANDLE_GOBJECT:
  case NTS_TAG_HANDLE_OBJC:
  case NTS_TAG_HANDLE_COM:
    return nts_value_native(a) == nts_value_native(b);
  default:
    return nts_value_reference(a) == nts_value_reference(b);
  }
}

static double nts_number_order(double a, double b) {
  return a < b ? -1.0 : a > b ? 1.0 : a == b ? 0.0 : (double)NAN;
}

static double nts_bigint_order(NtsValue a, NtsValue b) {
  const __int128 left =
      nts_bigint_unbox((const NtsBigIntBox *)nts_value_reference(a));
  if (b.tag == NTS_TAG_STRING) {
    return nts_bigint_compare_string(left,
                                     (const NtsString *)nts_value_reference(b));
  }
  __int128 right;
  double number = 0.0;
  if (b.tag == NTS_TAG_BIGINT) {
    right = nts_bigint_unbox((const NtsBigIntBox *)nts_value_reference(b));
  } else {
    number = nts_value_to_number(b);
    if (isnan(number)) {
      return (double)NAN;
    }
    if (number >= 0x1p127) {
      return -1.0;
    }
    if (number < -0x1p127) {
      return 1.0;
    }
    right = (__int128)number;
  }
  if (left != right) {
    return left < right ? -1.0 : 1.0;
  }
  return nts_number_order(trunc(number), number);
}

double nts_primitive_order(NtsValue a, NtsValue b) {
  if (a.tag == NTS_TAG_STRING && b.tag == NTS_TAG_STRING) {
    return (double)nts_string_cmp((const NtsString *)nts_value_reference(a),
                                  (const NtsString *)nts_value_reference(b));
  }
  if (a.tag == NTS_TAG_BIGINT) {
    return nts_bigint_order(a, b);
  }
  if (b.tag == NTS_TAG_BIGINT) {
    return -nts_bigint_order(b, a);
  }
  return nts_number_order(nts_value_to_number(a), nts_value_to_number(b));
}

bool nts_primitive_equal(NtsValue a, NtsValue b) {
  if (a.tag == b.tag) {
    return nts_value_strict_eq(a, b);
  }
  const bool a_absent = a.tag == NTS_TAG_NULL || a.tag == NTS_TAG_UNDEFINED;
  const bool b_absent = b.tag == NTS_TAG_NULL || b.tag == NTS_TAG_UNDEFINED;
  if (a_absent || b_absent) {
    return a_absent && b_absent;
  }
  const bool a_coerces = a.tag == NTS_TAG_STRING || a.tag == NTS_TAG_BOOLEAN ||
                         a.tag == NTS_TAG_NUMBER || a.tag == NTS_TAG_BIGINT;
  const bool b_coerces = b.tag == NTS_TAG_STRING || b.tag == NTS_TAG_BOOLEAN ||
                         b.tag == NTS_TAG_NUMBER || b.tag == NTS_TAG_BIGINT;
  return a_coerces && b_coerces && nts_primitive_order(a, b) == 0.0;
}
