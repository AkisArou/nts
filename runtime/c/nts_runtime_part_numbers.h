/* Numbers. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* The `Number` predicates, each exactly specified -- no approximation here.
 *
 * A call rather than an expression because none of them is one operation. The
 * exception is `Number.isNaN`, which is `x != x` and is lowered as that: it
 * costs nothing, and folds away entirely where the specializer has narrowed the
 * value to an integer, which cannot be NaN. */
bool nts_is_finite(double x) { return isfinite(x); }

/* Finite and equal to its own truncation. `Math.floor` would do as well; the
 * point is that infinity is not an integer even though it has no fraction. */
bool nts_is_integer(double x) { return isfinite(x) && trunc(x) == x; }

/* An integer that a `double` represents uniquely: |x| <= 2^53 - 1. Above that
 * the spacing between representable doubles exceeds 1, so the value stands for
 * a range rather than for itself. */
bool nts_is_safe_integer(double x) {
  return nts_is_integer(x) && fabs(x) <= 9007199254740991.0;
}

/* The `Math` functions that are a call into libm, and the three that are not.
 *
 * Forwarded rather than lowered to an IR operation, because none of them is a
 * candidate for integer specialization -- a transcendental of an integer is not
 * an integer -- so an opcode would buy nothing and cost an arm in every pass.
 *
 * Each is checked against node rather than assumed to match libm. Two do not:
 * `pow` and `sign`. */

/* ECMAScript's exponentiation, which is **not** C's `pow`.
 *
 * Two divergences, and they are the same divergence twice: C99 answers 1 where
 * the specification answers NaN, both times because the *limit* is 1.
 *
 * The specification says that if the base is 1 or -1 and the exponent is an
 * infinity, the result is NaN. C99 says both are 1 -- and the difference is
 * reachable from ordinary source: `Math.pow(1, x)` where `x` overflows to
 * infinity.
 *
 * And `Number::exponentiate` step 1 is "if exponent is NaN, return NaN",
 * *before* it says anything about the base. C99 F.10.4.4 says `pow(+1, y)`
 * returns 1 for any y, **even a NaN**, so `1 ** NaN` answered 1 where node
 * answers NaN. Found by `test/language/expressions/exponentiation/
 * applying-the-exp-operator_A4.js`, which the census ran and which threw.
 *
 * Only `+1` needs it -- `pow(x, NaN)` is already NaN for every other base --
 * but the test is written on the exponent because that is where the
 * specification writes it, and a rule spelled as its own precondition is one
 * that keeps being true when the other arm moves. Note that `x ** 0` is
 * unaffected: zero is not a NaN, and both languages answer 1 for every base. */
double nts_math_pow(double base, double exponent) {
  if (exponent != exponent) {
    return NAN;
  }
  if ((base == 1.0 || base == -1.0) &&
      (exponent == INFINITY || exponent == -INFINITY)) {
    return NAN;
  }
  return pow(base, exponent);
}

/* `Math.sign`, which libm has no equivalent for. Zero keeps its sign and NaN
 * stays NaN, so this is neither `copysign` nor a pair of comparisons. */
double nts_math_sign(double x) {
  if (x != x || x == 0.0) {
    return x;
  }
  return x < 0.0 ? -1.0 : 1.0;
}

/* `Math.fround`: the nearest `float`, back as a `double`. */
double nts_math_fround(double x) { return (double)(float)x; }

/* `Math.f16round`: the nearest half, back as a `double`. Adding and taking away
 * 2^42 times `x`'s own power of two rounds it once, to even, at a half's last
 * place: 2^(e-10), and 2^-24 for everything below 2^-14. Through a `float` it
 * would round twice. */
double nts_math_f16round(double x) {
  const double size = fabs(x);
  if (!(size < 65520.0)) {
    return isnan(x) ? x : copysign(INFINITY, x);
  }
  uint64_t bits;
  memcpy(&bits, &size, sizeof(bits));
  bits &= UINT64_C(0x7FF0000000000000);
  if (bits < UINT64_C(0x3F10000000000000)) {
    bits = UINT64_C(0x3F10000000000000);
  }
  double step;
  memcpy(&step, &bits, sizeof(step));
  step *= 0x1p42;
  return copysign(size + step - step, x);
}

double nts_math_log(double x) { return log(x); }
double nts_math_log2(double x) { return log2(x); }
double nts_math_log10(double x) { return log10(x); }
double nts_math_log1p(double x) { return log1p(x); }
double nts_math_exp(double x) { return exp(x); }
double nts_math_expm1(double x) { return expm1(x); }
double nts_math_sin(double x) { return sin(x); }
double nts_math_cos(double x) { return cos(x); }
double nts_math_tan(double x) { return tan(x); }
double nts_math_asin(double x) { return asin(x); }
double nts_math_acos(double x) { return acos(x); }
double nts_math_atan(double x) { return atan(x); }
double nts_math_sinh(double x) { return sinh(x); }
double nts_math_cosh(double x) { return cosh(x); }
double nts_math_tanh(double x) { return tanh(x); }
double nts_math_cbrt(double x) { return cbrt(x); }
double nts_math_atan2(double y, double x) { return atan2(y, x); }
double nts_math_hypot(double a, double b) { return hypot(a, b); }
/* `Math.imul`: ToInt32 of each, the low 32 bits of the product, as a signed
 * integer. Multiplied as `uint32_t`, which wraps by definition -- an `int32_t`
 * product overflowing is undefined -- and folded back into the signed range by
 * comparison rather than by a cast whose result C leaves to the
 * implementation. */
double nts_math_imul(double a, double b) {
  uint32_t product = (uint32_t)nts_to_int32(a) * (uint32_t)nts_to_int32(b);
  return product <= (uint32_t)INT32_MAX ? (double)product
                                        : (double)product - 4294967296.0;
}

/* An integer's decimal digits, two at a time.
 *
 * quickjs-ng's `u32toa` is a divide-by-ten loop into a scratch buffer followed
 * by a `memcpy`, which measured 7.44ns for values up to a million -- most of
 * what `String(n)` costs, and more than twice what `std::to_string` takes for
 * the same work.
 *
 * This is the standard alternative and the reason it is faster is arithmetic
 * rather than cleverness: half as many divisions, the length known before the
 * first digit so the digits go straight into the caller's buffer, and no
 * second buffer to copy out of.
 *
 * A non-integer's digits come from zmij instead (`nts_number_digits`). */
static const char nts_digit_pairs[201] =
    "00010203040506070809101112131415161718192021222324252627282930313233343536"
    "37383940414243444546474849505152535455565758596061626364656667686970717273"
    "7475767778798081828384858687888990919293949596979899";

/* How many decimal digits `n` has. A comparison chain rather than a logarithm:
 * every branch here is perfectly predicted in a loop over similar values, and
 * the result is needed *before* the digits so they can be written backwards
 * into place. */
static uint32_t nts_digits10(uint32_t n) {
  if (n < 10u) {
    return 1;
  }
  if (n < 100u) {
    return 2;
  }
  if (n < 1000u) {
    return 3;
  }
  if (n < 10000u) {
    return 4;
  }
  if (n < 100000u) {
    return 5;
  }
  if (n < 1000000u) {
    return 6;
  }
  if (n < 10000000u) {
    return 7;
  }
  if (n < 100000000u) {
    return 8;
  }
  if (n < 1000000000u) {
    return 9;
  }
  return 10;
}

__attribute__((always_inline)) static inline void
nts_write_digit_pair(void *out, uint32_t at, uint32_t pair, bool wide) {
  if (wide) {
    ((uint16_t *)out)[at] = (unsigned char)nts_digit_pairs[pair];
    ((uint16_t *)out)[at + 1u] = (unsigned char)nts_digit_pairs[pair + 1u];
  } else {
    memcpy((char *)out + at, nts_digit_pairs + pair, 2u);
  }
}

__attribute__((always_inline)) static inline void
nts_write_trailing_digit_pair(void *out, uint32_t *at, uint32_t *n, bool wide) {
  *at -= 2u;
  const uint32_t quotient = *n / 100u;
  nts_write_digit_pair(out, *at, (*n - quotient * 100u) * 2u, wide);
  *n = quotient;
}

__attribute__((always_inline)) static inline void
nts_write_u32_digits_at_width(void *out, uint32_t n, uint32_t length,
                              bool wide) {
  /* A uint32 has at most four trailing pairs before its leading digit or
   * pair. The exact length selects the first write, including none for short
   * numbers. */
  uint32_t at = length;
  switch ((length - 1u) / 2u) {
  case 4:
    nts_write_trailing_digit_pair(out, &at, &n, wide);
    __attribute__((fallthrough));
  case 3:
    nts_write_trailing_digit_pair(out, &at, &n, wide);
    __attribute__((fallthrough));
  case 2:
    nts_write_trailing_digit_pair(out, &at, &n, wide);
    __attribute__((fallthrough));
  case 1:
    nts_write_trailing_digit_pair(out, &at, &n, wide);
    __attribute__((fallthrough));
  case 0:
    break;
  }
  if (at == 2u) {
    nts_write_digit_pair(out, 0, n * 2u, wide);
  } else if (wide) {
    ((uint16_t *)out)[0] = (uint16_t)('0' + n);
  } else {
    ((char *)out)[0] = (char)('0' + n);
  }
}

__attribute__((always_inline)) static inline void
nts_write_u32_digits(void *out, uint32_t n, uint32_t length, bool wide) {
#if NTS_POISON || !defined(__OPTIMIZE__)
  assert(length == nts_digits10(n));
#endif
  // Width is already decided by the allocation. Specialize the whole fill
  // once so that each pair can use its destination width directly.
  if (wide) {
    nts_write_u32_digits_at_width(out, n, length, true);
  } else {
    nts_write_u32_digits_at_width(out, n, length, false);
  }
}

/* The ordinary formatters know a range or a digit count at these calls.
 * Inline through the count dispatch so unused writes disappear there. */
__attribute__((always_inline)) static inline int nts_u32toa(char *buf,
                                                            uint32_t n) {
  const uint32_t length = nts_digits10(n);
  nts_write_u32_digits(buf, n, length, false);
  return (int)length;
}

/* `n`'s decimal digits, for a whole number below 2^53: at most sixteen, as a
 * high part and eight zero-padded low digits once it passes 32 bits. */
static int nts_u53toa(char *buf, uint64_t n) {
  if (n <= UINT32_MAX) {
    return nts_u32toa(buf, (uint32_t)n);
  }
  const int length = nts_u32toa(buf, (uint32_t)(n / 100000000u));
  uint32_t low = (uint32_t)(n % 100000000u);
  char *at = buf + length + 8;
  for (int pairs = 0; pairs < 4; pairs++) {
    const uint32_t pair = (low % 100u) * 2u;
    low /= 100u;
    *--at = nts_digit_pairs[pair + 1u];
    *--at = nts_digit_pairs[pair];
  }
  return length + 8;
}

/* The shortest digits that round-trip to `magnitude`, a finite positive
 * double, and where the decimal point goes among them: `0.00123` is `"123"`
 * with the point at -2, `1.5e300` is `"15"` at 301.
 *
 * zmij computes them (`zmij/README.md`): shortest, correctly rounded, and
 * verified. Its C entry points hand back text in Python's layout -- `0.001`,
 * `123.45`, `1.2345678901234568e+20`, `1e-07` -- and keep the decimal
 * significand and exponent internal, so they are read back from that text
 * here, at most 24 characters, before ECMAScript's layout places them. */
static int nts_number_digits(double magnitude, char *digits, int *point) {
  char text[zmij_double_buffer_size];
  const char *end = zmij_write(text, sizeof text, magnitude);
  const char *at = text;
  int length = 0;
  int before = 0;
  int zeros = 0;
  bool after = false;
  for (; at < end && *at != 'e'; at++) {
    if (*at == '.') {
      after = true;
    } else if (length == 0 && *at == '0') {
      /* A leading `0.` and the zeros after it place the point; they are not
       * digits of the answer. */
      zeros += after ? 1 : 0;
    } else {
      digits[length++] = *at;
      before += after ? 0 : 1;
    }
  }
  int exponent = 0;
  if (at < end) {
    const bool negative = at[1] == '-';
    for (at += 2; at < end; at++) {
      exponent = exponent * 10 + (*at - '0');
    }
    exponent = negative ? -exponent : exponent;
  }
  while (length > 1 && digits[length - 1] == '0') {
    length--;
  }
  *point = (before > 0 ? before : -zeros) + exponent;
  return length;
}

static char *nts_decimal_exponential(char *out, const char *digits, int length,
                                     int point) {
  *out++ = digits[0];
  if (length > 1) {
    *out++ = '.';
    memcpy(out, digits + 1, (size_t)(length - 1));
    out += length - 1;
  }
  *out++ = 'e';
  const int exponent = point - 1;
  *out++ = exponent < 0 ? '-' : '+';
  /* A finite binary64 decimal exponent needs at most three digits. */
  const uint32_t magnitude = (uint32_t)(exponent < 0 ? -exponent : exponent);
  const uint32_t digits_count = 1u + (magnitude >= 10u) + (magnitude >= 100u);
  nts_write_u32_digits(out, magnitude, digits_count, false);
  return out + digits_count;
}

/* ECMAScript's Number::toString(x) in radix 10, written into `out`, its length
 * returned: the one formatter behind every sink -- `String(n)`, templates and
 * `+`, JSON's numbers, `join`.
 *
 * At most 25 characters (`-0.000001` and seventeen digits), which every
 * caller's storage holds. */
static uint32_t nts_number_format(char *out, double x) {
  if (x != x) {
    memcpy(out, "NaN", 3);
    return 3;
  }
  if (isinf(x)) {
    if (x < 0) {
      memcpy(out, "-Infinity", 9);
      return 9;
    }
    memcpy(out, "Infinity", 8);
    return 8;
  }
  char *q = out;
  /* `-0` is not below zero, and `String(-0)` is `"0"`. */
  if (x < 0) {
    *q++ = '-';
    x = -x;
  }
  /* A whole number below 2^53 is its own shortest form, and everything below
   * 1e21 is written without an exponent: its digits, exactly. */
  if (x < 9007199254740992.0 && (double)(uint64_t)x == x) {
    return (uint32_t)(q - out) + (uint32_t)nts_u53toa(q, (uint64_t)x);
  }
  char digits[24];
  int point;
  const int length = nts_number_digits(x, digits, &point);
  /* ECMAScript's Number::toString, step by step: every digit and the zeros
   * that place them, the point inside the digits, a leading `0.` and some
   * zeros, or an exponent. The thresholds -- 21 above and -6 below -- are the
   * specification's, not a formatting preference. */
  if (point >= length && point <= 21) {
    memcpy(q, digits, (size_t)length);
    q += length;
    memset(q, '0', (size_t)(point - length));
    q += point - length;
  } else if (point > 0 && point <= 21) {
    memcpy(q, digits, (size_t)point);
    q += point;
    *q++ = '.';
    memcpy(q, digits + point, (size_t)(length - point));
    q += length - point;
  } else if (point > -6 && point <= 0) {
    *q++ = '0';
    *q++ = '.';
    memset(q, '0', (size_t)(-point));
    q += -point;
    memcpy(q, digits, (size_t)length);
    q += length;
  } else {
    q = nts_decimal_exponential(q, digits, length, point);
  }
  return (uint32_t)(q - out);
}

NtsString *nts_number_to_string(double x) {
  return nts_number_to_string_into(NULL, x);
}

/* A negative binary exponent needs at most 767 decimal digits
 * (2^53 * 5^1074 has 767). An integer needs at most 309. */
enum {
  NTS_DECIMAL_LIMBS = 86,
  /* toFixed reads at most 21 integer digits, 100 fraction digits, one
   * rounding digit and the rest of that limb. */
  NTS_DECIMAL_DIGITS = 130,
};

static int nts_decimal_multiply(uint32_t *limbs, int used, uint32_t factor) {
  uint64_t carry = 0;
  for (int i = 0; i < used; i++) {
    const uint64_t product = (uint64_t)limbs[i] * factor + carry;
    limbs[i] = (uint32_t)(product % 1000000000u);
    carry = product / 1000000000u;
  }
  if (carry != 0) {
    limbs[used++] = (uint32_t)carry;
  }
  return used;
}

/* If the reduced binary64 is m / 2^k, its exact decimal coefficient is
 * m * 5^k and its scale is k. Batching powers fits each limb operation in u64.
 */
static int nts_decimal_exact(double magnitude, char *digits, int *point,
                             int limit) {
  uint64_t bits;
  memcpy(&bits, &magnitude, sizeof bits);
  const int biased = (int)(bits >> 52);
  uint64_t coefficient = bits & UINT64_C(0xfffffffffffff);
  int exponent = -1074;
  if (biased != 0) {
    coefficient |= UINT64_C(1) << 52;
    exponent = biased - 1075;
  } else if (coefficient == 0) {
    digits[0] = '0';
    *point = 1;
    return 1;
  }
  if (exponent < 0) {
    const int zeros = __builtin_ctzll(coefficient);
    const int cancel = zeros < -exponent ? zeros : -exponent;
    coefficient >>= cancel;
    exponent += cancel;
  }
  if (exponent == 0) {
    *point = nts_u53toa(digits, coefficient);
    return *point;
  }
  uint32_t limbs[NTS_DECIMAL_LIMBS];
  limbs[0] = (uint32_t)(coefficient % 1000000000u);
  limbs[1] = (uint32_t)(coefficient / 1000000000u);
  int used = limbs[1] != 0 ? 2 : 1;
  const int scale = exponent < 0 ? -exponent : 0;
  if (scale != 0) {
    static const uint32_t powers_of_five[] = {
        1,     5,      25,      125,     625,      3125,      15625,
        78125, 390625, 1953125, 9765625, 48828125, 244140625,
    };
    int left = scale;
    while (left >= 12) {
      used = nts_decimal_multiply(limbs, used, powers_of_five[12]);
      left -= 12;
    }
    if (left != 0) {
      used = nts_decimal_multiply(limbs, used, powers_of_five[left]);
    }
  } else {
    while (exponent >= 29) {
      used = nts_decimal_multiply(limbs, used, 1u << 29);
      exponent -= 29;
    }
    if (exponent != 0) {
      used = nts_decimal_multiply(limbs, used, 1u << exponent);
    }
  }
  int length = nts_u32toa(digits, limbs[--used]);
  *point = length + used * 9 - scale;
  while (used > 0 && length < limit) {
    uint32_t limb = limbs[--used];
    char *end = digits + length + 9;
    for (int pair = 0; pair < 4; pair++) {
      const uint32_t index = (limb % 100u) * 2u;
      limb /= 100u;
      *--end = nts_digit_pairs[index + 1u];
      *--end = nts_digit_pairs[index];
    }
    *--end = (char)('0' + limb);
    length += 9;
  }
  return length;
}

/* Carry across every retained digit moves the point and preserves the width. */
static void nts_decimal_round(char *digits, int length, int keep, int *point) {
  if (keep >= length) {
    memset(digits + length, '0', (size_t)(keep - length));
    return;
  }
  if (digits[keep] < '5') {
    return;
  }
  for (int i = keep - 1; i >= 0; i--) {
    if (digits[i] != '9') {
      digits[i]++;
      return;
    }
    digits[i] = '0';
  }
  digits[0] = '1';
  (*point)++;
}

static char *nts_decimal_fixed(char *out, const char *digits, int length,
                               int point) {
  if (point >= length) {
    memcpy(out, digits, (size_t)length);
    memset(out + length, '0', (size_t)(point - length));
    return out + point;
  }
  if (point > 0) {
    memcpy(out, digits, (size_t)point);
    out[point] = '.';
    memcpy(out + point + 1, digits + point, (size_t)(length - point));
    return out + length + 1;
  }
  *out++ = '0';
  *out++ = '.';
  memset(out, '0', (size_t)-point);
  memcpy(out - point, digits, (size_t)length);
  return out - point + length;
}

NtsString *nts_number_to_fixed(double x, double digits) {
  if (!isfinite(x) || fabs(x) >= 1e21) {
    return nts_number_to_string(x);
  }

  char exact[NTS_DECIMAL_DIGITS];
  int point;
  const int fraction = (int)digits;
  const int length = nts_decimal_exact(fabs(x), exact, &point, 22 + fraction);
  int keep = point + fraction;
  if (keep <= 0) {
    if (keep == 0 && exact[0] >= '5') {
      exact[0] = '1';
      point++;
      keep = 1;
    } else {
      point = 1;
      keep = 1 + fraction;
      memset(exact, '0', (size_t)keep);
    }
  } else {
    nts_decimal_round(exact, length, keep, &point);
    if (point + fraction > keep) {
      exact[keep++] = '0';
    }
  }
  char output[128];
  char *start = output;
  if (x < 0) {
    *start++ = '-';
  }
  const char *end = nts_decimal_fixed(start, exact, keep, point);
  return nts_string_from_utf8(output, (size_t)(end - output));
}

static NtsString *nts_number_to_significant_digits(double x, int width,
                                                   bool exponential) {
  char digits[NTS_DECIMAL_DIGITS];
  int point;
  if (width > 0) {
    const int length = nts_decimal_exact(fabs(x), digits, &point, width + 1);
    nts_decimal_round(digits, length, width, &point);
  } else if (x != 0) {
    width = nts_number_digits(fabs(x), digits, &point);
  } else {
    digits[0] = '0';
    width = point = 1;
  }

  char output[128];
  char *start = output;
  if (x < 0) {
    *start++ = '-';
  }
  const char *end = exponential || point <= -6 || point > width
                        ? nts_decimal_exponential(start, digits, width, point)
                        : nts_decimal_fixed(start, digits, width, point);
  return nts_string_from_utf8(output, (size_t)(end - output));
}

NtsString *nts_number_to_exponential(double x, double digits) {
  if (!isfinite(x)) {
    return nts_number_to_string(x);
  }
  return nts_number_to_significant_digits(x, (int)digits + 1, true);
}

NtsString *nts_number_to_precision(double x, double digits) {
  if (!isfinite(x)) {
    return nts_number_to_string(x);
  }
  return nts_number_to_significant_digits(x, (int)digits, false);
}

/* `n.toString(radix)`. V8's `DoubleToRadixCString`, which is the only
 * implementation that agrees with node on the fraction.
 *
 * The buffer is 2200 bytes because that is what V8 uses and the bound is real
 * rather than generous: the smallest denormal in radix 2 has about 1075
 * fractional digits, and the largest double has about 1024 integer ones.
 *
 * `delta` is the termination argument. It starts at half the distance to the
 * next representable double and is scaled by the radix alongside the fraction,
 * so the loop stops as soon as the digits remaining could not change which
 * double this is. Rounding up carries through the fraction and, if it runs off
 * the front, into the integer part -- which is why the integer part is written
 * after the fraction and not before. */
NtsString *nts_number_to_string_radix(double x, double radix) {
  /* The lowering has bounded ToIntegerOrInfinity(radix) to 2..36, so the
     truncation is the radix, for the base-10 shortcut and for every digit
     below: 10.5 is base 10, which is ToString(x), and 36.5 is base 36. */
  int base = (int)radix;
  radix = (double)base;
  if (base == 10)
    return nts_number_to_string(x);

  if (x != x)
    return nts_string_from_utf8("NaN", 3);
  if (x == 0.0)
    return nts_string_from_utf8("0", 1);
  if (x > 1.7976931348623157e308)
    return nts_string_from_utf8("Infinity", 8);
  if (x < -1.7976931348623157e308)
    return nts_string_from_utf8("-Infinity", 9);

  static const char digits[] = "0123456789abcdefghijklmnopqrstuvwxyz";
  char buffer[2200];
  const size_t kBufferSize = sizeof buffer;
  size_t integer_cursor = kBufferSize / 2;
  size_t fraction_cursor = integer_cursor;

  bool negative = x < 0.0;
  if (negative)
    x = -x;

  double integer = floor(x);
  double fraction = x - integer;

  /* Half the gap to the next double, and never zero: `nextafter` of zero is
   * the smallest denormal, which is the floor a fraction can be compared to. */
  double delta = 0.5 * (nextafter(x, 1.0 / 0.0) - x);
  double smallest = nextafter(0.0, 1.0 / 0.0);
  if (delta < smallest)
    delta = smallest;

  if (fraction >= delta) {
    buffer[fraction_cursor++] = '.';
    do {
      fraction *= radix;
      delta *= radix;
      int digit = (int)fraction;
      buffer[fraction_cursor++] = digits[digit];
      fraction -= digit;
      if (fraction > 0.5 || (fraction == 0.5 && (digit & 1) != 0)) {
        if (fraction + delta > 1.0) {
          /* Round up, carrying back through the digits already written. A
           * carry off the front of the fraction lands on the integer part,
           * which is why that is computed afterwards. */
          for (;;) {
            if (fraction_cursor == integer_cursor) {
              integer += 1.0;
              break;
            }
            char c = buffer[--fraction_cursor];
            if (c == '.')
              continue;
            int at = c > '9' ? c - 'a' + 10 : c - '0';
            if (at + 1 < base) {
              buffer[fraction_cursor++] = digits[at + 1];
              break;
            }
          }
          break;
        }
      }
    } while (fraction >= delta && fraction_cursor + 1 < kBufferSize);
  }

  /* The integer part, least significant digit first, written backwards from
   * the middle of the buffer.
   *
   * `fmod` rather than a cast, because the value can exceed every integer type
   * -- `1e300` in radix 2 is a thousand digits and no `uint64_t` holds it. */
  /* A double whose ULP exceeds one cannot represent consecutive integers, so
   * every digit below that point is a zero node writes and this must not
   * invent. `fmod` on such a value returns a remainder built from bits the
   * double does not have, and `1e21` in radix 3 came out
   * `...2022201202222111` where node writes `...20222` and eleven zeros.
   *
   * `ilogb(v) > 52` is V8's `Double::Exponent() > 0`: the significand is 53
   * bits, so an exponent above 52 puts the unit in the last place above one.
   * Divide the exponent out first, writing the zeros it stands for. */
  while (integer_cursor > 0 && integer > 0.0 && ilogb(integer / radix) > 52) {
    integer /= radix;
    buffer[--integer_cursor] = '0';
  }
  while (integer > 0.0 && integer_cursor > 0) {
    double remainder = fmod(integer, radix);
    integer = (integer - remainder) / radix;
    buffer[--integer_cursor] = digits[(int)remainder];
  }
  /* Against the buffer's middle, not against `fraction_cursor`: the fraction
   * has already moved that one past the '.', so the two are never equal when
   * there is a fraction and `(0.5).toString(2)` came out `.1` for `0.1`. */
  if (integer_cursor == kBufferSize / 2)
    buffer[--integer_cursor] = '0';
  if (negative)
    buffer[--integer_cursor] = '-';

  return nts_string_from_utf8(buffer + integer_cursor,
                              fraction_cursor - integer_cursor);
}

/* Inlined, which is a quarter of `benches/cases/number-format`: 961ns to 729ns,
 * past both the `snprintf` it is measured against and bun.
 *
 * Only the `i32` fast path is inlined; everything else is one call to
 * `nts_number_format`, and inlining the formatter wholesale is the kind of
 * thing that usually loses. What makes
 * it win is the fast path's *shape*: the caller almost always knows the value
 * is a whole number, so with the body in front of it the compiler folds the
 * range tests away and what is left is the digit loop. Out of line, every call
 * re-asked questions the caller had already answered. */
__attribute__((always_inline)) NtsString *
nts_number_to_string_into(NtsHeader *into, double x) {
  /* An integer is not a general double, and the shortest-round-trip algorithm
   * charges it as one. Every index, count and identifier a program formats is
   * an integer, and V8 has the same split for anything that fits a Smi.
   *
   * `-0` needs no guard: it converts to `0`, `(double)0 == -0.0` is true, and
   * `String(-0)` is `"0"` -- the sign is not part of the answer, so this gives
   * exactly the right characters. NaN and the infinities fail the round-trip
   * test and fall through to `nts_number_format`, which spells them. */
  /* The range test comes *before* the conversion. It used to come after, and
   * the comment above says NaN and the infinities are expected to arrive here
   * and fall through -- converting either to `int32_t` is undefined before the
   * round-trip test can reject it. A candidate outside the range takes zero,
   * which no such input can equal, so the gate answers the same and executes.
   *
   * A sweep of every power of two against node found no wrong *characters*
   * here, which is what made this invisible: undefined execution and a wrong
   * answer are different failures, and only one of them prints. */
  const int32_t whole =
      x >= -2147483648.0 && x <= 2147483647.0 ? (int32_t)x : 0;
  if ((double)whole == x) {
    /* Straight into the string: no scratch buffer and no copy, because
     * `nts_digits10` knows the length before a digit is written. An integer is
     * at most eleven characters, so it always fits the caller's storage. */
    const uint32_t magnitude =
        whole < 0 ? (uint32_t)(-(int64_t)whole) : (uint32_t)whole;
    const uint32_t sign = whole < 0 ? 1u : 0u;
    const uint32_t length = nts_digits10(magnitude) + sign;
    /* Frame storage gets its header after its digits. Its data pointer holds
     * its own address, so a digit stored after the header, at an index the
     * compiler cannot bound, may as well have overwritten the header: the
     * caller's every later read of it would go back to memory, and nothing
     * stored into the frame could leave its loop. */
    NtsString *out = into != NULL ? (NtsString *)into : nts_str_raw(length, 0);
    char *data = (char *)out + NTS_STRING_UNITS;
    if (sign != 0u) {
      data[0] = '-';
    }
    nts_u32toa(data + sign, magnitude);
    if (into != NULL) {
      nts_str_place(into, length, 0);
    }
    out->flags |=
        NTS_STRING_ASCII | NTS_STRING_JSON_CLEAN | NTS_STRING_NUL_FREE;
    return out;
  }

  /* Everything else, out of line: one formatter behind every sink. */
  char text[NTS_NUMBER_STRING_MAX];
  const uint32_t total = nts_number_format(text, x);
  /* Always one byte: every character written in radix 10 is ASCII. */
  NtsString *out = nts_str_build(into, total, 0);
  memcpy(NTS_ELEMENTS(out, unsigned char), text, (size_t)total);
  out->flags |= NTS_STRING_ASCII | NTS_STRING_JSON_CLEAN | NTS_STRING_NUL_FREE;
  return out;
}
