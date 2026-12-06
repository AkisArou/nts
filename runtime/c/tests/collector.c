/* Candidate lifetime and collection admission. Conservative reference arrays,
 * with a grown-vs-inline control: the only changed input is initial capacity.
 * No checkpoint is allowed to hide a moving-threshold starvation. */
#include "nts_runtime.h"
#include <stdio.h>

static int failures;
static void check(const char *name, bool holds) {
  printf("%s %s\n", holds ? "ok" : "FAIL", name);
  failures += !holds;
}

static const NtsDescriptor leaf = {
    .kind = NTS_KIND_OBJECT,
    .size = sizeof(NtsHeader),
    .name = "leaf",
    .element = NTS_ARRAY_UNKNOWN,
};
static const NtsDescriptor refs = {
    .kind = NTS_KIND_ARRAY,
    .size = sizeof(NtsHeader *),
    .references = 1u,
    .cyclic = 1u,
    .name = "refs",
    .element = NTS_ARRAY_REFERENCE,
};

static NtsArray *array(bool grown) {
  NtsArray *a = nts_array_new(&refs, grown ? 0 : 1);
  a->header.length = 0;
  nts_array_push_ref(a, NULL);
  return a;
}

static void buffer(NtsHeader *p) {
  nts_retain(p);
  nts_release(p);
}

static void dead_arrays(bool grown) {
  nts_collect_cycles();
  size_t before = nts_live_count();
  for (size_t i = 0; i < 25000; i++) {
    NtsArray *a = array(grown);
    buffer(&a->header);
    nts_release(&a->header);
  }
  check(grown ? "grown dead arrays stay bounded without a checkpoint"
              : "inline dead arrays are the bounded control",
        nts_live_count() <= before + 10000);
  nts_collect_cycles();
  check("the explicit drain still balances", nts_live_count() == before);
}

static void cycles_meet_the_bound(void) {
  nts_collect_cycles();
  size_t before = nts_live_count();
  uint64_t epoch = nts_collection_epoch();
  for (size_t i = 0; i < 25000; i++) {
    NtsArray *a = nts_array_new(&refs, 0);
    nts_retain(&a->header);
    nts_array_push_ref(a, a);
    nts_release(&a->header);
  }
  check("cyclic garbage triggers once per fixed candidate bound",
        nts_collection_epoch() >= epoch + 2);
  check("uncollected cyclic storage is bounded",
        nts_live_count() <= before + 20000);
  nts_collect_cycles();
  check("real cycles remain collectable", nts_live_count() == before);
}

static void a_drain_rechecks_deferred_admission(void) {
  nts_collect_cycles();
  size_t before = nts_live_count();
  uint64_t epoch = nts_collection_epoch();
  NtsArray *owner = nts_array_new(&refs, 0);
  for (size_t i = 0; i < 10000; i++) {
    NtsArray *cycle = nts_array_new(&refs, 0);
    nts_retain(&cycle->header);
    nts_array_push_ref(cycle, cycle);
    nts_array_push_ref(owner, cycle);
  }
  /* All 10,000 non-zero decrements happen inside this destruction drain.
   * None may collect while the dying-list links occupy count words. */
  nts_release(&owner->header);
  check("a death rechecks candidate admission deferred by its drain",
        nts_collection_epoch() > epoch);
  check("the completed drain leaves no unreachable cycles",
        nts_live_count() == before);
  nts_collect_cycles();
}

static void swap_removal_and_collector_reset(void) {
  nts_collect_cycles();
  size_t before = nts_live_count();
  NtsArray *a = array(true), *b = array(true), *c = array(true);
  buffer(&a->header);
  buffer(&b->header);
  buffer(&c->header);
  nts_release(&b->header); /* c moves into b's roots slot. */
  nts_release(&c->header);
  nts_release(&a->header);
  check("removing a middle candidate updates the moved index",
        nts_live_count() == before);

  a = array(true);
  buffer(&a->header);
  nts_collect_cycles();
  check("a retained candidate survives collector processing",
        a->header.reserved == 1);
  buffer(&a->header); /* Must acquire a fresh slot after the clear. */
  nts_release(&a->header);
  check("collector processing invalidates the old roots index",
        nts_live_count() == before);
}

static void collector_compaction_updates_indices(void) {
  nts_collect_cycles();
  size_t before = nts_live_count();
  NtsArray *a = array(true), *b = array(true), *c = array(true);
  buffer(&a->header);
  buffer(&b->header);
  buffer(&c->header);
  nts_retain(&a->header); /* Black first root is removed during MarkRoots. */
  nts_collect_cycles();   /* b and c move down before their indices are cleared.
                           */
  check("root compaction preserves each retained candidate",
        a->header.reserved == 2 && b->header.reserved == 1 &&
            c->header.reserved == 1);
  buffer(&b->header);
  buffer(&c->header);
  nts_release(&b->header);
  nts_release(&c->header);
  nts_release(&a->header);
  nts_release(&a->header);
  check("compacted candidates can be buffered and removed again",
        nts_live_count() == before);
}

/* A retained slice in a garbage cycle's slots. The collector frees the slice
 * with the cycle and releases nothing as it frees, so it must account for the
 * slice's edge to its backing: give the backing back with the garbage when
 * nothing else holds it, and leave the count of one held elsewhere at exactly
 * its other holders.
 *
 *   length 12  a retained slice: the case
 *   length 11  copied into the slice's class, no backing kept: the control
 *   cyclic 0   the same slice in an array no cycle holds: the control
 *   held       who else holds the backing: nobody; the cycle, through a slot
 *              too; or the caller, which then finds it counted once */
typedef enum { HELD_NOWHERE, HELD_BY_THE_CYCLE, HELD_OUTSIDE } Held;

static void a_cycle_gives_back_a_slices_backing(uint32_t length, bool cyclic,
                                                Held held) {
  nts_collect_cycles();
  const size_t count = nts_live_count();
  const size_t bytes = nts_live_bytes();
  const char text[] = "abcdefghijklmnopqrstuvwxyz";
  NtsString *owner = nts_string_from_utf8(text, sizeof text - 1u);
  NtsString *part = nts_str_slice(owner, 2, 2 + length);
  const bool sliced = (part->flags & NTS_STRING_SLICE) != 0;
  NtsArray *a = nts_array_new(&refs, 3);
  a->header.length = 0;
  nts_array_push_ref(a, part);
  if (held == HELD_BY_THE_CYCLE) {
    nts_retain(owner);
    nts_array_push_ref(a, owner);
  }
  if (held != HELD_OUTSIDE) {
    nts_release(owner);
  }
  if (cyclic) {
    nts_retain(&a->header);
    nts_array_push_ref(a, a);
  }
  nts_release(&a->header);
  nts_collect_cycles();
  bool kept = true;
  if (held == HELD_OUTSIDE) {
    kept = owner->reserved == 1u && nts_live_count() == count + 1u;
    nts_release(owner);
  }
  char what[160];
  snprintf(what, sizeof what, "a %s %u-unit range%s is given back%s",
           cyclic ? "cycle's" : "dead array's", length,
           held == HELD_BY_THE_CYCLE ? ", its backing in a slot too,"
           : held == HELD_OUTSIDE    ? ", its backing held outside,"
                                     : "",
           held == HELD_OUTSIDE ? ", the backing counted once"
                                : " with its backing");
  check(what, sliced == (length > 11u) && kept && nts_live_count() == count &&
                  nts_live_bytes() == bytes);
}

int main(void) {
  /* Three live leaf allocations keep the moving live_count/2 trigger just
   * ahead of one candidate per two allocations in the grown-array arm. */
  NtsHeader *anchors[3];
  for (size_t i = 0; i < 3; i++)
    anchors[i] = nts_object_new(&leaf);
  dead_arrays(false);
  dead_arrays(true);
  cycles_meet_the_bound();
  a_drain_rechecks_deferred_admission();
  swap_removal_and_collector_reset();
  collector_compaction_updates_indices();
  a_cycle_gives_back_a_slices_backing(12, true, HELD_NOWHERE);
  a_cycle_gives_back_a_slices_backing(11, true, HELD_NOWHERE);
  a_cycle_gives_back_a_slices_backing(12, false, HELD_NOWHERE);
  a_cycle_gives_back_a_slices_backing(12, true, HELD_BY_THE_CYCLE);
  a_cycle_gives_back_a_slices_backing(12, true, HELD_OUTSIDE);
  a_cycle_gives_back_a_slices_backing(12, false, HELD_OUTSIDE);
  for (size_t i = 0; i < 3; i++)
    nts_release(anchors[i]);
  nts_collect_cycles();
  check("all fixture allocations balance", nts_live_count() == 0);
  return failures != 0;
}
