/* Every table hash is keyed by the process key (`docs/foundations/hashing.md`).
 *
 * In one process, under whatever key it drew: equal strings of both widths
 * hash alike, a literal hashes like a fresh equal string and keeps that hash
 * in its word of the static-string hash table, as does the runtime's own
 * static string, neither written itself, even from the first code a program
 * can run; a typed table and an erased one agree on every key, and a
 * bigint's halves keep their order. Across
 * processes, which this suite starts from itself: two draws differ, one
 * `NTS_HASH_KEY` repeats, a malformed one is refused, and a process the
 * system denies randomness says so and stops rather than running unkeyed. */
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

#if defined(__linux__)
#include <linux/audit.h>
#include <linux/filter.h>
#include <linux/seccomp.h>
#include <stddef.h>
#include <sys/prctl.h>
#include <sys/syscall.h>
#endif

#include "nts_runtime.h"

static int failures;

static void ok(const char *what, int holds) {
  printf("%s %s\n", holds ? "ok" : "FAIL", what);
  failures += !holds;
}

static NtsString *text(const char *bytes) {
  return nts_string_from_utf8(bytes, strlen(bytes));
}

static NtsValue string_value(NtsString *s) {
  return nts_value_of_reference(s, NTS_TAG_STRING);
}

/* The hash a fresh table keeps for `key`, by the kind it is written with. */
static NTS_MAP_HASH_TYPE stored_hash(NtsValue key, uint32_t kind) {
  NtsMap *map = nts_map_new(kind);
  map = nts_map_set(map, key, nts_value_of_undefined(), kind);
  const NTS_MAP_HASH_TYPE hash = map->hashes[map->used - 1u];
  nts_release(&map->header);
  return hash;
}

/* What the compilers emit for a literal: constant data whose hash word is its
 * index into the static-string hash table, after the runtime's own words. */
#define LITERAL(name, slot, bytes)                                             \
  static const struct {                                                        \
    NtsHeader header;                                                          \
    const void *data;                                                          \
    uint32_t hash;                                                             \
    unsigned char units[sizeof(bytes)];                                        \
  } name = {                                                                   \
      {&nts_desc_string1, NTS_IMMORTAL,                                        \
       NTS_STRING_STATIC | NTS_STRING_TERMINATED | NTS_STRING_CONTENT_FACTS,   \
       sizeof(bytes) - 1u},                                                    \
      (name).units,                                                            \
      NTS_RUNTIME_STATIC_STRINGS + (slot),                                     \
      bytes}

LITERAL(early_literal, 0u, "hashed before main");
LITERAL(word_literal, 1u, "keyed");
LITERAL(raced_literal, 2u, "raced on two threads");
#define LITERALS 3u
static uint32_t static_hashes[NTS_RUNTIME_STATIC_STRINGS + LITERALS];
#define TABLE_WORD(slot)                                                       \
  nts_hash_word_load(&static_hashes[NTS_RUNTIME_STATIC_STRINGS + (slot)])

#define STRING(literal) ((NtsString *)(const void *)&(literal).header)

/* A program whose constructors run before the runtime's own, as a Mach-O
 * consumer's link can order them (a priority orders constructors there only
 * within one object): here at 101, before the runtime's process key (102) on
 * every format. Its start comes first, as the compilers emit it, and must
 * draw the key itself; its first code then hashes a literal at once, and the
 * runtime's own constructor, after it, must keep that key. */
static uint32_t early_hash;
/* A relaunched process can instead reach a hash with only part of that state,
 * which `NTS_POISON` refuses by name: a number hashed before any start
 * (`NTS_HASH_KEYS_EARLY=none`), or a literal hashed after a start that drew
 * the key and installed no table (`=key-only`), which is half of a product
 * with literals. */
__attribute__((constructor(101))) static void program_loads(void) {
  const char *early = getenv("NTS_HASH_KEYS_EARLY");
  if (early && strcmp(early, "none") == 0) {
    (void)stored_hash(nts_value_of_number(19), NTS_KEY_NUMBER);
  } else if (early && strcmp(early, "key-only") == 0) {
    nts_program_start(NULL, 0);
    (void)stored_hash(string_value(STRING(early_literal)), NTS_KEY_STRING);
  }
  nts_program_start(static_hashes, NTS_RUNTIME_STATIC_STRINGS + LITERALS);
  early_hash = stored_hash(string_value(STRING(early_literal)), NTS_KEY_STRING);
}

static void both_widths_hash_alike(void) {
  /* A two-byte string holding only Latin-1 units: a slice of a wide one,
   * long enough to be a slice rather than a copy. */
  NtsString *wide_source = text("a key long enough to slice\xe4\xb8\x96");
  NtsString *wide = nts_str_slice(wide_source, 0, 26);
  NtsString *narrow = text("a key long enough to slice");
  NtsString *other = text("a key long enough to slicf");
  ok("the wide arm is two-byte and the narrow arm one-byte",
     (wide->flags & NTS_TWO_BYTE) != 0 && (narrow->flags & NTS_TWO_BYTE) == 0);
  ok("equal strings of both widths hash alike",
     stored_hash(string_value(wide), NTS_KEY_STRING) ==
         stored_hash(string_value(narrow), NTS_KEY_STRING));
  ok("a different string hashes apart",
     stored_hash(string_value(other), NTS_KEY_STRING) !=
         stored_hash(string_value(narrow), NTS_KEY_STRING));
  nts_release(wide);
  nts_release(wide_source);
  nts_release(narrow);
  nts_release(other);
}

static void check_substring_key(const char *label, NtsString *source,
                                double from, double to, NtsString *expected) {
  NtsString *made = nts_str_substring(source, from, to);
  NtsMap *map = nts_map_new(NTS_KEY_ERASED);
  nts_map_set(map, string_value(expected), nts_value_of_number(19),
              NTS_KEY_ERASED);
  const uint64_t range = nts_str_substring_range(source, from, to);
  const NTS_MAP_HASH_TYPE hash = nts_str_substring_hash(source, range);
  /* The string hash already has the high bit set, so the hash column holds
   * exactly what nts_hash_string returned for the independently built key. */
  const NTS_MAP_HASH_TYPE materialized_hash =
      stored_hash(string_value(made), NTS_KEY_STRING);
  const size_t before = nts_counted_allocations();
  const bool matches = nts_map_has_substring(map, source, range);
  const NtsValue result = nts_map_get_substring(map, source, range);
  assert(nts_counted_allocations() == before);
  NtsMap *copy = nts_map_new(NTS_KEY_STRING);
  const uint64_t miss = nts_map_entry_substring(copy, source, range, hash);
  nts_map_entry_set_substring(copy, miss, source, range, result, hash);
  NtsString *key = (NtsString *)nts_value_reference(copy->keys[0]);
  ok(label, matches && nts_string_eq(made, expected) &&
                nts_string_eq(key, made) && hash == materialized_hash &&
                hash == stored_hash(string_value(key), NTS_KEY_STRING) &&
                hash == map->hashes[0] && hash == copy->hashes[0] &&
                nts_value_tag(result) == NTS_TAG_NUMBER &&
                nts_value_number(result) == 19);
  nts_release(&copy->header);
  nts_release(&map->header);
  nts_release(made);
}

static void substring_keys_use_the_string_hash(void) {
  NtsString *narrow = text("!a key long enough to slice?");
  NtsString *wide = text("!a key long enough to slice\xe4\xb8\x96");
  NtsString *narrow_key = text("a key long enough to slice");
  NtsString *wide_key = nts_str_substring(wide, 1, 27);
  assert((wide_key->flags & NTS_TWO_BYTE) != 0);
  assert((narrow_key->flags & NTS_TWO_BYTE) == 0);
  check_substring_key("narrow range, wide key", narrow, 1, 27, wide_key);
  check_substring_key("wide range, narrow key", wide, 27, 1, narrow_key);
  NtsString *latin = text("!\xc3\xa9?");
  NtsString *accent = text("\xc3\xa9");
  check_substring_key("one-byte non-ASCII range", latin, 1.9, 2.1, accent);
  NtsString *astral = text("A\xf0\x9f\x98\x80Z");
  NtsString *high = nts_string_from_char_code_into(NULL, 0xD83D);
  NtsString *low = nts_string_from_char_code_into(NULL, 0xDE00);
  NtsString *empty = text("");
  check_substring_key("range ending inside a surrogate pair", astral, 1, 2,
                      high);
  check_substring_key("range starting inside a surrogate pair", astral, 2, 3,
                      low);
  check_substring_key("empty wide range", astral, 2, 2, empty);
  check_substring_key("empty narrow range", latin, -9, 0, empty);
  check_substring_key("whole wide range", astral, 0, astral->length, astral);
  check_substring_key("whole Latin-1 range", latin, 0, latin->length, latin);
  nts_release(empty);
  nts_release(low);
  nts_release(high);
  nts_release(astral);
  nts_release(accent);
  nts_release(latin);
  nts_release(wide_key);
  nts_release(narrow_key);
  nts_release(wide);
  nts_release(narrow);
}

static void substring_entries_keep_owned_keys(void) {
  NtsString *source = text("!a key long enough to slice?");
  NtsString *same_key = text("a key long enough to slice");
  NtsString *other = text("different key");
  const uint64_t range = nts_str_substring_range(source, 1, 27);
  const NTS_MAP_HASH_TYPE hash = nts_str_substring_hash(source, range);
  NtsMap *map = nts_map_new_f64(NTS_KEY_STRING);
  nts_map_set_f64(map, string_value(other), 1, NTS_KEY_STRING);
  for (uint32_t i = 0; map->used < map->capacity; i++) {
    NtsString *filler = nts_string_from_char_code_into(NULL, i);
    nts_map_set_f64(map, string_value(filler), 0, NTS_KEY_STRING);
    nts_release(filler);
  }
  const uint32_t capacity = map->capacity;
  const uint64_t miss = nts_map_entry_substring(map, source, range, hash);
  assert(
      !nts_map_entry_get_substring_f64(map, miss, source, range, hash).defined);
  nts_map_entry_set_substring_f64(map, miss, source, range, 21, hash);
  const uint64_t hit = nts_map_entry_substring(map, source, range, hash);
  NtsOptionalF64 found =
      nts_map_entry_get_substring_f64(map, hit, source, range, hash);
  ok("a range miss finds an insertion slot after growth",
     map->capacity > capacity && found.defined && found.payload == 21 &&
         map->hashes[capacity] == hash);
  const NtsOptionalF64 stale =
      nts_map_entry_get_substring_f64(map, miss, source, range, hash);
  ok("a stale range read agrees with a current entry",
     stale.defined == found.defined && stale.payload == found.payload);
  const void *stored = nts_value_reference(map->keys[capacity]);
  size_t before = nts_counted_allocations();
  nts_map_entry_set_substring_f64(map, miss, source, range, 22, hash);
  found = nts_map_entry_get_substring_f64(map, hit, source, range, hash);
  ok("a stale range write to a present key allocates nothing",
     found.defined && found.payload == 22 &&
         stored == nts_value_reference(map->keys[capacity]) &&
         nts_counted_allocations() == before);
  assert(nts_map_delete(map, string_value(same_key), NTS_KEY_STRING));
  const uint64_t stale_miss = nts_map_entry_substring(map, source, range, hash);
  NtsString *intervening = text("intervening key");
  nts_map_set_f64(map, string_value(intervening), 1, NTS_KEY_STRING);
  nts_release(intervening);
  before = nts_counted_allocations();
  nts_map_entry_set_substring_f64(map, stale_miss, source, range, 23, hash);
  assert(nts_counted_allocations() == before + 1);
  /* An owned key's units are still present after the source is poisoned and
   * released. This source is mutable storage local to this control. */
  memset(NTS_ELEMENTS(source, unsigned char), 0xA5, source->length);
  nts_release(source);
  found = nts_map_get_f64(map, string_value(same_key), NTS_KEY_STRING);
  ok("a stale range miss inserts a key with independent units",
     found.defined && found.payload == 23);
  nts_release(other);
  nts_release(same_key);
  nts_release(&map->header);
}

static void a_literal_hashes_lazily_into_its_table_word(void) {
  NtsString *early = text("hashed before main");
  ok("a literal hashed before main hashes like a fresh equal string",
     early_hash == stored_hash(string_value(early), NTS_KEY_STRING) &&
         TABLE_WORD(0) == nts_str_word(early));
  nts_release(early);
  NtsString *literal = STRING(word_literal);
  const uint32_t flags = literal->flags;
  ok("a literal starts unhashed", TABLE_WORD(1) == 0u);
  NtsString *fresh = text("keyed");
  const uint32_t fresh_hash = stored_hash(string_value(fresh), NTS_KEY_STRING);
  const uint32_t literal_hash =
      stored_hash(string_value(literal), NTS_KEY_STRING);
  ok("a literal hashes like a fresh equal string", literal_hash == fresh_hash);
  ok("and keeps that hash in its word of the table",
     TABLE_WORD(1) == nts_str_word(fresh) &&
         (TABLE_WORD(1) & NTS_STRING_HASH_KEPT) != 0);
  ok("without a write to itself",
     literal->flags == flags &&
         nts_str_word(literal) == NTS_RUNTIME_STATIC_STRINGS + 1u &&
         TABLE_WORD(2) == 0u);
  ok("and hashes the same from its kept word",
     stored_hash(string_value(literal), NTS_KEY_STRING) == literal_hash);
  /* A one-unit slice is the runtime's own static string for that unit. */
  NtsString *owned_source = text("owned");
  NtsString *owned = nts_str_slice(owned_source, 0, 1);
  NtsString *owned_fresh = text("o");
  const uint32_t owned_flags = owned->flags;
  ok("the runtime's own static string indexes the table's head, unhashed",
     (owned_flags & NTS_STRING_STATIC) != 0 && nts_str_word(owned) == 'o' &&
         nts_hash_word_load(&static_hashes['o']) == 0u);
  ok("and keeps the hash a fresh equal string has in its word of the table",
     stored_hash(string_value(owned), NTS_KEY_STRING) ==
             stored_hash(string_value(owned_fresh), NTS_KEY_STRING) &&
         nts_hash_word_load(&static_hashes['o']) == nts_str_word(owned_fresh) &&
         owned->flags == owned_flags && nts_str_word(owned) == 'o');
  nts_release(owned_fresh);
  nts_release(owned);
  nts_release(owned_source);
  nts_release(fresh);
}

static void typed_and_erased_tables_agree(void) {
  NtsString *s = text("both");
  NtsHeader *object = (NtsHeader *)nts_map_new(NTS_KEY_ERASED);
  NtsSymbol *symbol = nts_symbol_new(NULL);
  const struct {
    const char *what;
    NtsValue key;
    uint32_t kind;
  } keys[] = {
      {"a string", string_value(s), NTS_KEY_STRING},
      {"a number", nts_value_of_number(1.5), NTS_KEY_NUMBER},
      {"a reference", nts_value_of_reference(object, NTS_TAG_OBJECT),
       NTS_KEY_REFERENCE},
      {"a symbol", nts_value_of_reference((NtsHeader *)symbol, NTS_TAG_SYMBOL),
       NTS_KEY_SYMBOL},
  };
  for (size_t at = 0; at < sizeof keys / sizeof *keys; at++) {
    char what[96];
    snprintf(what, sizeof what,
             "%s hashes alike in a typed and an erased table", keys[at].what);
    ok(what, stored_hash(keys[at].key, keys[at].kind) ==
                 stored_hash(keys[at].key, NTS_KEY_ERASED));
  }
  ok("-0 and +0 are one key",
     stored_hash(nts_value_of_number(-0.0), NTS_KEY_NUMBER) ==
         stored_hash(nts_value_of_number(0.0), NTS_KEY_NUMBER));
  NtsString *three = text("3");
  ok("the number 3 and the string \"3\" hash apart",
     stored_hash(nts_value_of_number(3), NTS_KEY_ERASED) !=
         stored_hash(string_value(three), NTS_KEY_ERASED));
  nts_release(three);
  ok("null and undefined hash apart",
     stored_hash(nts_value_of_null(), NTS_KEY_ERASED) !=
         stored_hash(nts_value_of_undefined(), NTS_KEY_ERASED));

  /* Widening keeps every entry's hash, so the keys written before it are
   * still found after it (`NTS_POISON` checks each hash as it widens). */
  NtsMap *map = nts_map_new(NTS_KEY_STRING);
  map =
      nts_map_set(map, string_value(s), nts_value_of_number(1), NTS_KEY_STRING);
  map = nts_map_set(map, nts_value_of_number(2), nts_value_of_number(2),
                    NTS_KEY_ERASED);
  NtsString *again = text("both");
  ok("a key written before a table widens is found after",
     nts_map_has(map, string_value(again), NTS_KEY_ERASED) &&
         nts_map_has(map, nts_value_of_number(2), NTS_KEY_ERASED));
  nts_release(again);
  nts_release(&map->header);
  nts_release(s);
  nts_release(object);
  nts_release((NtsHeader *)symbol);
}

static uint32_t bigint_hash(unsigned __int128 value) {
  NtsBigIntBox *box = nts_bigint_box((__int128)value);
  const uint32_t hash = stored_hash(
      nts_value_of_reference(&box->header, NTS_TAG_BIGINT), NTS_KEY_ERASED);
  nts_release(&box->header);
  return hash;
}

static void a_bigint_hashes_in_order(void) {
  const unsigned __int128 low = 0x0123456789abcdefULL;
  const unsigned __int128 high = 0xfedcba9876543210ULL;
  ok("a bigint's halves keep their order",
     bigint_hash(high << 64 | low) != bigint_hash(low << 64 | high));
  ok("equal halves do not cancel",
     bigint_hash(low << 64 | low) != bigint_hash(0) &&
         bigint_hash(high << 64 | high) != bigint_hash(low << 64 | low));
}

/* Two threads hash one literal at once: both see one word, and a race
 * detector sees two relaxed atomic stores of the same bits. Each thread reads
 * its own table, made before either starts. They start together at a gate
 * each one passes once both have arrived: POSIX barriers are optional, and
 * Apple's C library has none. */
struct race {
  atomic_int *arrived;
  NtsMap *map;
  bool found;
};

static void *race_one(void *argument) {
  struct race *race = argument;
  atomic_fetch_add(race->arrived, 1);
  while (atomic_load(race->arrived) < 2) {
  }
  race->found = nts_map_has(race->map, string_value(STRING(raced_literal)),
                            NTS_KEY_STRING);
  return NULL;
}

static void a_literal_raced_on_two_threads_keeps_one_hash(void) {
  NtsString *equal = text("raced on two threads");
  const uint32_t expected = stored_hash(string_value(equal), NTS_KEY_STRING);
  atomic_int arrived = 0;
  struct race races[2];
  pthread_t threads[2];
  for (int at = 0; at < 2; at++) {
    races[at].arrived = &arrived;
    races[at].map =
        nts_map_set(nts_map_new(NTS_KEY_STRING), string_value(equal),
                    nts_value_of_undefined(), NTS_KEY_STRING);
    races[at].found = false;
  }
  for (int at = 0; at < 2; at++) {
    pthread_create(&threads[at], NULL, race_one, &races[at]);
  }
  for (int at = 0; at < 2; at++) {
    pthread_join(threads[at], NULL);
  }
  ok("a literal hashed on two threads at once is found by both",
     races[0].found && races[1].found);
  ok("and keeps the one hash its text has", TABLE_WORD(2) == expected);
  for (int at = 0; at < 2; at++) {
    nts_release(&races[at].map->header);
  }
  nts_release(equal);
}

/* --- across processes: this suite started again with `--print` ---------- */

/* This suite's own path, as it was started: what it starts again. */
static const char *self;

struct child {
  int status;
  char out[128];
  char err[256];
};

static void read_all(int fd, char *into, size_t cap) {
  size_t used = 0;
  for (;;) {
    const ssize_t got = read(fd, into + used, cap - 1u - used);
    if (got <= 0) {
      break;
    }
    used += (size_t)got;
  }
  into[used] = 0;
  close(fd);
}

#if defined(__linux__)
/* `getrandom` fails with ENOSYS, as on a kernel or a sandbox without it. */
static void deny_getrandom(void) {
  struct sock_filter filter[] = {
      BPF_STMT(BPF_LD | BPF_W | BPF_ABS, offsetof(struct seccomp_data, nr)),
      BPF_JUMP(BPF_JMP | BPF_JEQ | BPF_K, SYS_getrandom, 0, 1),
      BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | ENOSYS),
      BPF_STMT(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
  };
  struct sock_fprog program = {sizeof filter / sizeof *filter, filter};
  if (prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 ||
      prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &program) != 0) {
    perror("seccomp");
    _exit(97);
  }
}
#endif

static struct child run_child(const char *key, bool without_randomness,
                              const char *early) {
  struct child child = {0};
  int out[2], err[2];
  if (pipe(out) != 0 || pipe(err) != 0) {
    perror("pipe");
    exit(2);
  }
  const pid_t pid = fork();
  if (pid == 0) {
    dup2(out[1], 1);
    dup2(err[1], 2);
    close(out[0]);
    close(err[0]);
    if (key) {
      setenv("NTS_HASH_KEY", key, 1);
    } else {
      unsetenv("NTS_HASH_KEY");
    }
    if (without_randomness) {
#if defined(__linux__)
      deny_getrandom();
#endif
    }
    if (early) {
      setenv("NTS_HASH_KEYS_EARLY", early, 1);
      /* An arm that aborts on purpose leaves no core behind. */
      const struct rlimit none = {0, 0};
      setrlimit(RLIMIT_CORE, &none);
    } else {
      unsetenv("NTS_HASH_KEYS_EARLY");
    }
    char *const argv[] = {"hash_keys", "--print", NULL};
    execv(self, argv);
    _exit(98);
  }
  close(out[1]);
  close(err[1]);
  read_all(out[0], child.out, sizeof child.out);
  read_all(err[0], child.err, sizeof child.err);
  waitpid(pid, &child.status, 0);
  return child;
}

static bool exited(const struct child *child, int code) {
  return WIFEXITED(child->status) && WEXITSTATUS(child->status) == code;
}

static void each_process_draws_its_own_key(void) {
  const struct child a = run_child(NULL, false, NULL);
  const struct child b = run_child(NULL, false, NULL);
  ok("a process prints its hashes", exited(&a, 0) && a.out[0] != 0);
  ok("two processes draw different keys",
     exited(&b, 0) && strcmp(a.out, b.out) != 0);
  const struct child fixed = run_child("0123456789abcdef", false, NULL);
  const struct child again = run_child("0123456789ABCDEF", false, NULL);
  const struct child other = run_child("0123456789abcdee", false, NULL);
  ok("one NTS_HASH_KEY gives one key", exited(&fixed, 0) && exited(&again, 0) &&
                                           strcmp(fixed.out, again.out) == 0);
  ok("and another gives another",
     exited(&other, 0) && strcmp(fixed.out, other.out) != 0);
  const struct child malformed = run_child("0123456789abcdefg", false, NULL);
  ok("a malformed NTS_HASH_KEY is refused",
     exited(&malformed, 1) &&
         strstr(malformed.err, "NTS_HASH_KEY must be sixteen hexadecimal") &&
         malformed.out[0] == 0);
#if defined(__linux__)
  const struct child denied = run_child(NULL, true, NULL);
  ok("a process denied randomness says so and runs nothing",
     exited(&denied, 1) && denied.out[0] == 0 &&
         strstr(denied.err,
                "nts: no secure randomness for the hash key (getrandom: "));
#endif
}

/* A product's start establishes its whole hash state, the key and its
 * literal table together (`program_loads`, before the runtime's constructor).
 * A hash that finds only part of it is a defect, which `NTS_POISON` refuses by
 * name: one before any start, and a literal's after a start that installed no
 * table, where a release build would read past the runtime's own. */
static void a_hash_before_the_products_start_is_refused(void) {
#if defined(NTS_POISON) && NTS_POISON
  const struct child unstarted = run_child(NULL, false, "none");
  ok("a hash before any start is refused",
     WIFSIGNALED(unstarted.status) &&
         strstr(unstarted.err,
                "a key was hashed before the process key was drawn") != NULL);
  const struct child key_only = run_child(NULL, false, "key-only");
  ok("a literal hashed after a start without its table is refused",
     WIFSIGNALED(key_only.status) &&
         strstr(key_only.err, "static string 258 is outside the static-string "
                              "hash table of 258") != NULL);
#endif
}

int main(int argc, char **argv) {
  self = argv[0];
  if (argc > 1 && strcmp(argv[1], "--print") == 0) {
    NtsString *keyed = text("keyed");
    printf("%08x %08x\n", stored_hash(string_value(keyed), NTS_KEY_STRING),
           stored_hash(nts_value_of_number(1.5), NTS_KEY_NUMBER));
    nts_release(keyed);
    return 0;
  }
  both_widths_hash_alike();
  substring_keys_use_the_string_hash();
  substring_entries_keep_owned_keys();
  a_literal_hashes_lazily_into_its_table_word();
  typed_and_erased_tables_agree();
  a_bigint_hashes_in_order();
  a_literal_raced_on_two_threads_keeps_one_hash();
  each_process_draws_its_own_key();
  a_hash_before_the_products_start_is_refused();
  return failures != 0;
}
