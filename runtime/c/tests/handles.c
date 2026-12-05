/* Handles in an erased value: the tag block 8..15, where a C library's object
 * is a pointer and never a managed object, and counts through what its family
 * registered.
 *
 * What is checked, all of it before anything in the compiler produces such a
 * value -- the runtime half is in the tree and provably unreached first:
 *
 *   - a registered family's retain and release run for a value holding one of
 *     its handles, and for nothing else;
 *   - the handle block is a pointer and not managed (`NTS_TAG_IS_POINTER`,
 *     `NTS_TAG_IS_MANAGED`), so no reader of an `NtsHeader` reaches it;
 *   - `typeof` answers "object", truthiness is presence, and two values are
 *     strictly equal when they hold the same handle;
 *   - and every way it can go wrong aborts, in its own words: a handle whose
 *     family nothing registered, a family registered after a handle was
 *     counted, one registered twice, one registered outside the block, and
 *     `typeof` of a tag that is not one. Each runs in a child, because the
 *     answer is the abort. */
#include <signal.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include "nts_runtime.h"
#include "nts_test_host.h"

static int failures;

static void expect(const char *what, bool holds) {
  if (holds) {
    printf("ok   %s\n", what);
  } else {
    printf("FAIL %s\n", what);
    failures++;
  }
}

/* Two objects that hold each other, one of them a promise too. */
typedef struct PromisePair {
  NtsHeader header;
  NtsHeader *other;
  NtsHeader *promise;
} PromisePair;

/* A family's counting, observed. */
static int retained;
static int released;
static void count_retain(void *object) {
  (void)object;
  retained++;
}
static void count_release(void *object) {
  (void)object;
  released++;
}

static NtsValue handle(uint32_t tag, void *object) {
  NtsValue value = nts_value_of_undefined();
  value.tag = tag;
  value.as.native = object;
  return value;
}

/* Whether `body`, run in a child, aborts and says `words` on its way out. */
static bool aborts_saying(void (*body)(void), const char *words) {
  int pipe_ends[2];
  if (pipe(pipe_ends) != 0) {
    return false;
  }
  fflush(stdout);
  pid_t child = fork();
  if (child == 0) {
    close(pipe_ends[0]);
    dup2(pipe_ends[1], 2);
    body();
    _exit(0);
  }
  close(pipe_ends[1]);
  char said[512] = {0};
  size_t at = 0;
  ssize_t got;
  while (at + 1 < sizeof said &&
         (got = read(pipe_ends[0], said + at, sizeof said - 1 - at)) > 0) {
    at += (size_t)got;
  }
  close(pipe_ends[0]);
  int status = 0;
  waitpid(child, &status, 0);
  return WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT &&
         strstr(said, words) != NULL;
}

static int object_a;
static int object_b;

/* A handle of the COM tag, which nothing in these children registered. */
static void unregistered(void) {
  nts_value_retain(handle(NTS_TAG_HANDLE_COM, &object_a));
}

/* A handle counted, then its family registered. */
static void too_late(void) {
  nts_handle_family_register(NTS_TAG_HANDLE_OBJC, count_retain, count_release,
                             "first");
  nts_value_retain(handle(NTS_TAG_HANDLE_OBJC, &object_a));
  nts_handle_family_register(NTS_TAG_HANDLE_GOBJECT, count_retain,
                             count_release, "late");
}

static void twice(void) {
  nts_handle_family_register(NTS_TAG_HANDLE_OBJC, count_retain, count_release,
                             "once");
  nts_handle_family_register(NTS_TAG_HANDLE_OBJC, count_retain, count_release,
                             "again");
}

static void outside_the_block(void) {
  nts_handle_family_register(NTS_TAG_OBJECT, count_retain, count_release,
                             "misplaced");
}

static void unknown_typeof(void) { nts_tag_name(200); }

int main(void) {
  nts_test_host_install();

  expect("an unregistered handle aborts, naming its tag",
         aborts_saying(unregistered, "tag 10, and no family registered"));
  expect("a family registered after a handle was counted is too late",
         aborts_saying(too_late, "registered too late"));
  expect("a family registered twice aborts",
         aborts_saying(twice, "registered twice"));
  expect("a family outside the handle block aborts",
         aborts_saying(outside_the_block, "not one of the handle block's"));
  expect("typeof of an unknown tag aborts, naming it",
         aborts_saying(unknown_typeof, "tag 200, which is not one"));

  nts_handle_family_register(NTS_TAG_HANDLE_GOBJECT, count_retain,
                             count_release, "counted");
  NtsValue value = handle(NTS_TAG_HANDLE_GOBJECT, &object_a);
  nts_value_retain(value);
  nts_value_retain(value);
  nts_value_release(value);
  expect("a handle retains and releases through its family",
         retained == 2 && released == 1);
  nts_value_retain(nts_value_of_number(1.0));
  nts_value_release(nts_value_of_null());
  nts_value_retain(handle(NTS_TAG_HANDLE_GOBJECT, NULL));
  expect("and nothing else reaches it: a number, null, a NULL handle",
         retained == 2 && released == 1);

  expect("the handle block is a pointer",
         NTS_TAG_IS_POINTER(NTS_TAG_HANDLE_GOBJECT) &&
             NTS_TAG_IS_POINTER(NTS_TAG_HANDLE_OBJC) &&
             NTS_TAG_IS_POINTER(NTS_TAG_HANDLE_COM));
  expect("and never managed", !NTS_TAG_IS_MANAGED(NTS_TAG_HANDLE_GOBJECT) &&
                                  !NTS_TAG_IS_MANAGED(NTS_TAG_HANDLE_OBJC) &&
                                  !NTS_TAG_IS_MANAGED(NTS_TAG_HANDLE_COM));
  expect("the block is 8..15 and nothing below it",
         NTS_TAG_IS_HANDLE(8u) && NTS_TAG_IS_HANDLE(15u) &&
             !NTS_TAG_IS_HANDLE(NTS_TAG_NULL) && !NTS_TAG_IS_HANDLE(16u));

  NtsString *name = nts_tag_name(NTS_TAG_HANDLE_GOBJECT);
  NtsString *object = nts_string_from_utf8("object", 6);
  expect("typeof a handle is \"object\"", nts_string_eq(name, object));
  nts_release((NtsHeader *)object);
  nts_release((NtsHeader *)name);
  expect("a handle is truthy, and a NULL one is not",
         nts_value_truthy(value) &&
             !nts_value_truthy(handle(NTS_TAG_HANDLE_GOBJECT, NULL)));
  expect("two values holding one handle are strictly equal",
         nts_value_strict_eq(value, handle(NTS_TAG_HANDLE_GOBJECT, &object_a)));
  expect(
      "and two handles are not",
      !nts_value_strict_eq(value, handle(NTS_TAG_HANDLE_GOBJECT, &object_b)));

  /* Containers. Every copy the runtime makes of an erased slot owns a
   * reference of its own, and every container gives back what it holds when
   * it dies -- the box a handle used to travel in did both by being managed,
   * and a handle is not. */
  static const NtsDescriptor values = {
      .kind = NTS_KIND_ARRAY,
      .size = sizeof(NtsValue),
      .name = "NtsValue[]",
      .erased = 1,
      .element = NTS_ARRAY_VALUE,
      .release_foreign = nts_release_foreign,
  };
  retained = 0;
  released = 0;
  NtsValue held = handle(NTS_TAG_HANDLE_GOBJECT, &object_a);
  NtsArray *xs = nts_array_new(&values, 0.0);
  nts_value_retain(held);
  nts_array_push_value(xs, held);
  NtsArray *both = nts_array_concat_value(xs, xs);
  expect("concat of erased elements counts each handle it copies",
         retained == 3);
  NtsValue read = nts_array_element(
      nts_value_of_reference((NtsHeader *)both,
                             nts_tag_of_reference((NtsHeader *)both)),
      1.0, NTS_TAG_UNDEFINED);
  expect("an element read from an erased array owns a reference",
         read.as.native == &object_a && retained == 4);
  nts_value_release(read);
  NtsMap *map = nts_map_new(0.0);
  NtsString *key = nts_string_from_utf8("k", 1);
  nts_map_set(map, nts_value_of_reference((NtsHeader *)key, NTS_TAG_STRING),
              held, map->kind);
  nts_release((NtsHeader *)key);
  int before = released;
  nts_release((NtsHeader *)both);
  nts_release((NtsHeader *)xs);
  nts_release((NtsHeader *)map);
  nts_collect_cycles();
  expect("a dying map and erased arrays give back each handle they hold",
         released - before == 4 && released == retained);

  retained = 0;
  released = 0;
  NtsMap *tagged = nts_map_new(NTS_KEY_NUMBER);
  NtsValue k1 = nts_value_of_number(1);
  NtsValue k2 = nts_value_of_number(2);
  nts_map_set(tagged, k1, held, NTS_KEY_NUMBER);
  uint64_t entry = nts_map_entry(tagged, k1, NTS_KEY_NUMBER);
  NtsValue old = nts_map_entry_get(tagged, entry, k1, NTS_KEY_NUMBER);
  nts_map_entry_set(tagged, entry, k1, nts_value_of_number(4), NTS_KEY_NUMBER);
  expect("overwrite releases only the table's foreign value",
         retained == 2 && released == 1 && old.as.native == &object_a);
  nts_value_release(old);
  nts_map_set(tagged, k2, held, NTS_KEY_NUMBER);
  int32_t cursor = nts_map_next(tagged, 1);
  NtsValue iterated = nts_map_value_at(tagged, cursor);
  nts_map_delete(tagged, k2, NTS_KEY_NUMBER);
  expect("an iteration result owns its foreign value after deletion",
         retained == 4 && released == 3 && iterated.as.native == &object_a);
  nts_value_release(iterated);
  NtsValue wide_key = nts_value_of_boolean(true);
  nts_map_set(tagged, wide_key, held, NTS_KEY_ERASED);
  nts_map_clear(tagged);
  nts_release(&tagged->header);
  nts_collect_cycles();
  expect("widening and clearing balance tagged foreign values",
         retained == 5 && released == 5);

  retained = 0;
  released = 0;
  NtsMap *raw = nts_map_new_f64(NTS_KEY_NUMBER);
  NtsValue disguise = {0};
  disguise.tag = NTS_TAG_HANDLE_GOBJECT;
  disguise.as.native = &object_a;
  double numbers[2];
  memcpy(numbers, &disguise, sizeof numbers);
  nts_map_set_f64(raw, k1, numbers[0], NTS_KEY_NUMBER);
  nts_map_set_f64(raw, k2, numbers[1], NTS_KEY_NUMBER);
  nts_collect_cycles();
  nts_release(&raw->header);
  nts_collect_cycles();
  expect("raw numeric bits cannot acquire or release a foreign reference",
         retained == 0 && released == 0);

  /* A promise settled with a handle, on both ways a promise is freed. Its
   * descriptor names no erased table: its value slot is its own
   * (`nts_promise_release_foreign`), so each check fails if that edge is not
   * given back where the block is. */
  retained = 0;
  released = 0;
  NtsPromise *settled = nts_promise_new();
  nts_promise_fulfill_value(settled, held);
  expect("a promise settled with a handle counts it", retained == 1);
  nts_release((NtsHeader *)settled);
  expect("a promise whose count reaches zero gives back its handle",
         released == 1);

  /* Freed white: a promise held only from a cycle the collector finds, so
   * the collector frees it without its contents' release ever running. */
  static const uint32_t pair_refs[] = {
      offsetof(PromisePair, other),
      offsetof(PromisePair, promise),
  };
  static const NtsDescriptor pair = {
      .kind = NTS_KIND_OBJECT,
      .size = sizeof(PromisePair),
      .references = 2u,
      .cyclic = 1u,
      .offsets = pair_refs,
      .name = "PromisePair",
      .element = NTS_ARRAY_UNKNOWN,
  };
  retained = 0;
  released = 0;
  /* Each object's one count is the other's field, and `left` has one more,
   * this function's. */
  PromisePair *left = (PromisePair *)nts_object_new(&pair);
  PromisePair *right = (PromisePair *)nts_object_new(&pair);
  left->other = (NtsHeader *)right;
  right->other = (NtsHeader *)left;
  right->promise = 0;
  nts_retain((NtsHeader *)left);
  NtsPromise *cycled = nts_promise_new();
  nts_promise_fulfill_value(cycled, held);
  left->promise = (NtsHeader *)cycled;
  nts_collect_cycles();
  expect("a promise held from a live cycle keeps its handle",
         retained == 1 && released == 0);
  nts_release((NtsHeader *)left);
  expect("dropping the last outside count leaves the cycle to the collector",
         released == 0);
  nts_collect_cycles();
  expect("a promise the collector frees white gives back its handle",
         released == 1);

  printf("%s\n", failures == 0 ? "all handle checks passed"
                               : "some handle checks failed");
  return failures == 0 ? 0 : 1;
}
