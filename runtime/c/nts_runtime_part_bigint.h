/* Bigint. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* The low `bits` of a value, as two's complement.
 *
 * Split from the two entry points below because the masking is the same and
 * only the last step differs -- an unsigned answer stops at the mask and a
 * signed one carries the top bit outwards. */
static __int128 nts_bigint_low_bits(double bits, __int128 value, bool sign) {
  if (!(bits > 0.0)) {
    return 0;
  }
  if (bits >= 128.0) {
    if (!sign && value < 0) {
      nts_bigint_overflow();
    }
    return value;
  }
  unsigned width = (unsigned)bits;
  /* `ToIndex` truncates, so a width in (0, 1) is a width of zero -- and the
   * signed path below shifts by `width - 1`, which underflows to a shift count
   * no C shift has. The test above admits `0.5` because it asks about the
   * *double*; this asks about what the conversion produced. Zero bits of a
   * value is zero. Lowering's ToIndex guard already checked the range. */
  if (width == 0u) {
    return 0;
  }
  unsigned __int128 mask = ((unsigned __int128)1 << width) - 1;
  unsigned __int128 low = (unsigned __int128)value & mask;
  if (!sign) {
    return (__int128)low;
  }
  /* Sign-extend: if the top bit of the field is set the value is negative, and
   * the bits above the field are all ones. */
  unsigned __int128 top = (unsigned __int128)1 << (width - 1);
  if (low & top) {
    return (__int128)(low | ~mask);
  }
  return (__int128)low;
}

__int128 nts_bigint_as_intn(double bits, __int128 value) {
  return nts_bigint_low_bits(bits, value, true);
}

__int128 nts_bigint_as_uintn(double bits, __int128 value) {
  return nts_bigint_low_bits(bits, value, false);
}

/* Shifting a `bigint`, which C's own operators do not spell.
 *
 * Three of JavaScript's rules here are undefined behaviour in C, and node was
 * asked for each of them rather than assumed:
 *
 *     1n << -1n     is 0n     -- a negative count shifts the other way
 *     4n >> -1n     is 8n
 *     5n >> 300n    is 0n     -- a count past the width saturates
 *     -1n >> 300n   is -1n       arithmetically, so a negative value stays -1
 *
 * C leaves a shift by a negative count undefined, leaves a shift by more than
 * the operand's width undefined, and leaves `<<` on a negative left operand
 * undefined as well. Emitting `a << b` would therefore be wrong for three
 * separate reasons on inputs a program can easily reach, which is why these
 * exist rather than the operator.
 *
 * There is no `>>>` here on purpose: it is a TypeError on a bigint in
 * JavaScript, and the typechecker rejects it before this is reached.
 *
 * The signed domain is 128 bits. An upward shift that leaves it stops by name
 * rather than wrapping; a downward shift still saturates arithmetically. */

_Noreturn void nts_bigint_overflow(void) {
  static const char text[] =
      "a bigint past 128 bits, which this runtime does not hold";
  nts_refused(nts_string_from_utf8(text, sizeof(text) - 1));
}

/* Left, on the unsigned twin so a negative value's shift is defined. */
static __int128 nts_bigint_up(__int128 value, unsigned count) {
  if (value == 0) {
    return 0;
  }
  if (count >= 128u) {
    nts_bigint_overflow();
  }
  __int128 shifted = (__int128)((unsigned __int128)value << count);
  /* Reversing the shift must recover the operand, including its sign. This
   * accepts -1 << 127 (the minimum) and rejects 1 << 127 (past the maximum). */
  if ((shifted >> count) != value) {
    nts_bigint_overflow();
  }
  return shifted;
}

/* Right, arithmetically: the sign bit is replicated, so a negative value
 * saturates at -1 and a non-negative one at 0. */
static __int128 nts_bigint_down(__int128 value, unsigned count) {
  if (count >= 128u) {
    return value < 0 ? (__int128)-1 : (__int128)0;
  }
  return value >> count;
}

/* A count is itself a bigint, so it can be negative and it can be enormous.
 * The out-of-range test comes before negating it, because the one count whose
 * negation overflows is INT128_MIN, and that is past the width either way. */
__int128 nts_bigint_shl(__int128 value, __int128 count) {
  if (count < 0) {
    return count <= -128 ? (value < 0 ? (__int128)-1 : (__int128)0)
                         : nts_bigint_down(value, (unsigned)-count);
  }
  return nts_bigint_up(value, count >= 128 ? 128u : (unsigned)count);
}

__int128 nts_bigint_shr(__int128 value, __int128 count) {
  if (count < 0) {
    return nts_bigint_up(value, count <= -128 ? 128u : (unsigned)-count);
  }
  return count >= 128 ? (value < 0 ? (__int128)-1 : (__int128)0)
                      : nts_bigint_down(value, (unsigned)count);
}

__int128 nts_bigint_pow(__int128 base, __int128 exponent) {
  /* The caller lowers the JavaScript throw. An unchecked foreign call must
   * not quietly answer 1 for a negative exponent. */
  if (exponent < 0) {
    static const char text[] = "a negative bigint exponent reached the runtime";
    nts_refused(nts_string_from_utf8(text, sizeof(text) - 1));
  }
  __int128 result = 1;
  while (exponent != 0) {
    if ((exponent & 1) != 0 && __builtin_mul_overflow(result, base, &result)) {
      nts_bigint_overflow();
    }
    exponent >>= 1;
    /* The last square is unused. In particular min ** 1 fits even though
     * min squared does not. */
    if (exponent != 0 && __builtin_mul_overflow(base, base, &base)) {
      nts_bigint_overflow();
    }
  }
  return result;
}
