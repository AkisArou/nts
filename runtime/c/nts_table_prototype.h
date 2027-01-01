#ifndef NTS_TABLE_PROTOTYPE_H
#define NTS_TABLE_PROTOTYPE_H

#include "nts_runtime.h"

NTS_RUNTIME_SYMBOLS_BEGIN
NTS_ALLOCATES NtsMap *nts_table_new_null_proto(double kind);
NTS_READS_ONLY bool nts_table_has_null_proto(const NtsMap *table);
NTS_RUNTIME_SYMBOLS_END

#endif
