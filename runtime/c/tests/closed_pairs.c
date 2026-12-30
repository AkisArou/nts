/* A release that leaves one count asks its class's generated test whether the
 * object and one peer hold only each other. These tests write that test by
 * hand, as the emitters do, and check what the runtime does with its answer:
 * which objects die, when, by which counter, and what stays a candidate. */
#include "nts_runtime.h"
#include <stdio.h>

typedef struct Node {
  NtsHeader header;
  struct Node *next;
  struct Node *back;
  NtsHeader *kept;
} Node;

static int failures;
static void check(const char *name, bool holds) {
  printf("%s %s\n", holds ? "ok" : "FAIL", name);
  failures += !holds;
}

extern const NtsClosedPairDescriptor node_pair;
#define NODE (&node_pair.base)

static bool closed(Node *peer, Node *peers_edge, NtsHeader *object) {
  return peer && &peer->header != object && peer->header.descriptor == NODE &&
         peer->header.reserved == 1 && !(peer->header.flags & NTS_DYING) &&
         (NtsHeader *)peers_edge == object;
}

static NtsHeader *probe(NtsHeader *object) {
  Node *self = (Node *)object;
  Node *peer = self->next;
  if (peer && closed(peer, peer->back, object)) {
    self->next = NULL;
    peer->back = NULL;
    return &peer->header;
  }
  peer = self->back;
  if (peer && closed(peer, peer->next, object)) {
    self->back = NULL;
    peer->next = NULL;
    return &peer->header;
  }
  if (self->next == self) {
    self->next = NULL;
    return object;
  }
  return NULL;
}

static const uint32_t references[] = {
    offsetof(Node, next), offsetof(Node, back), offsetof(Node, kept)};
const NtsClosedPairDescriptor node_pair = {
    .base = {.kind = NTS_KIND_OBJECT,
             .size = sizeof(Node),
             .references = 3,
             .cyclic = NTS_CYCLIC_CLOSED_PAIR,
             .offsets = references,
             .name = "Node"},
    .probe = probe};
static const NtsDescriptor leaf = {
    .kind = NTS_KIND_OBJECT, .size = sizeof(NtsHeader), .name = "leaf"};
static const uint32_t box_references[] = {sizeof(NtsHeader),
                                          sizeof(NtsHeader) + sizeof(void *)};
typedef struct Box {
  NtsHeader header;
  Node *one;
  Node *two;
} Box;
static const NtsDescriptor box = {.kind = NTS_KIND_OBJECT,
                                  .size = sizeof(Box),
                                  .references = 2,
                                  .offsets = box_references,
                                  .name = "Box"};

static Node *make(void) { return (Node *)nts_object_new(NODE); }

/* The caller holds the first; the second is held by `next` alone. */
static Node *pair(void) {
  Node *one = make(), *two = make();
  one->next = two;
  nts_retain(&one->header);
  two->back = one;
  return one;
}

static size_t live, bytes, deaths, candidates;
static void begin(void) {
  nts_collect_cycles();
  live = nts_live_count();
  bytes = nts_live_bytes();
  deaths = nts_counted_pair_deaths();
  candidates = nts_cycle_candidates();
}
static bool freed(size_t pairs) {
  return nts_live_count() == live && nts_live_bytes() == bytes &&
         nts_counted_pair_deaths() == deaths + pairs;
}
static bool kept(size_t objects) {
  return nts_live_count() == live + objects &&
         nts_counted_pair_deaths() == deaths;
}

int main(void) {
  begin();
  nts_release(&pair()->header);
  check("a pair dies at its last outside release", freed(2));
  check("and was never a candidate", nts_cycle_candidates() == candidates);

  begin();
  Node *one = pair(), *two = one->next;
  nts_retain(&two->header);
  nts_release(&one->header);
  check("a held second member keeps both", kept(2));
  check("and the first becomes a candidate",
        nts_cycle_candidates() == candidates + 1);
  nts_release(&two->header);
  check("a buffered peer dies with the other member", freed(2));

  begin();
  one = pair(), two = one->next;
  nts_retain(&one->header), nts_release(&one->header);
  nts_retain(&two->header), nts_release(&two->header);
  nts_release(&one->header);
  check("two buffered members leave the candidate buffer", freed(2));
  Node *reused = make();
  nts_release(&reused->header);
  nts_collect_cycles();
  check("and a collection meets neither", freed(2));

  begin();
  one = pair();
  one->next->back = NULL;
  nts_release(&one->header);
  check("a partly built pair keeps its counts", kept(2));
  nts_release(&one->header);
  check("and dies by counting", freed(0));

  begin();
  one = make();
  nts_retain(&one->header);
  one->next = one;
  nts_release(&one->header);
  check("a self edge dies at its last outside release", freed(1));

  begin();
  one = make(), two = make();
  Node *three = make();
  one->next = two, two->next = three, three->next = one;
  nts_retain(&one->header);
  nts_release(&one->header);
  check("a cycle of three is a candidate, as before",
        kept(3) && nts_cycle_candidates() == candidates + 1);
  nts_collect_cycles();
  check("and the collector frees it", freed(0));

  begin();
  NtsHeader *outside = nts_object_new(&leaf);
  one = pair();
  one->kept = outside, one->next->kept = outside;
  nts_retain(outside), nts_retain(outside);
  nts_release(&one->header);
  check("each member gives up its other fields once",
        nts_live_count() == live + 1 && outside->reserved == 1);
  nts_release(outside);
  check("and the outside object outlives them", freed(2));

  begin();
  Box *holder = (Box *)nts_object_new(&box);
  holder->one = pair(), holder->two = pair();
  nts_release(&holder->header);
  check("two pairs die inside a running drain", freed(4));

  begin();
  one = pair(), two = pair();
  one->kept = &two->header;
  nts_release(&one->header);
  check("a pair held by a dying pair dies in the same drain", freed(4));

  begin();
  one = pair(), two = one->next;
  one->kept = &two->header;
  nts_retain(&two->header);
  nts_release(&one->header);
  check("a peer held twice by its pair is the collector's", kept(2));
  nts_collect_cycles();
  check("which frees both", freed(0));

  printf("%s\n", failures ? "FAILED" : "green");
  return failures != 0;
}
