/* Value text. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* `typeof` for a tag.
 *
 * Allocates, because a string in this runtime is a heap object and there is no
 * static one to hand back. That cost is why the common shape -- comparing
 * against a literal -- wants folding to an integer compare rather than going
 * through here, and why `NtsTag`'s values are the spellings rather than an
 * arbitrary numbering: the fold is then a table lookup at compile time.
 *
 * An unrecognised tag **aborts, naming it**. It answered "undefined" once, on
 * the argument that a wrong word is easier to find than a death -- but it is
 * also easier not to find: a tag added without an arm here would print
 * `typeof handle` as "undefined" for as long as nobody looked, and a death
 * that names the tag says which value it died on. */
NtsString *nts_tag_name(uint32_t tag) {
  switch (tag) {
  case NTS_TAG_UNDEFINED:
    return nts_string_from_utf8("undefined", 9);
  case NTS_TAG_BOOLEAN:
    return nts_string_from_utf8("boolean", 7);
  case NTS_TAG_NUMBER:
    return nts_string_from_utf8("number", 6);
  case NTS_TAG_STRING:
    return nts_string_from_utf8("string", 6);
  case NTS_TAG_FUNCTION:
    return nts_string_from_utf8("function", 8);
  case NTS_TAG_SYMBOL:
    return nts_string_from_utf8("symbol", 6);
  case NTS_TAG_OBJECT:
  /* `typeof null` is `"object"`. A famous wart, and the specification's, so
   * the two tags answer with one spelling. */
  case NTS_TAG_NULL:
  /* A C library's object, as GJS answers for a `GObject`. */
  case NTS_TAG_HANDLE_GOBJECT:
  case NTS_TAG_HANDLE_OBJC:
  case NTS_TAG_HANDLE_COM:
    return nts_string_from_utf8("object", 6);
  case NTS_TAG_BIGINT:
    return nts_string_from_utf8("bigint", 6);
  default:
    fprintf(stderr, "nts: `typeof` of a value with tag %u, which is not one\n",
            tag);
    abort();
  }
}

__attribute__((always_inline)) void
nts_str_number_fragment(NtsStringFragment *part, double value) {
  const int32_t whole =
      value >= -2147483648.0 && value <= 2147483647.0 ? (int32_t)value : 0;
  if ((double)whole == value) {
    const bool negative = whole < 0;
    const uint32_t magnitude =
        negative ? 0u - (uint32_t)whole : (uint32_t)whole;
    part->storage.magnitude = magnitude;
    part->part = (NtsConcatPart){
        &part->storage.magnitude, nts_digits10(magnitude) + (uint32_t)negative,
        NTS_CONCAT_INTEGER | (negative ? NTS_CONCAT_NEGATIVE : 0u)};
    return;
  }
  char *text = part->storage.text;
  part->part = (NtsConcatPart){text, nts_number_format(text, value), 0};
}

void nts_str_bool_fragment(NtsStringFragment *part, bool value) {
  part->part =
      value ? (NtsConcatPart){"true", 4, 0} : (NtsConcatPart){"false", 5, 0};
}

/* `String(true)`. Two answers and no formatting. */
NtsString *nts_bool_to_string(bool value) {
  return value ? nts_string_from_utf8("true", 4)
               : nts_string_from_utf8("false", 5);
}

/* `String(2n)`, in decimal and exact.
 *
 * A `bigint` prints with no exponent and no rounding however large it is, which
 * is the whole reason it is not a double -- so this is repeated division rather
 * than anything `printf` offers, C having no conversion for a 128-bit integer.
 *
 * The magnitude is taken on the *unsigned* twin: the most negative value of a
 * two's-complement type has no positive counterpart, and negating it in the
 * signed type is undefined. */
static char *nts_bigint_digits(char *end, __int128 value) {
  const bool negative = value < 0;
  unsigned __int128 magnitude =
      negative ? (unsigned __int128)0 - (unsigned __int128)value
               : (unsigned __int128)value;
  do {
    *--end = (char)('0' + (unsigned)(magnitude % 10u));
    magnitude /= 10u;
  } while (magnitude != 0);
  if (negative) {
    *--end = '-';
  }
  return end;
}

static NtsString *nts_bigint_text(__int128 value, bool inspect) {
  char digits[41]; /* 39 digits, a sign, and an optional suffix. */
  char *end = digits + sizeof digits;
  if (inspect) {
    *--end = 'n';
  }
  const char *start = nts_bigint_digits(end, value);
  return nts_string_from_utf8(start, (size_t)(digits + sizeof digits - start));
}

void nts_str_bigint_fragment(NtsStringFragment *part, uint64_t low,
                             uint64_t high) {
  char *end = part->storage.text + sizeof part->storage.text;
  const unsigned __int128 bits = ((unsigned __int128)high << 64u) | low;
  const char *start = nts_bigint_digits(end, (__int128)bits);
  part->part = (NtsConcatPart){start, (uint32_t)(end - start), 0};
}

NtsString *nts_bigint_to_string(__int128 value) {
  return nts_bigint_text(value, false);
}

NtsString *nts_string_adopt_foreign(const NtsString *s) {
  const bool wide = (s->flags & NTS_TWO_BYTE) != 0;
  const uint32_t length = s->length;
  NtsString *copy = nts_str_raw(length, wide);
  memcpy(NTS_ELEMENTS(copy, unsigned char), NTS_STRING_DATA(s),
         (size_t)length * (wide ? 2u : 1u));
  return copy;
}
