/* Heap storage shared by the runtime implementation files. Node bindings
 * can preinclude nts_runtime.h before any of these files are read, so this
 * allocator configuration has its own include guard.
 *
 * Two kinds of storage, one census owner:
 *
 * - `nts_storage_alloc` and `nts_storage_resize`: storage an operation makes
 *   for its own use, such as scratch freed before it returns or a C string
 *   the caller frees. The census charges it to the operation's site when one
 *   is active, and otherwise counts it as unattributed.
 * - `nts_storage_runtime_alloc`, `_zeroed` (`calloc`'s count and size) and
 *   `_resize`: storage the runtime
 *   or its host keeps past any one operation, such as a host's timers and
 *   tables. The census always counts it as unattributed runtime-owned, so a
 *   table that grows during some operation is not charged to that site.
 *
 * `nts_storage_free` gives back either kind, from any thread. */
#ifndef NTS_RUNTIME_STORAGE_H
#define NTS_RUNTIME_STORAGE_H

#include "nts_runtime.h"

#include <stdlib.h>

#ifdef NTS_MEMORY_CENSUS
NTS_RUNTIME_SYMBOLS_BEGIN
void *nts_census_backing_alloc(size_t bytes);
void *nts_census_backing_resize(void *storage, size_t bytes);
void *nts_census_runtime_alloc(size_t bytes);
void *nts_census_runtime_zeroed(size_t count, size_t size);
void *nts_census_runtime_resize(void *storage, size_t bytes);
NTS_RUNTIME_SYMBOLS_END

#define nts_storage_alloc(bytes) nts_census_backing_alloc(bytes)
#define nts_storage_resize(storage, bytes)                                     \
  nts_census_backing_resize(storage, bytes)
#define nts_storage_runtime_alloc(bytes) nts_census_runtime_alloc(bytes)
#define nts_storage_runtime_zeroed(count, size)                                \
  nts_census_runtime_zeroed(count, size)
#define nts_storage_runtime_resize(storage, bytes)                             \
  nts_census_runtime_resize(storage, bytes)
#define nts_storage_free(storage) nts_census_native_free(storage)
#else
#define nts_storage_alloc(bytes) malloc(bytes)
#define nts_storage_resize(storage, bytes) realloc(storage, bytes)
#define nts_storage_runtime_alloc(bytes) malloc(bytes)
#define nts_storage_runtime_zeroed(count, size) calloc(count, size)
#define nts_storage_runtime_resize(storage, bytes) realloc(storage, bytes)
#define nts_storage_free(storage) free(storage)
#endif

#endif /* NTS_RUNTIME_STORAGE_H */
