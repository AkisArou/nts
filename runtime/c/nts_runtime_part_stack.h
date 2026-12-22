/* Stack. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* What glibc keeps at the top of its heap when memory is given back.
 *
 * Its default is 128 KB: past that, the free top of the heap goes back to the
 * system, and the next allocation faults the same pages in again. A program
 * that builds and drops a large string each time round paid that every time
 * round -- `json-stringify-typed` took 98,763 page faults a run, and 582 with
 * this kept. Sixteen megabytes is the order of a young generation, which is
 * what node and the JVM keep for the same reason; memory nobody touches again
 * is address space, not residence.
 *
 * The block size glibc stops serving from that heap is set with it, and has
 * to be: setting either one freezes glibc's own adjustment of the other, which
 * otherwise raises the size after a large block is freed so that the next one
 * comes from the heap. Frozen at its 128 KB default, every large block would
 * be a fresh mapping and fault again. 32 MB is the ceiling that adjustment
 * would have reached on a 64-bit build anyway.
 *
 * glibc only: the other allocators nts runs on do not give the top of the
 * heap back eagerly, so there is nothing there to keep. */
#if defined(__GLIBC__)
#define NTS_HEAP_TOP_KEPT (16 * 1024 * 1024)
#define NTS_HEAP_BLOCK_LIMIT (32 * 1024 * 1024)
#endif

#if !defined(_WIN32)
/* Unbounded recursion, ended by name.
 *
 * JavaScript ends it with a RangeError ("Maximum call stack size exceeded").
 * Compiled code has no limit of its own, so the stack runs into the kernel's
 * guard gap below it and the process died of SIGSEGV with nothing said
 * (`tests/outcomes/unbounded-recursion-is-a-range-error`). This says what
 * happened, and costs a call nothing: the fault is the test, as in Rust's
 * runtime, where a check on entry to every recursive function would be one
 * more compare and branch per call and would end a leaf's shrink-wrapping.
 * Compiled recursion raises a catchable RangeError before it gets here
 * (`nts_stack_exhausted`, below); this names what is left, a frame or a
 * runtime helper deeper than the margin the check keeps.
 *
 * Only the main thread's stack, the only one compiled code runs on: the
 * runtime starts no thread. A stack with no limit grows until memory runs
 * out and never faults, so it gets no handler. */
static const char *nts_stack_top;
static size_t nts_stack_size;
static struct sigaction nts_fault_before[2];
static char nts_fault_stack[64 << 10];

static void nts_on_fault(int signal, siginfo_t *info, void *context) {
  (void)context;
  const char *address = info->si_addr;
  /* The stack holds `[top - size, top]` and an overflow faults just below it,
   * in the guard gap (Linux keeps 1 MiB); `top` is this process's start, a
   * little under the true top, which only widens the window. A fault inside
   * the window is the stack's, since nothing else is mapped there. */
  if (address <= nts_stack_top &&
      (size_t)(nts_stack_top - address) <= nts_stack_size + ((size_t)2 << 20)) {
    static const char message[] =
        NTS_REFUSED "the call stack is exhausted: unbounded recursion, which "
                    "JavaScript ends with a RangeError this program cannot "
                    "catch\n";
    (void)!write(2, message, sizeof message - 1);
    abort();
  }
  /* Any other fault is whoever handled it before -- the default, or a
   * sanitizer's report: put that back and let the instruction fault again. */
  sigaction(signal, &nts_fault_before[signal == SIGBUS], 0);
}

static void nts_name_stack_overflow(void) {
  struct rlimit limit;
  if (getrlimit(RLIMIT_STACK, &limit) != 0 || limit.rlim_cur == RLIM_INFINITY) {
    return;
  }
  nts_stack_top = __builtin_frame_address(0);
  nts_stack_size = (size_t)limit.rlim_cur;
  /* The handler runs on a stack of its own: the one that faulted has no room
   * left for its frame. */
  stack_t alternate = {.ss_sp = nts_fault_stack,
                       .ss_size = sizeof nts_fault_stack};
  if (sigaltstack(&alternate, 0) != 0) {
    return;
  }
  struct sigaction action = {.sa_sigaction = nts_on_fault,
                             .sa_flags = SA_SIGINFO | SA_ONSTACK};
  sigemptyset(&action.sa_mask);
  sigaction(SIGSEGV, &action, &nts_fault_before[0]);
  /* Darwin reports a guard-page fault as SIGBUS. */
  sigaction(SIGBUS, &action, &nts_fault_before[1]);
}
#endif

/* # Stack exhaustion: a catchable RangeError
 *
 * A body that can recurse calls `nts_stack_exhausted` before each call that
 * can close a cycle (`compiler/core/src/hir/stack_checks.rs`), and throws
 * JavaScript's RangeError when it answers true; one whose throw nothing can
 * catch calls `nts_stack_check_or_exit` instead. The hot half is one compare of
 * the stack pointer against this thread's limit and one branch: the limit is
 * `_Thread_local`, at the same cost as a global (a direct `%fs:` operand in an
 * executable, as `nts_env` is), because every thread that runs compiled code
 * has its own stack -- a Node addon is called on node's main thread and on its
 * workers' -- and one limit compared against another thread's stack pointer
 * would throw at random or never.
 *
 * **The limit.** Set on a thread's first check, from that thread's own stack:
 * `headroom` above the stack's end, so a program has the whole stack the
 * system gave the thread, as it had before any check existed -- depth is
 * not node's contract, and a cap near node's own depth threw in programs
 * (test262's tail-call cases, 100,000 frames deep) that ran. A stack this
 * cannot find, or one no larger than the headroom, is not checked
 * (limit 0): its overflow meets the guard page and the fault handler above.
 * The sentinel sends the first check to the slow half.
 *
 * **The margin below it.** A passed check guarantees `headroom` to
 * everything that runs before the next check: the callee's frame, the
 * acyclic chain of bodies that never check and the C runtime helpers they
 * call, and the throw's own path (the error's allocation, and
 * `nts_uncaught`'s printing when nothing catches it). Every one of those is
 * bounded by the program's text rather than by its input, since a cycle
 * cannot avoid a check. A frame or helper larger than the margin still meets
 * the guard page, which the fault handler names. */
static _Thread_local uintptr_t nts_stack_limit = UINTPTR_MAX;

/* Read where it is, so a compare takes it as an operand: an asm `mov` would be
 * an instruction of its own on every check. */
#if (defined(__clang__) || defined(__GNUC__)) && defined(__x86_64__)
register uintptr_t nts_stack_pointer __asm__("rsp");
#define NTS_STACK_POINTER() nts_stack_pointer
#elif (defined(__clang__) || defined(__GNUC__)) && defined(__aarch64__)
register uintptr_t nts_stack_pointer __asm__("sp");
#define NTS_STACK_POINTER() nts_stack_pointer
#else
#define NTS_STACK_POINTER() ((uintptr_t)__builtin_frame_address(0))
#endif

static uintptr_t nts_stack_bottom(void) {
#if defined(_WIN32)
  ULONG_PTR low, high;
  GetCurrentThreadStackLimits(&low, &high);
  return (uintptr_t)low;
#elif defined(__APPLE__)
  pthread_t thread = pthread_self();
  return (uintptr_t)pthread_get_stackaddr_np(thread) -
         pthread_get_stacksize_np(thread);
#elif defined(__linux__)
  pthread_attr_t attributes;
  if (pthread_getattr_np(pthread_self(), &attributes) != 0) {
    return UINTPTR_MAX;
  }
  void *base = NULL;
  size_t bytes = 0;
  int status = pthread_attr_getstack(&attributes, &base, &bytes);
  (void)pthread_attr_destroy(&attributes);
  return status == 0 ? (uintptr_t)base : UINTPTR_MAX;
#else
  return UINTPTR_MAX;
#endif
}

/* The slow halves read the stack pointer themselves and keep every register
 * their caller holds: the check's cold path is then a call and a branch back,
 * and the caller keeps nothing live across it in a register of its own, which
 * cost every checked frame a push and a pop. A callee's stack pointer is the
 * caller's less its return address and frame, which the headroom covers. */
#if defined(__has_attribute)
#if __has_attribute(preserve_most) &&                                          \
    (defined(__x86_64__) || defined(__aarch64__))
#define NTS_STACK_SLOW NTS_NOINLINE __attribute__((cold, preserve_most))
#endif
#endif
#ifndef NTS_STACK_SLOW
#define NTS_STACK_SLOW NTS_NOINLINE
#endif

static NTS_STACK_SLOW bool nts_stack_exhausted_slow(void) {
  uintptr_t sp = NTS_STACK_POINTER();
  if (nts_stack_limit == UINTPTR_MAX) {
    const uintptr_t headroom = (uintptr_t)256 << 10;
    uintptr_t bottom = nts_stack_bottom();
    nts_stack_limit =
        bottom < sp && sp - bottom > 2 * headroom ? bottom + headroom : 0;
  }
  return sp <= nts_stack_limit;
}

__attribute__((always_inline)) bool nts_stack_exhausted(void) {
  uintptr_t sp = NTS_STACK_POINTER();
  if (__builtin_expect(sp > nts_stack_limit, 1)) {
    return false;
  }
  return nts_stack_exhausted_slow();
}

/* Returns when the first check on a thread found room, so its caller's cold
 * path rejoins the call it guards and ends nothing. */
static NTS_STACK_SLOW void nts_stack_overflow_exit(void) {
  if (!nts_stack_exhausted_slow()) {
    return;
  }
  static const char message[] = "Maximum call stack size exceeded";
  /* `nts_uncaught`'s own order: a callback's throw cannot cross its C caller,
   * and a landing means the product was not one whose throw ends it. */
  if (nts_env->in_callback != 0) {
    fprintf(stderr,
            "nts: a callback threw across a C boundary that cannot carry it: "
            "%s\n",
            message);
    exit(1);
  }
  if (nts_env->landing) {
    fputs("nts: a stack overflow ended a product whose uncaught throw reaches "
          "a landing\n",
          stderr);
    abort();
  }
  fprintf(stderr, "nts: uncaught RangeError: %s\n", message);
  exit(1);
}

__attribute__((always_inline)) void nts_stack_check_or_exit(void) {
  uintptr_t sp = NTS_STACK_POINTER();
  if (__builtin_expect(sp <= nts_stack_limit, 0)) {
    nts_stack_overflow_exit();
  }
}

#if defined(NTS_PROVIDER_RC) && NTS_POISON
static _Thread_local const NtsRegion *nts_detaching_from;

static void nts_detach_check(NtsHeader *child) {
  if (nts_region_owns(nts_detaching_from, child)) {
    fprintf(stderr, "nts: a detached object refers into its region\n");
    abort();
  }
}
#endif

#if defined(NTS_PROVIDER_RC)
static void nts_detach_retain(NtsHeader *child) { nts_retain(child); }
#endif

/* The thrown stack-overflow error, moved out of the call region it was bumped
 * from: the throw carries it past that region's reset. Borrows `object` and
 * answers an owned one -- `object` itself, retained, when no active region
 * made it. A shallow copy, so everything `object` refers to must already live
 * outside the region; the compiler emits this only for the error it has just
 * filled with immortal strings (`hir::stack_checks`), and the region pass
 * accepts no other. */
NtsHeader *nts_region_detach(NtsHeader *object) {
#if defined(NTS_PROVIDER_RC)
  NtsRegion *region = nts_env->region;
  if (!region || !nts_region_owns(region, object)) {
    nts_retain(object);
    return object;
  }
  const NtsDescriptor *descriptor = object->descriptor;
#if NTS_POISON
  nts_detaching_from = region;
  descriptor->trace_fields(object, nts_detach_check);
#endif
  nts_region_window_close(region);
  nts_env->region = NULL;
  NtsHeader *copy = nts_object_new(descriptor);
  nts_env->region = region;
  nts_region_window_open(region);
  memcpy((unsigned char *)copy + sizeof(NtsHeader),
         (const unsigned char *)object + sizeof(NtsHeader),
         descriptor->size - sizeof(NtsHeader));
  descriptor->trace_fields(copy, nts_detach_retain);
  return copy;
#else
  return object;
#endif
}

void nts_process_start(void) {
#if defined(__GLIBC__)
  mallopt(M_MMAP_THRESHOLD, NTS_HEAP_BLOCK_LIMIT);
  mallopt(M_TOP_PAD, NTS_HEAP_TOP_KEPT);
#endif
#if !defined(_WIN32)
  nts_name_stack_overflow();
#endif
}
