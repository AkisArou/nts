/* Heap storage shared by the runtime implementation files. Node bindings
 * can preinclude nts_runtime.h before any of these files are read, so this
 * allocator configuration has its own include guard. */
#ifndef NTS_RUNTIME_STORAGE_H
#define NTS_RUNTIME_STORAGE_H

#include "nts_runtime.h"

#include <stdlib.h>

#ifdef NTS_MEMORY_CENSUS
NTS_RUNTIME_SYMBOLS_BEGIN
void *nts_census_backing_alloc(size_t bytes);
void *nts_census_backing_resize(void *storage, size_t bytes);
NTS_RUNTIME_SYMBOLS_END

#define nts_storage_alloc(bytes) nts_census_backing_alloc(bytes)
#define nts_storage_resize(storage, bytes)                                     \
  nts_census_backing_resize(storage, bytes)
#define nts_storage_free(storage) nts_census_native_free(storage)
#else
#define nts_storage_alloc(bytes) malloc(bytes)
#define nts_storage_resize(storage, bytes) realloc(storage, bytes)
#define nts_storage_free(storage) free(storage)
#endif

#endif /* NTS_RUNTIME_STORAGE_H */
