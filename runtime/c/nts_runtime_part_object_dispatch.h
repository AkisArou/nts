/* Object dispatch. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

const NtsHeader nts_bound_function_name = {0};

/* What a function is called, off its descriptor: `""` is a name, and a null
 * entry is a refusal, never a guess. Owned, as every `NtsString *` a helper
 * returns is: the compiler's names are immortal, and a bound function's is
 * made here. */
static NtsString *nts_function_name_of(const NtsHeader *function) {
  const NtsDescriptor *descriptor = function ? function->descriptor : NULL;
  const NtsHeader *name = descriptor ? descriptor->function_name : NULL;
  if (name == &nts_bound_function_name && descriptor->references > 0) {
    const NtsHeader *target =
        *(NtsHeader *const *)((const char *)function + descriptor->offsets[0]);
    NtsString *of = nts_function_name_of(target);
    NtsString *prefix = NTS_TEXT("bound ");
    NtsString *out = nts_concat_own(prefix, of);
    nts_release((NtsHeader *)prefix);
    nts_release((NtsHeader *)of);
    return out;
  }
  if (name && name != &nts_bound_function_name) {
    nts_retain((NtsHeader *)name);
    return (NtsString *)name;
  }
  fprintf(stderr,
          NTS_REFUSED "the name of `%s`, whose type does not say what it is "
                      "called\n",
          descriptor && descriptor->name ? descriptor->name : "?");
  abort();
}

NtsString *nts_function_name(NtsValue function) {
  return nts_function_name_of(nts_value_reference(function));
}

/* A closure or a class token. Node prints the function's source text, which a
 * compiled program does not keep, so this prints what node and every browser
 * print for a function they have no source for: a built-in's, with its name. */
NtsString *nts_function_to_string(NtsHeader *object) {
  static const char head[] = "function ";
  static const char tail[] = "() { [native code] }";
  NtsString *name = nts_function_name_of(object);
  int wide = (name->flags & NTS_TWO_BYTE) != 0;
  uint32_t at = sizeof head - 1u;
  uint32_t total = at + name->length + (uint32_t)(sizeof tail - 1u);
  NtsString *out = nts_str_build(NULL, total, wide);
  nts_join_put(out, 0, head, at, wide);
  nts_copy_units(out, at, name, wide);
  nts_join_put(out, at + name->length, tail, sizeof tail - 1u, wide);
  nts_release((NtsHeader *)name);
  return out;
}

static inline NtsArray *nts_array_slice_counted(const NtsArray *a, double from,
                                                double to,
                                                void *(*retain)(void *)) {
  uint32_t start = nts_str_clamp(from, a->header.length, 1);
  uint32_t end = nts_str_clamp(to, a->header.length, 1);
  uint32_t count = end > start ? end - start : 0u;
  NtsArray *out =
      nts_array_new_uninitialized(a->header.descriptor, (double)count);
  void *const *items = NTS_ITEMS(a, void *);
  void **into = NTS_ITEMS(out, void *);
  for (uint32_t at = 0; at < count; at++) {
    into[at] = retain(items[start + at]);
  }
  return out;
}
NtsArray *nts_array_slice_ref(const NtsArray *a, double from, double to) {
  return nts_array_slice_counted(a, from, to, nts_count_managed);
}
NtsArray *nts_array_slice_foreign(const NtsArray *a, double from, double to) {
  return nts_array_slice_counted(a, from, to, nts_array_family(a)->retain);
}

/* A comparator sort's write-back, over slots of one type: `retain` and
 * `release` count an element of it. Written per type, as `reverse` is, so each
 * moves its own slots. */
#define NTS_ARRAY_SORT_WRITEBACK(name, type, retain, release)                  \
  void name(NtsArray *target, const NtsArray *snapshot, NtsArray *order) {     \
    uint32_t n = snapshot->header.length;                                      \
    if (n == 0) {                                                              \
      return;                                                                  \
    }                                                                          \
    uint32_t *permutation = NTS_ITEMS(order, uint32_t);                        \
    type const *source = NTS_ITEMS(snapshot, type);                            \
    type *items = NTS_ITEMS(target, type);                                     \
    if (target == snapshot) {                                                  \
      /* No callback can reach toSorted's private copy. Each cycle hands its   \
       * references on; even its temporary owns a move, never another count.   \
       */                                                                      \
      for (uint32_t start = 0; start < n; start++) {                           \
        uint32_t at = start;                                                   \
        type held = items[at];                                                 \
        while (permutation[at] != start) {                                     \
          uint32_t next = permutation[at];                                     \
          items[at] = items[next];                                             \
          permutation[at] = at;                                                \
          at = next;                                                           \
        }                                                                      \
        items[at] = held;                                                      \
        permutation[at] = at;                                                  \
      }                                                                        \
    } else if (target->header.length >= n &&                                   \
               memcmp(items, source, (size_t)n * sizeof(type)) == 0) {         \
      for (uint32_t at = 0; at < n; at++) {                                    \
        items[at] = source[permutation[at]];                                   \
      }                                                                        \
    } else {                                                                   \
      /* A mutation can drop the target's last reference to an element. The    \
       * separate snapshot owns every source slot until this reconciliation    \
       * ends. Retain before overwriting, and an appended slot keeps that      \
       * count. */                                                             \
      for (uint32_t at = 0; at < n; at++) {                                    \
        type item = source[permutation[at]];                                   \
        retain(item);                                                          \
        if (at < target->header.length) {                                      \
          type *slots = NTS_ITEMS(target, type);                               \
          type old = slots[at];                                                \
          slots[at] = item;                                                    \
          release(old);                                                        \
        } else {                                                               \
          nts_array_reserve(target);                                           \
          NTS_ITEMS(target, type)[target->header.length] = item;               \
          target->header.length++;                                             \
        }                                                                      \
      }                                                                        \
    }                                                                          \
  }
NTS_ARRAY_SORT_WRITEBACK(nts_array_sort_writeback_ref, NtsHeader *, nts_retain,
                         nts_release)
NTS_ARRAY_SORT_WRITEBACK(nts_array_sort_writeback_value, NtsValue,
                         nts_value_retain, nts_value_release)
