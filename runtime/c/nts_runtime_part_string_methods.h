/* String methods. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* A number a JSON tape holds (`nts_json.c`), as `JSON.parse` reads it: the
 * span the scan admitted is JSON's grammar, a subset of ffc's general one, so
 * its answer is the nearest double -- `-0` and `1e400` (Infinity) included.
 * Here rather than beside the scan because ffc is this file's. */
double nts_json_number(const NtsString *s, const NtsArray *tape, double at) {
  NTS_NOT_REFUSED(s);
  const double *items = NTS_ITEMS(tape, const double);
  const uint32_t entry = (uint32_t)at;
  const uint32_t start = (uint32_t)items[entry + 1];
  const uint32_t length = (uint32_t)items[entry + 2] - start;
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    return nts_decimal_value(NTS_ELEMENTS(s, const char) + start, length);
  }
  char stack[64];
  char *text =
      length <= sizeof stack ? stack : (char *)nts_side_heap_alloc(length);
  if (!text) {
    fprintf(stderr, NTS_REFUSED "out of memory reading a JSON number\n");
    abort();
  }
  const uint16_t *units = NTS_ELEMENTS(s, const uint16_t) + start;
  for (uint32_t i = 0; i < length; i++) {
    text[i] = (char)units[i];
  }
  const double value = nts_decimal_value(text, length);
  if (text != stack) {
    nts_heap_free(text);
  }
  return value;
}

/* StrWhiteSpaceChar is the same set used by trim. Keep the scan out of the
 * numeric entry paths, where a digit or sign already settles the question. */
static inline __attribute__((always_inline)) uint32_t
nts_number_space_end(NtsUnits input) {
  uint32_t at = 0;
  if (input.wide) {
    const uint16_t *text = input.data;
    while (at < input.length && nts_str_is_space(text[at])) {
      at++;
    }
  } else {
    const unsigned char *text = input.data;
    while (at < input.length && nts_str_is_space(text[at])) {
      at++;
    }
  }
  return at;
}

static NTS_NOINLINE uint32_t nts_skip_number_space(NtsUnits input) {
  return nts_number_space_end(input);
}

/* Specialize the grammar to the storage width at entry. The digit loops
 * then read one known-width unit at a time. */
static inline __attribute__((always_inline)) double
nts_parse_float_units(NtsUnits input) {
  uint32_t units = input.length;
  uint32_t at = 0;
  uint32_t first = nts_units_at(input, 0);
  /* The range contains the signs, dot and digits. Its other characters also
   * bypass trimming and are rejected by the grammar below. */
  if (first - '+' > '9' - '+') {
    at = nts_skip_number_space(input);
    if (at == units) {
      return (double)NAN;
    }
    first = nts_units_at(input, at);
  }
  uint32_t start = at;
  bool negative = first == '-';
  if (first == '+' || negative) {
    if (++at == units) {
      return (double)NAN;
    }
    first = nts_units_at(input, at);
  }
  if (first == 'I') {
    static const char infinity[] = "Infinity";
    if (units - at < sizeof infinity - 1) {
      return (double)NAN;
    }
    for (uint32_t i = 1; i < sizeof infinity - 1; i++) {
      if (nts_units_at(input, at + i) != (uint16_t)infinity[i]) {
        return (double)NAN;
      }
    }
    return negative ? -(double)INFINITY : (double)INFINITY;
  }

  uint32_t digits = at;
  while (at < units && nts_units_at(input, at) >= '0' &&
         nts_units_at(input, at) <= '9') {
    at++;
  }
  bool any = at > digits;
  if (at < units && nts_units_at(input, at) == '.') {
    at++;
    while (at < units && nts_units_at(input, at) >= '0' &&
           nts_units_at(input, at) <= '9') {
      at++;
      any = true;
    }
  }
  if (!any) {
    return (double)NAN;
  }
  /* An exponent counts only if it has at least one digit after it. `"1e"` is
   * 1 and not NaN, so the scan backs up rather than failing. */
  if (at < units &&
      (nts_units_at(input, at) == 'e' || nts_units_at(input, at) == 'E')) {
    uint32_t after = at + 1u;
    if (after < units && (nts_units_at(input, after) == '+' ||
                          nts_units_at(input, after) == '-')) {
      after++;
    }
    uint32_t exponent = after;
    while (after < units && nts_units_at(input, after) >= '0' &&
           nts_units_at(input, after) <= '9') {
      after++;
    }
    if (after > exponent) {
      at = after;
    }
  }

  /* The admitted prefix as bytes. Every unit in it is ASCII by construction --
   * a digit, a sign, a dot or an `e` -- so one byte each is exact and no
   * encoding step is needed: a narrow string's are read where they are. */
  uint32_t length = at - start;
  if (!input.wide) {
    return nts_decimal_value((const char *)input.data + start, length);
  }
  char stack[64];
  char *text = stack;
  if (length + 1u > sizeof stack) {
    text = (char *)nts_side_heap_alloc((size_t)length + 1u);
    if (!text) {
      return (double)NAN;
    }
  }
  for (uint32_t i = 0; i < length; i++) {
    text[i] = (char)nts_units_at(input, start + i);
  }
  text[length] = '\0';
  double value = nts_decimal_value(text, length);
  if (text != stack) {
    nts_heap_free(text);
  }
  return value;
}

static NTS_NOINLINE double nts_parse_float_wide(const NtsString *s) {
  return nts_parse_float_units((NtsUnits){NTS_STRING_DATA(s), s->length, true});
}

double nts_parse_float(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  if (!s || s->length == 0) {
    return (double)NAN;
  }
  if ((s->flags & NTS_TWO_BYTE) != 0) {
    return nts_parse_float_wide(s);
  }
  return nts_parse_float_units(
      (NtsUnits){NTS_STRING_DATA(s), s->length, false});
}

static inline double nts_parse_int_decimal(const unsigned char *text,
                                           const unsigned char *end,
                                           uint32_t digit, bool negative) {
  /* At most 15 decimal digits fit exactly in a double. Accumulate that
   * prefix as an integer, then keep the general parser's floating-point
   * accumulation for longer inputs. */
  const unsigned char *exact_end = end - text > 15 ? text + 15 : end;
  int64_t exact = digit;
  while (++text < exact_end) {
    digit = (uint32_t)*text - '0';
    if (digit > 9u) {
      return negative ? -(double)exact : (double)exact;
    }
    exact = exact * 10 + digit;
  }
  double value = (double)exact;
  for (; text < end; text++) {
    digit = (uint32_t)*text - '0';
    if (digit > 9u) {
      break;
    }
    value = value * 10.0 + (double)digit;
  }
  return negative ? -value : value;
}

static inline __attribute__((always_inline)) double
nts_parse_int_digits(NtsUnits input, uint32_t at, int32_t base, bool negative) {
  uint32_t units = input.length;
  if (base != 0 && (base < 2 || base > 36)) {
    return (double)NAN;
  }
  if ((base == 0 || base == 16) && at + 1 < units &&
      nts_units_at(input, at) == '0' &&
      (nts_units_at(input, at + 1) == 'x' ||
       nts_units_at(input, at + 1) == 'X')) {
    at += 2;
    base = 16;
  }
  if (base == 0) {
    base = 10;
  }
  if (base == 10 && !input.wide) {
    const unsigned char *text = input.data;
    uint32_t digit = (uint32_t)text[at] - '0';
    return digit <= 9u
               ? nts_parse_int_decimal(text + at, text + units, digit, negative)
               : (double)NAN;
  }
  double value = 0.0;
  uint32_t digits = 0;
  while (at < units) {
    uint16_t unit = nts_units_at(input, at);
    int32_t digit;
    if (unit >= '0' && unit <= '9') {
      digit = (int32_t)(unit - '0');
    } else if (unit >= 'a' && unit <= 'z') {
      digit = (int32_t)(unit - 'a') + 10;
    } else if (unit >= 'A' && unit <= 'Z') {
      digit = (int32_t)(unit - 'A') + 10;
    } else {
      break;
    }
    if (digit >= base) {
      break;
    }
    value = value * (double)base + (double)digit;
    digits++;
    at++;
  }
  if (digits == 0) {
    return (double)NAN;
  }
  return negative ? -value : value;
}

static inline __attribute__((always_inline)) double
nts_parse_int_slow_units(NtsUnits input, int32_t base) {
  uint32_t at = 0;
  uint32_t first = nts_units_at(input, 0);
  bool negative = false;
  if (first - '0' > 9u) {
    if (first != '+' && first != '-') {
      at = nts_number_space_end(input);
      if (at == input.length) {
        return (double)NAN;
      }
      first = nts_units_at(input, at);
    }
    negative = first == '-';
    if (first == '+' || negative) {
      if (++at == input.length) {
        return (double)NAN;
      }
    }
  }
  return nts_parse_int_digits(input, at, base, negative);
}

/* A tail from the narrow decimal path keeps the scan's live registers off
 * that path. Dispatch on width once for both the whitespace and digit loops. */
static NTS_NOINLINE double nts_parse_int_slow(const NtsString *s,
                                              int32_t base) {
  const NtsUnits input = nts_units(s);
  if (input.wide) {
    return nts_parse_int_slow_units((NtsUnits){input.data, input.length, true},
                                    base);
  }
  return nts_parse_int_slow_units((NtsUnits){input.data, input.length, false},
                                  base);
}

double nts_parse_int(const NtsString *s, int32_t base) {
  NTS_NOT_REFUSED(s);
  if (!s || s->length == 0) {
    return (double)NAN;
  }
  if ((s->flags & NTS_TWO_BYTE) != 0 || (base != 10 && base != 0)) {
    return nts_parse_int_slow(s, base);
  }
  const unsigned char *text = NTS_ELEMENTS(s, const unsigned char);
  const unsigned char *end = text + s->length;
  uint32_t digit = (uint32_t)*text - '0';
  bool negative = false;
  if (digit > 9u) {
    negative = *text == '-';
    if (*text != '+' && !negative) {
      return nts_parse_int_slow(s, base);
    }
    if (++text == end) {
      return (double)NAN;
    }
    digit = (uint32_t)*text - '0';
    if (digit > 9u) {
      return (double)NAN;
    }
  }
  if (base == 0 && digit == 0 && end - text >= 2 && (text[1] | 0x20) == 'x') {
    return nts_parse_int_slow(s, base);
  }
  return nts_parse_int_decimal(text, end, digit, negative);
}

double nts_str_to_number(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  if (s == NULL) {
    return 0.0;
  }
  const NtsUnits input = nts_units(s);
  /* A narrow string is already bytes, and NBSP is its only non-ASCII space. */
  if (!input.wide) {
    if (input.length == 0) {
      return 0.0;
    }
    const unsigned char *from = input.data;
    const unsigned char *to = from + input.length;
    while (from < to && nts_str_is_space(*from)) {
      from++;
    }
    while (to > from && nts_str_is_space(to[-1])) {
      to--;
    }
    return from == to
               ? 0.0
               : nts_number_literal((const char *)from, (size_t)(to - from));
  }
  const uint16_t *wide = input.data;
  uint32_t from = 0;
  uint32_t to = input.length;
  while (from < to && nts_str_is_space(wide[from])) {
    from++;
  }
  while (to > from && nts_str_is_space(wide[to - 1])) {
    to--;
  }
  if (from == to) {
    return 0.0;
  }

  size_t length = (size_t)(to - from);
  /* A wide one is copied to bytes. Long enough for every literal a program
   * writes and short enough to sit in a frame; past it a heap copy, since the
   * value is decided by the leading digits and the exponent and neither
   * survives truncation. The heap copy is scratch that never becomes an
   * object. Anything above 0x7F settles it. */
  char inline_buffer[256];
  char *text = inline_buffer;
  char *owned = NULL;
  if (length > sizeof inline_buffer) {
    owned = (char *)nts_side_heap_alloc(length);
    if (owned == NULL) {
      return (double)NAN;
    }
    text = owned;
  }
  for (size_t at = 0; at < length; at++) {
    uint32_t unit = wide[from + at];
    if (unit > 0x7Fu) {
      nts_heap_free(owned);
      return (double)NAN;
    }
    text[at] = (char)unit;
  }
  double answer = nts_number_literal(text, length);
  nts_heap_free(owned);
  return answer;
}

NtsString *nts_str_trim(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_trimmed(s, true, true);
}

NtsString *nts_str_trim_start(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_trimmed(s, true, false);
}

NtsString *nts_str_trim_end(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_trimmed(s, false, true);
}

/* `split`, with a string separator.
 *
 * Two passes, because an array is allocated at its final length: one to count
 * the pieces and one to cut them. The alternative is pushing into a growing
 * array, which reallocates and then has to be trimmed.
 *
 * Three answers here are the specification's rather than the obvious ones, and
 * node was asked for each:
 *
 *   "".split(",")   is [""]   -- one empty piece
 *   "".split("")    is []     -- *no* pieces, which is the one special case
 *   "a\u{1F600}".split("") is three, not two: an empty separator cuts between
 *                              code *units*, so a surrogate pair comes apart.
 *
 * The last is why this counts units rather than code points, deliberately,
 * where `for...of` over the same string counts points.
 */
NtsArray *nts_str_split(const NtsString *s, const NtsString *sep) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(sep);
  if (sep->length == 0) {
    NtsArray *out = nts_array_new(&nts_desc_ref_acyclic, (double)s->length);
    for (uint32_t at = 0; at < s->length; at++) {
      NTS_ITEMS(out, NtsHeader *)
      [at] = nts_str_slice(s, (double)at, (double)(at + 1));
    }
    return out;
  }

  uint32_t pieces = 1;
  if (sep->length <= s->length) {
    for (uint32_t at = 0; at + sep->length <= s->length;) {
      double found = nts_str_find(s, sep, at, 0);
      if (found < 0.0) {
        break;
      }
      pieces++;
      at = (uint32_t)found + sep->length;
    }
  }

  NtsArray *out = nts_array_new(&nts_desc_ref_acyclic, (double)pieces);
  uint32_t written = 0;
  uint32_t from = 0;
  while (written + 1 < pieces) {
    double found = nts_str_find(s, sep, from, 0);
    uint32_t cut = (uint32_t)found;
    NTS_ITEMS(out, NtsHeader *)
    [written++] = nts_str_slice(s, (double)from, (double)cut);
    from = cut + sep->length;
  }
  NTS_ITEMS(out, NtsHeader *)
  [written] = nts_str_slice(s, (double)from, (double)s->length);
  return out;
}

/* `replace` and `replaceAll`, with a string pattern.
 *
 * The replacement is not copied literally. `$` introduces four substitutions,
 * and every one of these answers was transcribed from node rather than reasoned
 * about:
 *
 *     "a-b".replace("-", "$$")     is "a$b"
 *     "a-b".replace("-", "[$&]")   is "a[-]b"    the match itself
 *     "a-b".replace("-", "[$`]")   is "a[a]b"    everything before it
 *     "a-b".replace("-", "[$']")   is "a[b]b"    everything after it
 *     "a-b".replace("-", "$x")     is "a$xb"     anything else stays literal
 *
 * `$1` through `$99` are group references. A *string* pattern has no groups, so
 * they fall into the literal case with everything else, and a trailing `$` at
 * the very end of the replacement is literal too.
 *
 * `$`` and `$'` are why this measures before it allocates instead of
 * computing one length up front: both expand to a slice of the subject whose
 * size depends on *where* the match was, so two matches of the same pattern can
 * contribute different amounts.
 *
 * The empty pattern is the awkward one, and node settled both halves:
 *
 *     "abc".replace("", "+")       is "+abc"     one match, at the front
 *     "abc".replaceAll("", "-")    is "-a-b-c-"  four, including both ends
 */

/* The next match at or after `from`, or -1. An empty pattern matches at every
 * position *including* the end, which is what puts a separator on both ends of
 * `"abc".replaceAll("", "-")`. */
static double nts_str_match_from(const NtsString *s, const NtsString *pattern,
                                 uint32_t from) {
  if (pattern->length == 0) {
    return from <= s->length ? (double)from : -1.0;
  }
  return nts_str_find(s, pattern, from, 0);
}

/* Copy `s[from..to)` to `out[at]`, returning where the next unit goes.
 *
 * `out` is narrow only when every input was, so the widths either match -- one
 * `memcpy` -- or the destination is wide and the source is not, which is the
 * one case that has to widen as it goes. */
static uint32_t nts_str_paste(NtsString *out, uint32_t at, const NtsString *s,
                              uint32_t from, uint32_t to) {
  uint32_t length = to > from ? to - from : 0u;
  if (length == 0) {
    return at;
  }
  if (out->flags & NTS_TWO_BYTE) {
    uint16_t *into = NTS_ELEMENTS(out, uint16_t) + at;
    if (s->flags & NTS_TWO_BYTE) {
      memcpy(into, NTS_ELEMENTS(s, const uint16_t) + from,
             (size_t)length * sizeof(uint16_t));
    } else {
      const unsigned char *bytes = NTS_ELEMENTS(s, const unsigned char) + from;
      for (uint32_t i = 0; i < length; i++) {
        into[i] = bytes[i];
      }
    }
  } else {
    memcpy(NTS_ELEMENTS(out, unsigned char) + at,
           NTS_ELEMENTS(s, const unsigned char) + from, length);
  }
  return at + length;
}

/* Expand one replacement for a match of `matched` units at `at`.
 *
 * With `out` null this measures and writes nothing, which is the first of the
 * two passes; with `out` set it writes and returns the same count. One function
 * for both so the two can never disagree about what `$'` means. */
static uint32_t nts_str_expand(const NtsString *rep, const NtsString *s,
                               uint32_t at, uint32_t matched, NtsString *out,
                               uint32_t cursor) {
  uint32_t written = 0;
  for (uint32_t i = 0; i < rep->length;) {
    if (nts_unit(rep, i) != '$' || i + 1 >= rep->length) {
      if (out) {
        cursor = nts_str_paste(out, cursor, rep, i, i + 1);
      }
      written++;
      i++;
      continue;
    }
    uint16_t next = nts_unit(rep, i + 1);
    uint32_t from = 0;
    uint32_t to = 0;
    switch (next) {
    case '$': /* an escaped dollar, which stands for one of itself */
      if (out) {
        cursor = nts_str_paste(out, cursor, rep, i, i + 1);
      }
      written++;
      i += 2;
      continue;
    case '&':
      from = at;
      to = at + matched;
      break;
    case '`':
      from = 0;
      to = at;
      break;
    case '\'':
      from = at + matched;
      to = s->length;
      break;
    default: /* `$x` is two literal characters, and so is a `$` before a digit
              */
      if (out) {
        cursor = nts_str_paste(out, cursor, rep, i, i + 2);
      }
      written += 2;
      i += 2;
      continue;
    }
    if (out) {
      cursor = nts_str_paste(out, cursor, s, from, to);
    }
    written += to - from;
    i += 2;
  }
  return written;
}

NtsString *nts_str_replace_general(const NtsString *s, const NtsString *pattern,
                                   const NtsString *replacement, bool all) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(pattern);
  NTS_NOT_REFUSED(replacement);
  /* An empty pattern advances by one so the walk terminates; a non-empty one
   * resumes past the match, which is what keeps `"aaa".replaceAll("aa", "b")`
   * to a single replacement, as node has it. */
  uint32_t step = pattern->length ? pattern->length : 1u;

  /* First pass: the exact length, since `$`` and `$'` make it depend on
   * every match position. */
  uint32_t total = 0;
  uint32_t last = 0;
  uint32_t at = 0;
  uint32_t matches = 0;
  for (;;) {
    double found = nts_str_match_from(s, pattern, at);
    if (found < 0.0) {
      break;
    }
    uint32_t m = (uint32_t)found;
    total += m - last;
    total += nts_str_expand(replacement, s, m, pattern->length, NULL, 0);
    last = m + pattern->length;
    at = m + step;
    matches++;
    if (!all) {
      break;
    }
  }
  if (matches == 0) {
    /* Nothing matched, so the answer *is* the subject, and it is handed back
     * retained rather than copied. Safe because a string is immutable and the
     * count is what decides its lifetime: the caller owns one reference either
     * way and cannot tell which object it got. A `replace` that finds nothing
     * is common enough to be worth not copying for. */
    nts_retain((NtsHeader *)s);
    return (NtsString *)s;
  }
  total += s->length - last;

  int wide = ((s->flags | replacement->flags) & NTS_TWO_BYTE) != 0;
  NtsString *out = nts_str_raw(total, wide);

  /* Second pass, following exactly the walk the first one took. */
  uint32_t cursor = 0;
  uint32_t written = 0;
  last = 0;
  at = 0;
  while (written < matches) {
    double found = nts_str_match_from(s, pattern, at);
    uint32_t m = (uint32_t)found;
    cursor = nts_str_paste(out, cursor, s, last, m);
    cursor += nts_str_expand(replacement, s, m, pattern->length, out, cursor);
    last = m + pattern->length;
    at = m + step;
    written++;
  }
  nts_str_paste(out, cursor, s, last, s->length);
  return out;
}

NtsString *nts_str_replace(const NtsString *s, const NtsString *pattern,
                           const NtsString *replacement) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(pattern);
  NTS_NOT_REFUSED(replacement);
  return nts_str_replace_general(s, pattern, replacement, false);
}

NtsString *nts_str_replace_all(const NtsString *s, const NtsString *pattern,
                               const NtsString *replacement) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(pattern);
  NTS_NOT_REFUSED(replacement);
  return nts_str_replace_general(s, pattern, replacement, true);
}

static inline const void *nts_string_operand_data(const NtsString *s,
                                                  uint32_t inline_storage) {
  return inline_storage ? nts_inline_string_data(s) : NTS_STRING_DATA(s);
}

/* Mixed-width equality can read both operands directly. */
static inline bool nts_string_eq_mixed(const unsigned char *narrow,
                                       const uint16_t *wide, uint32_t length) {
  for (uint32_t i = 0; i < length; i++) {
    if ((uint16_t)narrow[i] != wide[i]) {
      return false;
    }
  }
  return true;
}

/* Equality is by value, not by identity: `"a" + "b" === "ab"` is true in
 * JavaScript, and the two are different allocations. */
__attribute__((always_inline)) bool
nts_string_eq_storage(const NtsString *a, const NtsString *b,
                      uint32_t inline_operands) {
  if (a == b) {
    return true;
  }
  /* **A null is the absence, and the absence equals no string.**
   *
   * A nullable string slot holds `NULL` for `undefined`, so
   * `table["missing"] === "1"` arrives here as `(NULL, "1")` and this
   * dereferenced it -- `nts_string_eq` in `module.init`, SIGSEGV, with `http`'s
   * whole addon failing to load.
   *
   * The `a == b` above already answers `true` for two absences, which is what
   * `undefined === undefined` is, so only the mixed case is left and it is
   * `false` by the language. Reached the moment a program looked up a key that
   * is not there and compared the result, which `Record<string, string |
   * undefined>` invites -- and nothing had, because a dotted read on such a
   * type was refused and the bracketed form was rare. */
  if (a == 0 || b == 0) {
    return false;
  }
  if (a->length != b->length) {
    return false;
  }
  int a_wide = (a->flags & NTS_TWO_BYTE) != 0;
  int b_wide = (b->flags & NTS_TWO_BYTE) != 0;
  if (a_wide == b_wide) {
    size_t width = a_wide ? 2u : 1u;
    return memcmp(nts_string_operand_data(a, inline_operands & 1u),
                  nts_string_operand_data(b, inline_operands & 2u),
                  (size_t)a->length * width) == 0;
  }
  if (inline_operands == 0u) {
    const NtsString *narrow = a_wide ? b : a;
    const NtsString *wide = a_wide ? a : b;
    return nts_string_eq_mixed(NTS_ELEMENTS(narrow, unsigned char),
                               NTS_ELEMENTS(wide, uint16_t), a->length);
  }
  const void *a_units = nts_string_operand_data(a, inline_operands & 1u);
  const void *b_units = nts_string_operand_data(b, inline_operands & 2u);
  return nts_string_eq_mixed(a_wide ? b_units : a_units,
                             a_wide ? a_units : b_units, a->length);
}

bool nts_string_eq(const NtsString *a, const NtsString *b) {
  NTS_NOT_REFUSED(a);
  NTS_NOT_REFUSED(b);
  return nts_string_eq_storage(a, b, 0u);
}

typedef struct NtsKeyBytes {
  uint64_t head, tail;
} NtsKeyBytes;

/* The first and the last bytes of a text, up to eight of each: two loads that
 * may overlap. `nts_codegen_common::key_names::bytes` is the same. */
static inline NtsKeyBytes nts_key_bytes(const unsigned char *text,
                                        uint32_t length) {
  NtsKeyBytes of = {0, 0};
  if (length >= 8) {
    memcpy(&of.head, text, 8);
    memcpy(&of.tail, text + length - 8, 8);
  } else if (length >= 4) {
    uint32_t head, tail;
    memcpy(&head, text, 4);
    memcpy(&tail, text + length - 4, 4);
    of.head = head;
    of.tail = tail;
  } else if (length != 0) {
    of.head = text[0];
    of.tail = ((uint32_t)text[length >> 1] << 8) | text[length - 1];
  }
  return of;
}

/* What the first slot a key selects does not answer: a key that is no name or
 * is not in its own slot, a text of more than 16 units, whose middle is not in
 * its two words, and one stored two bytes a unit, which no table holds. */
__attribute__((cold, noinline)) static int32_t
nts_key_index_search(const NtsString *key, const NtsKeyNames *names,
                     NtsKeyBytes of, uint64_t at) {
  if ((key->flags & NTS_TWO_BYTE) != 0) {
    for (uint32_t name = 0; name < names->count; name++) {
      if (nts_string_eq(key, names->names[name])) {
        return (int32_t)name;
      }
    }
    return -1;
  }
  for (;; at = (at + 1) & (UINT64_MAX >> names->shift)) {
    const NtsKeySlot *slot = &names->slots[at];
    if (slot->length == NTS_KEY_SLOT_EMPTY ||
        (slot->length == key->length && slot->head == of.head &&
         slot->tail == of.tail &&
         (key->length <= 16 || nts_string_eq(key, slot->name)))) {
      return slot->position;
    }
  }
}

__attribute__((noinline)) static int32_t
nts_key_index_units(const NtsString *key, const NtsKeyNames *names) {
  uint32_t length = key->length;
  NtsKeyBytes of = nts_key_bytes(NTS_ELEMENTS(key, unsigned char), length);
  uint64_t word = (of.head ^ ((of.tail << 29) | (of.tail >> 35))) + length;
  uint64_t at = (word * names->multiplier) >> names->shift;
  const NtsKeySlot *slot = &names->slots[at];
  if (__builtin_expect(slot->head == of.head && slot->tail == of.tail &&
                           slot->length == length && length <= 16 &&
                           (key->flags & NTS_TWO_BYTE) == 0,
                       1)) {
    return slot->position;
  }
  return nts_key_index_search(key, names, of, at);
}

__attribute__((always_inline)) int32_t nts_key_index(const NtsString *key,
                                                     const NtsKeyNames *names) {
  NTS_NOT_REFUSED(key);
  if (names->count <= NTS_KEY_NAMES_FEW) {
    /* A name written in the program, or taken from an object's own keys, is
     * the literal itself. The bound is a constant to every compiled caller,
     * so this is one comparison a name and no loop. */
    for (uint32_t at = 0; at < names->count; at++) {
      if (key == names->names[at]) {
        return (int32_t)at;
      }
    }
  }
  return nts_key_index_units(key, names);
}

/* The order of two lengths whose shared units all agree: a prefix sorts
 * before its extension, and two strings of the same length are equal. */
static inline int nts_length_order(uint32_t a, uint32_t b) {
  return a == b ? 0 : a < b ? -1 : 1;
}

/* The two sides can have different widths. Compare their units directly
 * so a comparison never needs to allocate a widened operand. */
static inline __attribute__((always_inline)) int
nts_string_cmp_units(NtsUnits left, NtsUnits right) {
  const uint32_t shared =
      left.length < right.length ? left.length : right.length;
  for (uint32_t i = 0; i < shared; i++) {
    const uint16_t x = nts_units_at(left, i);
    const uint16_t y = nts_units_at(right, i);
    if (x != y) {
      return x < y ? -1 : 1;
    }
  }
  return nts_length_order(left.length, right.length);
}

/* Keep the wide paths out of the one-byte comparator a sort inlines. */
static NTS_NOINLINE int nts_string_cmp_wide(const NtsString *a,
                                            const NtsString *b) {
  const NtsUnits left = nts_units(a);
  const NtsUnits right = nts_units(b);
  return nts_string_cmp_units(left, right);
}

static NTS_NOINLINE int nts_string_cmp_wide_storage(NtsUnits left,
                                                    NtsUnits right) {
  return nts_string_cmp_units(left, right);
}

static inline __attribute__((always_inline)) int
nts_string_cmp_narrow(const NtsString *a, const NtsString *b,
                      uint32_t inline_operands) {
  /* Both one-byte, the common case: a word of each at a time, then the
   * first differing byte. Every load stays inside the shared units, and each
   * side's data pointer is read once. */
  const uint32_t shared = a->length < b->length ? a->length : b->length;
  const unsigned char *left = nts_string_operand_data(a, inline_operands & 1u);
  const unsigned char *right = nts_string_operand_data(b, inline_operands & 2u);
  uint32_t i = 0;
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
  for (; i + 8u <= shared; i += 8u) {
    uint64_t x;
    uint64_t y;
    memcpy(&x, left + i, 8u);
    memcpy(&y, right + i, 8u);
    if (x != y) {
      i += (uint32_t)__builtin_ctzll(x ^ y) / 8u;
      return left[i] < right[i] ? -1 : 1;
    }
  }
#endif
  for (; i < shared; i++) {
    if (left[i] != right[i]) {
      return left[i] < right[i] ? -1 : 1;
    }
  }
  return nts_length_order(a->length, b->length);
}

int nts_string_cmp(const NtsString *a, const NtsString *b) {
  NTS_NOT_REFUSED(a);
  NTS_NOT_REFUSED(b);
  if (a == b) {
    return 0;
  }
  if (((a->flags | b->flags) & NTS_TWO_BYTE) != 0) {
    return nts_string_cmp_wide(a, b);
  }
  return nts_string_cmp_narrow(a, b, 0u);
}

__attribute__((always_inline)) int
nts_string_cmp_storage(const NtsString *a, const NtsString *b,
                       uint32_t inline_operands) {
  if (a == b) {
    return 0;
  }
  if (((a->flags | b->flags) & NTS_TWO_BYTE) != 0) {
    const NtsUnits left = {nts_string_operand_data(a, inline_operands & 1u),
                           a->length, (a->flags & NTS_TWO_BYTE) != 0};
    const NtsUnits right = {nts_string_operand_data(b, inline_operands & 2u),
                            b->length, (b->flags & NTS_TWO_BYTE) != 0};
    return nts_string_cmp_wide_storage(left, right);
  }
  return nts_string_cmp_narrow(a, b, inline_operands);
}
