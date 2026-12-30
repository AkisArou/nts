/* Environment. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* One environment: everything a runtime owns that a second runtime must not
 * see.
 *
 * Until now these were forty-seven file-scope statics, and that was not merely
 * untidy -- it was the reason `nts_retain` could be non-atomic. "A runtime owns
 * its heap and a managed reference does not cross between runtimes" was a
 * premise the code asserted and nothing enforced. Gathering the mutable state
 * into one object a lane points at makes it structural: two environments are
 * two heaps, and there is no longer a shared word for them to race over.
 *
 * The immutable tables stay where they are. A descriptor is the same on every
 * lane and copying it per environment would buy nothing.
 *
 * FIELD ORDER IS MEASURED, NOT COSMETIC. The first nine fields are what
 * `nts_release` and `nts_alloc` touch on every call, and they are placed to
 * share one cache line. As separate statics they sat at 0xb0, 0xe0, 0xf0 and
 * 0x118 -- 104 bytes across three lines. Reproducing both layouts with typed
 * globals and a noinline body, the release predicate ran 0.62s scattered
 * against 0.21s packed over 500M iterations, which is the locality plus the
 * adjacent `draining`/`collecting` pair folding into one compare. That is a
 * microbenchmark of the predicate and not of any program: what it justifies is
 * the field order, not a claim about `nts-bench`, which is measured separately.
 *
 * Reached through a `_Thread_local` pointer. Measured against a plain global
 * pointer at 0.215s against 0.212s -- inside run-to-run noise -- so the thread
 * safety is free and the contract's "an owner thread cannot retain a closed
 * environment" costs nothing to honour. */
/* Whether this build recycles memory itself. Decided here rather than beside
 * the allocator because `NtsEnvironment` has a field that depends on it, and a
 * struct cannot be laid out by a macro defined two hundred lines later.
 *
 * Not under AddressSanitizer. A recycling allocator hands the same address back
 * after a free, which is precisely the pattern the sanitizer exists to catch --
 * so a build made to find use-after-free must get its memory from `malloc` and
 * give it back. The cycle collector's use-after-free was found that way and
 * would have been invisible behind a free list.
 *
 * `NTS_NO_RECYCLE` forces the same, for anyone measuring what the recycling is
 * worth. */
#ifdef NTS_PROVIDER_RC
#if defined(__SANITIZE_ADDRESS__) || defined(NTS_NO_RECYCLE)
#define NTS_RECYCLES 0
#elif defined(__has_feature)
#if __has_feature(address_sanitizer)
#define NTS_RECYCLES 0
#else
#define NTS_RECYCLES 1
#endif
#else
#define NTS_RECYCLES 1
#endif
#else
/* The bump allocator never frees, so there is nothing to recycle. */
#define NTS_RECYCLES 0
#endif

typedef struct NtsQueue {
  NtsTask *items;
  uint32_t head;
  uint32_t len;
  uint32_t capacity;
} NtsQueue;

#if NTS_RECYCLES
#define NTS_CLASS_STEP 16u
#define NTS_CLASSES 65u /* up to 1024 bytes */
#endif

struct NtsEnvironment {
  /* Where an uncaught `throw` lands, innermost first, or null for a program
     whose outer edge is the end of the process. Not on the hot path and first
     only because it is the one field a `throw` reads. See `NtsLanding`. */
  NtsLanding *landing;
  /* A raise recorded by `nts_raise` and not yet taken. See it for why one slot
     is enough and why this is not a `jmp_buf`. */
  int raising;
  NtsValue raised;
  /* How many callback bridges are on the stack below here.
     A `throw` inside a callback has C frames between it and any landing --
     frames belonging to a library that called us and knows nothing about a
     non-local jump. `longjmp` past them skips whatever they hold: a lock, an
     allocation, an iterator half-advanced. So while this is non-zero the throw
     is not delivered outward at all. See `nts_uncaught`. */
  size_t in_callback;
  /* Whether a callback returning to a foreign loop is a checkpoint. Set once,
     before module evaluation; see `nts_checkpoint_after_callbacks`. */
  bool checkpoint_after_callbacks;
  /* Whether one returning returns to that loop, where the host can say, and
     whether a checkpoint is already posted for one that did not; see
     `nts_callbacks_return_to_loop_when`. */
  bool (*returns_to_loop)(void);
  bool checkpoint_posted;
  /* -- one cache line: the reference-counting and allocation hot path -- */
  size_t retains;
  size_t releases;
  size_t roots_len;
  /* Candidates at which the next collection runs: what the last one left
   * alive, or `NTS_COLLECT_THRESHOLD` while that is less. Zero until the
   * first collection, which reads as the constant. */
  size_t collect_at;
  size_t roots_cap;
  NtsHeader **roots;
  size_t candidates;
  /* Which collection is next: advanced as each one ends, so a node rooted at
   * a checkpoint and the trace that follows read the same number (see
   * `nts_collection_epoch`). */
  uint64_t epoch;
  size_t bytes_held;
  bool draining;
  bool collecting;
  /* The call region allocations come from, or null for the heap. Read by
   * every `nts_alloc`, so it sits with what that reads. See `NtsRegion`. */
  NtsRegion *region;

  /* -- allocation -- */
#ifndef NTS_PROVIDER_RC
  unsigned char *bump;
  size_t bump_left;
#endif
#if NTS_RECYCLES
  void *recycled[NTS_CLASSES];
#endif
  /* Region blocks given back and kept for the next open, newest first. */
  struct NtsRegionBlock *region_kept;
  size_t region_kept_len;

  /* -- diagnostics, aggregated on read at a safe point -- */
  size_t allocated;
  size_t reclaimed;
  size_t permanent;
  size_t allocations;
  /* Deaths a generated typed release finished itself (`nts_object_reclaim`).
     Counted only with `NTS_COUNT_OPERATIONS`, like `releases`. */
  size_t typed_deaths;
  size_t peak_live;
  /* Units the content-facts scan read (`nts_str_scan_facts`), counted the
     same way. */
  size_t fact_units;

  /* -- destruction and cycle collection -- */
  NtsHeader *dying;
  NtsHeader **work;
  size_t work_len;
  size_t work_cap;
  NtsHeader **dead;
  size_t dead_len;
  size_t dead_cap;
  NtsHeader **zeroed;
  size_t zeroed_len;
  size_t zeroed_cap;

  /* -- host, scheduling and interning -- */
  NtsHost host;
  bool host_installed;
  NtsTimerId node_timer;
  /* Operations the program awaits that are outstanding (`nts_pending_*`). */
  uint32_t pending;
  uint32_t depth;
  bool checkpoint_active;
  bool join_active;
  NtsQueue microtask_queue;
  NtsQueue tick_queue;
  /* Promises that rejected with nothing listening, this turn, oldest first.
     Most get a handler before the turn ends, and those leave when the list
     fills (`nts_drop_handled_rejections`). The checkpoint reports the rest and
     clears it. `rejected_at` is the first one a report has not come to, and is
     past the start only while one runs or after an embedder survived one. */
  NtsPromise **rejected;
  uint32_t rejected_at;
  uint32_t rejected_len;
  uint32_t rejected_cap;
  NtsMap *symbol_registry;
  /* `process.argv`, `argv0` and `execArgv`, made on first read and held for
     the environment's life (`nts_command_line_argv`); `command_line_held` is
     what making them added to `permanent`. */
  NtsArray *command_line_argv;
  NtsString *command_line_argv0;
  NtsArray *command_line_exec_argv;
  size_t command_line_held;
  /* The Web-platform runtime, as one managed reference. Not traced by the
     cycle collector: an environment is not an `NtsHeader` and cannot be part
     of a cycle, so this is a root rather than an edge. */
  NtsHeader *platform;

#if defined(NTS_CLOSED_PAIRS) && defined(NTS_COUNT_OPERATIONS)
  size_t pair_deaths;
#endif

  /* Symbols cache the hash of their ordinal in this environment. */
  uint64_t next_symbol_identity;

  /* Every live environment, so a process-wide diagnostic can sum them. Read
   * only at a safe point by a lane that has coordinated with the owners; it is
   * not a synchronization mechanism and nothing on the hot path touches it. */
  NtsEnvironment *next;
};

/* The environment this lane is running in.
 *
 * One default is created for the standalone case, because a program that never
 * asks for an environment still has exactly one. */
static NtsEnvironment nts_default_environment;
static NtsEnvironment *nts_environments = &nts_default_environment;
/* `static` is load-bearing rather than tidiness: with external linkage the
 * compiler must assume any call it cannot see reassigns this, and reload it
 * after every one. File-local, nothing outside can name it, so repeated
 * `nts_env->` reads in one function collapse to a single fetch. */
static _Thread_local NtsEnvironment *nts_env = &nts_default_environment;

NtsEnvironmentScope nts_environment_enter(NtsEnvironment *environment) {
  NtsEnvironmentScope scope;
  scope.previous = nts_env;
  nts_env = environment;
  return scope;
}

/* Restored rather than cleared to null: entering is a save/restore around a
 * call, and a null in between would make an ordinary nested entry look like a
 * closed environment. The contract's requirement is that leaving cannot leave
 * an owner thread pointing at something closed, which restoring satisfies. */
void nts_environment_leave(NtsEnvironmentScope *scope) {
  nts_env = scope->previous;
  scope->previous = 0;
}

NtsEnvironment *nts_environment_current(void) { return nts_env; }

void nts_environment_install_platform(NtsHeader *runtime) {
  /* Retain first, so installing a value over itself is not a release followed
     by a use of what it just freed. */
  nts_retain(runtime);
  NtsHeader *previous = nts_env->platform;
  nts_env->platform = runtime;
  nts_release(previous);
}

bool nts_environment_has_platform(void) { return nts_env->platform != NULL; }

NtsHeader *nts_environment_platform(void) {
  if (!nts_env->platform) {
    fprintf(stderr,
            "nts: the Web-platform runtime was read before it was installed\n");
    abort();
  }
  return nts_env->platform;
}

/* A second environment, for a host that runs more than one.
 *
 * Heap-allocated because how many there are is a runtime question, while the
 * default one is static because a program that never asks for an environment
 * still has exactly one and it must exist before `main` does -- top-level code
 * allocates, and only four entry points in this file require a host. */
static inline void *nts_heap_zeroed(size_t bytes, uint32_t site);
static inline void nts_heap_free(void *block);

NtsEnvironment *nts_environment_create(void) {
  NtsEnvironment *environment =
      (NtsEnvironment *)nts_heap_zeroed(sizeof(NtsEnvironment), 0);
  if (!environment) {
    fprintf(stderr, "nts: out of memory creating an environment\n");
    abort();
  }
  environment->next = nts_environments;
  nts_environments = environment;
  return environment;
}

/* Close an environment and stop counting it.
 *
 * Refuses one that still holds objects. The alternative is to unlink it and
 * free the struct, which silently subtracts its allocations from every
 * process-wide total -- so a leak inside a closed environment would read as
 * less memory rather than more, which is the wrong direction for the one
 * question these counters exist to answer.
 *
 * Refuses the current one for the same reason `leave` restores rather than
 * clears: an owner lane must not be left pointing at something closed. */
static void nts_command_line_release(NtsEnvironment *environment);

void nts_environment_destroy(NtsEnvironment *environment) {
  if (environment == nts_env) {
    fprintf(stderr,
            "nts: an environment cannot destroy itself while current\n");
    abort();
  }
  if (environment == &nts_default_environment) {
    fprintf(stderr, "nts: the default environment is not destroyable\n");
    abort();
  }
  /* Give up what the environment owns, then collect, and only then ask
     whether anything is left.

     The collection is not tidiness. A release that takes a count to zero does
     *not* free an object the candidate buffer is holding -- it paints it black
     and leaves it, because freeing memory the buffer still points at is how
     the collector's own use-after-free happened. So an environment whose last
     references were dropped normally still has objects the buffer has not been
     through, and the liveness check below would call that a leak and abort on
     a program that did everything right. */
  {
    NtsEnvironmentScope scope = nts_environment_enter(environment);
    if (environment->platform) {
      nts_release(environment->platform);
      environment->platform = 0;
    }
    nts_command_line_release(environment);
    nts_collect_cycles();
    nts_environment_leave(&scope);
  }
  if (environment->allocated != environment->reclaimed) {
    fprintf(stderr,
            "nts: %zu object(s) still live in an environment being closed\n",
            environment->allocated - environment->reclaimed);
    abort();
  }
  NtsEnvironment **link = &nts_environments;
  while (*link && *link != environment) {
    link = &(*link)->next;
  }
  if (*link) {
    *link = environment->next;
  }
  nts_heap_free(environment->rejected);
  nts_heap_free(environment);
}

/* Sum one counter across every live environment.
 *
 * This is the whole of what keeps the memory harness, the eight counter-reading
 * C runtime tests and the differential leak check working after the counters
 * stopped being process-global: they ask a process-wide question, and the
 * answer is now a sum rather than a load. Aggregation on read is also why none
 * of this needed to become atomic -- the cost is paid once, here, by whoever
 * asks, instead of on every retain by everyone who does not.
 *
 * Read at a safe point. A lane that walks this list while another owner is
 * mutating its own counters gets a torn total; that is a coordination
 * requirement on the caller, not something a lock here could fix, because the
 * counters are plain by design. */
static size_t nts_total(size_t offset) {
  size_t total = 0;
  for (const NtsEnvironment *e = nts_environments; e; e = e->next) {
    total += *(const size_t *)((const unsigned char *)e + offset);
  }
  return total;
}
#define NTS_TOTAL(field) nts_total(offsetof(NtsEnvironment, field))

/* Allocated and reclaimed, so that a test can see reference counting balance
 * from inside the program rather than infer it from memory use. */

size_t nts_live_count(void) {
  return NTS_TOTAL(allocated) - NTS_TOTAL(reclaimed);
}

/* Allocations the runtime holds for the life of the process **by design**.
 *
 * This includes the `Symbol.for` registry and the default environment's command
 * line objects. Registered symbols are never collected, and the environment
 * owns the command line for its lifetime, independent of any compiled module.
 *
 * Separate from `nts_live_count` rather than subtracted inside it, because that
 * count is answering "what is still held" and the honest answer includes these.
 * The leak check subtracts these roots from the count after native teardown. */
size_t nts_permanent_count(void) { return NTS_TOTAL(permanent); }

/* The same allocations again, in a window a measurement can zero.
 *
 * `nts_env->allocated` cannot be zeroed: `nts_live_count` is the difference
 * between it and `nts_env->reclaimed`, so resetting one half would read the
 * whole heap as freed and the leak check would go quiet. */

size_t nts_counted_allocations(void) { return NTS_TOTAL(allocations); }

/* One place, so a fifth allocator cannot arrive and be counted by one of these
 * and not the other. Objects, arrays, strings and maps all come through it. */
static void nts_note_allocation(void) {
  nts_env->allocated++;
  nts_env->allocations++;
#ifdef NTS_COUNT_OPERATIONS
  size_t live = nts_env->allocated - nts_env->reclaimed;
  if (live > nts_env->peak_live) {
    nts_env->peak_live = live;
  }
#endif
}

/* Every call to `nts_retain` and `nts_release`, counted where it arrives rather
 * than where it has an effect.
 *
 * That distinction is the whole measurement. A retain of a null pointer returns
 * on its first line and changes nothing -- and sixty-five percent of the
 * reference-counting operations in `awfy-list` were exactly that, emitted for a
 * constant the compiler had written two lines above. Counting effects would
 * have called that free. It was not free: it was a call.
 *
 * So this measures what the *compiler asked for*, which is the thing an elision
 * pass is trying to make smaller. */

size_t nts_counted_retains(void) { return NTS_TOTAL(retains); }
size_t nts_counted_releases(void) { return NTS_TOTAL(releases); }
size_t nts_counted_typed_deaths(void) { return NTS_TOTAL(typed_deaths); }
#ifdef NTS_COUNT_OPERATIONS
size_t nts_counted_pair_deaths(void) {
#ifdef NTS_CLOSED_PAIRS
  return NTS_TOTAL(pair_deaths);
#else
  return 0;
#endif
}
#endif
size_t nts_counted_peak_live(void) { return NTS_TOTAL(peak_live); }
size_t nts_counted_fact_units(void) { return NTS_TOTAL(fact_units); }

/* A generated typed release's arrival, counted as `nts_release` counts its
 * own: once, before anything it decides. A typed release that hands the
 * object to `nts_release` does not call this, so each release the compiler
 * emitted is counted exactly once, whichever path it takes. */
void nts_count_release(void) {
#ifdef NTS_COUNT_OPERATIONS
  nts_env->releases++;
#endif
}

/* Zeroed between phases, so a measurement can exclude set-up it did not mean to
 * charge the program for. */
void nts_counting_reset(void) {
  for (NtsEnvironment *e = nts_environments; e; e = e->next) {
    e->retains = 0;
    e->releases = 0;
    e->allocations = 0;
    e->typed_deaths = 0;
#if defined(NTS_CLOSED_PAIRS) && defined(NTS_COUNT_OPERATIONS)
    e->pair_deaths = 0;
#endif
    e->peak_live = e->allocated - e->reclaimed;
    e->fact_units = 0;
  }
}
