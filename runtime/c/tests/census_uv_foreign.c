/* The census counts the libuv host's foreign queue: grown on the thread that
 * posts, freed on the loop's owner.
 *
 * A worker posts twenty completions through `nts_post_from_any_thread` while
 * the owner allocates and frees through the census at the same time. The
 * queue grows on the worker past its first sixteen entries (384 bytes, then
 * 768), and the owner's run takes the whole batch and frees it. The control
 * posts nothing and is otherwise the same run, so the difference between the
 * two unattributed rows is the queue alone: two allocations and 1,152 bytes,
 * every one of them given back.
 *
 * The census writes its counters at exit, so each arm runs in a child and the
 * parent reads what it wrote. */
/* The bundled libuv's flags set their own. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif

#include "nts_runtime_storage.h"
#include "nts_uv_host.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

/* An instrumented program supplies its site count; this one has none, so every
 * byte is unattributed. */
const uint32_t nts_census_program_site_count = 0;

enum { POSTS = 20, ROUNDS = 2000 };

static int failures;
static void check(const char *what, bool ok) {
  printf("%s %s\n", ok ? "ok" : "FAIL", what);
  failures += !ok;
}

static int ran;
static void count(void *state) {
  (void)state;
  ran++;
}

static void *post(void *posts) {
  for (intptr_t at = 0; at < (intptr_t)posts; at++) {
    nts_post_from_any_thread((NtsTask){count, 0, 0});
  }
  return NULL;
}

static void work(intptr_t posts) {
  nts_process_start();
  nts_uv_host_install(NULL);
  pthread_t worker;
  if (pthread_create(&worker, NULL, post, (void *)posts) != 0) {
    exit(3);
  }
  /* The owner's own census traffic, at the same time as the posts. */
  for (int round = 0; round < ROUNDS; round++) {
    nts_storage_free(nts_storage_runtime_alloc(64));
  }
  pthread_join(worker, NULL);
  nts_uv_host_run();
  nts_uv_host_shutdown();
  exit(ran == posts ? 0 : 4);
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

/* One arm in a child; its unattributed row, or false. */
static bool arm(const char *self, intptr_t posts, unsigned long long row[3]) {
  char path[4096];
  snprintf(path, sizeof path, "%s.%d.census.json", self, (int)posts);
  /* The child would print what this one has buffered a second time. */
  fflush(stdout);
  pid_t child = fork();
  if (child == 0) {
    setenv("NTS_MEMORY_CENSUS_OUTPUT", path, 1);
    work(posts);
  }
  int status = 0;
  bool ended = child > 0 && waitpid(child, &status, 0) == child &&
               WIFEXITED(status) && WEXITSTATUS(status) == 0;
  FILE *file = fopen(path, "r");
  static char text[1 << 16];
  size_t read = file ? fread(text, 1, sizeof text - 1, file) : 0;
  text[read] = 0;
  if (file) {
    fclose(file);
    remove(path);
  }
  row[0] = field(text, "unattributed", "allocations");
  row[1] = field(text, "unattributed", "allocated_bytes");
  row[2] = field(text, "unattributed", "live_bytes");
  return ended && read > 0;
}

int main(int argc, char **argv) {
  (void)argc;
  unsigned long long control[3], posted[3];
  check("the control ran and wrote its counters", arm(argv[0], 0, control));
  check("every post ran and the counters were written",
        arm(argv[0], POSTS, posted));
  check("the queue's two buffers are two allocations",
        posted[0] - control[0] == 2);
  check("the queue's 384 and 768 bytes are counted",
        posted[1] - control[1] == 384 + 768);
  check("the queue is given back on the owner", posted[2] == control[2]);
  return failures ? 1 : 0;
}
