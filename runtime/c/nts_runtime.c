/* The Native TypeScript C runtime: the half that allocates or is too large to
 * inline. See nts_runtime.h for why this is a translation unit rather than text
 * pasted into every generated file.
 *
 * The system headers a runtime needs -- <stdio.h>, <stdlib.h>, <string.h> --
 * are confined here. That is the point: a generated file no longer picks up the
 * hundreds of names they declare, so a TypeScript `function div()` no longer
 * collides with C's.
 */

/* pthread_getattr_np supplies the running thread's stack mapping on Linux. */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE
#endif

/* Before any system header, which is what a feature-test macro requires: the
 * stack-overflow handler's `sigaction` and `getrlimit` are POSIX, which strict
 * ISO C does not declare, and the differential compiles with `-std=c11`. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
/* XSI on top: the stack-overflow handler's `sigaltstack` and `SA_ONSTACK`
 * are not in the POSIX base. */
#ifndef _XOPEN_SOURCE
#define _XOPEN_SOURCE 700
#endif

#include "nts_runtime_storage.h"

#if !defined(_WIN32)
#include <locale.h>
#include <pthread.h>
#include <signal.h>
#include <sys/resource.h>
#include <unistd.h>
#endif

/* An embedding translation unit can have included glibc headers before this
 * file, which has already fixed the set of declared extensions. */
#if defined(__GLIBC__) && !defined(__USE_GNU)
extern int pthread_getattr_np(pthread_t, pthread_attr_t *);
#endif
/* `_NSGetExecutablePath`, for `process.execPath` (`nts_command_line_argv`). */
#if defined(__APPLE__)
#include <mach-o/dyld.h>
#endif

/* The `getrandom` system call, for the process's hash key
 * (`nts_hash_key_draw`). Called by number: glibc declares its wrapper only
 * from 2.25, and a Linux target may link an older one. `syscall` is declared
 * here as every Linux libc defines it, because its header declares it only
 * under feature macros that a program including this file after its own
 * headers may not have set. */
#if defined(__linux__)
#include <sys/syscall.h>
long syscall(long number, ...);
#endif

#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
/* The JSON escape kernel's vectors (`nts_json_scan_narrow`). */
#if defined(__AVX2__) || defined(__SSE2__)
#include <immintrin.h>
#endif
/* `_aligned_malloc` for element blocks on Windows; glibc's `mallopt`, which
 * keeps the top of its heap (`NTS_HEAP_TOP_KEPT`). */
#if defined(_WIN32) || defined(__GLIBC__)
#include <malloc.h>
#endif

/* Everything below is the product's own (`NTS_RUNTIME_SYMBOLS_BEGIN` in
 * nts_runtime.h): the runtime's definitions, its undeclared helpers and the
 * vendored zmij and ffc. A header declaring an external symbol is included
 * above this line, never below it. Windows' own headers further down are the
 * exception the macro allows: it is empty there. */
NTS_RUNTIME_SYMBOLS_BEGIN

void nts_hresult_clear(int32_t status, void *slot, size_t size) {
  if (status < 0) {
    memset(slot, 0, size);
  }
}

/* Vendored code is held to upstream's warning standard, not ours, and the
 * pragmas are pushed and popped around it so that everything below is still
 * compiled with all of them on. `runtime_checkpoint` builds with `-Werror
 * -Wunused-parameter`, which upstream code need not pass. */
#if defined(__clang__) || defined(__GNUC__)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-parameter"
#pragma GCC diagnostic ignored "-Wsign-compare"
#pragma GCC diagnostic ignored "-Wunused-function"
#pragma GCC diagnostic ignored "-Wunused-but-set-variable"
#pragma GCC diagnostic ignored "-Wmissing-field-initializers"
#pragma GCC diagnostic ignored "-Wimplicit-fallthrough"
#pragma GCC diagnostic ignored "-Wconversion"
#pragma GCC diagnostic ignored "-Wshadow"
#pragma GCC diagnostic ignored "-Wcast-qual"
#pragma GCC diagnostic ignored "-Wunused-macros"
#pragma GCC diagnostic ignored "-Wfloat-equal"
#endif
/* **A program built for a CPU it is not running on says so, first.**
 *
 * Native x86-64 code is built for x86-64-v3 by default -- AVX2, BMI2 and FMA:
 * Intel from Haswell (2013), AMD from Zen (2017) -- the user's decision of
 * 2026-10-22, worth 1.15-3x on six benchmark rows. On an older CPU the first
 * AVX2 instruction would be a SIGILL somewhere arbitrary. This runs before
 * anything else the program does (the earliest constructor priority), is
 * itself compiled for the baseline (`target("arch=x86-64")`), and turns that
 * crash into a sentence naming the fix. A target built with
 * `cpu: "baseline"` defines no `__AVX2__`, and carries none of this. */
#if defined(__x86_64__) && defined(__AVX2__)
__attribute__((constructor(101), target("arch=x86-64"))) static void
nts_require_the_cpu_it_was_built_for(void) {
  __builtin_cpu_init();
  if (__builtin_cpu_supports("avx2") && __builtin_cpu_supports("bmi2") &&
      __builtin_cpu_supports("fma")) {
    return;
  }
  fputs("nts: this program was built for x86-64-v3 (AVX2, BMI2 and FMA: Intel "
        "Haswell and AMD Zen onwards), and this CPU lacks it.\n"
        "nts: rebuild it with `cpu: \"baseline\"` on its target in "
        "nts.config.ts to run here.\n",
        stderr);
  _Exit(1);
}
#endif

/* The shortest round-trip digits of a double (`nts_number_digits`): zmij,
 * vendored unedited (`zmij/README.md`). GNU's `asm`, which `-std=c11` does not
 * have, is mapped for its include rather than that tree edited.
 *
 * Included rather than compiled beside, and that is deliberate: several places
 * build a program and each names its `.c` files explicitly. A second
 * translation unit would need all of them to agree; a header-style include
 * needs none of them to change, and the file is emitted into a `zmij/`
 * subdirectory of the output so this path resolves the same whether the
 * runtime is compiled from `runtime/c` or from an emitted directory.
 *
 * clang-tidy flags including a `.c`, and it is right to: it usually means
 * somebody meant the header. Here it is the point, so the check is suppressed
 * at the line with the reason above it rather than turned off.
 *
 * **Its source is the one include outside the symbol region.** zmij.c takes
 * <assert.h>, which declares again on every inclusion, so inside the region
 * glibc's `__assert_fail` became hidden and the link failed (`hidden symbol
 * '__assert_fail' isn't defined`). Its API header is declared inside instead,
 * and a definition takes the visibility of its earlier declaration, so its
 * exported functions are still the product's own. */
#include "zmij/zmij-c.h"
NTS_RUNTIME_SYMBOLS_END
#define asm __asm__
/* NOLINTNEXTLINE(bugprone-suspicious-include) */
#include "zmij/zmij.c"
#undef asm
NTS_RUNTIME_SYMBOLS_BEGIN
/* Decimal text to the nearest double (`nts_decimal_value`): ffc.h, a C99 port
 * of fast_float, vendored unedited (`ffc/README.md`). Exact -- Eisel-Lemire,
 * with fast_float's own slow path for what that cannot decide -- and blind to
 * the C library's locale, which `strtod` was not. The runtime never changes
 * the rounding mode, so `FFC_ROUNDS_TO_NEAREST` drops the check for it. */
#define FFC_IMPL
#define FFC_ROUNDS_TO_NEAREST
#include "ffc/ffc.h"
#if defined(__clang__) || defined(__GNUC__)
#pragma GCC diagnostic pop
#endif

/* Keep the fragments in declaration order. */
// clang-format off
#define NTS_RUNTIME_ROOT
#include "nts_runtime_part_environment.h"
#include "nts_runtime_part_object_descriptors.h"
#include "nts_runtime_part_allocation.h"
#include "nts_runtime_part_object_storage.h"
#include "nts_runtime_part_value_equality.h"
#include "nts_runtime_part_bigint.h"
#include "nts_runtime_part_foreign_handles.h"
#include "nts_runtime_part_collection.h"
#include "nts_runtime_part_exceptions.h"
#include "nts_runtime_part_callbacks.h"
#include "nts_runtime_part_diagnostics.h"
#include "nts_runtime_part_array_storage.h"
#include "nts_runtime_part_strings.h"
#include "nts_runtime_part_json_quote.h"
#include "nts_runtime_part_array_fill.h"
#include "nts_runtime_part_inline_helpers.h"
#include "nts_runtime_part_array_join.h"
#include "nts_runtime_part_object_dispatch.h"
#include "nts_runtime_part_array_methods.h"
#include "nts_runtime_part_numbers.h"
#include "nts_runtime_part_value_text.h"
#include "nts_runtime_part_utf8.h"
#include "nts_runtime_part_console.h"
#include "nts_runtime_part_native_bridge.h"
#include "nts_runtime_part_number_parsing.h"
#include "nts_runtime_part_uri.h"
#include "nts_runtime_part_string_methods.h"
#include "nts_runtime_part_map_layout.h"
#include "nts_runtime_part_string_hash.h"
#include "nts_runtime_part_map_keys.h"
#include "nts_runtime_part_date.h"
#include "nts_runtime_part_regexp.h"
#include "nts_runtime_part_buffers.h"
#include "nts_runtime_part_typed_arrays.h"
#include "nts_runtime_part_symbols.h"
#include "nts_runtime_part_maps.h"
#include "nts_runtime_part_string_iteration.h"
#include "nts_runtime_part_checkpoint.h"
#include "nts_runtime_part_stack.h"
#include "nts_runtime_part_process_host.h"
#include "nts_runtime_part_locale.h"
#include "nts_runtime_part_promises.h"
#include "nts_runtime_part_timers.h"
#undef NTS_RUNTIME_ROOT
// clang-format on

NTS_RUNTIME_SYMBOLS_END
