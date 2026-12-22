/* String iteration. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* How many code units the code point at `at` occupies.
 *
 * A string iterates by code *point*: node yields three items for
 * `"a\u{1F600}b"`, of one, two and one units, where `length` is four. Stepping
 * by one unit would yield the halves of a surrogate pair as two separate
 * strings, each of them a lone surrogate, which is not what any program means.
 *
 * A high surrogate not followed by a low one is one unit wide and yields
 * itself, which is what JavaScript does with unpaired surrogates rather than
 * an error. */
double nts_str_point_width(const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  if (!(at >= 0.0) || at + 1.0 >= (double)s->length) {
    return 1.0;
  }
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    /* One byte per unit cannot hold a surrogate at all. */
    return 1.0;
  }
  const uint16_t *units = NTS_ELEMENTS(s, uint16_t);
  uint32_t index = (uint32_t)at;
  uint16_t high = units[index];
  uint16_t low = units[index + 1];
  bool paired =
      high >= 0xD800u && high <= 0xDBFFu && low >= 0xDC00u && low <= 0xDFFFu;
  return paired ? 2.0 : 1.0;
}
