/* Allocation. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* The NoGC provider: a bump allocator that never frees. For compiler bring-up,
 * allocation testing and bounded-lifetime tools, and what `nts` builds unless
 * it is passed `--rc`. */
size_t nts_live_bytes(void) { return NTS_TOTAL(bytes_held); }

#ifdef NTS_MEMORY_CENSUS
#ifndef NTS_PROVIDER_RC
#error "the memory census requires reference counting"
#endif

/* The generated module supplies this symbol. Conversely it needs the
 * census-only entry points below. A mixed link has an undefined symbol. */
extern const uint32_t nts_census_program_site_count;

#include <stdatomic.h>

typedef struct NtsCensusCounter {
  uint64_t allocations;
  uint64_t allocated_bytes;
  uint64_t live_bytes;
  uint64_t peak_live_bytes;
  uint64_t reset_bytes;
  uint64_t reserved_bytes;
  uint64_t peak_reserved_bytes;
} NtsCensusCounter;

typedef struct NtsCensusRegionBlock {
  size_t unassigned;
  uint32_t owner;
  bool attributed_here;
} NtsCensusRegionBlock;

typedef struct NtsCensusAllocation {
  void *pointer;
  size_t live;
  size_t reserved;
  uint32_t site;
  NtsCensusRegionBlock *block;
  struct NtsCensusAllocation *next;
  struct NtsCensusAllocation *region_next;
} NtsCensusAllocation;

static NtsCensusCounter *census_sites;
static NtsCensusCounter census_total;
static uint64_t census_shared_region_bytes;
static uint64_t census_region_resets;
static _Thread_local uint64_t census_site;
#define NTS_CENSUS_BUCKETS 65536u
static NtsCensusAllocation *census_blocks[NTS_CENSUS_BUCKETS];

static _Noreturn void census_fail(const char *reason) {
  fprintf(stderr, "nts: memory census: %s\n", reason);
  abort();
}

/* One lock over every census table and counter. The program runs on one
 * thread, but a host allocates and frees on others: a completion posted from
 * a worker grows the foreign queue, a block or delegate called off the owner
 * copies its arguments, and a COM object ends on whichever thread drops it.
 *
 * Held only across census bookkeeping, which calls libc's allocator for its
 * own metadata and never the census owner. It is not recursive: a census
 * mutation that reached another while holding it would deadlock, so the
 * holder is recorded (the address of a thread-local, unique per live thread)
 * and a re-entry or a release by another thread stops with its name. */
static atomic_uintptr_t census_holder;
static _Thread_local unsigned char census_thread;

static void census_lock(void) {
  uintptr_t self = (uintptr_t)&census_thread;
  if (atomic_load_explicit(&census_holder, memory_order_relaxed) == self) {
    census_fail("the census lock was taken again by the thread holding it");
  }
  uintptr_t free_holder = 0;
  while (!atomic_compare_exchange_weak_explicit(&census_holder, &free_holder,
                                                self, memory_order_acquire,
                                                memory_order_relaxed)) {
    free_holder = 0;
  }
}

static void census_unlock(void) {
  uintptr_t self = (uintptr_t)&census_thread;
  if (!atomic_compare_exchange_strong_explicit(&census_holder, &self, 0,
                                               memory_order_release,
                                               memory_order_relaxed)) {
    census_fail("the census lock was released by a thread not holding it");
  }
}

static void census_write_row(FILE *file, const NtsCensusCounter *row) {
  fprintf(file,
          "{\"allocations\":\"%llu\",\"allocated_bytes\":\"%llu\","
          "\"live_bytes\":\"%llu\",\"peak_live_bytes\":\"%llu\","
          "\"reset_bytes\":\"%llu\",\"reserved_bytes\":\"%llu\","
          "\"peak_reserved_bytes\":\"%llu\"}",
          (unsigned long long)row->allocations,
          (unsigned long long)row->allocated_bytes,
          (unsigned long long)row->live_bytes,
          (unsigned long long)row->peak_live_bytes,
          (unsigned long long)row->reset_bytes,
          (unsigned long long)row->reserved_bytes,
          (unsigned long long)row->peak_reserved_bytes);
}

#ifdef NTS_CLOSED_PAIRS
static uint64_t census_pair_deaths;

static void census_note_pair_deaths(size_t deaths) {
  census_lock();
  census_pair_deaths += deaths;
  census_unlock();
}
#endif

static void census_write(void) {
  const char *path = getenv("NTS_MEMORY_CENSUS_OUTPUT");
  if (!path) {
    return;
  }
  FILE *file = fopen(path, "w");
  if (!file) {
    census_fail("cannot open NTS_MEMORY_CENSUS_OUTPUT");
  }
  /* A host's other threads can still be running at exit. */
  census_lock();
  fputs("{\"schema\":1,\"total\":", file);
  census_write_row(file, &census_total);
  fputs(",\"unattributed\":", file);
  census_write_row(file, &census_sites[0]);
#ifdef NTS_CLOSED_PAIRS
  fprintf(file, ",\"pair_deaths\":\"%llu\"",
          (unsigned long long)census_pair_deaths);
#endif
  fprintf(
      file,
      ",\"shared_region_reserved_bytes\":\"%llu\",\"region_resets\":\"%llu\","
      "\"sites\":[",
      (unsigned long long)census_shared_region_bytes,
      (unsigned long long)census_region_resets);
  for (uint32_t site = 1; site <= nts_census_program_site_count; ++site) {
    if (site != 1) {
      fputc(',', file);
    }
    fprintf(file, "{\"ordinal\":%u,\"counts\":", site);
    census_write_row(file, &census_sites[site]);
    fputc('}', file);
  }
  fputs("]}\n", file);
  census_unlock();
  if (ferror(file) || fclose(file) != 0) {
    census_fail("cannot write NTS_MEMORY_CENSUS_OUTPUT");
  }
}

static void census_start(void) {
  if (census_sites) {
    return;
  }
  census_sites =
      calloc((size_t)nts_census_program_site_count + 1, sizeof(*census_sites));
  if (!census_sites || atexit(census_write) != 0) {
    census_fail("cannot initialize counters");
  }
}

__attribute__((constructor)) static void census_require_program(void) {
  census_start();
}

uint64_t nts_census_site(uint64_t sites) {
  census_start();
  uint64_t previous = census_site;
  census_site = sites;
  return previous;
}

static uint32_t census_result(void) { return (uint32_t)census_site; }

static uint32_t census_backing(void) {
  uint32_t backing = (uint32_t)(census_site >> 32);
  return backing ? backing : census_result();
}

static void census_peak(NtsCensusCounter *row) {
  if (row->live_bytes > row->peak_live_bytes) {
    row->peak_live_bytes = row->live_bytes;
  }
  if (row->reserved_bytes > row->peak_reserved_bytes) {
    row->peak_reserved_bytes = row->reserved_bytes;
  }
}

/* Live allocations reserve their slices. The first attributed allocation
 * owns the remaining block, including while it waits on the kept list. */
static void census_region_capacity(NtsCensusRegionBlock *block, size_t bytes) {
  if (block->owner) {
    NtsCensusCounter *row = &census_sites[block->owner];
    row->reserved_bytes = row->reserved_bytes - block->unassigned + bytes;
    census_peak(row);
  } else {
    census_shared_region_bytes =
        census_shared_region_bytes - block->unassigned + bytes;
  }
  block->unassigned = bytes;
}

static void census_region_attribute(NtsCensusRegionBlock *block,
                                    uint32_t site) {
  if (!block->attributed_here && site) {
    size_t bytes = block->unassigned;
    census_region_capacity(block, 0);
    block->owner = site;
    block->attributed_here = true;
    census_region_capacity(block, bytes);
  }
}

static void census_record(uint32_t site, size_t live, size_t reserved,
                          bool region) {
  census_start();
  if (site > nts_census_program_site_count) {
    census_fail("unknown site ordinal");
  }
  NtsCensusCounter *row = &census_sites[site];
  row->allocations++;
  row->allocated_bytes += live;
  row->live_bytes += live;
  row->reserved_bytes += reserved;
  census_total.allocations++;
  census_total.allocated_bytes += live;
  census_total.live_bytes += live;
  if (!region) {
    census_total.reserved_bytes += reserved;
  }
  census_peak(row);
  census_peak(&census_total);
}

static void census_release(uint32_t site, size_t live, size_t reserved,
                           bool region) {
  NtsCensusCounter *row = &census_sites[site];
  row->live_bytes -= live;
  row->reserved_bytes -= reserved;
  census_total.live_bytes -= live;
  if (region) {
    row->reset_bytes += live;
    census_total.reset_bytes += live;
  } else {
    census_total.reserved_bytes -= reserved;
  }
}

void nts_census_frame(const void *slot, uint32_t site, size_t bytes,
                      uint32_t entering) {
  // The emitter's slot address identifies the pair in generated code.
  (void)slot;
  census_lock();
  if (entering) {
    census_record(site, bytes, bytes, false);
  } else {
    census_release(site, bytes, bytes, false);
  }
  census_unlock();
}

static NtsCensusAllocation **census_slot(const void *pointer) {
  uintptr_t bits = (uintptr_t)pointer >> 4;
  bits ^= bits >> 19;
  NtsCensusAllocation **slot = &census_blocks[bits % NTS_CENSUS_BUCKETS];
  while (*slot && (*slot)->pointer != pointer) {
    slot = &(*slot)->next;
  }
  return slot;
}

static NtsCensusAllocation *census_remove(const void *pointer) {
  NtsCensusAllocation **slot = census_slot(pointer);
  NtsCensusAllocation *allocation = *slot;
  if (allocation) {
    *slot = allocation->next;
  }
  return allocation;
}

static NtsCensusAllocation *census_take(void *pointer, size_t live,
                                        size_t reserved, uint32_t site,
                                        NtsCensusRegionBlock *block) {
  if (!pointer) {
    return NULL;
  }
  census_lock();
  NtsCensusAllocation **slot = census_slot(pointer);
  NtsCensusAllocation *allocation = *slot;
  if (allocation) {
    /* A heap free-list entry remains reserved until it is reused. */
    census_release(allocation->site, 0, allocation->reserved, false);
  } else {
    allocation = calloc(1, sizeof(*allocation));
    if (!allocation) {
      census_fail("cannot allocate counter metadata");
    }
    *slot = allocation;
  }
  allocation->pointer = pointer;
  allocation->live = live;
  allocation->reserved = reserved;
  allocation->site = site;
  allocation->block = block;
  if (block) {
    census_region_capacity(block, block->unassigned - reserved);
  }
  census_record(site, live, reserved, block != NULL);
  if (block) {
    census_region_attribute(block, site);
  }
  census_unlock();
  return allocation;
}

static void census_give(const void *pointer, bool cached) {
  census_lock();
  NtsCensusAllocation **slot = census_slot(pointer);
  NtsCensusAllocation *allocation = *slot;
  if (!allocation) {
    census_unlock();
    return;
  }
  if (cached) {
    census_release(allocation->site, allocation->live, 0, false);
    allocation->live = 0;
  } else {
    census_release(allocation->site, allocation->live, allocation->reserved,
                   false);
    *slot = allocation->next;
    free(allocation);
  }
  census_unlock();
}

static void census_resize(NtsCensusAllocation *allocation, size_t live,
                          size_t reserved) {
  NtsCensusCounter *row = &census_sites[allocation->site];
  if (live > allocation->live) {
    uint64_t growth = live - allocation->live;
    row->allocated_bytes += growth;
    census_total.allocated_bytes += growth;
  }
  row->live_bytes = row->live_bytes - allocation->live + live;
  row->reserved_bytes = row->reserved_bytes - allocation->reserved + reserved;
  census_total.live_bytes = census_total.live_bytes - allocation->live + live;
  NtsCensusRegionBlock *block = allocation->block;
  if (block) {
    census_region_capacity(block,
                           block->unassigned + allocation->reserved - reserved);
  } else {
    census_total.reserved_bytes =
        census_total.reserved_bytes - allocation->reserved + reserved;
  }
  allocation->live = live;
  allocation->reserved = reserved;
  census_peak(row);
  census_peak(&census_total);
}

static void census_relocate(NtsCensusAllocation *allocation, void *pointer,
                            size_t live, size_t reserved) {
  census_resize(allocation, live, reserved);
  NtsCensusAllocation **slot = census_slot(pointer);
  allocation->pointer = pointer;
  allocation->next = *slot;
  *slot = allocation;
}

#endif

#ifdef NTS_PROVIDER_RC
/* Whether an uninitialized allocation is filled with a pattern that is not
 * zero, so that reading a slot nobody wrote is visible rather than lucky.
 * Off by default; the differential suite turns it on. */
#ifndef NTS_POISON
#define NTS_POISON 0
#endif

/* Blocks that have been given back, by size.
 *
 * Reference counting knows the moment an object dies, which is what makes this
 * worth having: the memory is free *now*, and the next allocation of that size
 * is almost always about to happen. A parser that slices a string per token
 * allocates and frees the same few sizes forever, and `malloc` is asked to
 * solve a general problem it does not have.
 *
 * Segregated by size so a free is a push and an allocation is a pop, with no
 * search and no coalescing. Sizes above the largest class fall through to
 * `malloc`, which is the right tool once the allocation is large enough that
 * one call does not matter.
 *
 * This is what a nursery buys a tracing collector, arrived at from the other
 * direction: counting already knows what a tracing collector would have to
 * discover. */
/* Declared only where it is used. Every use is behind `NTS_RECYCLES`, and a
 * declaration that is not makes an AddressSanitizer build -- the one case that
 * turns recycling off -- fail on `-Wunused-variable`, which the tests build
 * with `-Werror`. */
#endif

/* # Call regions (see the header for what they are for)
 *
 * A region is a chain of blocks bumped through, newest first. Its `NtsRegion`
 * lives at the start of the first block it took, so an open costs a block from
 * the kept list and no `malloc`. A block is 1 MiB; an allocation larger than a
 * quarter of one gets a block of its own, chained behind the one being bumped
 * through so the space left in that one is not abandoned.
 *
 * **Membership is never asked.** The compiler's facts say a region's objects
 * are written only while it is the active region (nothing outside stores into
 * them, and the caller only reads the result), and that nothing else grows
 * while one is. So a growth that frees its old block frees region memory
 * exactly when a region is active, and `nts_env->region` answers what an
 * address-range check would. Blocks can then come from `malloc` like anything
 * else: no address space reserved up front, nothing per platform. Under
 * `NTS_POISON` the claim is checked against the chain instead of trusted.
 *
 * **Accounting by window.** While a region is active, every change to the
 * allocated and reclaimed counts and to `bytes_held` is that region's -- the
 * same facts again: its call makes nothing on the heap, and no heap object dies
 * in it (a collection due then waits, see `nts_collect_cycles`). So each
 * activation records the counters at its start and adds what moved at its end,
 * and a reset gives back the difference. No allocation path learned anything,
 * and a fifth one cannot be added and forgotten.
 *
 * An object made in a region is immortal (`nts_fresh_count`), so a reset is the
 * only thing that frees one and a stray release from outside does nothing. A
 * reset under `NTS_POISON` fills the blocks it keeps, so a read through a
 * pointer that outlived its region is a pattern rather than a stale value;
 * AddressSanitizer keeps no blocks at all and sees the read itself. */
#ifdef NTS_PROVIDER_RC
#define NTS_REGION_BLOCK ((size_t)1 << 20)
#define NTS_REGION_OWN_BLOCK (NTS_REGION_BLOCK / 4u)
/* Enough for the next open of a region the size of most results, and no more:
 * 8 MiB of reused, already-touched memory per environment. A reset beyond it
 * gives the block back to `malloc`, so a program that once parsed a large
 * document does not hold its high-water mark forever. */
#define NTS_REGION_KEEP 8u

typedef struct NtsRegionBlock {
  struct NtsRegionBlock *next;
  /* The whole block, this header included. */
  size_t size;
#ifdef NTS_MEMORY_CENSUS
  NtsCensusRegionBlock census;
#endif
} NtsRegionBlock;

struct NtsRegion {
  NtsRegionBlock *blocks;
  unsigned char *top;
  unsigned char *end;
  /* The activation this one interrupted: an outer region whose call opened
   * this one, or null for the heap. Activations nest like calls. */
  NtsRegion *outer;
  bool active;
  /* What the counters moved by over every window so far, and where the open
   * window started. */
  size_t allocated;
  size_t reclaimed;
  size_t bytes;
  size_t at_allocated;
  size_t at_reclaimed;
  size_t at_bytes;
  /* Arguments a region object may point at, held until the reset
   * (`nts_region_keep`): `malloc`'d, because the region's own blocks are what
   * the reset gives back first. */
  NtsHeader **kept;
  uint32_t kept_len;
  uint32_t kept_cap;
#ifdef NTS_MEMORY_CENSUS
  NtsCensusAllocation *census_allocations;
  NtsRegionBlock *census_block;
#endif
};

static void nts_region_window_open(NtsRegion *region) {
  region->at_allocated = nts_env->allocated;
  region->at_reclaimed = nts_env->reclaimed;
  region->at_bytes = nts_env->bytes_held;
}

static void nts_region_window_close(NtsRegion *region) {
  region->allocated += nts_env->allocated - region->at_allocated;
  region->reclaimed += nts_env->reclaimed - region->at_reclaimed;
  region->bytes += nts_env->bytes_held - region->at_bytes;
}

static NtsRegionBlock *nts_region_block_take(size_t size) {
  if (size == NTS_REGION_BLOCK && nts_env->region_kept) {
    NtsRegionBlock *kept = nts_env->region_kept;
    nts_env->region_kept = kept->next;
    nts_env->region_kept_len--;
#ifdef NTS_MEMORY_CENSUS
    kept->census.attributed_here = false;
#endif
    return kept;
  }
  NtsRegionBlock *block = (NtsRegionBlock *)malloc(size);
  if (!block) {
    fprintf(stderr, "nts: out of memory for a region\n");
    abort();
  }
  block->size = size;
#ifdef NTS_MEMORY_CENSUS
  census_start();
  block->census = (NtsCensusRegionBlock){0};
  census_lock();
  census_region_capacity(&block->census, size);
  census_total.reserved_bytes += size;
  census_peak(&census_total);
  census_unlock();
#endif
  return block;
}

static void nts_region_block_give(NtsRegionBlock *block) {
#if NTS_RECYCLES
  if (block->size == NTS_REGION_BLOCK &&
      nts_env->region_kept_len < NTS_REGION_KEEP) {
#if NTS_POISON
    memset(block + 1, 0xA5, block->size - sizeof *block);
#endif
    block->next = nts_env->region_kept;
    nts_env->region_kept = block;
    nts_env->region_kept_len++;
    return;
  }
#endif
#ifdef NTS_MEMORY_CENSUS
  census_lock();
  census_region_capacity(&block->census, 0);
  census_total.reserved_bytes -= block->size;
  census_unlock();
#endif
  free(block);
}

/* The slow half of a bump: a block of its own for a large allocation, or a
 * fresh block to bump through. */
static NTS_NOINLINE void *nts_region_refill(NtsRegion *region, size_t bytes,
                                            size_t align) {
  size_t head = (sizeof(NtsRegionBlock) + align - 1u) & ~(align - 1u);
  if (bytes > NTS_REGION_OWN_BLOCK) {
    NtsRegionBlock *own = nts_region_block_take(head + align + bytes);
    /* Behind the block being bumped through, which keeps its space. */
    own->next = region->blocks->next;
    region->blocks->next = own;
    uintptr_t at =
        ((uintptr_t)own + head + align - 1u) & ~(uintptr_t)(align - 1u);
#ifdef NTS_MEMORY_CENSUS
    region->census_block = own;
#endif
    return (void *)at;
  }
  NtsRegionBlock *block = nts_region_block_take(NTS_REGION_BLOCK);
  block->next = region->blocks;
  region->blocks = block;
  region->top = (unsigned char *)(block + 1);
  region->end = (unsigned char *)block + block->size;
  uintptr_t at =
      ((uintptr_t)region->top + align - 1u) & ~(uintptr_t)(align - 1u);
  region->top = (unsigned char *)(at + bytes);
#ifdef NTS_MEMORY_CENSUS
  region->census_block = block;
#endif
  return (void *)at;
}

/* `align` is a power of two no larger than `NTS_ELEMENT_ALIGN`. */
static inline void *nts_region_take(NtsRegion *region, size_t bytes,
                                    size_t align) {
  uintptr_t at =
      ((uintptr_t)region->top + align - 1u) & ~(uintptr_t)(align - 1u);
  if (at + bytes <= (uintptr_t)region->end) {
    region->top = (unsigned char *)(at + bytes);
#ifdef NTS_MEMORY_CENSUS
    region->census_block = region->blocks;
#endif
    return (void *)at;
  }
  return nts_region_refill(region, bytes, align);
}

#ifdef NTS_MEMORY_CENSUS
static void *census_region_take(NtsRegion *region, size_t live, size_t bytes,
                                size_t align, uint32_t site) {
  void *pointer = nts_region_take(region, bytes, align);
  NtsCensusAllocation *allocation =
      census_take(pointer, live, bytes, site, &region->census_block->census);
  allocation->region_next = region->census_allocations;
  region->census_allocations = allocation;
  return pointer;
}
#endif

/* Allocation that names its region (`nts_object_new_in` and its family): a
 * cohort's members, whose sites the compiler hands the region's box. The
 * environment's counters move as for any allocation, and the region's by the
 * same amounts, so the reset gives back exactly what the region took; nothing
 * else is made active, so every other allocation keeps its own home. */
static inline NtsRegion *nts_region_of_box(NtsHeader *box) {
  return (NtsRegion *)((NtsBoxed *)box)->boxed;
}

/* `nts_alloc`, from `region`. */
static void *nts_alloc_in(NtsRegion *region, size_t bytes) {
#ifdef NTS_MEMORY_CENSUS
  size_t requested = bytes;
#endif
  bytes = (bytes + 15u) & ~(size_t)15u;
  nts_env->bytes_held += bytes;
  region->bytes += bytes;
#ifdef NTS_MEMORY_CENSUS
  return census_region_take(region, requested, bytes, 16u, census_result());
#else
  return nts_region_take(region, bytes, 16u);
#endif
}

/* `nts_note_allocation`, counted to `region` too. */
static void nts_note_allocation_in(NtsRegion *region) {
  nts_note_allocation();
  region->allocated++;
}

/* An element block from `region`; the caller counts its bytes, as growth does
 * for the heap's. */
static void *nts_elements_alloc_in(NtsRegion *region, size_t bytes) {
#ifdef NTS_MEMORY_CENSUS
  return census_region_take(region, bytes, bytes, NTS_ELEMENT_ALIGN,
                            census_backing());
#else
  return nts_region_take(region, bytes, NTS_ELEMENT_ALIGN);
#endif
}

/* A region nothing allocates from yet: its first block, holding the region
 * itself, and no window. */
static NtsRegion *nts_region_new(void) {
  NtsRegionBlock *block = nts_region_block_take(NTS_REGION_BLOCK);
  block->next = NULL;
  NtsRegion *region = (NtsRegion *)(block + 1);
  region->blocks = block;
  region->top = (unsigned char *)(region + 1);
  region->end = (unsigned char *)block + block->size;
  region->outer = NULL;
  region->active = false;
  region->allocated = 0;
  region->reclaimed = 0;
  region->bytes = 0;
  region->kept = NULL;
  region->kept_len = 0;
  region->kept_cap = 0;
#ifdef NTS_MEMORY_CENSUS
  region->census_allocations = NULL;
#endif
  return region;
}

/* Make `region` the one allocations come from, interrupting whatever was:
 * the heap, or an outer region whose window closes until the suspend. */
static void nts_region_activate(NtsRegion *region) {
  if (region->active) {
    fprintf(stderr, "nts: a region was activated twice\n");
    abort();
  }
  region->outer = nts_env->region;
  if (region->outer) {
    nts_region_window_close(region->outer);
  }
  nts_region_window_open(region);
  region->active = true;
  nts_env->region = region;
}

NtsRegion *nts_region_open(void) {
  NtsRegion *region = nts_region_new();
  nts_region_activate(region);
  return region;
}

void nts_region_suspend(NtsRegion *region) {
  if (nts_env->region != region) {
    fprintf(stderr, "nts: a region was suspended that is not the active one\n");
    abort();
  }
  nts_region_window_close(region);
  region->active = false;
  nts_env->region = region->outer;
  if (region->outer) {
    nts_region_window_open(region->outer);
  }
  region->outer = NULL;
}

#if NTS_POISON
/* Under `NTS_POISON`, refuse a reset while the collector has a root in the
 * region, a root pointing into it, or a worklist entry in it
 * (`nts_runtime_part_native_bridge.h`). */
static void nts_region_audit_collector(const NtsRegion *region);
#endif

void nts_region_reset(NtsRegion *region) {
  /* A throw out of the region's call reaches its reset with it still active:
   * the suspend after the call never ran. */
  if (region->active) {
    if (nts_env->region != region) {
      fprintf(stderr, "nts: a region was reset while one opened inside it is "
                      "still active\n");
      abort();
    }
    nts_region_suspend(region);
  }
#if NTS_POISON
  nts_region_audit_collector(region);
#endif
  nts_env->reclaimed += region->allocated - region->reclaimed;
  nts_env->bytes_held -= region->bytes;
  /* Read before the blocks go: `region` lives in the last one, given back
   * last. */
  NtsHeader **kept = region->kept;
  uint32_t kept_len = region->kept_len;
#ifdef NTS_MEMORY_CENSUS
  census_lock();
  census_region_resets++;
  for (NtsCensusAllocation *allocation = region->census_allocations;
       allocation;) {
    NtsCensusAllocation *next = allocation->region_next;
    census_remove(allocation->pointer);
    census_release(allocation->site, allocation->live, allocation->reserved,
                   true);
    NtsCensusRegionBlock *block = allocation->block;
    census_region_capacity(block, block->unassigned + allocation->reserved);
    free(allocation);
    allocation = next;
  }
  census_unlock();
#endif
  NtsRegionBlock *block = region->blocks;
  while (block) {
    NtsRegionBlock *next = block->next;
    nts_region_block_give(block);
    block = next;
  }
  /* What the region's objects pointed at, given up once nothing does. */
  for (uint32_t at = 0; at < kept_len; at++) {
    nts_release(kept[at]);
  }
  nts_heap_free(kept);
}

bool nts_region_owns(const NtsRegion *region, const void *pointer) {
  uintptr_t at = (uintptr_t)pointer;
  for (const NtsRegionBlock *block = region->blocks; block;
       block = block->next) {
    if (at >= (uintptr_t)block && at < (uintptr_t)block + block->size) {
      return true;
    }
  }
  return false;
}

/* Under `NTS_POISON`: refuse, by name, memory the facts say cannot be here. */
#if NTS_POISON
static void nts_region_expect_own(const void *pointer, const char *what) {
  if (nts_env->region && !nts_region_owns(nts_env->region, pointer)) {
    fprintf(stderr,
            "nts: %s that is not the active region's was given back inside "
            "it\n",
            what);
    abort();
  }
}
#endif

/* Whether a block an object owns beside itself -- an array's elements, a
 * table, a buffer's bytes -- is being given back inside a region, which keeps
 * it until its reset. Exactly when one is active: see the note on membership
 * above. */
static inline bool nts_region_keeps(const void *block, const char *what) {
  if (nts_env->region == NULL) {
    return false;
  }
#if NTS_POISON
  nts_region_expect_own(block, what);
#else
  (void)block;
  (void)what;
#endif
  return true;
}
#else
/* NoGC never frees, so a region would buy nothing; and a host-GC backend never
 * calls these. */
NtsRegion *nts_region_open(void) { return NULL; }
void nts_region_suspend(NtsRegion *region) { (void)region; }
void nts_region_reset(NtsRegion *region) { (void)region; }
bool nts_region_owns(const NtsRegion *region, const void *pointer) {
  (void)region;
  (void)pointer;
  return false;
}
#endif

/* The count a new object starts with: one reference, the caller's -- or, made
 * in a region, none to count, because the region's reset is what frees it. */
static inline uintptr_t nts_fresh_count(void) {
#ifdef NTS_PROVIDER_RC
  return nts_env->region ? (uintptr_t)NTS_IMMORTAL : 1u;
#else
  return 1u;
#endif
}

#define NTS_ROOT_NONE SIZE_MAX
#ifdef NTS_PROVIDER_RC
/* The heap prefix's second word is a candidate index while buffered, invalid
 * otherwise, and a free-list link only after the block is dead. memcpy keeps
 * those differently typed uses alias-safe; both optimize to one word access.
 * Regions and foreign holders have no heap prefix and never use this slot. */
static inline void nts_root_index_store(void *object, size_t index) {
  memcpy((unsigned char *)object - 8u, &index, sizeof index);
}

static inline size_t nts_root_index(const void *object) {
  size_t index;
  memcpy(&index, (const unsigned char *)object - 8u, sizeof index);
  return index;
}
#endif

void *nts_alloc(size_t bytes) {
#ifdef NTS_MEMORY_CENSUS
  size_t requested = bytes;
#endif
  bytes = (bytes + 15u) & ~(size_t)15u;
  nts_env->bytes_held += bytes;

#ifdef NTS_PROVIDER_RC
  /* No size in front: only `nts_free_block` reads it, and nothing made in a
   * region reaches it. */
  if (__builtin_expect(nts_env->region != NULL, 0)) {
#ifdef NTS_MEMORY_CENSUS
    return census_region_take(nts_env->region, requested, bytes, 16u,
                              census_result());
#else
    return nts_region_take(nts_env->region, bytes, 16u);
#endif
  }
  /* Its own allocation, because it will be given back. The size is kept in
   * front of the object so that `nts_free` knows what it is returning without
   * consulting the descriptor -- which a freed object may no longer have. */
#if NTS_RECYCLES
  size_t klass = bytes / NTS_CLASS_STEP;
  if (klass < NTS_CLASSES && nts_env->recycled[klass]) {
    void *block = nts_env->recycled[klass];
    /* The list is threaded through the free blocks themselves, in the word
     * after the size -- which is dead while the block is dead. */
    nts_env->recycled[klass] = *(void **)((unsigned char *)block + 8u);
    nts_root_index_store((unsigned char *)block + 16u, NTS_ROOT_NONE);
#ifdef NTS_MEMORY_CENSUS
    census_take((unsigned char *)block + 16u, requested, bytes + 16u,
                census_result(), NULL);
#endif
    return (unsigned char *)block + 16u;
  }
#endif
  size_t *block = (size_t *)malloc(bytes + 16u);
  if (!block) {
    fprintf(stderr, "nts: out of memory\n");
    abort();
  }
  *block = bytes;
  nts_root_index_store((unsigned char *)block + 16u, NTS_ROOT_NONE);
#ifdef NTS_MEMORY_CENSUS
  census_take((unsigned char *)block + 16u, requested, bytes + 16u,
              census_result(), NULL);
#endif
  return (unsigned char *)block + 16u;
#else
  if (bytes > nts_env->bump_left) {
    size_t chunk = bytes > (size_t)1048576 ? bytes : (size_t)1048576;
    nts_env->bump = (unsigned char *)malloc(chunk);
    if (!nts_env->bump) {
      fprintf(stderr, "nts: out of memory\n");
      abort();
    }
    nts_env->bump_left = chunk;
  }
  void *result = nts_env->bump;
  nts_env->bump += bytes;
  nts_env->bump_left -= bytes;
  return result;
#endif
}

/* Give an object's memory back. Only the reference-counting provider has
 * anything to give: under NoGC there is no per-object allocation to return, and
 * the last release is where a tracing collector would do nothing at all. */
/* Give back a block `nts_alloc` handed out.
 *
 * Paired with `nts_free` below, which is the one every death path calls: this
 * is the block alone, and that one is the block *and* whatever hangs off it.
 */
static void nts_free_block(void *object) {
#ifdef NTS_PROVIDER_RC
#if NTS_POISON
  /* Nothing on the heap dies while a region is active: its call makes nothing
   * there, and what it reads its caller keeps alive (the second of the three
   * facts). A death here is an analysis that admitted a call it should not
   * have, and its counts would land in the region's window. */
  if (nts_env->region) {
    fprintf(stderr, "nts: a heap object died inside a region's call\n");
    abort();
  }
  if (nts_root_index(object) != NTS_ROOT_NONE) {
    fprintf(stderr, "nts: a buffered allocation was freed\n");
    abort();
  }
#endif
  size_t *block = (size_t *)((unsigned char *)object - 16u);
  size_t bytes = *block;
  nts_env->bytes_held -= bytes;
#if NTS_RECYCLES
  size_t klass = bytes / NTS_CLASS_STEP;
  if (klass < NTS_CLASSES) {
#ifdef NTS_MEMORY_CENSUS
    census_give(object, true);
#endif
    *(void **)((unsigned char *)block + 8u) = nts_env->recycled[klass];
    nts_env->recycled[klass] = block;
    return;
  }
#endif
#ifdef NTS_MEMORY_CENSUS
  census_give(object, false);
#endif
  free(block);
#else
  (void)object;
#endif
}

typedef struct {
  NtsHeader header;
  const void *data;
  uint32_t hash;
  NtsString *owner;
} NtsStringSlice;

_Static_assert(offsetof(NtsStringSlice, data) ==
                       offsetof(NtsInlineString, data) &&
                   offsetof(NtsStringSlice, hash) ==
                       offsetof(NtsInlineString, hash),
               "slices share the native string prefix");

/* A string's death: its block, and the count that says it was reclaimed.
 *
 * A string holds no references, erased or foreign slots, so nothing else the
 * general death path does applies to one, and the two places strings die on
 * their own both come here: a release that reaches zero, and an append that
 * outgrew the block it was given. Strings cannot reach a cycle: a slice's one
 * edge, to the string it retains, is released by `nts_free_slice`. A cycle's
 * garbage can still hold strings, which the collector frees with it; it walks
 * that edge like any other (`nts_each_reference`). */
static void nts_free_slice(NtsHeader *string);

static inline void nts_reclaim_string_block(NtsHeader *string) {
  nts_env->reclaimed++;
  nts_free_block(string);
}

static inline void nts_free_string(NtsHeader *string) {
  if (__builtin_expect((string->flags & NTS_STRING_SLICE) != 0, 0)) {
    nts_free_slice(string);
    return;
  }
  nts_reclaim_string_block(string);
}

/* Out of line: `nts_free_string` is inlined into every append
 * (`nts_str_retire`), and a release of the owner inlined there with it took
 * registers from the loop around the append (`clbg-fasta`). */
static NTS_NOINLINE void nts_free_slice(NtsHeader *string) {
  NtsHeader *owner = (NtsHeader *)((NtsStringSlice *)string)->owner;
  nts_reclaim_string_block(string);
  nts_release(owner);
}

/* Where an array's elements start while they sit in its own block: the first
 * `NTS_ELEMENT_ALIGN` boundary after the header.
 *
 * 32 bytes, an AVX2 register. Native code is built for x86-64-v3 by default
 * (the user's decision, 2026-10-22), and a vector loop over elements that
 * start 16 bytes off a 32-byte boundary splits half its loads and stores
 * across cache lines: `elementwise` under AVX2 ran 157 us with 16-byte
 * elements against 74 with 32-byte ones, and C++ 75 -- 792M split loads where
 * C++ took 120 (the numbers study's perf counts). Sixteen bytes of slack per
 * array, once, for every vector load its elements will take. */
static unsigned char *nts_array_inline_elements(const NtsArray *array) {
  uintptr_t after = (uintptr_t)array + sizeof(NtsArray);
  return (unsigned char *)((after + (NTS_ELEMENT_ALIGN - 1u)) &
                           ~(uintptr_t)(NTS_ELEMENT_ALIGN - 1u));
}

/* An element block on an `NTS_ELEMENT_ALIGN` boundary, and its release, which
 * must be the matching one. C11's `aligned_alloc` where the C library has it;
 * the Windows CRT has none and spells the pair `_aligned_malloc` and
 * `_aligned_free`. `bytes` is a multiple of the alignment, as `aligned_alloc`
 * requires. */
#if defined(_WIN32)
static void *nts_elements_alloc_heap(size_t bytes) {
  return _aligned_malloc(bytes, NTS_ELEMENT_ALIGN);
}
static void nts_elements_free_heap(void *block) { _aligned_free(block); }
#else
static void *nts_elements_alloc_heap(size_t bytes) {
  return aligned_alloc(NTS_ELEMENT_ALIGN, bytes);
}
static void nts_elements_free_heap(void *block) { free(block); }
#endif

static void *nts_elements_alloc(size_t bytes) {
#ifdef NTS_PROVIDER_RC
  if (nts_env->region) {
#ifdef NTS_MEMORY_CENSUS
    return census_region_take(nts_env->region, bytes, bytes, NTS_ELEMENT_ALIGN,
                              census_backing());
#else
    return nts_region_take(nts_env->region, bytes, NTS_ELEMENT_ALIGN);
#endif
  }
#endif
#ifdef NTS_MEMORY_CENSUS
  void *block = nts_elements_alloc_heap(bytes);
  census_take(block, bytes, bytes, census_backing(), NULL);
  return block;
#else
  return nts_elements_alloc_heap(bytes);
#endif
}

static void nts_elements_free(void *block) {
#ifdef NTS_PROVIDER_RC
  if (nts_region_keeps(block, "an element block")) {
    return;
  }
#endif
#ifdef NTS_MEMORY_CENSUS
  census_give(block, false);
#endif
  nts_elements_free_heap(block);
}

/* Heap-only storage keeps its lifetime even while a region is active. */
static inline void *nts_heap_alloc(size_t bytes, uint32_t site) {
  void *block = malloc(bytes);
#ifdef NTS_MEMORY_CENSUS
  census_take(block, bytes, bytes, site, NULL);
#else
  (void)site;
#endif
  return block;
}

static inline void nts_heap_free(void *block) {
#ifdef NTS_MEMORY_CENSUS
  census_give(block, false);
#endif
  free(block);
}

static inline void *nts_heap_zeroed(size_t bytes, uint32_t site) {
  void *block = calloc(bytes, 1u);
#ifdef NTS_MEMORY_CENSUS
  census_take(block, bytes, bytes, site, NULL);
#else
  (void)site;
#endif
  return block;
}

static inline void *nts_heap_resize(void *block, size_t bytes, uint32_t site) {
#ifdef NTS_MEMORY_CENSUS
  assert(bytes != 0);
  /* Out of the table before `realloc` can give its address to another
   * thread's allocation, and back in under its new one after. */
  NtsCensusAllocation *allocation = NULL;
  if (block) {
    census_lock();
    allocation = census_remove(block);
    census_unlock();
  }
#else
  (void)site;
#endif
  void *moved = realloc(block, bytes);
#ifdef NTS_MEMORY_CENSUS
  if (allocation) {
    census_lock();
    if (moved) {
      census_relocate(allocation, moved, bytes, bytes);
    } else {
      census_relocate(allocation, block, allocation->live,
                      allocation->reserved);
    }
    census_unlock();
  } else {
    census_take(moved, bytes, bytes, site, NULL);
  }
#endif
  return moved;
}

static inline void *nts_side_heap_alloc(size_t bytes) {
#ifdef NTS_MEMORY_CENSUS
  return nts_heap_alloc(bytes, census_backing());
#else
  return nts_heap_alloc(bytes, 0);
#endif
}

#ifdef NTS_MEMORY_CENSUS
void *nts_census_native_alloc(size_t bytes) {
  return nts_heap_alloc(bytes, census_result());
}

void nts_census_native_free(void *block) { nts_heap_free(block); }

void *nts_census_backing_alloc(size_t bytes) {
  return nts_side_heap_alloc(bytes);
}

void *nts_census_backing_resize(void *storage, size_t bytes) {
  return nts_heap_resize(storage, bytes, census_backing());
}

/* Storage the runtime keeps past any operation: unattributed, as the
 * runtime's own queues are, whichever site is active when it grows. */
void *nts_census_runtime_alloc(size_t bytes) {
  return nts_heap_alloc(bytes, 0);
}

void *nts_census_runtime_zeroed(size_t count, size_t size) {
  if (size != 0 && count > SIZE_MAX / size) {
    return NULL;
  }
  return nts_heap_zeroed(count * size, 0);
}

void *nts_census_runtime_resize(void *storage, size_t bytes) {
  return nts_heap_resize(storage, bytes, 0);
}
#endif

/* The same for a map's table and a buffer's bytes, which `malloc` holds and
 * `free` gives back -- or the active region does both. */
static void *nts_side_alloc(size_t bytes) {
#ifdef NTS_PROVIDER_RC
  if (nts_env->region) {
#ifdef NTS_MEMORY_CENSUS
    return census_region_take(nts_env->region, bytes, bytes, 16u,
                              census_backing());
#else
    return nts_region_take(nts_env->region, bytes, 16u);
#endif
  }
#endif
  return nts_side_heap_alloc(bytes);
}

/* Zeroed: a region's block may be one a reset kept, and a fresh `ArrayBuffer`
 * reads as zeroes. */
static void *nts_side_zeroed(size_t bytes) {
#ifdef NTS_PROVIDER_RC
  if (nts_env->region) {
#ifdef NTS_MEMORY_CENSUS
    void *block = census_region_take(nts_env->region, bytes, bytes, 16u,
                                     census_backing());
#else
    void *block = nts_region_take(nts_env->region, bytes, 16u);
#endif
    memset(block, 0, bytes);
    return block;
  }
#endif
#ifdef NTS_MEMORY_CENSUS
  return nts_heap_zeroed(bytes, census_backing());
#else
  return nts_heap_zeroed(bytes, 0);
#endif
}

static void nts_side_free(void *block, const char *what) {
#ifdef NTS_PROVIDER_RC
  if (nts_region_keeps(block, what)) {
    return;
  }
#else
  (void)what;
#endif
  nts_heap_free(block);
}

/* Whether an array's elements still sit in the block the array itself lives in.
 *
 * The one growth that moves them out is the only thing that makes this false,
 * and two places need to know: the grow path, which must not free the inline
 * block, and reclamation, which must free every other one. */
static bool nts_array_is_inline(const NtsArray *array) {
  return array->elements == nts_array_inline_elements(array);
}
