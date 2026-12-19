/* One product's program, as the compilers emit it: a literal whose hash word
 * indexes the static-string hash table, the table, and the constructor that
 * installs it (`nts_static_hashes_install`). Linked with its own copy of the
 * runtime into a shared object, as an addon is; `host.c` loads two. */
#include <string.h>

#include "nts_runtime.h"

static const struct {
  NtsHeader header;
  const void *data;
  uint32_t hash;
  unsigned char units[8];
} literal = {
    {&nts_desc_string1, NTS_IMMORTAL,
     NTS_STRING_STATIC | NTS_STRING_TERMINATED | NTS_STRING_CONTENT_FACTS, 7u},
    literal.units,
    NTS_RUNTIME_STATIC_STRINGS,
    "product"};
static uint32_t static_hashes[NTS_RUNTIME_STATIC_STRINGS + 1u];

__attribute__((constructor(103))) static void install(void) {
  nts_static_hashes_install(static_hashes, NTS_RUNTIME_STATIC_STRINGS + 1u);
}

/* Whether this product's literal, used as a key, finds an equal fresh string
 * and keeps its hash in this product's own table. */
__attribute__((visibility("default"))) int product_keeps_its_literal(void) {
  NtsMap *map = nts_map_new(NTS_KEY_STRING);
  map = nts_map_set(
      map,
      nts_value_of_reference((NtsString *)(const void *)&literal.header,
                             NTS_TAG_STRING),
      nts_value_of_undefined(), NTS_KEY_STRING);
  NtsString *fresh = nts_string_from_utf8("product", strlen("product"));
  const bool found = nts_map_has(
      map, nts_value_of_reference(fresh, NTS_TAG_STRING), NTS_KEY_STRING);
  const bool kept =
      nts_hash_word_load(&static_hashes[NTS_RUNTIME_STATIC_STRINGS]) ==
      map->hashes[0];
  nts_release(fresh);
  nts_release(&map->header);
  return found && kept;
}
