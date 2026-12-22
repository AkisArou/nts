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
