/* Json quote. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* # JSON's quoted strings: 25.5.4.3 `QuoteJSONString`
 *
 * `runtime/web-platform/src/json/text.ts` is the specification and the oracle.
 * Its `quoteJSONString` and `firstEscapeIndex` call these where the target
 * provides them (`typeof nts_json_quote === "function"`, which `hir::features`
 * answers per backend) and keep their own loops everywhere else, so node, Bun
 * and every target without them run the TypeScript, and any difference is a
 * disagreement the differential sees.
 *
 * Table 78 escapes seven units by name -- `\b`, `\t`, `\n`, `\f`, `\r`, `\"`
 * and `\\` -- and every other control character, and a surrogate with no
 * partner, is `\uXXXX` in lowercase. A well-formed pair is one code point and
 * is written as it stands; `/` and U+007F are written bare.
 *
 * Almost nothing in a document needs any of it, so the work is finding the
 * first unit that does: 32 bytes at a time with AVX2 (x86-64-v3, the default
 * native target), 16 with SSE2, eight in a little-endian 64-bit word, and
 * units otherwise. Narrow scans below 16 remaining units stay inline; the
 * long scan and the wide scan stay out of line. A tail shorter than a step is
 * read as the last
 * whole step, overlapping what was already read, with the units before it
 * shifted out of the answer. A wide string's surrogates are found as
 * candidates by the same comparison and settled one by one, against their
 * neighbour. */

/* Bit 7 of each byte of `word` set where JSON text escapes that byte: below
 * U+0020, `"` or `\`. Exact per byte -- no carry crosses into a neighbour, as
 * the classic has-a-zero-byte trick's borrow does -- so the lowest set bit is
 * the first such byte whatever the bytes before it were, which the overlapping
 * last step relies on. */
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
static inline uint64_t nts_json_escapes_in_word(uint64_t word) {
  const uint64_t low = 0x7F7F7F7F7F7F7F7Full;
  const uint64_t high = 0x8080808080808080ull;
  /* Bit 7 set where a byte is at least U+0020: below 0x80 by the sum, at or
   * above it by its own bit. */
  const uint64_t printable = ((word & low) + 0x6060606060606060ull) | word;
  const uint64_t quote = word ^ 0x2222222222222222ull;
  const uint64_t backslash = word ^ 0x5C5C5C5C5C5C5C5Cull;
  /* Bit 7 clear only where the byte is zero: the sum reaches 0x80 for every
   * other below 0x80, and its own bit is set for the rest. */
  const uint64_t not_quote = ((quote & low) + low) | quote;
  const uint64_t not_backslash = ((backslash & low) + low) | backslash;
  return ~(printable & not_quote & not_backslash) & high;
}
#endif

#if defined(__SSE2__)
/* The bits of a 16-byte window's units JSON text escapes. */
static inline uint32_t nts_json_escapes_in_16(const unsigned char *at) {
  const __m128i bytes = _mm_loadu_si128((const __m128i *)(const void *)at);
  const __m128i hits = _mm_or_si128(
      _mm_or_si128(_mm_cmpeq_epi8(bytes, _mm_set1_epi8('"')),
                   _mm_cmpeq_epi8(bytes, _mm_set1_epi8('\\'))),
      _mm_cmpeq_epi8(_mm_min_epu8(bytes, _mm_set1_epi8(0x1F)), bytes));
  return (uint32_t)_mm_movemask_epi8(hits);
}
#endif

/* The long part of a narrow scan, where at least 16 units remain: 32 bytes a
 * step with AVX2, then 16 with SSE2 (or eight in a word), the last step
 * overlapping what was read. Out of line: a key or a short value never comes
 * here. */
static NTS_NOINLINE uint32_t nts_json_scan_narrow_long(
    const unsigned char *units, uint32_t at, uint32_t length) {
#if defined(__AVX2__)
  const __m256i quote = _mm256_set1_epi8('"');
  const __m256i backslash = _mm256_set1_epi8('\\');
  const __m256i control = _mm256_set1_epi8(0x1F);
  while (length - at >= 32u) {
    const __m256i bytes =
        _mm256_loadu_si256((const __m256i *)(const void *)(units + at));
    const __m256i hits = _mm256_or_si256(
        _mm256_or_si256(_mm256_cmpeq_epi8(bytes, quote),
                        _mm256_cmpeq_epi8(bytes, backslash)),
        _mm256_cmpeq_epi8(_mm256_min_epu8(bytes, control), bytes));
    const uint32_t mask = (uint32_t)_mm256_movemask_epi8(hits);
    if (mask != 0u) {
      return at + (uint32_t)__builtin_ctz(mask);
    }
    at += 32u;
  }
#endif
#if defined(__SSE2__)
  while (at < length) {
    const uint32_t from = length - at < 16u ? length - 16u : at;
    const uint32_t mask = nts_json_escapes_in_16(units + from) >> (at - from);
    if (mask != 0u) {
      return at + (uint32_t)__builtin_ctz(mask);
    }
    at = from + 16u;
  }
  return length;
#else
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
  while (at < length) {
    const uint32_t from = length - at < 8u ? length - 8u : at;
    uint64_t word;
    memcpy(&word, units + from, sizeof word);
    const uint64_t mask = nts_json_escapes_in_word(word) >> (8u * (at - from));
    if (mask != 0u) {
      return at + (uint32_t)__builtin_ctzll(mask) / 8u;
    }
    at = from + 8u;
  }
#endif
  for (; at < length; at++) {
    if (units[at] < 0x20u || units[at] == '"' || units[at] == '\\') {
      return at;
    }
  }
  return length;
#endif
}

/* The first unit at or after `at` that JSON text escapes in a narrow string's
 * `units`, or `length`. A narrow string holds no surrogate, so every candidate
 * is an answer. Inline for fewer than 16 units left: one 16-byte window
 * where the string has sixteen units, up to two words where it has eight,
 * else a unit at a time. */
__attribute__((always_inline)) static inline uint32_t
nts_json_scan_narrow(const unsigned char *units, uint32_t at, uint32_t length) {
  if (length - at >= 16u) {
    return nts_json_scan_narrow_long(units, at, length);
  }
#if defined(__SSE2__)
  if (length >= 16u) {
    const uint32_t from = length - 16u;
    const uint32_t mask = nts_json_escapes_in_16(units + from) >> (at - from);
    return mask != 0u ? at + (uint32_t)__builtin_ctz(mask) : length;
  }
#endif
#if __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
  while (at < length && length >= 8u) {
    const uint32_t from = length - at < 8u ? length - 8u : at;
    uint64_t word;
    memcpy(&word, units + from, sizeof word);
    const uint64_t mask = nts_json_escapes_in_word(word) >> (8u * (at - from));
    if (mask != 0u) {
      return at + (uint32_t)__builtin_ctzll(mask) / 8u;
    }
    at = from + 8u;
  }
#endif
  for (; at < length; at++) {
    if (units[at] < 0x20u || units[at] == '"' || units[at] == '\\') {
      return at;
    }
  }
  return length;
}

/* The first unit at or after `at` in a wide string's `units` that JSON text
 * escapes or that is a surrogate, which it escapes unless its partner is
 * beside it; or `length`. */
static uint32_t nts_json_candidates_wide(const uint16_t *units, uint32_t at,
                                         uint32_t length) {
#if defined(__AVX2__)
  const __m256i quote = _mm256_set1_epi16('"');
  const __m256i backslash = _mm256_set1_epi16('\\');
  const __m256i control = _mm256_set1_epi16(0x1F);
  const __m256i surrogate_bits = _mm256_set1_epi16((short)0xF800);
  const __m256i surrogate = _mm256_set1_epi16((short)0xD800);
  while (at < length && length >= 16u) {
    const uint32_t from = length - at < 16u ? length - 16u : at;
    const __m256i x =
        _mm256_loadu_si256((const __m256i *)(const void *)(units + from));
    const __m256i hits = _mm256_or_si256(
        _mm256_or_si256(_mm256_cmpeq_epi16(x, quote),
                        _mm256_cmpeq_epi16(x, backslash)),
        _mm256_or_si256(_mm256_cmpeq_epi16(_mm256_min_epu16(x, control), x),
                        _mm256_cmpeq_epi16(_mm256_and_si256(x, surrogate_bits),
                                           surrogate)));
    /* Two mask bits a unit. */
    const uint32_t mask =
        (uint32_t)_mm256_movemask_epi8(hits) >> (2u * (at - from));
    if (mask != 0u) {
      return at + (uint32_t)__builtin_ctz(mask) / 2u;
    }
    at = from + 16u;
  }
#endif
  for (; at < length; at++) {
    const uint16_t unit = units[at];
    if (unit < 0x20u || unit == '"' || unit == '\\' ||
        (unit & 0xF800u) == 0xD800u) {
      return at;
    }
  }
  return length;
}

/* `nts_json_scan_narrow` for a wide string: its candidates, less each lead
 * whose trail follows it, which is one code point written as it stands. */
static NTS_NOINLINE uint32_t nts_json_scan_wide(const uint16_t *units,
                                                uint32_t at, uint32_t length) {
  for (;;) {
    at = nts_json_candidates_wide(units, at, length);
    if (at == length || (units[at] & 0xF800u) != 0xD800u) {
      return at;
    }
    if (units[at] > 0xDBFFu || at + 1u == length ||
        (units[at + 1u] & 0xFC00u) != 0xDC00u) {
      return at;
    }
    at += 2u;
  }
}

/* The first unit at or after `at` that JSON text escapes in `s`, or its
 * length. */
__attribute__((always_inline)) static inline uint32_t
nts_json_scan(const NtsString *s, uint32_t at) {
  if ((s->flags & NTS_TWO_BYTE) != 0) {
    return nts_json_scan_wide(NTS_ELEMENTS(s, const uint16_t), at, s->length);
  }
  return nts_json_scan_narrow(NTS_ELEMENTS(s, const unsigned char), at,
                              s->length);
}

/* `nts_json_scan`, skipped where the facts prove there is nothing to find:
 * JSON-clean and well-formed, since a lone surrogate is escaped. */
static inline uint32_t nts_json_first_escape_at(const NtsString *s,
                                                uint32_t at) {
  const uint32_t clean = NTS_STRING_JSON_CLEAN | NTS_STRING_WELL_FORMED;
  if ((nts_str_proved(s, clean) & clean) != clean) {
    return nts_json_scan(s, at);
  }
  /* Starting the scan inside a pair exposes its trail even when the whole
   * string is well-formed. Every later pair in the suffix is complete. */
  if (at != 0 && (s->flags & NTS_TWO_BYTE) != 0 &&
      (NTS_ELEMENTS(s, const uint16_t)[at] & 0xFC00u) == 0xDC00u) {
    return at;
  }
  return s->length;
}

/* The escape JSON text writes for `unit`, which it escapes, into `text`; how
 * many units it is. */
static uint32_t nts_json_escape(char text[6], uint16_t unit) {
  static const char hex[] = "0123456789abcdef";
  text[0] = '\\';
  switch (unit) {
  case '"':
    text[1] = '"';
    return 2u;
  case '\\':
    text[1] = '\\';
    return 2u;
  case '\b':
    text[1] = 'b';
    return 2u;
  case '\t':
    text[1] = 't';
    return 2u;
  case '\n':
    text[1] = 'n';
    return 2u;
  case '\f':
    text[1] = 'f';
    return 2u;
  case '\r':
    text[1] = 'r';
    return 2u;
  default:
    text[1] = 'u';
    text[2] = hex[unit >> 12];
    text[3] = hex[(unit >> 8) & 0xFu];
    text[4] = hex[(unit >> 4) & 0xFu];
    text[5] = hex[unit & 0xFu];
    return 6u;
  }
}

/* How many units `s` quoted takes, `first` being its first escape: its own,
 * the two quotes, and what each escape adds. Wide enough for any string: the
 * caller decides what is too long. */
static uint64_t nts_json_quoted_length(const NtsString *s, uint32_t first) {
  uint64_t total = (uint64_t)s->length + 2u;
  char text[6];
  for (uint32_t at = first; at < s->length; at = nts_json_scan(s, at + 1u)) {
    total += nts_json_escape(text, nts_unit(s, at)) - 1u;
  }
  return total;
}

/* `count` units of ASCII `text` into `out` at unit `into`; where it ends. */
static inline uint32_t nts_json_put_text(NtsString *out, uint32_t into,
                                         const char *text, uint32_t count) {
  if ((out->flags & NTS_TWO_BYTE) != 0) {
    uint16_t *units = NTS_ELEMENTS(out, uint16_t) + into;
    for (uint32_t i = 0; i < count; i++) {
      units[i] = (unsigned char)text[i];
    }
  } else {
    unsigned char *bytes = NTS_ELEMENTS(out, unsigned char) + into;
    for (uint32_t i = 0; i < count; i++) {
      bytes[i] = (unsigned char)text[i];
    }
  }
  return into + count;
}

/* Units [from, to) of `s` into `out` at unit `into`, widened where `out` is
 * wide and `s` is not; where they end. `out` is never narrower than `s`. */
static inline uint32_t nts_json_put_units(NtsString *out, uint32_t into,
                                          const NtsString *s, uint32_t from,
                                          uint32_t to) {
  const uint32_t count = to - from;
  if ((out->flags & NTS_TWO_BYTE) == 0) {
    memcpy(NTS_ELEMENTS(out, unsigned char) + into,
           NTS_ELEMENTS(s, const unsigned char) + from, count);
  } else if ((s->flags & NTS_TWO_BYTE) != 0) {
    memcpy(NTS_ELEMENTS(out, uint16_t) + into,
           NTS_ELEMENTS(s, const uint16_t) + from,
           (size_t)count * sizeof(uint16_t));
  } else {
    uint16_t *units = NTS_ELEMENTS(out, uint16_t) + into;
    const unsigned char *bytes = NTS_ELEMENTS(s, const unsigned char) + from;
    for (uint32_t i = 0; i < count; i++) {
      units[i] = bytes[i];
    }
  }
  return into + count;
}

/* `s` quoted, into `out` from unit `into` on, `first` being its first escape:
 * the quote, each plain run and each escape, and the quote.
 * Every escape after the first is found by the same scan, resuming where the
 * last stopped, so `s` is read once end to end.
 *
 * `out` may be `s` itself, appended to in place: everything written lands at
 * or past `into`, which is at or past `s`'s length, and everything read is
 * before it. */
__attribute__((always_inline)) static inline uint32_t
nts_json_write(NtsString *out, uint32_t into, const NtsString *s,
               uint32_t first) {
  const uint32_t length = s->length;
  char text[6];
  uint32_t plain = 0;
  into = nts_json_put_text(out, into, "\"", 1u);
  for (uint32_t at = first; at < length; at = nts_json_scan(s, plain)) {
    into = nts_json_put_units(out, into, s, plain, at);
    into = nts_json_put_text(out, into, text,
                             nts_json_escape(text, nts_unit(s, at)));
    plain = at + 1u;
  }
  into = nts_json_put_units(out, into, s, plain, length);
  return nts_json_put_text(out, into, "\"", 1u);
}

/* How far past the first escape a string is written in one pass, into room
 * for the worst case -- six units for each unit left -- rather than counted
 * first and scanned twice. 64 units: at most 320 units of room a string never
 * uses, and only one that has an escape; one with none is sized exactly. */
#define NTS_JSON_ONE_PASS 64u

/* The room `s` quoted needs, `first` being its first escape: exact where
 * nothing or more than `NTS_JSON_ONE_PASS` units follow it, else the worst
 * case for what does (`nts_json_write` answers the exact end). */
static uint64_t nts_json_room(const NtsString *s, uint32_t first) {
  const uint32_t tail = s->length - first;
  if (tail == 0u || tail > NTS_JSON_ONE_PASS) {
    return nts_json_quoted_length(s, first);
  }
  return (uint64_t)s->length + 2u + 5u * (uint64_t)tail;
}

/* The worst case only where it is written in place anyway: an estimate
 * must never be what makes the append grow its string. So a room that did
 * not fit is measured exactly before growing, and may fit after all. */
static NTS_NOINLINE NtsString *
nts_str_add_json_quoted_grown(NtsString *a, const NtsString *s, uint32_t first,
                              uint64_t room, int consume) {
  const int wide = (s->flags & NTS_TWO_BYTE) != 0;
  if (room != (uint64_t)s->length + 2u) {
    room = nts_json_quoted_length(s, first);
  }
  if (consume && nts_str_fits(a, room, wide)) {
    a->length = nts_json_write(a, a->length, s, first);
    return a;
  }
  const uint32_t at = a->length;
  NtsString *out = nts_str_grow(a, room, wide);
  if (out == NULL) {
    out = NTS_REFUSED_STRING;
  } else {
    out->length = nts_json_write(out, at, s, first);
  }
  return nts_str_replaced(out, a, consume);
}

/* `a + quoteJSONString(s)`, by `nts_str_append_*`'s rules: wide where either
 * side is, as `nts_str_append` widens, and `s` read whole before `a` is
 * written, since it may be `a` itself. */
__attribute__((always_inline)) static inline NtsString *
nts_str_add_json_quoted(NtsString *a, const NtsString *s, int consume) {
  const uint32_t first = nts_json_first_escape_at(s, 0u);
  const uint64_t room = nts_json_room(s, first);
  if (consume && nts_str_fits(a, room, (s->flags & NTS_TWO_BYTE) != 0)) {
    a->length = nts_json_write(a, a->length, s, first);
    return a;
  }
  return nts_str_add_json_quoted_grown(a, s, first, room, consume);
}

NtsString *nts_json_quote(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  const uint32_t first = nts_json_first_escape_at(s, 0u);
  NtsString *out = nts_str_allocate_total(nts_json_room(s, first),
                                          (s->flags & NTS_TWO_BYTE) != 0);
  out->length = nts_json_write(out, 0u, s, first);
  out->flags |= (nts_str_facts(s) & NTS_STRING_ASCII) | NTS_STRING_WELL_FORMED |
                NTS_STRING_NUL_FREE;
  return out;
}

double nts_json_first_escape(const NtsString *s, double from) {
  NTS_NOT_REFUSED(s);
  /* The TypeScript loop's own guard: nothing from the end on, nor from NaN. */
  if (!(from < (double)s->length)) {
    return -1.0;
  }
  const uint32_t at =
      nts_json_first_escape_at(s, from > 0.0 ? (uint32_t)from : 0u);
  return at == s->length ? -1.0 : (double)at;
}

NtsString *nts_str_append_json_quoted(NtsString *a, const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_add_json_quoted(a, s, 1);
}

NtsString *nts_str_concat_json_quoted(const NtsString *a, const NtsString *s) {
  NTS_NOT_REFUSED(s);
  return nts_str_add_json_quoted((NtsString *)a, s, 0);
}

/* # The indent: 25.5.2's `space`
 *
 * `text` is what the writers made, so it is JSON with no space outside a
 * string, and its grammar alone places every line break: after an opening
 * bracket, after a comma and before a closing one, each followed by `gap` once
 * per level, and one space after a colon. An empty object or array stays
 * closed. The walk runs twice, to size the result and to fill it; everything
 * between two breaks is copied as one run. */

/* The unit after the string that opens at `at`. */
static inline uint32_t nts_json_string_end(const NtsString *text, uint32_t at) {
  for (at++;; at++) {
    const uint32_t unit = nts_unit(text, at);
    if (unit == '"') {
      return at + 1u;
    }
    at += unit == '\\';
  }
}

/* A line break and `depth` gaps, at unit `into` of `out`; where they end. With
 * no `out`, only where they would. */
__attribute__((always_inline)) static inline uint64_t
nts_json_break(NtsString *out, uint64_t into, const NtsString *gap,
               uint32_t depth) {
  if (out == NULL) {
    return into + 1u + (uint64_t)gap->length * depth;
  }
  uint32_t at = nts_json_put_text(out, (uint32_t)into, "\n", 1u);
  while (depth-- != 0u) {
    at = nts_json_put_units(out, at, gap, 0u, gap->length);
  }
  return at;
}

/* Units [from, to) of `text`, the same way. */
__attribute__((always_inline)) static inline uint64_t
nts_json_run(NtsString *out, uint64_t into, const NtsString *text,
             uint32_t from, uint32_t to) {
  return out == NULL ? into + (to - from)
                     : nts_json_put_units(out, (uint32_t)into, text, from, to);
}

/* `text` opened up into `out`, or only measured where `out` is NULL: how many
 * units it takes. */
__attribute__((always_inline)) static inline uint64_t
nts_json_open_up(NtsString *out, const NtsString *text, const NtsString *gap) {
  const uint32_t length = text->length;
  uint64_t into = 0;
  uint32_t depth = 0;
  uint32_t copied = 0;
  uint32_t at = 0;
  while (at < length) {
    const uint32_t unit = nts_unit(text, at);
    if (unit == '"') {
      at = nts_json_string_end(text, at);
      continue;
    }
    if (unit == '}' || unit == ']') {
      into = nts_json_run(out, into, text, copied, at);
      copied = at;
      depth--;
      into = nts_json_break(out, into, gap, depth);
      at++;
      continue;
    }
    at++;
    if (unit == '{' || unit == '[') {
      const uint32_t next = nts_unit(text, at);
      if (next == '}' || next == ']') {
        at++;
        continue;
      }
      depth++;
    } else if (unit != ',' && unit != ':') {
      continue;
    }
    into = nts_json_run(out, into, text, copied, at);
    copied = at;
    if (unit != ':') {
      into = nts_json_break(out, into, gap, depth);
    } else if (out == NULL) {
      into++;
    } else {
      into = nts_json_put_text(out, (uint32_t)into, " ", 1u);
    }
  }
  return nts_json_run(out, into, text, copied, length);
}

NtsString *nts_json_indent(const NtsString *text, const NtsString *gap,
                           uint32_t limit) {
  NTS_NOT_REFUSED(text);
  NTS_NOT_REFUSED(gap);
  /* No gap leaves the compact text, which may still be the caller's own to
   * append to, so the answer is a string of its own. */
  const int opened = gap->length != 0u;
  const int wide = ((text->flags | gap->flags) & NTS_TWO_BYTE) != 0;
  const uint64_t total =
      opened ? nts_json_open_up(NULL, text, gap) : text->length;
  NtsString *out = nts_str_join_allocation(total, wide, limit);
  if (out == NULL) {
    return NTS_REFUSED_STRING;
  }
  if (opened) {
    nts_json_open_up(out, text, gap);
  } else {
    nts_json_put_units(out, 0u, text, 0u, text->length);
  }
  return out;
}
