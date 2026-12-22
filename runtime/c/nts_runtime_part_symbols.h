/* Symbols. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* Symbols.
 *
 * A symbol's identity is its cell. An optional description supplies its text
 * and a cached hash supplies its table placement.
 *
 *   Symbol("a") === Symbol("a")          false -- two allocations
 *   Symbol.for("a") === Symbol.for("a")  true  -- one registry entry
 *
 * The description takes no part in either, which is why it can be null.
 *
 * `references` is 1 with an offset table naming the description, so the
 * collector walks it like any other object field. `cyclic` is 0 and that is a
 * statement rather than an omission: a symbol's only reference is a string,
 * and a string holds no references, so no symbol can reach itself. */
static const uint32_t nts_refs_symbol[] = {
    (uint32_t)offsetof(NtsSymbol, description)};
static const NtsDescriptor nts_desc_symbol = {
    .kind = NTS_KIND_SYMBOL,
    .size = (uint32_t)sizeof(NtsSymbol),
    .references = 1u,
    .offsets = nts_refs_symbol,
    .name = "Symbol",
    .element = NTS_ARRAY_UNKNOWN,
};

/* The `Symbol.for` registry: keys to the symbols made for them.
 *
 * A strong reference on purpose, and the specification's own rule -- a
 * registered symbol is reachable from the registry for the life of the runtime,
 * which is exactly the difference between `Symbol.for("a")` and `Symbol("a")`.
 * So it is not a leak; it is the semantics. */

NtsSymbol *nts_symbol_new(NtsString *description) {
  NTS_NOT_REFUSED(description);
  NtsSymbol *symbol = (NtsSymbol *)nts_alloc(sizeof(NtsSymbol));
  symbol->header.descriptor = &nts_desc_symbol;
  symbol->header.reserved = nts_fresh_count();
  symbol->header.flags = 0;
  symbol->header.length = 0;
  symbol->description = description;
  symbol->hash =
      nts_hash_scalar(NTS_TAG_SYMBOL, nts_env->next_symbol_identity++);
  if (description) {
    nts_retain((NtsHeader *)description);
  }
  nts_note_allocation();
  return symbol;
}

NtsSymbol *nts_symbol_for(NtsString *key) {
  NTS_NOT_REFUSED(key);
  if (!nts_env->symbol_registry) {
    nts_env->symbol_registry =
        nts_map_alloc(&nts_desc_map, NTS_KEY_STRING, NTS_MAP_TAGGED);
    /* The map header. Its key block is counted where it is allocated, in
     * `nts_map_rehash`, and is accounted for on the first insertion below. */
    nts_env->permanent++;
  }
  NtsValue slot = nts_value_of_reference((NtsHeader *)key, NTS_TAG_STRING);
  NtsValue found = nts_map_get(nts_env->symbol_registry, slot, NTS_KEY_STRING);
  if (nts_value_tag(found) == NTS_TAG_SYMBOL) {
    /* Owned already: `nts_map_get` retains what it hands back, which is this
     * file's convention throughout -- `nts_map_key_at` and `nts_map_value_at`
     * do the same, and `produces_owned` in `hir::own` says a call yields an
     * owned reference with no exception for helpers.
     *
     * **Retaining again here is a leak**, and I wrote one. The reasoning that
     * produced it was that the registry owns the cell so the caller must be
     * given a second reference -- true, and the second reference had already
     * been given. The tell was in the numbers: seventeen calls left the count
     * at twenty rather than at one. */
    return (NtsSymbol *)nts_value_reference(found);
  }
  size_t before = nts_live_count();
  NtsSymbol *symbol = nts_symbol_new(key);
  nts_map_set(nts_env->symbol_registry, slot,
              nts_value_of_reference((NtsHeader *)symbol, NTS_TAG_SYMBOL),
              NTS_KEY_STRING);
  /* Whatever that took: the symbol, the key the registry now holds, and the
   * table's block the first time it grows. Measured rather than enumerated,
   * because enumerating it would be a second copy of the map's own growth rule
   * and would be wrong the first time that rule changed. */
  nts_env->permanent += nts_live_count() - before;
  return symbol;
}

NtsString *nts_symbol_key_for(const NtsSymbol *symbol) {
  if (!symbol || !nts_env->symbol_registry) {
    return 0;
  }
  /* Walked rather than looked up, because the registry maps key to symbol and
   * this asks the other way. `Symbol.keyFor` is rare and a second index would
   * cost every `Symbol.for` a write to keep it. */
  /* `used` rather than `header.length`: the registry never deletes, so the two
   * are equal, and `used` is what indexes the entry array. */
  for (uint32_t at = 0; at < nts_env->symbol_registry->used; at++) {
    NtsValue value = nts_map_value_at(nts_env->symbol_registry, (int32_t)at);
    if (nts_value_tag(value) == NTS_TAG_SYMBOL &&
        (const NtsSymbol *)nts_value_reference(value) == symbol) {
      NtsValue key = nts_map_key_at(nts_env->symbol_registry, (int32_t)at);
      /* Owned already: `nts_map_key_at` retains before it returns. */
      return (NtsString *)nts_value_reference(key);
    }
  }
  return 0;
}

NtsString *nts_symbol_description(const NtsSymbol *symbol) {
  NtsString *description = symbol ? symbol->description : 0;
  /* Owned, like every other reference handed out of this file. The symbol holds
   * one and the caller is given another. */
  if (description) {
    nts_retain((NtsHeader *)description);
  }
  return description;
}

NtsString *nts_symbol_to_string(const NtsSymbol *symbol) {
  /* Four allocations and one survivor. `nts_string_from_utf8` and `nts_concat`
   * are both `NTS_ALLOCATES` and both *borrow* their arguments, so every
   * intermediate here is owned by this function and has to be given back --
   * and none of them was. Under the bump allocator that is invisible; under
   * reference counting it is **three objects per call**, which is what
   * `examples/string-of-a-symbol-in-an-erased-slot` measured as 84 held over 29
   * cases.
   *
   * Nothing had run it: the rc lane runs every example, and until that example
   * existed no example called `String()` on a symbol at all. A leak in a helper
   * no counted program reaches is a leak nobody can see.
   *
   * `head` is `open` itself when the symbol has no description -- `Symbol()`
   * prints as `Symbol()` -- so the release below is guarded on their being
   * different objects rather than written twice. */
  NtsString *open = nts_string_from_utf8("Symbol(", 7);
  NtsString *close = nts_string_from_utf8(")", 1);
  const NtsString *inside =
      symbol && symbol->description ? symbol->description : 0;
  NtsString *head = inside ? nts_concat_own(open, inside) : open;
  NtsString *whole = nts_concat_own(head, close);
  if (head != open) {
    nts_release((NtsHeader *)head);
  }
  nts_release((NtsHeader *)open);
  nts_release((NtsHeader *)close);
  return whole;
}

NtsString *nts_access_key_description(NtsValue key) {
  uint32_t tag = nts_value_tag(key);
  switch (tag) {
  case NTS_TAG_UNDEFINED:
  case NTS_TAG_NULL:
  case NTS_TAG_BOOLEAN:
  case NTS_TAG_NUMBER:
  case NTS_TAG_BIGINT:
  case NTS_TAG_STRING:
    return nts_primitive_to_string(key, tag);
  case NTS_TAG_SYMBOL: {
    const NtsSymbol *symbol = (const NtsSymbol *)nts_value_reference(key);
    const NtsString *description = symbol ? symbol->description : NULL;
    if (!description || description->length <= 128u) {
      return nts_symbol_to_string(symbol);
    }
    /* Node v24.20.0 / V8 NoSideEffectsToMaybeString: count UTF-16 units,
     * including any lone surrogate at either cut, rather than UTF-8 bytes. */
    NtsString *first = nts_str_slice(description, 0, 56);
    NtsString *last = nts_str_slice(description, description->length - 56u,
                                    description->length);
    NtsString *middle = NTS_TEXT("...<omitted>...");
    NtsString *head = nts_concat(first, middle);
    NtsString *shortened = nts_concat(head, last);
    NtsSymbol abbreviated = *symbol;
    abbreviated.description = shortened;
    NtsString *out = nts_symbol_to_string(&abbreviated);
    nts_release((NtsHeader *)first);
    nts_release((NtsHeader *)last);
    nts_release((NtsHeader *)middle);
    nts_release((NtsHeader *)head);
    nts_release((NtsHeader *)shortened);
    return out;
  }
  default:
    /* A diagnostic must never call user code. An erased object key still
     * raises the catchable TypeError, with its description omitted. */
    return NULL;
  }
}
