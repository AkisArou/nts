/* A state suspended on a promise nobody can settle is found by the collector.
 *
 * The state holds the promise, the promise its reaction, and the reaction the
 * state's own count, moved there from the running job. No count falls when the
 * cycle closes. Each case empties the candidate buffer while the state is still
 * held from outside, so that only an offer made by the move can free it. A
 * compiled program gets there when a turn of the loop ends between two awaits
 * (`tests/memory/a-frame-abandoned-on-a-later-turn`).
 */
#include <stdio.h>

#include "nts_test_host.h"

static int failures;

static void expect(const char *what, size_t got, size_t want) {
  if (got != want) {
    printf("FAIL %s\n  got  %zu\n  want %zu\n", what, got, want);
    failures++;
  } else {
    printf("ok   %s\n", what);
  }
}

/* What `await` leaves behind: a frame and the promise it waits on. */
typedef struct {
  NtsHeader header;
  NtsPromise *awaited;
} Frame;

static const uint32_t frame_offsets[] = {(uint32_t)offsetof(Frame, awaited)};

static const NtsDescriptor desc_frame = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(Frame),
    .references = 1u,
    .cyclic = 1u,
    .offsets = frame_offsets,
    .name = "Frame",
    .element = NTS_ARRAY_UNKNOWN,
};

static void frame_resume(void *state) { nts_release((NtsHeader *)state); }

/* A frame that holds the only count of the promise it waits on. */
static Frame *frame_new(void) {
  Frame *frame = (Frame *)nts_object_new(&desc_frame);
  frame->awaited = nts_promise_new();
  return frame;
}

static NtsTask resumption(Frame *frame) {
  return (NtsTask){frame_resume, 0, frame};
}

static void a_frame_is_offered(void) {
  size_t before = nts_live_count();
  Frame *frame = frame_new();
  nts_promise_suspend(frame->awaited, resumption(frame));
  expect("the cycle outlives the move", nts_live_count() - before, 3u);
  nts_collect_cycles();
  expect("a suspended frame is offered", nts_live_count() - before, 0u);
}

/* The control: the promise is still held outside, so the frame is live, and
 * settling it runs the frame to its end. */
static void a_held_promise_keeps_its_frame(void) {
  size_t before = nts_live_count();
  Frame *frame = frame_new();
  NtsPromise *held = frame->awaited;
  nts_retain((NtsHeader *)held);
  nts_promise_suspend(held, resumption(frame));
  nts_collect_cycles();
  expect("a frame on a held promise stays", nts_live_count() - before, 3u);
  nts_promise_fulfill_void(held);
  nts_release((NtsHeader *)held);
  nts_checkpoint();
  expect("a resumed frame is counted away", nts_live_count() - before, 0u);
}

/* A settled promise hands the frame to the queue, which is outside every
 * cycle: nothing is offered. */
static void a_settled_promise_offers_nothing(void) {
  size_t before = nts_live_count();
  size_t candidates = nts_cycle_candidates();
  Frame *frame = frame_new();
  nts_promise_fulfill_void(frame->awaited);
  nts_promise_suspend(frame->awaited, resumption(frame));
  expect("a queued frame is no candidate", nts_cycle_candidates() - candidates,
         0u);
  nts_checkpoint();
  expect("a queued frame is counted away", nts_live_count() - before, 0u);
}

/* `return pending` in an `async` function. The collection between the call and
 * the adoption's first job finds the adoption held by the queue. */
static void an_adoption_is_offered(void) {
  size_t before = nts_live_count();
  NtsPromise *outer = nts_promise_new();
  NtsPromise *inner = nts_promise_new();
  nts_promise_adopt(outer, inner);
  nts_release((NtsHeader *)outer);
  nts_release((NtsHeader *)inner);
  nts_collect_cycles();
  expect("a queued adoption stays", nts_live_count() - before, 3u);
  nts_checkpoint();
  nts_collect_cycles();
  expect("a subscribed adoption is offered", nts_live_count() - before, 0u);
}

/* Frames abandoned in a loop that reaches no checkpoint: the offer polls, so
 * garbage stays bounded by the collector's threshold. */
static void offers_poll(void) {
  size_t before = nts_live_count();
  size_t most = 0;
  for (int i = 0; i < 50000; i++) {
    Frame *frame = frame_new();
    nts_promise_suspend(frame->awaited, resumption(frame));
    size_t live = nts_live_count() - before;
    most = live > most ? live : most;
  }
  expect("abandoned frames stay bounded", most <= 3u * 10001u, 1u);
  nts_collect_cycles();
  expect("the last of them go", nts_live_count() - before, 0u);
}

int main(void) {
  nts_test_host_install();
  a_frame_is_offered();
  a_held_promise_keeps_its_frame();
  a_settled_promise_offers_nothing();
  an_adoption_is_offered();
  offers_poll();
  nts_test_host_install();
  return failures != 0;
}
