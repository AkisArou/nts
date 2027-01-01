#include "nts_table_prototype.h"

/* A dictionary owns its prototype identity. A copy has a fresh header and
 * the ordinary Object prototype. */
enum { NTS_TABLE_NULL_PROTOTYPE = 1u };
_Static_assert((NTS_TABLE_NULL_PROTOTYPE &
                (NTS_COLOR_MASK | NTS_BUFFERED | NTS_DYING)) == 0u,
               "a table's prototype is independent of its collector state");

NtsMap *nts_table_new_null_proto(double kind) {
  NtsMap *table = nts_table_new(kind);
  table->header.flags |= NTS_TABLE_NULL_PROTOTYPE;
  return table;
}

bool nts_table_has_null_proto(const NtsMap *table) {
  return (table->header.flags & NTS_TABLE_NULL_PROTOTYPE) != 0;
}
