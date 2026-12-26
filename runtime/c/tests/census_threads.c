/* The census counts storage made and given back on every thread.
 *
 * A platform host allocates off the program's thread: a completion posted from
 * a worker grows libuv's foreign queue, a block or delegate called elsewhere
 * copies its arguments, and a COM object ends on whichever thread drops it.
 * Each of those reaches the census's one table, so this suite has four threads
 * and the main one make, grow and free storage at once, and mutate the census
 * through a frame slot too, under ThreadSanitizer.
 *
 * Every number is exact. Without the census lock, ThreadSanitizer reports the
 * race and lost updates leave the counts wrong; a re-entered or foreign-held
 * lock stops the run by name.
 *
 * The census writes its counters at exit, so the work runs in a child, and
 * the parent reads what the child wrote. */
#define _POSIX_C_SOURCE 200809L

#include "nts_runtime.h"
#include "nts_runtime_storage.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

/* An instrumented program supplies its site count; this one has none, so every
 * byte is unattributed. */
const uint32_t nts_census_program_site_count = 0;

enum { THREADS = 4, ROUNDS = 2000, GROWN = 65536, SCRATCH = 32, FRAME = 64 };

static int failures;
static void check(const char *what, bool ok) {
  printf("%s %s\n", ok ? "ok" : "FAIL", what);
  failures += !ok;
}

/* One round: runtime-owned storage that grows far enough to move, scratch
 * made the way an operation makes it, and both given back. */
static void *rounds(void *unused) {
  (void)unused;
  for (int round = 0; round < ROUNDS; round++) {
    unsigned char *kept = nts_storage_runtime_alloc(16);
    kept[0] = (unsigned char)round;
    kept = nts_storage_runtime_resize(kept, GROWN);
    kept[GROWN - 1] = kept[0];
    unsigned char *scratch = nts_storage_alloc(SCRATCH);
    scratch[SCRATCH - 1] = kept[GROWN - 1];
    nts_storage_free(scratch);
    nts_storage_free(kept);
  }
  return NULL;
}

static void *frames(void *unused) {
  (void)unused;
  unsigned char slot = 0;
  for (int round = 0; round < ROUNDS; round++) {
    nts_census_frame(&slot, 0, FRAME, 1);
    nts_census_frame(&slot, 0, FRAME, 0);
  }
  return NULL;
}

static void work(void) {
  pthread_t threads[THREADS];
  for (int at = 0; at < THREADS; at++) {
    if (pthread_create(&threads[at], NULL, rounds, NULL) != 0) {
      exit(3);
    }
  }
  pthread_t framer;
  if (pthread_create(&framer, NULL, frames, NULL) != 0) {
    exit(3);
  }
  rounds(NULL);
  for (int at = 0; at < THREADS; at++) {
    pthread_join(threads[at], NULL);
  }
  pthread_join(framer, NULL);
}

/* The decimal string the census wrote for `field` inside `row`. */
static unsigned long long field(const char *text, const char *row,
                                const char *field) {
  char key[64];
  snprintf(key, sizeof key, "\"%s\":{", row);
  const char *at = strstr(text, key);
  if (!at) {
    return ~0ull;
  }
  snprintf(key, sizeof key, "\"%s\":\"", field);
  at = strstr(at, key);
  return at ? strtoull(at + strlen(key), NULL, 10) : ~0ull;
}

int main(int argc, char **argv) {
  (void)argc;
  char path[4096];
  snprintf(path, sizeof path, "%s.census.json", argv[0]);
  pid_t child = fork();
  if (child == 0) {
    setenv("NTS_MEMORY_CENSUS_OUTPUT", path, 1);
    work();
    exit(0);
  }
  int status = 0;
  check("the child ran every thread to the end",
        child > 0 && waitpid(child, &status, 0) == child && WIFEXITED(status) &&
            WEXITSTATUS(status) == 0);
  FILE *file = fopen(path, "r");
  static char text[1 << 16];
  size_t read = file ? fread(text, 1, sizeof text - 1, file) : 0;
  text[read] = 0;
  if (file) {
    fclose(file);
    remove(path);
  }
  check("the census wrote its counters", read > 0);

  const unsigned long long workers = THREADS + 1;
  const unsigned long long made = workers * ROUNDS * 2 + ROUNDS;
  const unsigned long long bytes =
      workers * ROUNDS * (GROWN + SCRATCH) + (unsigned long long)ROUNDS * FRAME;
  check("every allocation and frame is one count",
        field(text, "unattributed", "allocations") == made);
  check("every byte made and grown is counted",
        field(text, "unattributed", "allocated_bytes") == bytes);
  check("everything given back on any thread returns to zero",
        field(text, "unattributed", "live_bytes") == 0 &&
            field(text, "unattributed", "reserved_bytes") == 0);
  check("the total is the unattributed row",
        field(text, "total", "allocations") == made &&
            field(text, "total", "allocated_bytes") == bytes &&
            field(text, "total", "live_bytes") == 0);
  return failures ? 1 : 0;
}
