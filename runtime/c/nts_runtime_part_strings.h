/* Strings. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Copy a string into two-byte slots, whichever way it was stored. `into` may
 * be the string's own block past its length (an append in place). */
static void nts_widen_units(uint16_t *into, NtsUnits units) {
  if (units.wide) {
    memcpy(into, units.data, (size_t)units.length * 2u);
    return;
  }
  const unsigned char *bytes = units.data;
  for (uint32_t i = 0; i < units.length; i++) {
    into[i] = bytes[i];
  }
}

static void nts_widen(uint16_t *into, const NtsString *from) {
  nts_widen_units(into, nts_units(from));
}

/* `nts_widen` into a block allocated for the copy, which no source can
 * overlap: the loop needs no overlap check and vectorises. */
static void nts_widen_fresh(uint16_t *restrict into, const NtsString *from) {
  const NtsUnits units = nts_units(from);
  if (units.wide) {
    memcpy(into, units.data, (size_t)units.length * 2u);
    return;
  }
  const unsigned char *restrict bytes = units.data;
  for (uint32_t i = 0; i < units.length; i++) {
    into[i] = bytes[i];
  }
}

/* Declared in the header: `nts_unicode.c` allocates its result directly. */

/* Give storage the caller already has a string's header, instead of allocating
 * one.
 *
 * The count is `NTS_IMMORTAL`, which is what makes the rest of the system need
 * no new rule: retain and release already do nothing to an immortal object, and
 * the compiler emits a release wherever this string's live range ends whether
 * it is on the heap or not. `nts_env->allocated` is deliberately not touched --
 * this did not allocate, and `nts_live_count` is how reference counting is
 * tested.
 */
static NtsString *nts_str_place(NtsHeader *into, uint32_t length, int wide) {
  into->descriptor = wide ? &nts_desc_string2 : &nts_desc_string1;
  into->reserved = NTS_IMMORTAL;
  into->flags = nts_str_inline_flags(wide);
  into->length = length;
  unsigned char *units = (unsigned char *)into + NTS_STRING_UNITS;
  NTS_STRING_DATA(into) = units;
  return into;
}

/* The caller's frame where it offered one, the heap otherwise.
 *
 * A caller offers storage only where the compiler proved two things: that this
 * string does not outlive the frame, and that its length cannot exceed what the
 * storage holds. So there is no fallback path here and no test of the capacity
 * -- a run-time fallback would be a heap object the compiler already decided
 * not to release. */
static NtsString *nts_str_build(NtsHeader *into, uint32_t length, int wide) {
  return into ? nts_str_place(into, length, wide) : nts_str_raw(length, wide);
}

/* One code unit, whichever width the string is stored at. */
static uint16_t nts_unit_at(const NtsString *s, uint32_t at) {
  return (s->flags & NTS_TWO_BYTE) != 0
             ? NTS_ELEMENTS(s, uint16_t)[at]
             : (uint16_t)NTS_ELEMENTS(s, unsigned char)[at];
}

/* `padStart` and `padEnd`, which differ only by which end the filling goes.
 *
 * A fresh string even where nothing is added: `"abc".padStart(2)` is `"abc"`,
 * and returning the argument would hand the caller a reference it does not own.
 * Strings are values, so a copy is the same answer. */
static NtsString *nts_str_pad(const NtsString *s, double target,
                              const NtsString *pad, int at_start) {
  /* The caller checks the target before narrowing when padding contributes
   * units. A NaN target or empty filler leaves the input length alone. */
  uint32_t fill = pad->length != 0u && target > (double)s->length
                      ? (uint32_t)target - s->length
                      : 0u;
  uint32_t total = s->length + fill;
  int wide = ((s->flags | (fill != 0u ? pad->flags : 0u)) & NTS_TWO_BYTE) != 0;
  NtsString *out = nts_str_raw(total, wide);
  uint32_t head = at_start ? fill : 0u;
  if (wide) {
    nts_widen(NTS_ELEMENTS(out, uint16_t) + head, s);
  } else {
    memcpy(NTS_ELEMENTS(out, unsigned char) + head,
           NTS_ELEMENTS(s, unsigned char), s->length);
  }
  uint32_t at = at_start ? 0u : s->length;
  for (uint32_t i = 0; i < fill; i++) {
    uint16_t unit = nts_unit_at(pad, i % pad->length);
    if (wide) {
      NTS_ELEMENTS(out, uint16_t)[at + i] = unit;
    } else {
      NTS_ELEMENTS(out, unsigned char)[at + i] = (unsigned char)unit;
    }
  }
  out->length = total;
  return out;
}

NtsString *nts_str_pad_start(const NtsString *s, double target,
                             const NtsString *pad) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(pad);
  return nts_str_pad(s, target, pad, 1);
}

NtsString *nts_str_pad_end(const NtsString *s, double target,
                           const NtsString *pad) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(pad);
  return nts_str_pad(s, target, pad, 0);
}

/* Whether every surrogate in the string is half of a pair.
 *
 * A one-byte string cannot hold one at all, which is most strings and is the
 * whole of the answer for them. A wide one answers from its facts, scanning
 * only what they do not yet cover. */
bool nts_str_is_well_formed(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    return true;
  }
  return (nts_str_proved(s, NTS_STRING_WELL_FORMED) & NTS_STRING_WELL_FORMED) !=
         0;
}

/* The same string with every lone surrogate replaced by U+FFFD. */
NtsString *nts_str_to_well_formed(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  int wide = (s->flags & NTS_TWO_BYTE) != 0;
  NtsString *out = nts_str_raw(s->length, wide);
  if (!wide) {
    memcpy(NTS_ELEMENTS(out, unsigned char), NTS_ELEMENTS(s, unsigned char),
           s->length);
    return out;
  }
  const uint16_t *units = NTS_ELEMENTS(s, uint16_t);
  uint16_t *into = NTS_ELEMENTS(out, uint16_t);
  for (uint32_t i = 0; i < s->length; i++) {
    if (units[i] >= 0xD800u && units[i] <= 0xDBFFu && i + 1u < s->length &&
        units[i + 1u] >= 0xDC00u && units[i + 1u] <= 0xDFFFu) {
      into[i] = units[i];
      into[i + 1u] = units[i + 1u];
      i++;
    } else if (units[i] >= 0xD800u && units[i] <= 0xDFFFu) {
      into[i] = 0xFFFDu;
    } else {
      into[i] = units[i];
    }
  }
  return out;
}

/* The smallest capacity a grown string of `n` units gets: a power of two, and
 * never below `NTS_STRING_FLOOR`.
 *
 * Branchless, and that is not a flourish: this runs on *every* append, to ask
 * whether the string still has room. Written as a loop it was O(log n) per
 * append and so O(n log n) to build a string of n units -- 150us where node
 * took 110 for twenty thousand appends, most of it shifting a one upwards to
 * rediscover a capacity that had not changed. */
static uint32_t nts_round_up_pow2(uint32_t n) {
  /* A floor, so that a short string is not built by doubling from one. Ninety
   * code units -- a line of decoded text -- reached capacity through 1, 2, 4,
   * 8, 16, 32, 64, 128: eight allocations to hold what one could. Starting at
   * sixteen makes it two, and sixteen units is sixteen bytes of slack on a
   * narrow string, which is less than the header it hangs off.
   *
   * The invariant survives it: this is still the capacity a length implies, so
   * `capacity == nts_round_up_pow2(length)` still holds for every grown
   * string. */
  if (n <= NTS_STRING_FLOOR) {
    return NTS_STRING_FLOOR;
  }
  /* Doubling, but not for ever. Past a point it is the wrong shape: a string
   * of 1M+1 units would take 2M, and the slack is no longer the few bytes that
   * bought the allocations back. So growth becomes linear in fixed chunks,
   * which is what `sds` does at the same threshold and for the same reason.
   *
   * The invariant holds either way -- this is still the capacity a length
   * implies -- because both halves are functions of `n` alone. */
  if (n > NTS_STRING_DOUBLE_TO) {
    /* Never past the language's limit: an append that fits a grown string's
     * room is then one the limit allows, so only growth has to ask
     * (`NTS_STRING_LIMIT`). The last chunk is the only one it shortens. */
    const uint32_t chunked =
        (n + (NTS_STRING_CHUNK - 1u)) & ~(NTS_STRING_CHUNK - 1u);
    return chunked > NTS_STRING_LIMIT ? NTS_STRING_LIMIT : chunked;
  }
  /* The next power of two at or above `n`, from the bit position of the
   * highest one in `n - 1`. `n > NTS_STRING_FLOOR` above, so `n - 1` is at
   * least sixteen and the count is defined.
   *
   * The smear this replaced -- five shifts and five ors -- is the textbook
   * spelling and was already the fast half of a fix. It is still ten
   * instructions to rediscover a capacity, on every append, and the machine
   * has had the instruction since 2003. */
  return 1u << (32 - (uint32_t)__builtin_clz(n - 1u));
}

/* An inline string of `length` units whose flag word is `flags`, its units
 * left for the caller to write. The unit past them is reserved for
 * `nts_str_terminate` and not written. */
__attribute__((always_inline)) static inline NtsString *
nts_str_allocate(uint32_t length, int wide, uint32_t flags) {
  /* The same 2^31 - 1 bound `nts_array_allocate` enforces, and for the same
   * reason: `hir::flow` gives `OpKind::Length` an `int32` fact, and that
   * operation covers a string's length as well as an array's. A string this
   * runtime could build past the bound would make the fact false, and a false
   * fact about a length is a loop counter that wraps.
   *
   * This is the bound on new inline allocations. 2^31 units is 2 GB one-byte
   * or 4 GB wide; node's own maximum string is smaller than either. */
  if (length > (uint32_t)NTS_MAX_LENGTH) {
    fprintf(stderr, NTS_REFUSED "a string of %u code units is too long\n",
            length);
    abort();
  }
  size_t width = wide ? 2u : 1u;
  NtsString *out =
      (NtsString *)nts_alloc(NTS_STRING_UNITS + ((size_t)length + 1) * width);
  out->descriptor = wide ? &nts_desc_string2 : &nts_desc_string1;
  out->reserved = nts_fresh_count();
  nts_note_allocation();
  out->flags = flags;
  out->length = length;
  unsigned char *units = (unsigned char *)out + NTS_STRING_UNITS;
  NTS_STRING_DATA(out) = units;
  return out;
}

NtsString *nts_str_raw(uint32_t length, int wide) {
  return nts_str_allocate(length, wide, nts_str_inline_flags(wide));
}

/* A fixed-width head and tail cover each short span without overreading it.
 * The length decides how much to copy, including for a view ending at its
 * owner's last byte. The target is fresh and cannot overlap the source. */
__attribute__((always_inline)) static inline void
nts_copy_narrow_units(unsigned char *restrict out, const void *restrict data,
                      uint32_t length) {
  const unsigned char *in = data;
  if (length >= 16u) {
    if (length > 32u) {
      memcpy(out, in, length);
    } else {
      memcpy(out, in, 16u);
      memcpy(out + length - 16u, in + length - 16u, 16u);
    }
  } else if (length >= 8u) {
    memcpy(out, in, 8u);
    memcpy(out + length - 8u, in + length - 8u, 8u);
  } else if (length >= 4u) {
    memcpy(out, in, 4u);
    memcpy(out + length - 4u, in + length - 4u, 4u);
  } else if (length >= 2u) {
    memcpy(out, in, 2u);
    memcpy(out + length - 2u, in + length - 2u, 2u);
  } else if (length != 0u) {
    *out = *in;
  }
}

/* Read every input through its data pointer, which also covers retained views.
 */
__attribute__((always_inline)) static inline void
nts_concat_fill(NtsString *out, NtsUnits a, NtsUnits b, bool wide) {
  unsigned char *bytes = (unsigned char *)out + NTS_STRING_UNITS;
  if (wide) {
    uint16_t *units = (uint16_t *)bytes;
    nts_widen_units(units, a);
    nts_widen_units(units + a.length, b);
  } else {
    nts_copy_narrow_units(bytes, a.data, a.length);
    nts_copy_narrow_units(bytes + a.length, b.data, b.length);
  }
}

/* The runtime's own static strings' words of the static-string hash table
 * (`nts_program_start`): a one-unit string's is its unit, then the
 * empty string's and the refused one's. */
#define NTS_STATIC_EMPTY_STRING 256u
#define NTS_STATIC_REFUSED_STRING 257u
_Static_assert(NTS_STATIC_REFUSED_STRING + 1u == NTS_RUNTIME_STATIC_STRINGS,
               "the runtime's static strings are not the table's head");

const NtsInlineString nts_string_refused = {
    {&nts_desc_string1, NTS_IMMORTAL, NTS_STRING_STATIC, NTS_STRING_LIMIT + 1u},
    NULL,
    NTS_STATIC_REFUSED_STRING};

void nts_refused_observed(const char *where) {
  fprintf(stderr,
          NTS_REFUSED "%s was handed a refused string (`nts_string_refused`)\n",
          where);
  abort();
}

/* `a + b` for the runtime's own strings, which stops past the storage bound
 * rather than answer null: a function's or a symbol's printed name. */
static NtsString *nts_concat_own(const NtsString *a, const NtsString *b) {
  const NtsUnits left = nts_units(a);
  const NtsUnits right = nts_units(b);
  const bool wide = left.wide || right.wide;
  NtsString *out = nts_str_allocate(left.length + right.length, wide,
                                    nts_str_inline_flags(wide));
  nts_concat_fill(out, left, right, wide);
  return out;
}

NtsString *nts_concat(const NtsString *a, const NtsString *b) {
  /* Each length is within the storage bound, below 2^31, so the sum does not
   * wrap; and once it is within the language's limit the allocation's own
   * bound is proved, so this is the only test the call makes. The refused
   * string's length is one past the limit, so an operand that is a refusal
   * refuses here too. */
  const uint32_t total = a->length + b->length;
  if (total > NTS_STRING_LIMIT) {
    return NTS_REFUSED_STRING;
  }
  const NtsUnits left = nts_units(a);
  const NtsUnits right = nts_units(b);
  const bool wide = left.wide || right.wide;
  NtsString *out = nts_str_allocate(total, wide, nts_str_inline_flags(wide));
  nts_concat_fill(out, left, right, wide);
  return out;
}

NtsString *nts_concat_into(NtsHeader *into, const NtsString *a,
                           const NtsString *b) {
  if (into == NULL) {
    return nts_concat(a, b);
  }
  /* The caller's known lengths can turn these copies into stores. */
  const int wide = ((a->flags | b->flags) & NTS_TWO_BYTE) != 0;
  NtsString *out = nts_str_place(into, a->length + b->length, wide);
  if (wide) {
    uint16_t *units = NTS_ELEMENTS(out, uint16_t);
    nts_widen(units, a);
    nts_widen(units + a->length, b);
  } else {
    unsigned char *bytes = NTS_ELEMENTS(out, unsigned char);
    memcpy(bytes, NTS_ELEMENTS(a, unsigned char), a->length);
    memcpy(bytes + a->length, NTS_ELEMENTS(b, unsigned char), b->length);
  }
  return out;
}

__attribute__((always_inline)) static inline void
nts_write_u32_digits(void *out, uint32_t n, uint32_t length, bool wide);

static inline NtsString *nts_str_allocate_total(uint64_t length, int wide) {
  /* The caller enforces the language limit. Keep the allocator's storage
   * invariant on internal callers, before narrowing their widened totals. */
  if (length > NTS_MAX_LENGTH) {
    fprintf(stderr, NTS_REFUSED "a string of %llu code units is too long\n",
            (unsigned long long)length);
    abort();
  }
  return nts_str_raw((uint32_t)length, wide != 0);
}

/* Descriptor printing uses the storage check. A source join supplies its own
 * semantic limit, past which it answers the refused string, which the program
 * turns into a catchable RangeError. */
static inline NtsString *nts_str_join_allocation(uint64_t total, int wide,
                                                 uint32_t limit) {
  if (limit != UINT32_MAX && total > limit) {
    return NULL;
  }
  return nts_str_allocate_total(total, wide);
}

/* The emitters supply one scalar descriptor per part. ThinLTO can specialize
 * each fill to its part and width without importing a variable-arity loop. */
NtsString *nts_str_concat_alloc(uint64_t length, int wide) {
  return nts_str_allocate_total(length, wide);
}

__attribute__((always_inline)) void
nts_str_concat_write_part(NtsString *string, uint32_t offset, const void *data,
                          uint32_t length, uint32_t kind, int wide) {
  unsigned char *out = (unsigned char *)string + NTS_STRING_UNITS +
                       ((size_t)offset << (wide != 0));
  if ((kind & NTS_CONCAT_INTEGER) != 0) {
    const uint32_t sign = (kind & NTS_CONCAT_NEGATIVE) != 0;
    if (sign != 0u) {
      if (wide) {
        *(uint16_t *)out = '-';
      } else {
        *out = '-';
      }
    }
    nts_write_u32_digits(out + (wide ? 2u : 1u) * sign, *(const uint32_t *)data,
                         length - sign, wide != 0);
  } else if (wide) {
    nts_widen_units((uint16_t *)out,
                    (NtsUnits){data, length, (kind & NTS_CONCAT_WIDE) != 0});
  } else {
    memcpy(out, data, length);
  }
}

static uint32_t nts_digits10(uint32_t n);

__attribute__((always_inline)) uint32_t nts_str_u32_length(uint32_t magnitude,
                                                           uint32_t min,
                                                           uint32_t max) {
  static const uint32_t powers[10] = {
      1u,      10u,      100u,      1000u,      10000u,
      100000u, 1000000u, 10000000u, 100000000u, 1000000000u};
  uint32_t length;
  if (min == max) {
    length = min;
  } else if (max - min == 1u) {
    /* One bound left open: one compare, `1 + (n >= 10)` below 100. */
    length = min + (magnitude >= powers[min]);
  } else {
    /* Any wider range: log10 estimated from the bit length (1233 / 4096 is
     * just under log10 2), then corrected by one compare. `| 1` gives zero
     * its one digit and moves no magnitude across a power of ten, since
     * every power of ten past 1 is even. */
    const uint32_t odd = magnitude | 1u;
    const uint32_t guess = ((32u - (uint32_t)__builtin_clz(odd)) * 1233u) >> 12;
    length = guess + (odd >= powers[guess]);
  }
#if NTS_POISON || !defined(__OPTIMIZE__)
  assert(length == nts_digits10(magnitude));
#endif
  return length;
}

__attribute__((always_inline)) void
nts_str_concat_write_u32(NtsString *string, uint32_t offset, uint32_t magnitude,
                         uint32_t length, uint32_t negative, int wide) {
  unsigned char *out = (unsigned char *)string + NTS_STRING_UNITS +
                       ((size_t)offset << (wide != 0));
  if (negative != 0u) {
    if (wide) {
      *(uint16_t *)out = '-';
    } else {
      *out = '-';
    }
  }
  nts_write_u32_digits(out + (wide ? 2u : 1u) * negative, magnitude,
                       length - negative, wide != 0);
}

/* A grown copy of `a` with room for `total` units at width `wide`, holding
 * `a`'s units and its length. `a` is left for the caller to retire once it has
 * appended, since what it appends may be read out of `a` itself. */
__attribute__((always_inline)) static inline NtsString *
nts_str_grow_copy(const NtsString *a, uint32_t total, int wide) {
  /* Sized to the next power of two so that the *next* append has somewhere to
   * go. That is what makes a loop of n appends cost log n allocations instead
   * of n, and it is why the capacity can be derived from the length rather
   * than stored beside it. */
  /* The copy proves nothing yet: its first consumer scans it whole, at most
   * once per doubling, which costs less than carrying `a`'s proved prefix on
   * every growth. The block is fresh, so no unit of `a` overlaps it. */
  NtsString *out = nts_str_allocate(nts_round_up_pow2(total), wide,
                                    NTS_GROWN | (wide ? NTS_TWO_BYTE : 0u));
  unsigned char *restrict units = (unsigned char *)out + NTS_STRING_UNITS;
  if (wide) {
    nts_widen_fresh((uint16_t *)(void *)units, a);
  } else {
    memcpy(units, NTS_STRING_DATA(a), a->length);
  }
  out->length = a->length;
  return out;
}

/* `nts_str_grow_copy`, out of line, for a caller with no append of its own. */
static NTS_NOINLINE NtsString *nts_str_regrow(const NtsString *a,
                                              uint32_t total, int wide) {
  /* A refusal stays one: an append of nothing onto the refused string. */
  if (a->length > NTS_STRING_LIMIT) {
    return NTS_REFUSED_STRING;
  }
  return nts_str_grow_copy(a, total, wide);
}

/* Whether `a`, which the caller hands over, takes `extra` more code units, two
 * bytes wide if `wide`, in place. An append keeps no fact and writes no
 * terminator: the facts are proved for a prefix the appends leave alone, and
 * a borrow terminates.
 *
 * One growth policy for every append -- `nts_str_append`, and the helpers that
 * append a number, a unit or a slice without making a string of it first.
 *
 * In place when every one of these holds. `reserved == 1` is the whole safety
 * argument: one reference exists and this call is consuming it, so nobody can
 * be looking at the units being overwritten. An immortal string -- a literal,
 * or frame storage -- fails it, which is right: neither is ours to write. And
 * the room is there only in an `NTS_GROWN` string, which is never hashed
 * (`NTS_HASHED`), so no kept hash can go stale. Only `nts_str_grow_copy`
 * makes one, so the string written is inline storage, even for an append of
 * nothing (`NTS_ROOM`). A grown string's capacity never passes the language's
 * limit (`nts_round_up_pow2`), so what fits needs no test of the limit. */
__attribute__((always_inline)) static inline int
nts_str_fits(const NtsString *a, uint64_t extra, int wide) {
  const int already_wide = (a->flags & NTS_TWO_BYTE) != 0;
  return a->reserved == 1u && (a->flags & NTS_GROWN) != 0 &&
         (wide || already_wide) == already_wide &&
         (uint64_t)a->length + extra <= nts_round_up_pow2(a->length);
}

/* Give back the string a grown copy replaced.
 *
 * Returned rather than released where the count says it is ours alone: no
 * other reference exists and a string is never a collection candidate, so
 * nothing is buffered that could be left pointing at it.
 *
 * `nts_free_string` and not `nts_free_block`: the first does the reclaiming
 * bookkeeping, and `nts_live_count` is how reference counting is tested.
 * Freeing the block alone gave the memory back and left the object counted as
 * live, which the suite reported as five leaks -- correctly. It was
 * `nts_destroy`, the general death path, which costs a string a walk of
 * everything it does not hold: 13% of `json-serialize` and 15% of
 * `json-stringify-typed`, whose accumulators outgrow their blocks.
 *
 * This is what keeps growth off the bill. Six reallocations building a string
 * were six releases, and the operation they were counted against is one the
 * program never asked for. */
static inline void nts_str_retire(NtsString *a) {
  if (a->reserved == 1u) {
    nts_free_string((NtsHeader *)a);
  } else if (a->reserved != NTS_IMMORTAL) {
    /* Out of line: this is inlined into every append, and a string both
     * shared and outgrown is the rare case. `nts_release` inlines its fast
     * path, and copied into an append loop it took a register the loop kept
     * its index in (`str-append-loop`, +23%). */
    nts_release_counted((NtsHeader *)a);
  }
  /* An immortal left alone. A literal or frame storage has no count to give
   * back -- retain and release both return on their first line -- so releasing
   * one is a call that decides nothing, and `let out = ""` in front of a loop
   * put exactly one of those on every string built in this program. */
}

#define NTS_JSON_CLEAN_UNIT(unit)                                              \
  ((unit) >= 0x20u && (unit) != '"' && (unit) != '\\')

#define NTS_UNIT_FACTS(unit)                                                   \
  (((unit) < 0x80u ? NTS_STRING_ASCII : 0u) |                                  \
   (NTS_JSON_CLEAN_UNIT(unit) ? NTS_STRING_JSON_CLEAN : 0u) |                  \
   ((unit) != 0u ? NTS_STRING_NUL_FREE : 0u) |                                 \
   (((unit) & 0xF800u) != 0xD800u ? NTS_STRING_WELL_FORMED : 0u))

/* A string of the given UTF-16 units, narrow if every one fits a byte. Only
 * the width is asked of the units: the first consumer proves any content
 * fact it needs. */
static NtsString *nts_str_build_utf16(NtsHeader *into, const uint16_t *units,
                                      uint32_t length) {
  int wide = 0;
  for (uint32_t at = 0; at < length; at++) {
    if (units[at] > 0xFFu) {
      wide = 1;
      break;
    }
  }
  NtsString *out = nts_str_build(into, length, wide);
  if (wide) {
    memcpy(NTS_ELEMENTS(out, uint16_t), units,
           (size_t)length * sizeof(uint16_t));
  } else {
    unsigned char *bytes = NTS_ELEMENTS(out, unsigned char);
    for (uint32_t at = 0; at < length; at++) {
      bytes[at] = (unsigned char)units[at];
    }
  }
  return out;
}

NtsString *nts_str_alloc(const uint16_t *units, uint32_t length) {
  return nts_str_build_utf16(NULL, units, length);
}

/* The empty string and every string of one narrow code unit, made once.
 *
 * A range of a string is a new string, and a short one is mostly header: a
 * parser's `"a"`, a tokenizer's `charAt`, a split into characters each cost an
 * allocation, and under counting a death, for a value that is the same every
 * time. A string is immutable to the program -- the one write into an existing
 * string is `nts_str_append`'s, and that only into one whose count says it is
 * the sole owner, which an immortal never is -- so these are shared, as V8's
 * single-character string table is. `benchmarks/cases/json-parse` makes two per
 * row, its `"tags":["a","b"]`. */
typedef struct {
  NtsHeader header;
  const void *data;
  uint32_t hash;
  unsigned char units[2];
} NtsUnitString;
_Static_assert(offsetof(NtsUnitString, data) ==
                       offsetof(NtsInlineString, data) &&
                   offsetof(NtsUnitString, units) == NTS_STRING_UNITS,
               "a shared string's units are not where every string's are");

#define NTS_UNIT_STRING(unit)                                                  \
  {{&nts_desc_string1, NTS_IMMORTAL,                                           \
    NTS_STRING_STATIC | NTS_STRING_TERMINATED | NTS_UNIT_FACTS(unit), 1u},     \
   nts_unit_strings[unit].units,                                               \
   (unit),                                                                     \
   {(unsigned char)(unit), 0u}}
#define NTS_UNIT_STRINGS_4(unit)                                               \
  NTS_UNIT_STRING(unit), NTS_UNIT_STRING((unit) + 1),                          \
      NTS_UNIT_STRING((unit) + 2), NTS_UNIT_STRING((unit) + 3)
#define NTS_UNIT_STRINGS_16(unit)                                              \
  NTS_UNIT_STRINGS_4(unit), NTS_UNIT_STRINGS_4((unit) + 4),                    \
      NTS_UNIT_STRINGS_4((unit) + 8), NTS_UNIT_STRINGS_4((unit) + 12)
#define NTS_UNIT_STRINGS_64(unit)                                              \
  NTS_UNIT_STRINGS_16(unit), NTS_UNIT_STRINGS_16((unit) + 16),                 \
      NTS_UNIT_STRINGS_16((unit) + 32), NTS_UNIT_STRINGS_16((unit) + 48)

/* Constant, as every static string is: its hash is kept in its word of the
 * static-string hash table, which its own word indexes. */
static const NtsUnitString nts_unit_strings[256] = {
    NTS_UNIT_STRINGS_64(0), NTS_UNIT_STRINGS_64(64), NTS_UNIT_STRINGS_64(128),
    NTS_UNIT_STRINGS_64(192)};
static const NtsUnitString nts_empty_string = {
    {&nts_desc_string1, NTS_IMMORTAL,
     NTS_STRING_STATIC | NTS_STRING_TERMINATED | NTS_STRING_CONTENT_FACTS, 0u},
    nts_empty_string.units,
    NTS_STATIC_EMPTY_STRING,
    {0u, 0u}};

/* A contiguous selection preserves the content facts of its source. For
 * UTF-16 the cut may split a pair at either end. */
static uint32_t nts_str_range_facts(const NtsString *s, uint32_t from,
                                    uint32_t to) {
  /* A proved prefix proves every range inside it; past it, nothing is known
   * but what a one-byte result's width proves by itself. */
  const uint32_t flags = s->flags;
  uint32_t facts = flags & NTS_STRING_CONTENT_FACTS;
  if ((flags & NTS_STRING_PREFIX) != 0 && to > NTS_STRING_PROVED(s)) {
    facts = 0u;
  }
  if ((flags & NTS_TWO_BYTE) != 0 && (facts & NTS_STRING_WELL_FORMED) != 0) {
    const uint16_t *units = NTS_ELEMENTS(s, const uint16_t);
    if ((units[from] & 0xFC00u) == 0xDC00u ||
        (units[to - 1u] & 0xFC00u) == 0xD800u) {
      facts &= ~NTS_STRING_WELL_FORMED;
    }
  }
  return facts;
}

/* The content facts of units `[from, to)` of a one-byte string. Branch-free
 * over the bytes, so the compiler vectorises it. A byte is always
 * well-formed. */
static uint32_t nts_narrow_facts(const unsigned char *units, uint32_t from,
                                 uint32_t to) {
  unsigned char high = 0;
  unsigned char escaped = 0;
  unsigned char zero = 0;
  for (uint32_t at = from; at < to; at++) {
    const unsigned char unit = units[at];
    high |= unit;
    escaped |= (unsigned char)((unit < 0x20u) | (unit == '"') | (unit == '\\'));
    zero |= (unsigned char)(unit == 0u);
  }
  return ((high & 0x80u) == 0 ? NTS_STRING_ASCII : 0u) |
         (escaped == 0 ? NTS_STRING_JSON_CLEAN : 0u) |
         (zero == 0 ? NTS_STRING_NUL_FREE : 0u) | NTS_STRING_WELL_FORMED;
}

/* The same for two-byte units, a pair checked whole: a trail at `from` has
 * no lead before it, since a proved prefix never ends after one. */
static uint32_t nts_wide_facts(const uint16_t *units, uint32_t from,
                               uint32_t to) {
  uint32_t facts = NTS_STRING_CONTENT_FACTS;
  for (uint32_t at = from; at < to; at++) {
    const uint16_t unit = units[at];
    facts &= NTS_UNIT_FACTS(unit) | NTS_STRING_WELL_FORMED;
    if ((unit & 0xF800u) == 0xD800u) {
      if (unit <= 0xDBFFu && at + 1u < to &&
          (units[at + 1u] & 0xFC00u) == 0xDC00u) {
        at++; /* A trail is not ASCII, is JSON-clean and is not zero. */
      } else {
        facts &= ~NTS_STRING_WELL_FORMED;
      }
    }
  }
  return facts;
}

/* `nts_str_proved`'s scan: the units past the proved prefix (all of them
 * where none is proved), the result kept as the new prefix where the string's
 * hash word is free. A fact already false of the prefix stays false, and the
 * scan is skipped where nothing is left to prove. A wide prefix stops before
 * a final lead surrogate, which an append may yet pair. A hashed string keeps
 * no prefix: it is settled, so its whole facts are final, and it keeps them
 * exact (`NTS_STRING_EXACT`), false ones included. */
uint32_t nts_str_scan_facts(const NtsString *s) {
  NTS_NOT_REFUSED(s);
  uint32_t flags = s->flags;
  const bool wide = (flags & NTS_TWO_BYTE) != 0;
  uint32_t from = 0;
  uint32_t facts = NTS_STRING_CONTENT_FACTS;
  if ((flags & NTS_STRING_PREFIX) != 0) {
#if defined(NTS_POISON) && NTS_POISON
    if ((flags & NTS_HASHED) != 0) {
      fprintf(stderr, NTS_REFUSED "a hashed string claims a proved prefix\n");
      abort();
    }
#endif
    from = NTS_STRING_PROVED(s);
    facts = flags & NTS_STRING_CONTENT_FACTS;
  }
  const uint32_t length = s->length;
  uint32_t end = length;
  if (wide && end > from &&
      (NTS_ELEMENTS(s, const uint16_t)[end - 1u] & 0xFC00u) == 0xD800u) {
    end--;
  }
  const uint32_t open = NTS_STRING_ASCII | NTS_STRING_JSON_CLEAN |
                        NTS_STRING_NUL_FREE |
                        (wide ? NTS_STRING_WELL_FORMED : 0u);
  if (from < end && (facts & open) != 0) {
#ifdef NTS_COUNT_OPERATIONS
    nts_env->fact_units += end - from;
#endif
    facts &= wide ? nts_wide_facts(NTS_ELEMENTS(s, const uint16_t), from, end)
                  : nts_narrow_facts(NTS_ELEMENTS(s, const unsigned char), from,
                                     end);
  }
  /* The whole string's facts: a final lead surrogate held back from the
   * prefix is, for now, unpaired. */
  uint32_t whole = facts;
  if (end != length) {
    whole &= NTS_UNIT_FACTS(NTS_ELEMENTS(s, const uint16_t)[end]);
  }
  if ((flags & NTS_STRING_STATIC) == 0) {
    NtsString *kept = (NtsString *)s;
    if ((flags & NTS_HASHED) == 0) {
      nts_str_set_word(kept, end);
      kept->flags =
          (flags & ~NTS_STRING_CONTENT_FACTS) | facts | NTS_STRING_PREFIX;
    } else {
      kept->flags =
          (flags & ~NTS_STRING_CONTENT_FACTS) | whole | NTS_STRING_EXACT;
    }
  }
  return whole;
}

/* The allocation class a slice object takes. A range whose inline copy
 * (header, units and terminator) fits the same class is copied instead: the
 * same bytes, no owner kept alive, and no pointer to follow. That is up to 11
 * bytes of a one-byte string and 5 units of a two-byte one. */
#define NTS_STRING_SLICE_CLASS ((sizeof(NtsStringSlice) + 15u) & ~(size_t)15u)
_Static_assert(NTS_STRING_SLICE_CLASS - NTS_STRING_UNITS - 1u == 11u &&
                   (NTS_STRING_SLICE_CLASS - NTS_STRING_UNITS) / 2u - 1u == 5u,
               "the slice copy break-even is 11 narrow bytes, 5 wide units");

#define NTS_STRING_SLICE_MIN_BACKING (64u * 1024u)
#define NTS_STRING_SLICE_RETAIN_RATIO 8u

static bool nts_str_can_slice(const NtsString *owner, size_t range_bytes) {
  if (owner->flags & NTS_STRING_STATIC) {
    return true;
  }
#ifdef NTS_PROVIDER_RC
  if (nts_env->region) {
    /* A region reclaims the two allocations together, at reset. */
    return nts_region_owns(nts_env->region, owner);
  }
#endif
  if (owner->reserved == NTS_IMMORTAL) {
    return false;
  }
#ifdef NTS_PROVIDER_RC
  /* The heap charge still includes spare capacity after hashing clears
   * NTS_GROWN. The allocator's own size word records that charge. */
  const size_t *block = (const size_t *)((const unsigned char *)owner - 16u);
  const size_t backing = *block - NTS_STRING_UNITS;
  return backing < NTS_STRING_SLICE_MIN_BACKING ||
         range_bytes >= (backing + NTS_STRING_SLICE_RETAIN_RATIO - 1u) /
                            NTS_STRING_SLICE_RETAIN_RATIO;
#else
  /* The bump provider reclaims all its allocations together. */
  (void)range_bytes;
  return true;
#endif
}

static NtsString *nts_str_copy_range(NtsHeader *into, const NtsString *s,
                                     uint32_t from, uint32_t to,
                                     uint32_t facts) {
  const uint32_t length = to - from;
  if ((s->flags & NTS_TWO_BYTE) == 0) {
    NtsString *out = nts_str_build(into, length, 0);
    memcpy(NTS_ELEMENTS(out, unsigned char),
           NTS_ELEMENTS(s, const unsigned char) + from, length);
    out->flags |= facts;
    return out;
  }

  /* When copying wide storage anyway, keep a narrow result compact. */
  const uint16_t *units = NTS_ELEMENTS(s, const uint16_t) + from;
  NtsString *out = nts_str_build_utf16(into, units, length);
  out->flags |= facts;
  return out;
}

/* A range of 2 to 11 bytes of a one-byte string, copied into the slice's
 * allocation class: a fixed size, and two overlapping loads and stores in
 * place of a call to `memcpy`. Every load stays inside the range. */
static NtsString *nts_str_copy_short(const NtsString *s, uint32_t from,
                                     uint32_t length, uint32_t facts) {
  NtsString *out = (NtsString *)nts_alloc(NTS_STRING_SLICE_CLASS);
  out->descriptor = &nts_desc_string1;
  out->reserved = nts_fresh_count();
  nts_note_allocation();
  out->flags = nts_str_inline_flags(0) | facts;
  out->length = length;
  unsigned char *into = (unsigned char *)out + NTS_STRING_UNITS;
  NTS_STRING_DATA(out) = into;
  const unsigned char *units = NTS_ELEMENTS(s, const unsigned char) + from;
  if (length >= 8u) {
    uint64_t head, tail;
    memcpy(&head, units, 8u);
    memcpy(&tail, units + length - 8u, 8u);
    memcpy(into, &head, 8u);
    memcpy(into + length - 8u, &tail, 8u);
  } else if (length >= 4u) {
    uint32_t head, tail;
    memcpy(&head, units, 4u);
    memcpy(&tail, units + length - 4u, 4u);
    memcpy(into, &head, 4u);
    memcpy(into + length - 4u, &tail, 4u);
  } else {
    uint16_t head, tail;
    memcpy(&head, units, 2u);
    memcpy(&tail, units + length - 2u, 2u);
    memcpy(into, &head, 2u);
    memcpy(into + length - 2u, &tail, 2u);
  }
  return out;
}

static NtsString *nts_str_range(NtsHeader *into, const NtsString *s,
                                uint32_t from, uint32_t to) {
  if (to <= from) {
    return into ? nts_str_place(into, 0, 0)
                : (NtsString *)(void *)&nts_empty_string;
  }
  const uint32_t length = to - from;
  if (into == NULL && length == 1u) {
    const uint16_t unit = nts_unit(s, from);
    if (unit <= 0xFFu) {
      return (NtsString *)(void *)&nts_unit_strings[unit];
    }
  }
  const uint32_t facts = nts_str_range_facts(s, from, to);
  if (into == NULL) {
    const size_t width = (s->flags & NTS_TWO_BYTE) ? 2u : 1u;
    const size_t bytes = (size_t)length * width;
    if (NTS_STRING_UNITS + bytes + width <= NTS_STRING_SLICE_CLASS) {
      /* A one-unit range of a one-byte string answered the cached unit
       * string above, so a narrow copy here is at least 2 bytes. */
      return width == 1u ? nts_str_copy_short(s, from, length, facts)
                         : nts_str_copy_range(NULL, s, from, to, facts);
    }
    const NtsString *owner =
        (s->flags & NTS_STRING_SLICE) ? ((const NtsStringSlice *)s)->owner : s;
    if (nts_str_can_slice(owner, bytes)) {
      NtsStringSlice *out = (NtsStringSlice *)nts_alloc(sizeof(NtsStringSlice));
      out->header = (NtsHeader){
          s->descriptor, nts_fresh_count(),
          (s->flags & NTS_TWO_BYTE) | facts | NTS_STRING_SLICE, length};
      out->data = NTS_ELEMENTS(s, const unsigned char) + (size_t)from * width;
      out->owner = (NtsString *)owner;
      nts_retain((NtsHeader *)owner);
      nts_note_allocation();
      return &out->header;
    }
  }
  return nts_str_copy_range(into, s, from, to, facts);
}

static uint32_t nts_str_clamp_cold(double index, uint32_t length, int relative);

/* `ToIntegerOrInfinity` then a clamp into `[0, length]`, with a negative index
 * counted from the end -- which is what makes `s.slice(-2)` the last two.
 * With `cold`, everything past the whole-index case is a call to
 * `nts_str_clamp_cold`. */
static inline uint32_t nts_str_clamp_in(double index, uint32_t length,
                                        int relative, int cold) {
  /* The case every real call is: a whole number the caller already computed as
   * an index into this string. Three comparisons settle it, where the general
   * path below costs a `trunc` and the sign handling that `s.slice(-2)` needs
   * and this does not.
   *
   * The cast is defined because the range test came first: a value in
   * `[0, length]` is inside `uint32`. And `x == (double)(uint32_t)x` is false
   * for a fraction and for a NaN, so both fall through to the general path
   * rather than being quietly truncated here.
   *
   * Worth a special case because slicing is what a parser does, and a parser
   * indexes with integers. Two of these run per `substring`. */
  if (index >= 0.0 && index <= (double)length &&
      index == (double)(uint32_t)index) {
    return (uint32_t)index;
  }
  if (cold) {
    return nts_str_clamp_cold(index, length, relative);
  }
  index = nts_to_integer(index);
  if (relative && index < 0) {
    index += (double)length;
  }
  if (index < 0) {
    return 0u;
  }
  if (index >= (double)length) {
    return length;
  }
  return (uint32_t)index;
}

static uint32_t nts_str_clamp(double index, uint32_t length, int relative) {
  return nts_str_clamp_in(index, length, relative, 0);
}

/* The clamp past its whole-index case, out of line, for an entry a caller's
 * inliner takes whole only without it: `startsWith(needle, at)` inlined into
 * a parser's key test. Every other caller keeps the clamp inline, since an
 * array's `slice(-2)` takes the general path every time. */
static NTS_NOINLINE uint32_t nts_str_clamp_cold(double index, uint32_t length,
                                                int relative) {
  return nts_str_clamp_in(index, length, relative, 0);
}

/* Where `needle` first occurs at or after `from`, or -1.
 *
 * The narrow-narrow case gets `memchr` and `memcmp`, which is not a
 * micro-optimization: both are vectorized in every C library worth using, and
 * the naive form -- a branch per code unit, through a function that has to ask
 * which width the string is -- was fourteen times more work than the loop this
 * benchmark was written to measure. Most strings in most programs are narrow,
 * so this is the path that runs. */
static double nts_str_find(const NtsString *s, const NtsString *needle,
                           uint32_t from, int backwards) {
  if (needle->length > s->length) {
    return -1.0;
  }
  uint32_t last = s->length - needle->length;

  const int both_narrow = ((s->flags | needle->flags) & NTS_TWO_BYTE) == 0;
  if (both_narrow && !backwards) {
    const unsigned char *text = NTS_ELEMENTS(s, unsigned char);
    const unsigned char *want = NTS_ELEMENTS(needle, unsigned char);
    if (needle->length == 0) {
      return (double)(from <= last ? from : last);
    }
    uint32_t at = from;
    while (at <= last) {
      const unsigned char *hit = (const unsigned char *)memchr(
          text + at, want[0], (size_t)(last - at) + 1u);
      if (!hit) {
        return -1.0;
      }
      at = (uint32_t)(hit - text);
      if (memcmp(hit, want, needle->length) == 0) {
        return (double)at;
      }
      at++;
    }
    return -1.0;
  }

  uint32_t first = backwards ? (from < last ? from : last) : from;
  if (first > last) {
    return -1.0;
  }
  uint32_t count = backwards ? first : last - first;
  for (uint32_t step = 0; step <= count; step++) {
    uint32_t at = backwards ? first - step : first + step;
    uint32_t matched = 0;
    while (matched < needle->length &&
           nts_unit(s, at + matched) == nts_unit(needle, matched)) {
      matched++;
    }
    if (matched == needle->length) {
      return (double)at;
    }
  }
  return -1.0;
}

double nts_str_code_point_at(const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  at = nts_to_integer(at);
  double unit = nts_str_char_code_at(s, at);
  if (unit != unit) {
    return unit;
  }
  uint32_t index = (uint32_t)at;
  uint16_t lead = (uint16_t)unit;
  /* A surrogate pair is one code point spread over two units. */
  if (lead >= 0xD800u && lead <= 0xDBFFu && index + 1 < s->length) {
    uint16_t trail = nts_unit(s, index + 1);
    if (trail >= 0xDC00u && trail <= 0xDFFFu) {
      return (double)(0x10000u + ((lead - 0xD800u) << 10) + (trail - 0xDC00u));
    }
  }
  return unit;
}

double nts_str_index_of(const NtsString *s, const NtsString *needle) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  return nts_str_find(s, needle, 0u, 0);
}

/* `indexOf(needle, from)`, which is the same search from somewhere other than
 * the start. `nts_str_find` has taken a start position all along; the one
 * argument form is this one with a zero, and `path.indexOf(':', index + 1)` --
 * a scan that resumes -- is what wanted the other. */
double nts_str_index_of_from(const NtsString *s, const NtsString *needle,
                             double from) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  return nts_str_find(s, needle, nts_str_clamp(from, s->length, 0), 0);
}

double nts_str_last_index_of(const NtsString *s, const NtsString *needle) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  return nts_str_find(s, needle, s->length, 1);
}

/* NaN is special for lastIndexOf: unlike every other position here it
 * selects the end, just as an omitted or undefined position does. */
double nts_str_last_index_of_from(const NtsString *s, const NtsString *needle,
                                  double from) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  uint32_t start = isnan(from) ? s->length : nts_str_clamp(from, s->length, 0);
  return nts_str_find(s, needle, start, 1);
}

bool nts_str_includes_from(const NtsString *s, const NtsString *needle,
                           double from) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  return nts_str_index_of_from(s, needle, from) >= 0.0;
}

bool nts_str_includes(const NtsString *s, const NtsString *needle) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  return nts_str_find(s, needle, 0u, 0) >= 0.0;
}

/* Compare at one UTF-16 position, without allocating a substring. The bounds
 * use subtraction so no length/position addition can wrap. */
/* `nts_str_matches_at` where either side is two-byte: unit by unit, or one
 * `memcmp` when both are. The bounds are checked. */
static NTS_NOINLINE bool
nts_str_matches_wide(const NtsString *s, const NtsString *needle, uint32_t at) {
  const NtsUnits text = nts_units(s);
  const NtsUnits want = nts_units(needle);
  if (text.wide && want.wide) {
    return memcmp((const uint16_t *)text.data + at, want.data,
                  (size_t)want.length * 2u) == 0;
  }
  for (uint32_t unit = 0; unit < want.length; unit++) {
    if (nts_units_at(text, at + unit) != nts_units_at(want, unit)) {
      return false;
    }
  }
  return true;
}

static bool nts_str_matches_at(const NtsString *s, const NtsString *needle,
                               uint32_t at) {
  const uint32_t length = needle->length;
  if (length > s->length - at) {
    return false;
  }
  /* Both one-byte, the common case. A two-byte side is out of line, so every
   * caller can afford to inline this. */
  if (((s->flags | needle->flags) & NTS_TWO_BYTE) != 0) {
    return nts_str_matches_wide(s, needle, at);
  }
  const unsigned char *left = NTS_ELEMENTS(s, const unsigned char) + at;
  const unsigned char *right = NTS_ELEMENTS(needle, const unsigned char);
  /* A needle the compiler knows (a literal, once `nts_str_starts_with_at` is
   * inlined into its caller) has a constant length: one `memcmp`, which
   * expands into a word compare or two against constants. Any other needle
   * is compared by a loop, as a call into the library costs more than the
   * few bytes a prefix test reads (`str-search-defaults`). */
  if (__builtin_constant_p(length)) {
    return memcmp(left, right, length) == 0;
  }
  for (uint32_t unit = 0; unit < length; unit++) {
    if (left[unit] != right[unit]) {
      return false;
    }
  }
  return true;
}

bool nts_str_starts_with(const NtsString *s, const NtsString *needle) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  return nts_str_matches_at(s, needle, 0u);
}

bool nts_str_starts_with_at(const NtsString *s, const NtsString *needle,
                            double at) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  return nts_str_matches_at(s, needle, nts_str_clamp_in(at, s->length, 0, 1));
}

bool nts_str_ends_with(const NtsString *s, const NtsString *needle) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  return needle->length <= s->length &&
         nts_str_matches_at(s, needle, s->length - needle->length);
}

bool nts_str_ends_with_at(const NtsString *s, const NtsString *needle,
                          double at) {
  NTS_NOT_REFUSED(s);
  NTS_NOT_REFUSED(needle);
  uint32_t end = nts_str_clamp(at, s->length, 0);
  return needle->length <= end &&
         nts_str_matches_at(s, needle, end - needle->length);
}

NtsString *nts_str_char_at_into(NtsHeader *into, const NtsString *s,
                                double at) {
  NTS_NOT_REFUSED(s);
  at = nts_to_integer(at);
  if (at < 0 || at >= (double)s->length) {
    /* Out of range is the empty string, unlike `charCodeAt`'s NaN. */
    return nts_str_build(into, 0, 0);
  }
  uint32_t index = (uint32_t)at;
  return nts_str_range(into, s, index, index + 1u);
}

NtsString *nts_str_char_at(const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  return nts_str_char_at_into(NULL, s, at);
}

/* `s[i]`, which is not `s.charAt(i)`.
 *
 * The difference is the whole reason this exists beside it. `charAt` answers
 * `""` for an index that is not there; `s[i]` answers `undefined`, and
 * TypeScript types it `string` regardless -- exactly what it says about
 * `xs[i]`, where the bounds test is what checks the claim. So this keeps that
 * bargain rather than inventing a third answer: an index outside the string
 * stops the program where an index outside an array would. */
NtsString *nts_str_at_into(NtsHeader *into, const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  /* **Not `nts_to_integer` first.** A property key is an *index* only when it
   * is a non-negative integer, so node answers `undefined` for `s[1.7]` and
   * `s[NaN]`: `"1.7"` and `"NaN"` are property names that are not there.
   * Converting first made both of them a character -- `"abc"[1.7]` answered
   * `"b"` and `"abc"[NaN]` answered `"a"` -- which is a *wrong answer* rather
   * than the stop this is documented to give, and the comment above is about
   * an index outside the string while neither of these is an index at all.
   *
   * The array path has been right about this by construction: `xs[i]` lowers
   * to a bounds test on the unconverted value, and `NaN` fails every
   * comparison. This is that test written out, which is also why `at !=
   * nts_to_integer(at)` is the second half rather than the whole of it -- a
   * `NaN` fails the first half and a fraction passes it. */
  if (!(at >= 0.0 && at < (double)s->length) || at != nts_to_integer(at)) {
    nts_bounds(at, s->length);
  }
  uint32_t index = (uint32_t)at;
  return nts_str_range(into, s, index, index + 1u);
}

NtsString *nts_str_at(const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  return nts_str_at_into(NULL, s, at);
}

/* `s.at(i)`, which is neither `s[i]` nor `s.charAt(i)`.
 *
 * **Three spellings and three answers for an index that is not there**, and the
 * language means a different one each time: `charAt` gives `""`, `s[i]` stops
 * the program the way an out-of-range array index does, and `at` gives
 * `undefined` -- which for a reference is the null pointer, the same answer
 * `nts_array_at_ref` gives for the same reason.
 *
 * And `at` is the only one of the three that counts a negative index from the
 * end, which is the reason the method exists at all. */
NtsString *nts_str_relative_at(const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  double offset = nts_relative_offset(at, s->length);
  if (offset < 0) {
    return NULL;
  }
  uint32_t index = (uint32_t)offset;
  return nts_str_range(NULL, s, index, index + 1u);
}

NtsString *nts_str_repeat(const NtsString *s, double times) {
  NTS_NOT_REFUSED(s);
  if (!(times >= 1.0) || s->length == 0u) {
    return nts_str_alloc(0, 0);
  }
  /* The language guard has checked the product before this allocation.
   * Copy the original units once, then double the initialized prefix. */
  uint32_t total = (uint32_t)(floor(times) * (double)s->length);
  bool wide = (s->flags & NTS_TWO_BYTE) != 0;
  NtsString *out = nts_str_raw(total, wide);
  unsigned char *units = NTS_ELEMENTS(out, unsigned char);
  size_t width = wide ? 2u : 1u;
  size_t bytes = (size_t)total * width;
  size_t written = (size_t)s->length * width;
  memcpy(units, NTS_STRING_DATA(s), written);
  while (written < bytes) {
    size_t remaining = bytes - written;
    size_t copy = remaining < written ? remaining : written;
    memcpy(units + written, units, copy);
    written += copy;
  }
  return out;
}

NtsString *nts_str_slice_into(NtsHeader *into, const NtsString *s, double from,
                              double to) {
  NTS_NOT_REFUSED(s);
  /* Negative counts from the end, which is what distinguishes `slice` from
   * `substring`. */
  uint32_t start = nts_str_clamp(from, s->length, 1);
  uint32_t end = nts_str_clamp(to, s->length, 1);
  return nts_str_range(into, s, start, end);
}

NtsString *nts_str_slice(const NtsString *s, double from, double to) {
  NTS_NOT_REFUSED(s);
  return nts_str_slice_into(NULL, s, from, to);
}

static inline void nts_substring_bounds(const NtsString *s, double from,
                                        double to, uint32_t *start,
                                        uint32_t *end) {
  NTS_NOT_REFUSED(s);
  /* Negative clamps to zero and the two ends swap if they are out of order,
   * which is what distinguishes `substring` from `slice`. */
  const uint32_t a = nts_str_clamp(from, s->length, 0);
  const uint32_t b = nts_str_clamp(to, s->length, 0);
  *start = a < b ? a : b;
  *end = a < b ? b : a;
}

_Static_assert(NTS_STRING_LIMIT <= UINT32_MAX,
               "a substring range uses u32 start and length");

__attribute__((always_inline)) uint64_t
nts_str_substring_range(const NtsString *source, double from, double to) {
  uint32_t start, end;
  nts_substring_bounds(source, from, to, &start, &end);
  return ((uint64_t)start << 32) | (end - start);
}

static inline uint32_t nts_substring_start(uint64_t range) {
  return (uint32_t)(range >> 32);
}

static inline uint32_t nts_substring_length(uint64_t range) {
  return (uint32_t)range;
}

static inline NtsUnits nts_substring_units(const NtsString *source,
                                           uint64_t range) {
  NtsUnits text = nts_units(source);
  text.data = (const unsigned char *)text.data +
              (size_t)nts_substring_start(range) * (text.wide ? 2u : 1u);
  text.length = nts_substring_length(range);
  return text;
}

/* A stored Map key owns its text, so a short key never holds the source. */
static NtsString *nts_substring_copy(const NtsString *source, uint64_t range) {
  const uint32_t start = nts_substring_start(range);
  const uint32_t length = nts_substring_length(range);
  if (length == 0) {
    return (NtsString *)(void *)&nts_empty_string;
  }
  if (length == 1) {
    const uint16_t unit = nts_unit(source, start);
    if (unit <= 0xFFu) {
      return (NtsString *)(void *)&nts_unit_strings[unit];
    }
  }
  const uint32_t end = start + length;
  const uint32_t facts = nts_str_range_facts(source, start, end);
  if ((source->flags & NTS_TWO_BYTE) == 0 &&
      length < NTS_STRING_SLICE_CLASS - NTS_STRING_UNITS) {
    return nts_str_copy_short(source, start, length, facts);
  }
  return nts_str_copy_range(NULL, source, start, end, facts);
}

NtsString *nts_str_substring_general(NtsHeader *into, const NtsString *s,
                                     double from, double to) {
  uint32_t start, end;
  nts_substring_bounds(s, from, to, &start, &end);
  return nts_str_range(into, s, start, end);
}

NtsString *nts_str_substring(const NtsString *s, double from, double to) {
  NTS_NOT_REFUSED(s);
  return nts_str_substring_general(NULL, s, from, to);
}

/* # Appending without making the string appended
 *
 * `out += String(n)`, `out += s[i]`, `out += s.charAt(i)`,
 * `out += String.fromCharCode(c)` and `out += s.slice(a, b)` each made a
 * string to append -- a number's text, a one-unit string, a slice -- copied it
 * onto `out` and gave it back. These write it into `out` directly
 * (`hir::destinations` sends the calls here).
 *
 * Two entry points for each, as `+` has two. `nts_str_append_*` consumes `a`,
 * as `nts_str_append` does, and grows it by the same policy
 * (`nts_str_fits`): in place only where the count is one. `nts_str_concat_*`
 * leaves `a` as it was and answers a fresh grown string, as `nts_concat` does:
 * `rc` chooses it where `a` is read again or is not this function's to give,
 * which is the split it makes between `nts_str_append` and `nts_concat`, so no
 * call ever asks which it is. Each reads what it appends before growing,
 * since that may be `a` itself. */

static uint32_t nts_number_format(char *out, double x);
static uint32_t nts_digits10(uint32_t n);
__attribute__((always_inline)) static inline int nts_u32toa(char *buf,
                                                            uint32_t n);

/* The units of an append's target, a grown string (`nts_str_fits`). */
#define NTS_ROOM(out, T) ((T *)((unsigned char *)(out) + NTS_STRING_UNITS))

/* Every append is two halves. The inline half writes into `a` where it is
 * handed over and fits (`nts_str_fits`), and answers `a`; nothing else is
 * live across its copy, and it makes no test of the limit. The other half is
 * a helper's `_grown` function, out of line: it grows `a` here, writes, and
 * gives `a` back when it was handed over. `consume` is a constant at every
 * call, so a non-consuming entry is a call to its `_grown` half alone.
 *
 * The grown copy has room for `extra` more units, two bytes wide if `wide` or
 * if `a` already is; or it is null past the language's limit
 * (`NTS_STRING_LIMIT`), with `a` as it was. Either way a grown string's units
 * are inline: an append addresses them from the header (`NTS_ROOM`), with no
 * load of its data pointer. */
__attribute__((always_inline)) static inline NtsString *
nts_str_grow(const NtsString *a, uint64_t extra, int wide) {
  const uint64_t total = (uint64_t)a->length + extra;
  if (total > NTS_STRING_LIMIT) {
    return NULL;
  }
  return nts_str_grow_copy(a, (uint32_t)total,
                           wide || (a->flags & NTS_TWO_BYTE) != 0);
}

/* A `_grown` half's answer once written: `out`, with `a` given back when it
 * was handed over. Or, where `out` is null, null: the append was refused,
 * nothing was written, and `a` is given back the same way. */
__attribute__((always_inline)) static inline NtsString *
nts_str_replaced(NtsString *out, NtsString *a, int consume) {
  if (consume) {
    nts_str_retire(a);
  }
  return out;
}

/* Nothing to append: `a` itself when handed over, else a fresh copy, since
 * the non-consuming entry answers a string of its own. */
__attribute__((always_inline)) static inline NtsString *
nts_str_unchanged(NtsString *a, int consume) {
  if (consume) {
    return a;
  }
  return nts_str_regrow(a, a->length, (a->flags & NTS_TWO_BYTE) != 0);
}

/* `right` written at `at` in `out`, whose room holds it.
 *
 * One unit on the right is spelled out rather than handed to a copy. `out +=
 * c` is the shape a decoder writes, once per code point, and the right-hand
 * side of it is a string of length one. `memcpy` of one byte is a call into
 * the C library's vector dispatch, which reads its length, picks a strategy
 * and moves a byte: on `benches/cases/node-utf8` that was 494,776 calls to
 * `__memcpy_avx_unaligned_erms`, seven per cent of the whole program, to do
 * 494,776 bytes of work. The branch is free where it does not hit -- one
 * compare against a length already loaded -- and where it does it is a
 * store. */
__attribute__((always_inline)) static inline void
nts_str_put_string(NtsString *out, uint32_t at, NtsUnits right) {
  if ((out->flags & NTS_TWO_BYTE) != 0) {
    uint16_t *units = NTS_ROOM(out, uint16_t) + at;
    if (right.length == 1u) {
      units[0] = nts_units_at(right, 0);
    } else {
      nts_widen_units(units, right);
    }
  } else {
    unsigned char *bytes = NTS_ROOM(out, unsigned char) + at;
    if (right.length == 1u) {
      bytes[0] = *(const unsigned char *)right.data;
    } else {
      memcpy(bytes, right.data, right.length);
    }
  }
  out->length = at + right.length;
}

static NTS_NOINLINE NtsString *
nts_str_add_string_grown(NtsString *a, NtsUnits right, int consume) {
  const uint32_t at = a->length;
  NtsString *out = nts_str_grow(a, right.length, right.wide);
  if (out == NULL) {
    out = NTS_REFUSED_STRING;
  } else {
    nts_str_put_string(out, at, right);
  }
  return nts_str_replaced(out, a, consume);
}

/* `a + b`: `b`'s units onto `a`. `b` is read whole first: it may be `a`
 * itself, whose units stay valid until `nts_str_replaced` gives it back, and
 * growth is a call, past which a frame string's header (whose address its
 * data pointer holds) is reloaded rather than known. */
__attribute__((always_inline)) static inline NtsString *
nts_str_add_string(NtsString *a, const NtsString *b, int consume) {
  const NtsUnits right = nts_units(b);
  if (consume && nts_str_fits(a, right.length, right.wide)) {
    nts_str_put_string(a, a->length, right);
    return a;
  }
  return nts_str_add_string_grown(a, right, consume);
}

__attribute__((always_inline)) NtsString *nts_str_append(NtsString *a,
                                                         const NtsString *b) {
  return nts_str_add_string(a, b, 1);
}

/* A fresh grown string, so the appends after it write in place: the first
 * link of a chain (`appended_results::consumed_left_sides`). */
NtsString *nts_str_concat_grown(const NtsString *a, const NtsString *b) {
  return nts_str_add_string((NtsString *)a, b, 0);
}

/* `unit` written at `at` in `out`, whose room holds it. */
__attribute__((always_inline)) static inline void
nts_str_put_unit(NtsString *out, uint32_t at, uint16_t unit) {
  if ((out->flags & NTS_TWO_BYTE) != 0) {
    NTS_ROOM(out, uint16_t)[at] = unit;
  } else {
    NTS_ROOM(out, unsigned char)[at] = (unsigned char)unit;
  }
  out->length = at + 1u;
}

static NTS_NOINLINE NtsString *
nts_str_add_unit_grown(NtsString *a, uint16_t unit, int consume) {
  const uint32_t at = a->length;
  NtsString *out = nts_str_grow(a, 1u, unit > 0xFFu);
  if (out == NULL) {
    out = NTS_REFUSED_STRING;
  } else {
    nts_str_put_unit(out, at, unit);
  }
  return nts_str_replaced(out, a, consume);
}

/* One code unit onto `a`. */
__attribute__((always_inline)) static inline NtsString *
nts_str_add_unit(NtsString *a, uint16_t unit, int consume) {
  if (consume && nts_str_fits(a, 1u, unit > 0xFFu)) {
    nts_str_put_unit(a, a->length, unit);
    return a;
  }
  return nts_str_add_unit_grown(a, unit, consume);
}

/* A number's text, measured before anything is written: the digits of a
 * whole number in the `i32` range, or the general formatter's text. */
typedef struct NtsNumberText {
  char text[NTS_NUMBER_STRING_MAX];
  uint32_t length;
  uint32_t magnitude;
  uint32_t sign;
  int integral;
} NtsNumberText;

__attribute__((always_inline)) static inline void
nts_number_text(NtsNumberText *t, double n) {
  const int32_t whole =
      n >= -2147483648.0 && n <= 2147483647.0 ? (int32_t)n : 0;
  t->integral = (double)whole == n;
  t->magnitude = whole < 0 ? (uint32_t)(-(int64_t)whole) : (uint32_t)whole;
  t->sign = whole < 0 ? 1u : 0u;
  t->length = t->integral ? nts_digits10(t->magnitude) + t->sign
                          : nts_number_format(t->text, n);
}

/* `t` written at `at` in `out`, whose room holds it. */
__attribute__((always_inline)) static inline void
nts_str_put_number(NtsString *out, uint32_t at, NtsNumberText *t) {
  if ((out->flags & NTS_TWO_BYTE) == 0) {
    char *data = (char *)NTS_ROOM(out, unsigned char) + at;
    if (t->integral) {
      if (t->sign != 0u) {
        data[0] = '-';
      }
      nts_u32toa(data + t->sign, t->magnitude);
    } else {
      memcpy(data, t->text, t->length);
    }
  } else {
    if (t->integral) {
      if (t->sign != 0u) {
        t->text[0] = '-';
      }
      nts_u32toa(t->text + t->sign, t->magnitude);
    }
    uint16_t *units = NTS_ROOM(out, uint16_t) + at;
    for (uint32_t i = 0; i < t->length; i++) {
      units[i] = (unsigned char)t->text[i];
    }
  }
  out->length = at + t->length;
}

static NTS_NOINLINE NtsString *
nts_str_add_number_grown(NtsString *a, NtsNumberText *t, int consume) {
  const uint32_t at = a->length;
  NtsString *out = nts_str_grow(a, t->length, 0);
  if (out == NULL) {
    out = NTS_REFUSED_STRING;
  } else {
    nts_str_put_number(out, at, t);
  }
  return nts_str_replaced(out, a, consume);
}

/* `a + String(n)`: the number's text, as `nts_number_to_string` writes it,
 * straight into the string.
 *
 * A whole number in the `i32` range takes `nts_number_to_string_into`'s fast
 * path: its digits counted first (`nts_digits10`), so exactly that much room is
 * reserved and they are written where they go, with no scratch buffer. Every
 * count and identifier a template writes is one; through the general
 * formatter and a copy, `str-template` was 3-6% slower than the string it
 * replaced. Anything else is `nts_number_format` and one copy. */
__attribute__((always_inline)) static inline NtsString *
nts_str_add_number(NtsString *a, double n, int consume) {
  NtsNumberText t;
  nts_number_text(&t, n);
  if (consume && nts_str_fits(a, t.length, 0)) {
    nts_str_put_number(a, a->length, &t);
    return a;
  }
  return nts_str_add_number_grown(a, &t, consume);
}

/* `a + s[i]`, with `s[i]`'s rule for an index that is not there: it stops the
 * program, as `nts_str_at` does, and `s[1.7]` and `s[NaN]` are not indices. */
__attribute__((always_inline)) static inline NtsString *
nts_str_add_at(NtsString *a, const NtsString *s, double at, int consume) {
  if (!(at >= 0.0 && at < (double)s->length) || at != nts_to_integer(at)) {
    nts_bounds(at, s->length);
  }
  return nts_str_add_unit(a, nts_unit(s, (uint32_t)at), consume);
}

/* `a + s.charAt(i)`: the index converted as `charAt` converts it, and nothing
 * appended for one outside the string, which `charAt` answers with `""`. */
__attribute__((always_inline)) static inline NtsString *
nts_str_add_char_at(NtsString *a, const NtsString *s, double at, int consume) {
  at = nts_to_integer(at);
  if (at < 0 || at >= (double)s->length) {
    return nts_str_unchanged(a, consume);
  }
  return nts_str_add_unit(a, nts_unit(s, (uint32_t)at), consume);
}

/* `length` units of `s` from `start` written at `at` in `out`, whose room
 * holds them. */
__attribute__((always_inline)) static inline void
nts_str_put_slice(NtsString *out, uint32_t at, const NtsString *s,
                  uint32_t start, uint32_t length) {
  const int from_wide = (s->flags & NTS_TWO_BYTE) != 0;
  if ((out->flags & NTS_TWO_BYTE) != 0) {
    uint16_t *into = NTS_ROOM(out, uint16_t) + at;
    if (from_wide) {
      memcpy(into, NTS_ELEMENTS(s, const uint16_t) + start,
             (size_t)length * sizeof(uint16_t));
    } else {
      const unsigned char *bytes = NTS_ELEMENTS(s, const unsigned char) + start;
      for (uint32_t i = 0; i < length; i++) {
        into[i] = bytes[i];
      }
    }
  } else {
    unsigned char *into = NTS_ROOM(out, unsigned char) + at;
    if (from_wide) {
      const uint16_t *units = NTS_ELEMENTS(s, const uint16_t) + start;
      for (uint32_t i = 0; i < length; i++) {
        into[i] = (unsigned char)units[i];
      }
    } else {
      memcpy(into, NTS_ELEMENTS(s, const unsigned char) + start, length);
    }
  }
  out->length = at + length;
}

static NTS_NOINLINE NtsString *
nts_str_add_slice_grown(NtsString *a, const NtsString *s, uint32_t start,
                        uint32_t length, int wide, int consume) {
  const uint32_t at = a->length;
  NtsString *out = nts_str_grow(a, length, wide);
  if (out == NULL) {
    out = NTS_REFUSED_STRING;
  } else {
    nts_str_put_slice(out, at, s, start, length);
  }
  return nts_str_replaced(out, a, consume);
}

/* `a + s.slice(from, to)`, with `slice`'s bounds: negative counts from the
 * end, and an empty range appends nothing. A slice of a wide string that
 * holds no wide unit keeps a narrow `a` narrow. */
__attribute__((always_inline)) static inline NtsString *
nts_str_add_slice(NtsString *a, const NtsString *s, double from, double to,
                  int consume) {
  const uint32_t start = nts_str_clamp(from, s->length, 1);
  const uint32_t end = nts_str_clamp(to, s->length, 1);
  if (end <= start) {
    return nts_str_unchanged(a, consume);
  }
  const uint32_t length = end - start;
  int wide = 0;
  if ((s->flags & NTS_TWO_BYTE) != 0 && (a->flags & NTS_TWO_BYTE) == 0) {
    const uint16_t *units = NTS_ELEMENTS(s, const uint16_t) + start;
    for (uint32_t i = 0; i < length && !wide; i++) {
      wide = units[i] > 0xFFu;
    }
  }
  if (consume && nts_str_fits(a, length, wide)) {
    nts_str_put_slice(a, a->length, s, start, length);
    return a;
  }
  return nts_str_add_slice_grown(a, s, start, length, wide, consume);
}

/* Inlined, as `nts_number_to_string_into` is: a caller that knows its number
 * is whole folds the range test away and keeps the digit loop. */
__attribute__((always_inline)) NtsString *nts_str_append_number(NtsString *a,
                                                                double n) {
  return nts_str_add_number(a, n, 1);
}

__attribute__((always_inline)) NtsString *
nts_str_concat_number(const NtsString *a, double n) {
  return nts_str_add_number((NtsString *)a, n, 0);
}

NtsString *nts_str_append_at(NtsString *a, const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  return nts_str_add_at(a, s, at, 1);
}

NtsString *nts_str_concat_at(const NtsString *a, const NtsString *s,
                             double at) {
  NTS_NOT_REFUSED(s);
  return nts_str_add_at((NtsString *)a, s, at, 0);
}

NtsString *nts_str_append_char_at(NtsString *a, const NtsString *s, double at) {
  NTS_NOT_REFUSED(s);
  return nts_str_add_char_at(a, s, at, 1);
}

NtsString *nts_str_concat_char_at(const NtsString *a, const NtsString *s,
                                  double at) {
  NTS_NOT_REFUSED(s);
  return nts_str_add_char_at((NtsString *)a, s, at, 0);
}

/* `a + String.fromCharCode(c)`, one argument: its code unit, by the same
 * conversion as `nts_string_from_char_code`. */
NtsString *nts_str_append_char_code(NtsString *a, double code) {
  return nts_str_add_unit(a, nts_to_uint16(code), 1);
}

NtsString *nts_str_concat_char_code(const NtsString *a, double code) {
  return nts_str_add_unit((NtsString *)a, nts_to_uint16(code), 0);
}

NtsString *nts_str_append_slice(NtsString *a, const NtsString *s, double from,
                                double to) {
  NTS_NOT_REFUSED(s);
  return nts_str_add_slice(a, s, from, to, 1);
}

NtsString *nts_str_concat_slice(const NtsString *a, const NtsString *s,
                                double from, double to) {
  NTS_NOT_REFUSED(s);
  return nts_str_add_slice((NtsString *)a, s, from, to, 0);
}
