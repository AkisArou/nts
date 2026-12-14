/* Symbol identity follows the cell and table placement follows the hash
 * assigned at creation. Both typed and erased tables use that hash. */
#include <stdio.h>
#include <string.h>

#include "nts_runtime.h"

static int failures;
static int checks;

static void ok(const char *what, int holds) {
  checks++;
  if (holds) {
    printf("ok %s\n", what);
    return;
  }
  printf("FAIL %s\n", what);
  failures++;
}

static NtsString *text(const char *bytes) {
  return nts_string_from_utf8(bytes, strlen(bytes));
}

static NtsValue symbol_value(NtsSymbol *s) {
  return nts_value_of_reference((NtsHeader *)s, NTS_TAG_SYMBOL);
}

static int says(NtsString *s, const char *expected) {
  NtsString *want = text(expected);
  return nts_string_eq(s, want);
}

/* Identity is the address, so two symbols made the same way differ. */
static void a_fresh_symbol_is_its_own_identity(void) {
  NtsSymbol *a = nts_symbol_new(text("a"));
  NtsSymbol *b = nts_symbol_new(text("a"));
  ok("two symbols with one description are different", a != b);
  NtsSymbol *same = a;
  ok("and each is itself", same == a);
  ok("a symbol answers `symbol` to typeof",
     says(nts_tag_name(NTS_TAG_SYMBOL), "symbol"));
  /* The tag is inside the reference range, so the tracer, retain and release
   * all reach a symbol without knowing what one is. */
  ok("a symbol is a managed object", NTS_TAG_IS_MANAGED(NTS_TAG_SYMBOL));
  /* And outside the object range, or `typeof sym` would answer "object". */
  ok("a symbol is not an object", NTS_TAG_SYMBOL < NTS_TAG_OBJECT);
  /* A value that arrives without a tag gets one from what it is, and a symbol
   * has to be told apart from an object there too -- otherwise a symbol read
   * back out of a promise, which is the path that has no compile-time tag,
   * answers `"object"` to `typeof`. */
  ok("a symbol read from its cell is tagged a symbol",
     nts_tag_of_reference((NtsHeader *)a) == NTS_TAG_SYMBOL);
  ok("and a string is still tagged a string",
     nts_tag_of_reference((NtsHeader *)text("s")) == NTS_TAG_STRING);
}

/* The registry hands back what it already made. */
static void a_registered_symbol_is_one_symbol(void) {
  NtsSymbol *first = nts_symbol_for(text("shared"));
  uint32_t first_hash = first->hash;
  NtsSymbol *again = nts_symbol_for(text("shared"));
  ok("Symbol.for gives one symbol per key", first == again);
  ok("a registry hit preserves the cached hash", again->hash == first_hash);

  NtsSymbol *other = nts_symbol_for(text("elsewhere"));
  ok("and different symbols for different keys", first != other);

  /* The distinction that makes the registry worth having at all. */
  NtsSymbol *unregistered = nts_symbol_new(text("shared"));
  ok("an unregistered symbol is not the registered one", unregistered != first);

  ok("keyFor answers for a registered symbol",
     says(nts_symbol_key_for(first), "shared"));
  ok("and answers nothing for one that was not registered",
     nts_symbol_key_for(unregistered) == 0);
}

/* The description is for printing and takes no part in identity. */
static void the_description_is_not_the_identity(void) {
  NtsSymbol *described = nts_symbol_new(text("tag"));
  ok("a description reads back",
     says(nts_symbol_description(described), "tag"));
  ok("String(sym) wraps it",
     says(nts_symbol_to_string(described), "Symbol(tag)"));

  NtsSymbol *bare = nts_symbol_new(0);
  ok("a symbol may have none", nts_symbol_description(bare) == 0);
  ok("and prints as the empty parenthesis",
     says(nts_symbol_to_string(bare), "Symbol()"));
}

/* Map<symbol, V> has a typed key kind. Map<string | symbol, V> uses
 * the erased key kind, as in EventEmitter._events. */
static void a_symbol_keyed_map(void) {
  NtsSymbol *one = nts_symbol_new(text("one"));
  NtsSymbol *two = nts_symbol_new(text("two"));

  NtsMap *by_symbol = nts_map_new(NTS_KEY_SYMBOL);
  nts_map_set(by_symbol, symbol_value(one), nts_value_of_number(1),
              by_symbol->kind);
  nts_map_set(by_symbol, symbol_value(two), nts_value_of_number(2),
              by_symbol->kind);
  ok("two symbols are two keys", by_symbol->header.length == 2);
  ok("and each finds its own value",
     nts_value_number(
         nts_map_get(by_symbol, symbol_value(one), by_symbol->kind)) == 1);
  nts_map_set(by_symbol, symbol_value(one), nts_value_of_number(9),
              by_symbol->kind);
  ok("and storing again replaces rather than adds",
     by_symbol->header.length == 2 &&
         nts_value_number(
             nts_map_get(by_symbol, symbol_value(one), by_symbol->kind)) == 9);

  /* A symbol and a string of the same spelling can coexist in a table. */
  NtsMap *mixed = nts_map_new(NTS_KEY_ERASED);
  NtsValue as_text =
      nts_value_of_reference((NtsHeader *)text("one"), NTS_TAG_STRING);
  nts_map_set(mixed, symbol_value(one), nts_value_of_number(10), mixed->kind);
  nts_map_set(mixed, as_text, nts_value_of_number(20), mixed->kind);
  ok("a symbol and a string of the same description are two keys",
     mixed->header.length == 2);
  ok("the symbol keeps its own value",
     nts_value_number(nts_map_get(mixed, symbol_value(one), mixed->kind)) ==
         10);
  ok("and the string keeps its own",
     nts_value_number(nts_map_get(mixed, as_text, mixed->kind)) == 20);
  ok("a symbol nothing stored is absent",
     !nts_map_has(mixed, symbol_value(two), mixed->kind));

  ok("an erased caller finds a symbol in a typed table",
     nts_value_number(
         nts_map_get(by_symbol, symbol_value(one), NTS_KEY_ERASED)) == 9);
  ok("a string is absent from a typed symbol table",
     !nts_map_has(by_symbol, as_text, NTS_KEY_ERASED));
  nts_map_set(by_symbol, as_text, nts_value_of_number(20), NTS_KEY_ERASED);
  ok("a string write widens the symbol table and keeps both keys",
     by_symbol->kind == NTS_KEY_ERASED && by_symbol->header.length == 3 &&
         nts_value_number(
             nts_map_get(by_symbol, symbol_value(one), NTS_KEY_SYMBOL)) == 9 &&
         nts_value_number(nts_map_get(by_symbol, as_text, NTS_KEY_ERASED)) ==
             20);

  /* A hash and equality based on the description would merge these keys. */
  NtsSymbol *twin_a = nts_symbol_new(text("twin"));
  NtsSymbol *twin_b = nts_symbol_new(text("twin"));
  NtsMap *twins = nts_map_new(NTS_KEY_ERASED);
  nts_map_set(twins, symbol_value(twin_a), nts_value_of_number(1), twins->kind);
  nts_map_set(twins, symbol_value(twin_b), nts_value_of_number(2), twins->kind);
  ok("two symbols of one description are two map keys",
     twins->header.length == 2);
  ok("and each keeps its own value",
     nts_value_number(nts_map_get(twins, symbol_value(twin_a), twins->kind)) ==
             1 &&
         nts_value_number(
             nts_map_get(twins, symbol_value(twin_b), twins->kind)) == 2);

  /* The same through the homogeneous key kind, which takes a different branch
   * of `nts_key_eq` entirely. */
  NtsMap *twins_by_symbol = nts_map_new(NTS_KEY_SYMBOL);
  nts_map_set(twins_by_symbol, symbol_value(twin_a), nts_value_of_number(1),
              twins_by_symbol->kind);
  nts_map_set(twins_by_symbol, symbol_value(twin_b), nts_value_of_number(2),
              twins_by_symbol->kind);
  ok("and by the symbol key kind too", twins_by_symbol->header.length == 2);
}

static void same_creation_sequence_has_the_same_table_hashes(void) {
  enum { count = 8 };
  NtsEnvironment *environments[2];
  NtsMap *maps[2];
  uint32_t typed_hashes[2][count];

  for (size_t run = 0; run < 2; run++) {
    environments[run] = nts_environment_create();
    NtsEnvironmentScope scope = nts_environment_enter(environments[run]);
    NtsString *padding =
        run ? text("allocation before the first symbol") : NULL;
    maps[run] = nts_map_new(NTS_KEY_SYMBOL);
    for (size_t i = 0; i < count; i++) {
      NtsSymbol *symbol = nts_symbol_new(NULL);
      nts_map_set(maps[run], symbol_value(symbol), nts_value_of_number(i),
                  NTS_KEY_SYMBOL);
      nts_release(&symbol->header);
    }
    memcpy(typed_hashes[run], maps[run]->hashes, sizeof typed_hashes[run]);
    nts_map_set(maps[run], nts_value_of_boolean(true), nts_value_of_number(0),
                NTS_KEY_ERASED);
    if (padding) {
      nts_release(padding);
    }
    nts_environment_leave(&scope);
  }

  ok("the two sequences use distinct cells",
     nts_value_reference(maps[0]->keys[0]) !=
         nts_value_reference(maps[1]->keys[0]));
  ok("the same creation sequence yields the same typed table hashes",
     memcmp(typed_hashes[0], typed_hashes[1], sizeof typed_hashes[0]) == 0);
  ok("the same creation sequence yields the same erased table hashes",
     memcmp(maps[0]->hashes, maps[1]->hashes, sizeof typed_hashes[0]) == 0);
  ok("fresh symbols have different hashes within a sequence",
     typed_hashes[0][0] != typed_hashes[0][1]);

  for (size_t run = 0; run < 2; run++) {
    NtsEnvironmentScope scope = nts_environment_enter(environments[run]);
    nts_release(&maps[run]->header);
    nts_environment_leave(&scope);
    nts_environment_destroy(environments[run]);
  }
}

/* A reference handed out is a reference the caller owns.
 *
 * The registry holds one and the caller is given another, so releasing what
 * `Symbol.for` returned must not take the registry's. The emitted code releases
 * every managed call result -- `produces_owned` says a call yields an owned
 * reference and makes no exception -- so a helper that hands back a borrowed
 * pointer is a use after free waiting for the allocator to reuse the block.
 *
 * `tooling/memory/cases/interned-symbol` is what found it: seventeen calls, 34
 * releases, no retains. The differential could not have -- freed memory nothing
 * reuses still reads correctly. */
static void a_handed_out_reference_is_owned(void) {
  NtsSymbol *first = nts_symbol_for(text("owned"));
  nts_release((NtsHeader *)first);

  /* **`nts_live_count` and not the object's own fields.**
   *
   * The first version of this check compared pointers and read
   * `first->header.flags` after the release, and it passed with the bug in
   * place: the registry still holds the same *address*, and freed memory that
   * nothing has reused still reads back exactly what it held. An instrument
   * that inspects the object it is asking about cannot answer "was this
   * freed", because the answer is stored in the thing that went away.
   *
   * The live count is outside the block. */
  /* One key string, made once. Making it inside the loop allocates seventeen
   * strings the registry does not take, and the count then grows for a reason
   * that has nothing to do with what is being asked -- which is what the first
   * version of this loop measured. */
  NtsString *key_text = text("owned");
  size_t live = nts_live_count();
  for (int at = 0; at < 17; at++) {
    NtsSymbol *each = nts_symbol_for(key_text);
    nts_release((NtsHeader *)each);
  }
  ok("seventeen acquire-and-release cycles free nothing",
     nts_live_count() == live);
  /* And leak nothing, which the count above cannot see: a reference taken and
   * never given back keeps the object live, so `nts_live_count` reads the same
   * either way. The two checks are opposite directions and neither implies the
   * other -- one retain too few frees the registry's symbol, one too many
   * pins it forever, and only reading the count itself catches the second.
   *
   * Safe to read here precisely because the check above established the object
   * was not freed; on a freed block this word is the dying list's next
   * pointer. */
  ok("and leave the registry holding exactly its own reference",
     first->header.reserved == 1);
  ok("and the registry still answers with a symbol",
     nts_symbol_key_for(nts_symbol_for(key_text)) != 0);

  size_t before_key = nts_live_count();
  NtsString *key = nts_symbol_key_for(first);
  ok("keyFor hands out an owned key", key != 0);
  nts_release((NtsHeader *)key);
  ok("and releasing it leaves the registry's own",
     nts_live_count() == before_key);
}

int main(void) {
  a_fresh_symbol_is_its_own_identity();
  a_registered_symbol_is_one_symbol();
  the_description_is_not_the_identity();
  a_symbol_keyed_map();
  same_creation_sequence_has_the_same_table_hashes();
  a_handed_out_reference_is_owned();
  printf("%d checks, %d failures\n", checks, failures);
  return failures == 0 ? 0 : 1;
}
