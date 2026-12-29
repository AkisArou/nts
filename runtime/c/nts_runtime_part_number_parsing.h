/* Number parsing. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* The code units `trim` removes.
 *
 * The specification's `WhiteSpace` and `LineTerminator` together, which is not
 * "what `isspace` says": it includes NBSP, the BOM, and the Unicode space
 * separators, and excludes nothing an ASCII test would have caught. Written out
 * because the set is small, closed, and worth being able to read.
 *
 * Everything below NBSP is answered inline, before the call: the scans that
 * ask (`trim`, `parseInt`, `parseFloat`, `Number`) mostly meet ASCII, and each
 * stops at the first unit that is not a space.
 */
static bool nts_str_is_unicode_space(uint32_t unit) {
  switch (unit) {
  case 0x00A0: /* NBSP */
  case 0x1680:
  case 0x2028: /* LS */
  case 0x2029: /* PS */
  case 0x202F:
  case 0x205F:
  case 0x3000:
  case 0xFEFF: /* ZWNBSP, the byte order mark */
    return true;
  default:
    return unit >= 0x2000u && unit <= 0x200Au;
  }
}

static inline bool nts_str_is_space(uint32_t unit) {
  if (unit <= 0x20u) {
    /* TAB, LF, VT, FF, CR and SP. */
    return unit == 0x20u || unit - 0x09u <= 0x0Du - 0x09u;
  }
  /* Nothing from `!` up to NBSP is a space: a digit leaves here. */
  return unit >= 0xA0u && nts_str_is_unicode_space(unit);
}

/* StringIntegerLiteral, with magnitude retained only through 2^127. Past that
 * every native BigInt is smaller in magnitude. Continue validating all code
 * units after overflow: a huge integer followed by a dot is still invalid.
 * No string copy or arbitrary-precision allocation is needed for ordering. */
typedef struct {
  unsigned __int128 magnitude;
  bool negative;
  bool past;
} NtsIntegerString;

static bool nts_str_integer(const NtsString *s, NtsIntegerString *out) {
  if (s == NULL) {
    return false;
  }
  uint32_t from = 0;
  uint32_t to = s->length;
  while (from < to && nts_str_is_space(nts_unit(s, from))) {
    from++;
  }
  while (to > from && nts_str_is_space(nts_unit(s, to - 1))) {
    to--;
  }
  *out = (NtsIntegerString){0, false, false};
  if (from == to) {
    return true;
  }

  bool signed_decimal = false;
  uint16_t unit = nts_unit(s, from);
  if (unit == '+' || unit == '-') {
    signed_decimal = true;
    out->negative = unit == '-';
    from++;
  }
  uint32_t base = 10;
  if (!signed_decimal && to - from >= 2 && nts_unit(s, from) == '0') {
    switch (nts_unit(s, from + 1)) {
    case 'x':
    case 'X':
      base = 16;
      break;
    case 'o':
    case 'O':
      base = 8;
      break;
    case 'b':
    case 'B':
      base = 2;
      break;
    default:
      break;
    }
    if (base != 10) {
      from += 2;
    }
  }
  if (from == to) {
    return false;
  }

  const unsigned __int128 limit = (unsigned __int128)1 << 127;
  for (; from < to; from++) {
    unit = nts_unit(s, from);
    uint32_t digit;
    if (unit >= '0' && unit <= '9') {
      digit = (uint32_t)(unit - '0');
    } else if (unit >= 'a' && unit <= 'f') {
      digit = (uint32_t)(unit - 'a') + 10u;
    } else if (unit >= 'A' && unit <= 'F') {
      digit = (uint32_t)(unit - 'A') + 10u;
    } else {
      return false;
    }
    if (digit >= base) {
      return false;
    }
    if (!out->past) {
      if (out->magnitude > (limit - digit) / base) {
        out->past = true;
      } else {
        out->magnitude = out->magnitude * base + digit;
      }
    }
  }
  out->negative = out->negative && (out->past || out->magnitude != 0);
  return true;
}

double nts_bigint_compare_string(__int128 value, const NtsString *text) {
  NTS_NOT_REFUSED(text);
  NtsIntegerString parsed;
  if (!nts_str_integer(text, &parsed)) {
    return (double)NAN;
  }
  bool negative = value < 0;
  if (negative != parsed.negative) {
    return negative ? -1.0 : 1.0;
  }
  if (parsed.past) {
    return negative ? 1.0 : -1.0;
  }
  /* Unsigned negation also covers the asymmetric -2^127 endpoint. */
  unsigned __int128 magnitude =
      negative ? (unsigned __int128)0 - (unsigned __int128)value
               : (unsigned __int128)value;
  int order = (magnitude > parsed.magnitude) - (magnitude < parsed.magnitude);
  return (double)(negative ? -order : order);
}

/* `trim`, `trimStart` and `trimEnd`, which differ only in which ends they
 * move. One walk each way and then a slice, so a string with nothing to trim
 * still allocates a copy -- which is what every other string operation here
 * does, strings being immutable. */
static NtsString *nts_str_trimmed(const NtsString *s, bool start, bool end) {
  uint32_t from = 0;
  uint32_t to = s->length;
  if (start) {
    while (from < to && nts_str_is_space(nts_unit(s, from))) {
      from++;
    }
  }
  if (end) {
    while (to > from && nts_str_is_space(nts_unit(s, to - 1))) {
      to--;
    }
  }
  return nts_str_slice(s, (double)from, (double)to);
}

/* `Number(s)`, which the specification calls StringToNumber.
 *
 * Not a C parser on the whole string, which is the obvious implementation and
 * the wrong one. C's accepts spellings JavaScript does not -- `inf`, `nan` and
 * a hexadecimal *float* with a `p` exponent -- and JavaScript accepts some C's
 * does not, `0b`, `0o`. So the grammar is checked here and the value of a span
 * it admits as a decimal literal comes from `nts_decimal_value`, correctly
 * rounded, which a hand-rolled accumulate-and-scale is not.
 *
 * Whitespace is `nts_str_is_space`, the same predicate `trim` uses, because
 * StrWhiteSpace and TrimString's are the same set. An empty or all-space string
 * is +0 rather than NaN -- `Number("")` is 0 and `Number(" ")` is 0, which is
 * the case people are surprised by and the one node agrees with.
 *
 * Anything outside ASCII is NaN: no numeric literal has a code unit above 0x7F.
 * A narrow string's bytes are read where they are; a wide one's are copied,
 * and a single unit above 0x7F settles it before the copy finishes.
 */
static bool nts_number_span_is_decimal(const char *text, size_t length) {
  size_t at = 0;
  if (at < length && (text[at] == '+' || text[at] == '-')) {
    at++;
  }
  size_t before = at;
  while (at < length && text[at] >= '0' && text[at] <= '9') {
    at++;
  }
  size_t integral = at - before;
  size_t fractional = 0;
  if (at < length && text[at] == '.') {
    at++;
    size_t start = at;
    while (at < length && text[at] >= '0' && text[at] <= '9') {
      at++;
    }
    fractional = at - start;
  }
  /* `.` alone, `+.` and `-` are not literals. One digit somewhere is the whole
   * requirement, and it may be on either side of the point: `1.`, `.5` and `1`
   * are all numbers and `.` is not. */
  if (integral == 0 && fractional == 0) {
    return false;
  }
  if (at < length && (text[at] == 'e' || text[at] == 'E')) {
    at++;
    if (at < length && (text[at] == '+' || text[at] == '-')) {
      at++;
    }
    size_t start = at;
    while (at < length && text[at] >= '0' && text[at] <= '9') {
      at++;
    }
    if (at == start) {
      return false;
    }
  }
  return at == length;
}

/* A radix literal: `0x`, `0o`, `0b` and their capitals.
 *
 * Unsigned by grammar -- `-0x10` is NaN in JavaScript, not -16 -- so the sign
 * is not consumed before this is asked. Accumulated in `double` rather than an
 * integer type because the specification's answer for a literal past 2^53 is
 * the rounded double, and an integer accumulator would wrap instead. */
static bool nts_number_radix(const char *text, size_t length, double *out) {
  if (length < 3 || text[0] != '0') {
    return false;
  }
  double radix;
  switch (text[1]) {
  case 'x':
  case 'X':
    radix = 16.0;
    break;
  case 'o':
  case 'O':
    radix = 8.0;
    break;
  case 'b':
  case 'B':
    radix = 2.0;
    break;
  default:
    return false;
  }
  double value = 0.0;
  for (size_t at = 2; at < length; at++) {
    char unit = text[at];
    double digit;
    if (unit >= '0' && unit <= '9') {
      digit = (double)(unit - '0');
    } else if (unit >= 'a' && unit <= 'f') {
      digit = (double)(unit - 'a') + 10.0;
    } else if (unit >= 'A' && unit <= 'F') {
      digit = (double)(unit - 'A') + 10.0;
    } else {
      return false;
    }
    if (digit >= radix) {
      return false;
    }
    value = value * radix + digit;
  }
  *out = value;
  return true;
}

/* The double nearest a decimal literal the grammar here has already admitted --
 * `[+-]digits[.digits][e[+-]digits]`, a digit on one side of the point at
 * least, every byte ASCII -- through ffc (fast_float): correctly rounded, and
 * the C library's locale has no say. Out of range is still an answer, ±Infinity
 * or ±0 as the specification asks, which ffc writes before it says so. A span
 * it does not read to the end is not one this admitted, and is NaN. */
static double nts_decimal_value(const char *text, size_t length) {
  ffc_parse_options options = ffc_parse_options_default();
  options.format = FFC_PRESET_GENERAL | FFC_FORMAT_FLAG_NO_INFNAN |
                   FFC_FORMAT_FLAG_ALLOW_LEADING_PLUS;
  double value = (double)NAN;
  const ffc_result read =
      ffc_from_chars_double_options(text, text + length, &value, options);
  if (read.ptr != text + length || read.outcome == FFC_OUTCOME_INVALID_INPUT) {
    return (double)NAN;
  }
  return value;
}

/* StringToNumber on a trimmed, non-empty span of ASCII-or-not bytes:
 * `Infinity` with an optional sign, a radix literal (unsigned by grammar), a
 * decimal literal, or NaN. */
static double nts_number_literal(const char *text, size_t length) {
  const char *body = text;
  size_t remaining = length;
  bool negative = false;
  if (body[0] == '+' || body[0] == '-') {
    negative = body[0] == '-';
    body++;
    remaining--;
  }
  /* `Infinity` with an optional sign, and nothing else spelled with letters. */
  if (remaining == 8 && memcmp(body, "Infinity", 8) == 0) {
    return negative ? -(double)INFINITY : (double)INFINITY;
  }
  double answer;
  if (nts_number_radix(text, length, &answer)) {
    return answer;
  }
  if (nts_number_span_is_decimal(text, length)) {
    return nts_decimal_value(text, length);
  }
  return (double)NAN;
}

/* `Number(v)` on an erased value: ECMAScript ToNumber over the tags a value can
 * carry.
 *
 * Four of the five are the specification verbatim -- a number is itself, a
 * boolean is 1 or 0, `null` is +0, `undefined` is NaN -- and a string is
 * StringToNumber, which is `nts_str_to_number` above rather than a second
 * parser.
 *
 * A **reference** answers NaN, and that is the one arm that is not the whole
 * rule. ToNumber of an object is ToPrimitive first, which runs `valueOf` and
 * `toString` off a prototype chain: `Number([])` is 0 and `Number([5])` is 5,
 * neither of which this can produce. So the lowering only emits this call where
 * the checker's type or a builtin argument's tag guard admits no object. The
 * builtin guard throws for Symbol/BigInt before this call. The arm is here
 * because a tag switch with a hole is worse than one with an answer that cannot
 * be reached. NaN is also what the specification gives for a plain `{}`, so the
 * unreachable case is at least not a surprising number. */
double nts_value_to_number(NtsValue value) {
  switch (nts_value_tag(value)) {
  case NTS_TAG_NUMBER:
    return nts_value_number(value);
  case NTS_TAG_BOOLEAN:
    return nts_value_boolean(value) ? 1.0 : 0.0;
  case NTS_TAG_STRING:
    return nts_str_to_number((const NtsString *)nts_value_reference(value));
  case NTS_TAG_NULL:
    return 0.0;
  case NTS_TAG_BIGINT:
    fputs(NTS_REFUSED "an implicit conversion of a bigint to a number, which "
                      "is a TypeError\n",
          stderr);
    abort();
  default:
    return (double)NAN;
  }
}

double nts_value_to_number_explicit(NtsValue value) {
  if (nts_value_tag(value) == NTS_TAG_BIGINT) {
    return (double)nts_bigint_unbox(
        (const NtsBigIntBox *)nts_value_reference(value));
  }
  return nts_value_to_number(value);
}

/* `parseFloat(string)`.
 *
 * Not `strtod` on the whole string, and not `Number(s)` either. Three
 * differences, each of which is a wrong answer rather than a rounding:
 *
 *   parseFloat("0x10")   is 0   -- it parses "0" and stops at 'x'; strtod reads
 *                                  a hexadecimal float and answers 16
 *   parseFloat("inf")    is NaN -- strtod accepts "inf" and "nan", the language
 *                                  accepts only "Infinity"
 *   parseFloat("12abc")  is 12  -- Number("12abc") is NaN
 *
 * So the longest prefix the grammar admits is measured here and `strtod` is
 * given only that. It is the same split `nts_parse_int` makes for the same
 * reason: stopping where the text stops being a number is the whole of what
 * these two do that a conversion does not.
 *
 * The digits themselves are handed to `strtod` rather than accumulated, because
 * correctly rounding a decimal string to the nearest double is exactly what it
 * is for, and doing it by multiplication loses the last bit. */
