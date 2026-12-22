/* Regexp. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

struct NtsRegExp {
  NtsHeader header;
  const NtsRegExpMatcher *matcher;
  double last_index;
};

typedef struct NtsRegExpChoice {
  uint32_t next;
  uint32_t at;
  size_t undo;
} NtsRegExpChoice;

typedef struct NtsRegExpRepeat {
  uint32_t count;
  uint32_t at;
} NtsRegExpRepeat;

typedef struct NtsRegExpUndo {
  uint32_t slot;
  NtsRegExpRepeat previous;
} NtsRegExpUndo;

struct NtsRegExpScratch {
  NtsRegExpRepeat *repeats;
  NtsRegExpChoice *choices;
  NtsRegExpUndo *undo;
  size_t choice_count;
  size_t choice_capacity;
  size_t undo_count;
  size_t undo_capacity;
};

static const NtsDescriptor nts_desc_regexp = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsRegExp),
    .name = "RegExp",
    .element = NTS_ARRAY_UNKNOWN,
};

NtsRegExp *nts_regexp_new(const NtsRegExpMatcher *matcher) {
  NtsRegExp *regexp = (NtsRegExp *)nts_alloc(sizeof(NtsRegExp));
  regexp->header.descriptor = &nts_desc_regexp;
  regexp->header.reserved = nts_fresh_count();
  regexp->header.flags = 0;
  regexp->header.length = 0;
  regexp->matcher = matcher;
  regexp->last_index = 0;
  nts_note_allocation();
  return regexp;
}

double nts_regexp_last_index(const NtsRegExp *regexp) {
  return regexp->last_index;
}

void nts_regexp_set_last_index(NtsRegExp *regexp, double index) {
  regexp->last_index = index;
}

bool nts_regexp_test(NtsRegExp *regexp, const NtsString *input) {
  NTS_NOT_REFUSED(input);
  const NtsRegExpMatcher *matcher = regexp->matcher;
  const bool update =
      (matcher->flags & (NTS_REGEXP_GLOBAL | NTS_REGEXP_STICKY)) != 0;
  const double start = update ? nts_to_integer(regexp->last_index) : 0;
  const NtsUnits units = nts_units(input);
  uint64_t span = UINT64_MAX;
  if (start <= units.length) {
    NtsRegExpScratch scratch = {0};
    if (matcher->repeat_slots != 0) {
      size_t bytes;
      if (__builtin_mul_overflow(matcher->repeat_slots, sizeof(NtsRegExpRepeat),
                                 &bytes))
        abort();
      scratch.repeats = (NtsRegExpRepeat *)nts_side_heap_alloc(bytes);
      if (scratch.repeats == NULL)
        abort();
      memset(scratch.repeats, 0, bytes);
    }
    span = matcher->search(units.data, units.length, units.wide,
                           start <= 0 ? 0u : (uint32_t)start, &scratch);
    nts_heap_free(scratch.repeats);
    nts_heap_free(scratch.choices);
    nts_heap_free(scratch.undo);
  }
  if (update)
    regexp->last_index = span == UINT64_MAX ? 0 : (double)(uint32_t)span;
  return span != UINT64_MAX;
}

static void *nts_regexp_grow(void *buffer, size_t *capacity, size_t element) {
  if (*capacity > SIZE_MAX / 2 / element)
    abort();
  *capacity = *capacity == 0 ? 16 : *capacity * 2;
#ifdef NTS_MEMORY_CENSUS
  void *next = nts_census_backing_resize(buffer, *capacity * element);
#else
  void *next = nts_heap_resize(buffer, *capacity * element, 0);
#endif
  if (next == NULL)
    abort();
  return next;
}

void nts_regexp_choice(NtsRegExpScratch *scratch, uint32_t next, uint32_t at) {
  if (scratch->choice_count == scratch->choice_capacity)
    scratch->choices = nts_regexp_grow(
        scratch->choices, &scratch->choice_capacity, sizeof(NtsRegExpChoice));
  scratch->choices[scratch->choice_count++] =
      (NtsRegExpChoice){next, at, scratch->undo_count};
}

uint64_t nts_regexp_backtrack(NtsRegExpScratch *scratch) {
  if (scratch->choice_count == 0)
    return UINT64_MAX;
  const NtsRegExpChoice choice = scratch->choices[--scratch->choice_count];
  while (scratch->undo_count != choice.undo) {
    const NtsRegExpUndo undo = scratch->undo[--scratch->undo_count];
    scratch->repeats[undo.slot] = undo.previous;
  }
  return (uint64_t)choice.next << 32 | choice.at;
}

static void nts_regexp_save_repeat(NtsRegExpScratch *scratch, uint32_t slot,
                                   NtsRegExpRepeat value) {
  if (scratch->choice_count != 0) {
    if (scratch->undo_count == scratch->undo_capacity)
      scratch->undo = nts_regexp_grow(scratch->undo, &scratch->undo_capacity,
                                      sizeof(NtsRegExpUndo));
    scratch->undo[scratch->undo_count++] =
        (NtsRegExpUndo){slot, scratch->repeats[slot]};
  }
  scratch->repeats[slot] = value;
}

void nts_regexp_begin_repeat(NtsRegExpScratch *scratch, uint32_t slot) {
  nts_regexp_save_repeat(scratch, slot, (NtsRegExpRepeat){0, 0});
}

uint32_t nts_regexp_repeat(NtsRegExpScratch *scratch, uint32_t slot,
                           uint32_t at, uint32_t min, uint64_t max,
                           uint32_t body, uint32_t next, uint32_t greedy) {
  const uint32_t count = scratch->repeats[slot].count;
  if (count >= max)
    return next;
  nts_regexp_save_repeat(scratch, slot, (NtsRegExpRepeat){count, at});
  if (count < min)
    return body;
  nts_regexp_choice(scratch, greedy ? next : body, at);
  return greedy ? body : next;
}

uint32_t nts_regexp_advance_repeat(NtsRegExpScratch *scratch, uint32_t slot,
                                   uint32_t at, uint32_t min) {
  const NtsRegExpRepeat prior = scratch->repeats[slot];
  if (at == prior.at && prior.count >= min)
    return 0;
  const uint32_t count =
      prior.count == UINT32_MAX ? prior.count : prior.count + 1;
  nts_regexp_save_repeat(scratch, slot, (NtsRegExpRepeat){count, at});
  return 1;
}

static inline bool nts_regexp_set_has_unit(const NtsRegExpSet *set,
                                           uint32_t unit) {
  const uint64_t word =
      set->blocks[(uint32_t)set->pages[unit >> 8] << 2 | (unit >> 6 & 3)];
  return (word >> (unit & 63) & 1) != 0;
}

/* Find any of up to four individual bytes in a word at once. Check the
 * first hit scalarly so word ordering and the borrow trick's extra high
 * bits do not affect the result. */
static uint32_t nts_regexp_find_small(const unsigned char *data,
                                      uint32_t length, uint32_t at,
                                      const unsigned char *needles,
                                      uint32_t count) {
  const uint64_t ones = UINT64_C(0x0101010101010101);
  const uint64_t high = UINT64_C(0x8080808080808080);
  while (length - at >= 8) {
    uint64_t word;
    uint64_t hits = 0;
    memcpy(&word, data + at, sizeof(word));
    for (uint32_t n = 0; n < count; ++n) {
      const uint64_t diff = word ^ (ones * needles[n]);
      hits |= (diff - ones) & ~diff & high;
    }
    if (hits != 0)
      break;
    at += 8;
  }
  for (; at < length; ++at) {
    for (uint32_t n = 0; n < count; ++n) {
      if (data[at] == needles[n])
        return at;
    }
  }
  return length;
}

uint32_t nts_regexp_find(const void *data, uint32_t length, uint32_t wide,
                         uint32_t at, const NtsRegExpSet *set) {
  if (at >= length)
    return length;
  if (wide == 0) {
    const unsigned char *bytes = (const unsigned char *)data;
    switch (set->needle_count) {
    case 0:
      return length;
    case 1: {
      const unsigned char *found =
          memchr(bytes + at, set->needles[0], length - at);
      return found == NULL ? length : (uint32_t)(found - bytes);
    }
    case 2:
    case 3:
    case 4:
      return nts_regexp_find_small(bytes, length, at, set->needles,
                                   set->needle_count);
    default:
      break;
    }
    const uint64_t *latin1 = set->blocks + ((uint32_t)set->pages[0] << 2);
    for (; at < length; ++at) {
      if (latin1[bytes[at] >> 6] >> (bytes[at] & 63) & 1)
        return at;
    }
    return length;
  }
  const uint16_t *units = (const uint16_t *)data;
  for (; at < length; ++at) {
    if (nts_regexp_set_has_unit(set, units[at]))
      return at;
  }
  return length;
}
