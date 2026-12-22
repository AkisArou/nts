/* Inline helpers. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* The coercions, as linkable symbols.
 *
 * `nts_to_int32` and its siblings are `static inline` in the header, which is
 * right for C -- every translation unit gets the ten instructions rather than a
 * call -- and invisible to any backend that is not a C compiler. A header is
 * not a contract another code generator can read.
 *
 * So the inline stays and this stands beside it: one definition, called by
 * nobody in C, giving a second backend a symbol to link against. It is the
 * smallest possible statement of the rule that what the runtime *offers* has
 * to be linkable, and the first thing across the C-to-LLVM boundary -- a double
 * in, an `int32_t` out, which is the simplest ABI there is to be wrong about.
 */
int32_t nts_to_int32_fn(double x) { return nts_to_int32(x); }

/* The presence bits, for exactly the same reason: two instructions in C and a
 * symbol everywhere else. The shift they apply is defined once, in the header,
 * and these are what stop a backend from needing to know it. */
/* `"k" in v` where `v` is `object` and some type declares `k` optionally. The
 * caller pairs this with an `instanceof`, so a non-reference reaching here is
 * the arm that already answered false. */
bool nts_presence_has_value(NtsValue value, uint32_t index) {
  if (!NTS_TAG_IS_MANAGED(nts_value_tag(value))) {
    return false;
  }
  const NtsHeader *object = nts_value_reference(value);
  return object && nts_presence_has(object, index);
}

void nts_presence_init_fn(NtsHeader *object, uint32_t mask) {
  nts_presence_init(object, mask);
}

void nts_presence_set_fn(NtsHeader *object, uint32_t index) {
  nts_presence_set(object, index);
}

void nts_presence_clear_fn(NtsHeader *object, uint32_t index) {
  nts_presence_clear(object, index);
}

bool nts_presence_has_fn(const NtsHeader *object, uint32_t index) {
  return nts_presence_has(object, index);
}

/* Rounding, for the same reason and with more in it: the header's definition
 * carries three cases a backend would have to get right on its own -- the half
 * that goes toward positive infinity, the value already integral near 2^53, and
 * the negative zero that `1 / x` can still tell apart. */
double nts_round_fn(double x) { return nts_round(x); }

/* The two comparisons, for the same reason. A backend that lowered these to
 * `llvm.minnum` would be right on ordinary numbers and wrong on both of the
 * cases these definitions exist for. */
double nts_min_fn(double a, double b) { return nts_min(a, b); }
double nts_max_fn(double a, double b) { return nts_max(a, b); }

/* The bounds checks, likewise. A backend that cannot read a C header cannot
 * inline `nts_check`, and reproducing it would be a second implementation of
 * the same rule to keep in step with the first. */
uint32_t nts_check_fn(const NtsArray *array, uint32_t index) {
  return nts_check(array, index);
}

uint32_t nts_index_fn(const NtsArray *array, double index) {
  return nts_index(array, index);
}

/* The growing pair, for the same reason: a backend that cannot inline needs the
 * rule as a symbol rather than a second copy of it. */
uint32_t nts_check_or_grow_fn(NtsArray *array, uint32_t index) {
  return nts_check_or_grow(array, index);
}

uint32_t nts_slot_or_grow_fn(NtsArray *array, double index) {
  return nts_slot_or_grow(array, index);
}

uint32_t nts_view_check_fn(const NtsView *view, uint32_t index) {
  return nts_view_check(view, index);
}

uint32_t nts_view_index_fn(const NtsView *view, double index) {
  return nts_view_index(view, index);
}

/* The frame-placed substring, likewise. Under `-flto` this is inlined and the
 * fast path costs a backend that cannot read the header nothing; without it,
 * one call -- still far cheaper than the allocation it replaces. */
__attribute__((always_inline)) NtsString *
nts_str_substring_into_fn(NtsHeader *into, const NtsString *s, double from,
                          double to) {
  NTS_NOT_REFUSED(s);
  return nts_str_substring_into(into, s, from, to);
}

/* The narrow coercions as linkable symbols. Each is one instruction around the
 * `uint32` reduction they already share, so out of line they cost a call that
 * `-flto` removes -- and in exchange a backend that cannot read a `static
 * inline` can compile `Uint8Array` arithmetic at all. `benches/cases/bytes` was
 * refused outright for want of one symbol. */
int8_t nts_to_int8_fn(double x) { return nts_to_int8(x); }
uint8_t nts_to_uint8_fn(double x) { return nts_to_uint8(x); }
int16_t nts_to_int16_fn(double x) { return nts_to_int16(x); }
uint16_t nts_to_uint16_fn(double x) { return nts_to_uint16(x); }

/* Reading a code unit, and the truthiness of a string.
 *
 * Both are `static inline` in the header for C's benefit and unreadable to any
 * other backend. Truthiness in particular is worth not reproducing: a string is
 * falsy when it is absent *or* empty, which is a null test and a length test
 * with a short circuit between them, and an LLVM backend that inlined it would
 * have to invent a basic block to keep the load out of the null case. */
uint16_t nts_unit_fn(const NtsString *s, uint32_t at) {
  NTS_NOT_REFUSED(s);
  return nts_unit(s, at);
}

double nts_str_char_code_at_fn(const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  return nts_str_char_code_at(s, at);
}

double nts_str_char_code_at_int_fn(const NtsString *s, int64_t at) {
  NTS_NOT_REFUSED(s);
  return nts_str_char_code_at_int(s, at);
}

__attribute__((always_inline)) uint16_t nts_inline_unit_fn(const NtsString *s,
                                                           uint32_t at) {
  NTS_NOT_REFUSED(s);
  return nts_inline_unit(s, at);
}

double nts_inline_char_code_at_fn(const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  return nts_inline_char_code_at(s, at);
}

double nts_inline_char_code_at_int_fn(const NtsString *s, int64_t at) {
  NTS_NOT_REFUSED(s);
  return nts_inline_char_code_at_int(s, at);
}

static NtsUnits nts_units_of(const void *data, uint32_t length,
                             uint32_t flags) {
  NtsUnits units;
  units.data = data;
  units.length = length;
  units.wide = (flags & NTS_TWO_BYTE) != 0;
  return units;
}

__attribute__((always_inline)) uint16_t nts_units_at_fn(const void *data,
                                                        uint32_t flags,
                                                        uint32_t at) {
  return nts_units_at(nts_units_of(data, 0, flags), at);
}

double nts_units_char_code_at_fn(const void *data, uint32_t length,
                                 uint32_t flags, double at) {
  return nts_units_char_code_at(nts_units_of(data, length, flags), at);
}

double nts_units_char_code_at_int_fn(const void *data, uint32_t length,
                                     uint32_t flags, int64_t at) {
  return nts_units_char_code_at_int(nts_units_of(data, length, flags), at);
}

bool nts_string_truthy(const NtsString *s) { return s != 0 && s->length != 0; }

/* The linkable companion to `nts_value_truthy`, which is a `static inline`.
 *
 * The C backend writes the inline one at the call site and the second backend
 * cannot: it emits calls by name, and a `static inline` has no name to call.
 * The same reason `nts_to_int32_fn` and `nts_round_fn` exist, and the same
 * suffix. */
bool nts_value_truthy_fn(NtsValue value) { return nts_value_truthy(value); }

/* And the same for the two mixed comparisons that are `static inline`.
 *
 * `x === 3` where `x` is erased is a tag test and a compare, which is small
 * enough to write at the call site and is why the header has it inline. The
 * second backend still needs a symbol. */
bool nts_value_eq_number_fn(NtsValue value, double number) {
  return nts_value_eq_number(value, number);
}

bool nts_value_eq_boolean_fn(NtsValue value, bool boolean) {
  return nts_value_eq_boolean(value, boolean);
}

uint32_t nts_to_uint32_fn(double x) { return nts_to_uint32(x); }

/* `String.fromCharCode(x)`: one UTF-16 code unit, from `ToUint16(x)`.
 *
 * `ToUint16` rather than a cast. The specification truncates towards zero,
 * takes the result modulo 2^16, and gives 0 for NaN and both infinities -- so
 * `String.fromCharCode(65601)` is "A" and `String.fromCharCode(NaN)` is
 * "\u0000". A `(uint16_t)` cast in C reaches the first of those by accident and
 * the second is undefined behaviour, which is why the conversion is shared with
 * the bitwise operators rather than written again here. */
NtsString *nts_string_from_char_code(double code) {
  return nts_string_from_char_code_into(NULL, code);
}

NtsString *nts_string_from_char_code_into(NtsHeader *into, double code) {
  uint16_t unit = nts_to_uint16(code);
  int wide = unit > 0xFFu;
  NtsString *out = nts_str_build(into, 1, wide);
  if (wide) {
    NTS_ELEMENTS(out, uint16_t)[0] = unit;
  } else {
    NTS_ELEMENTS(out, unsigned char)[0] = (unsigned char)unit;
  }
  return out;
}

/* `String.fromCodePoint(x)`, which is a different function and not a longer
 * name for the one above.
 *
 * A code point above 0xFFFF is *two* code units, so this can return a string of
 * length 2 where `fromCharCode` always returns one.
 *
 * **The range check is not here.** node throws a `RangeError` for anything that
 * is not an integer in [0, 0x10FFFF], and a `RangeError` is laid out by the
 * *program* -- its descriptor lives in the generated file -- so this function
 * has nothing to allocate and never did. It used to print the value and
 * `abort()` on that reasoning, which took the process down where node throws
 * something catchable: `punycode.ucs2.encode([NaN])` could not be tested at all
 * rather than failing one assertion. `hir::lower::guard_code_point` makes the
 * check where the class can be built, which is where `"x".repeat(-1)` already
 * put its own.
 *
 * What is left here is the empty string, and it is chosen the same way
 * `nts_str_repeat` chooses its clamp: a value that reaches this line got past
 * the guard, so the guard is broken, and the useful behaviour is the one a
 * differential can SEE. An `abort()` is a crashed case, which the harness
 * scores as declined and the step still reports as agreement -- measured, by
 * moving the guard's ceiling one past `0x10FFFF` and watching the suite stay
 * green. An empty string is a wrong answer, and a wrong answer is caught. */
NtsString *nts_string_from_code_point(double point) {
  return nts_string_from_code_point_into(NULL, point);
}

NtsString *nts_string_from_code_point_into(NtsHeader *into, double point) {
  if (!(point >= 0.0 && point <= 1114111.0) || point != nts_to_integer(point)) {
    return nts_str_build(into, 0, 0);
  }
  uint32_t value = (uint32_t)point;
  if (value <= 0xFFFFu) {
    return nts_string_from_char_code_into(into, (double)value);
  }
  NtsString *out = nts_str_build(into, 2, 1);
  out->flags |=
      NTS_STRING_WELL_FORMED | NTS_STRING_JSON_CLEAN | NTS_STRING_NUL_FREE;
  uint16_t *units = NTS_ELEMENTS(out, uint16_t);
  value -= 0x10000u;
  units[0] = (uint16_t)(0xD800u + (value >> 10));
  units[1] = (uint16_t)(0xDC00u + (value & 0x3FFu));
  return out;
}
