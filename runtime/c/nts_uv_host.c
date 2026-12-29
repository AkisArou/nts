#include "nts_uv_host.h"
#include "nts_runtime_storage.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The product's own from here on (nts_runtime.h's symbol region). */
NTS_RUNTIME_SYMBOLS_BEGIN

/* --- State -----------------------------------------------------------------
 *
 * One host, in file statics rather than behind `NtsHost::state`. The seam
 * passes a state pointer so that a host *can* be per-instance; this one is
 * not, because a process has one loop that owns the heap and two would be two
 * runtimes. The pointer is still threaded through, so making it per-instance
 * later is a change to this file alone.
 */

typedef struct {
  NtsTask *items;
  uint32_t head;
  uint32_t len;
  uint32_t capacity;
} NtsUvQueue;

typedef struct NtsUvTimer {
  uv_timer_t handle;
  NtsTask task;
  /* Which slot holds it, so firing a one-shot can release the slot without
   * searching for it. */
  uint32_t slot;
  /* The milliseconds between two runs of a repeating timer, or 0. In the
   * padding after `slot`, so a one-shot pays nothing for it: a program's own
   * delays end at 2^31, and a longer one of the host's repeats after the 49
   * days this holds. */
  uint32_t interval;
} NtsUvTimer;

/* A slot table rather than a list, so `clearTimeout` is a lookup rather than a
 * scan. The generation is what makes a stale id safe: clearing a timer that
 * already fired is legal and common, and without it the slot would have been
 * reused and a live timer cancelled instead. */
typedef struct {
  NtsUvTimer *timer; /* null when free */
  uint32_t generation;
  uint32_t next_free;
} NtsUvSlot;

#define NTS_UV_NO_SLOT 0xFFFFFFFFu

static uv_loop_t *nts_uv_loop;
/* The adapter to tell when work is scheduled (`nts_uv_host_on_schedule`). */
static void (*nts_uv_scheduled)(void);
static uv_idle_t nts_uv_idle;
static uv_async_t nts_uv_async;
static uv_thread_t nts_uv_owner;
static bool nts_uv_installed;
static bool nts_uv_running;
static uint32_t nts_uv_dropped;
/* Owner-only: the callbacks that foreign code can reach never read it. */
static bool nts_uv_active;

static int nts_uv_no_wakeup(uv_async_t *handle) {
  (void)handle;
  return 0;
}

/* Read and published under the foreign queue's lock. The fixed foreign entry
 * pays one indirect call, just as a libuv PLT call does, without a readiness
 * branch on every completion. Activation signals any inherited queued posts:
 * they may have arrived while the owner ran a previously detached batch. */
static int (*nts_uv_wakeup)(uv_async_t *handle) = nts_uv_no_wakeup;

/* Posted by the owner thread. */
static NtsUvQueue nts_uv_tasks;

/* Posted by any other thread, and drained on the owner's. `nts_uv_foreign` is
 * queue and the activation handoff are the only state a second thread
 * touches, under this mutex. Everything else is owner-only. */
static NtsUvQueue nts_uv_foreign;
static uv_mutex_t nts_uv_foreign_lock;

static NtsUvSlot *nts_uv_slots;
static uint32_t nts_uv_slots_len;
static uint32_t nts_uv_slots_capacity;
static uint32_t nts_uv_free_slot = NTS_UV_NO_SLOT;

static void nts_uv_fail(const char *what) {
  fprintf(stderr, "nts uv host: %s\n", what);
  abort();
}

static void nts_uv_activate(void);

/* --- A queue of tasks ------------------------------------------------------
 */

static void nts_uv_queue_push(NtsUvQueue *queue, NtsTask task) {
  if (queue->len == queue->capacity) {
    uint32_t capacity = queue->capacity ? queue->capacity * 2u : 16u;
    NtsTask *items = nts_storage_runtime_zeroed(capacity, sizeof(NtsTask));
    if (!items) {
      nts_uv_fail("out of memory growing a task queue");
    }
    /* Unwrap the ring while copying, so the new buffer starts at zero. */
    for (uint32_t i = 0; i < queue->len; i++) {
      items[i] = queue->items[(queue->head + i) % queue->capacity];
    }
    nts_storage_free(queue->items);
    queue->items = items;
    queue->capacity = capacity;
    queue->head = 0;
  }
  queue->items[(queue->head + queue->len) % queue->capacity] = task;
  queue->len++;
}

static bool nts_uv_queue_pop(NtsUvQueue *queue, NtsTask *task) {
  if (queue->len == 0) {
    return false;
  }
  *task = queue->items[queue->head];
  queue->head = (queue->head + 1) % queue->capacity;
  queue->len--;
  return true;
}

/* Give back every task still in the queue, which is the other half of "run or
 * dropped". */
static void nts_uv_queue_drop(NtsUvQueue *queue) {
  NtsTask task;
  while (nts_uv_queue_pop(queue, &task)) {
    if (task.drop) {
      task.drop(task.state);
    }
    nts_uv_dropped++;
  }
  nts_storage_free(queue->items);
  queue->items = 0;
  queue->capacity = 0;
  queue->head = 0;
}

/* --- The timer slot table --------------------------------------------------
 */

static uint32_t nts_uv_slot_claim(NtsUvTimer *timer) {
  if (nts_uv_free_slot != NTS_UV_NO_SLOT) {
    uint32_t index = nts_uv_free_slot;
    nts_uv_free_slot = nts_uv_slots[index].next_free;
    nts_uv_slots[index].timer = timer;
    return index;
  }
  if (nts_uv_slots_len == nts_uv_slots_capacity) {
    uint32_t capacity =
        nts_uv_slots_capacity ? nts_uv_slots_capacity * 2u : 16u;
    NtsUvSlot *slots =
        nts_storage_runtime_resize(nts_uv_slots, capacity * sizeof(NtsUvSlot));
    if (!slots) {
      nts_uv_fail("out of memory growing the timer table");
    }
    memset(slots + nts_uv_slots_capacity, 0,
           (capacity - nts_uv_slots_capacity) * sizeof(NtsUvSlot));
    nts_uv_slots = slots;
    nts_uv_slots_capacity = capacity;
  }
  uint32_t index = nts_uv_slots_len++;
  nts_uv_slots[index].timer = timer;
  nts_uv_slots[index].generation = 1;
  return index;
}

static void nts_uv_slot_release(uint32_t index) {
  nts_uv_slots[index].timer = 0;
  /* A wrapped generation would make one stale id valid again, out of four
   * billion cancellations of one slot. Skipping zero keeps "generation 0"
   * meaning "never used", which is what a freshly grown slot has. */
  nts_uv_slots[index].generation++;
  if (nts_uv_slots[index].generation == 0) {
    nts_uv_slots[index].generation = 1;
  }
  nts_uv_slots[index].next_free = nts_uv_free_slot;
  nts_uv_free_slot = index;
}

static NtsTimerId nts_uv_slot_id(uint32_t index) {
  /* One-based, so that zero is never a live id.
   *
   * The generation is masked to twenty-one bits so the whole id fits in the
   * fifty-three a `double` holds exactly: `setTimeout` hands its id to a
   * program, where it is a number, and an id that did not survive that round
   * trip would cancel the wrong timer. Two million reuses of one slot before
   * a stale id could alias, against four billion unmasked. */
  NtsTimerId generation = nts_uv_slots[index].generation & 0x1FFFFFu;
  return (generation << 32) | (NtsTimerId)(index + 1);
}

static NtsUvTimer *nts_uv_slot_find(NtsTimerId id) {
  uint32_t index = (uint32_t)(id & 0xFFFFFFFFu);
  uint32_t generation = (uint32_t)(id >> 32) & 0x1FFFFFu;
  if (index == 0 || index > nts_uv_slots_len) {
    return 0;
  }
  index--;
  if ((nts_uv_slots[index].generation & 0x1FFFFFu) != generation) {
    /* Already fired, or already cancelled. `clearTimeout` of a timer that
     * has run is a no-op, not an error. */
    return 0;
  }
  return nts_uv_slots[index].timer;
}

/* --- The five operations ---------------------------------------------------
 */

static bool nts_uv_is_owner(void *state) {
  (void)state;
  return uv_thread_equal(&nts_uv_owner, &(uv_thread_t){uv_thread_self()});
}

static void nts_uv_require_owner(const char *what) {
  if (!nts_uv_is_owner(0)) {
    fprintf(stderr,
            "nts uv host: %s from a thread that does not own the loop\n", what);
    abort();
  }
}

static void nts_uv_drain_tasks(uv_idle_t *idle) {
  (void)idle;
  /* One pass over what was queued when the drain started, not until the
   * queue is empty: a task that posts a task would otherwise starve the
   * loop, and posting is how a program yields to I/O. */
  uint32_t pending = nts_uv_tasks.len;
  for (uint32_t i = 0; i < pending; i++) {
    NtsTask task;
    if (!nts_uv_queue_pop(&nts_uv_tasks, &task)) {
      break;
    }
    /* `nts_task_run`, never `task.run`: the checkpoint belongs to the
     * runtime, so a host cannot omit one by forgetting. */
    nts_task_run(task);
  }
  if (nts_uv_tasks.len == 0) {
    uv_idle_stop(&nts_uv_idle);
  }
}

static void nts_uv_post_task(void *state, NtsTask task) {
  (void)state;
  nts_uv_require_owner("post_task");
  nts_uv_queue_push(&nts_uv_tasks, task);
  /* Started only while there is something to drain. An idle handle that
   * stays started keeps `uv_run` from ever blocking, which is a busy loop
   * that also never lets the process exit. */
  uv_idle_start(&nts_uv_idle, nts_uv_drain_tasks);
  if (nts_uv_scheduled) {
    nts_uv_scheduled();
  }
}

static void nts_uv_timer_closed(uv_handle_t *handle) {
  nts_storage_free(handle->data);
}

/* Close the handle and let go of the slot. The task is *not* dropped here:
 * whether it ran or was cancelled is the caller's to say. */
static void nts_uv_timer_retire(NtsUvTimer *timer) {
  nts_uv_slot_release(timer->slot);
  timer->handle.data = timer;
  uv_close((uv_handle_t *)&timer->handle, nts_uv_timer_closed);
}

static void nts_uv_timer_fired(uv_timer_t *handle) {
  NtsUvTimer *timer = (NtsUvTimer *)handle;
  if (timer->interval) {
    /* The task is run again and again, so it keeps its reference and the
     * handle stays live until it is cancelled -- which the task itself may do.
     *
     * Started again after the task, as node does, rather than by libuv's own
     * repeat, which starts it before: a timeout the task sets for the same
     * delay is then due first. */
    NtsTimerId id = nts_uv_slot_id(timer->slot);
    nts_task_run(timer->task);
    if (nts_uv_slot_find(id) == timer &&
        uv_timer_start(handle, nts_uv_timer_fired, timer->interval, 0) != 0) {
      nts_uv_fail("could not start a timer again");
    }
    return;
  }
  NtsTask task = timer->task;
  nts_uv_timer_retire(timer);
  nts_task_run(task);
}

static NtsTimerId nts_uv_post_delayed(void *state, NtsTask task,
                                      double delay_ms, bool repeating) {
  (void)state;
  nts_uv_require_owner("post_delayed");
  NtsUvTimer *timer = nts_storage_runtime_zeroed(1, sizeof(NtsUvTimer));
  if (!timer) {
    nts_uv_fail("out of memory allocating a timer");
  }
  if (uv_timer_init(nts_uv_loop, &timer->handle) != 0) {
    nts_uv_fail("could not initialise a timer");
  }
  timer->task = task;
  timer->slot = nts_uv_slot_claim(timer);

  /* Already whole, non-negative and bounded: `nts_delay` is the one place
   * that decides, so a host cannot decide differently. */
  uint64_t ms = (uint64_t)delay_ms;
  timer->interval = !repeating        ? 0
                    : ms > UINT32_MAX ? UINT32_MAX
                                      : (uint32_t)ms;
  if (uv_timer_start(&timer->handle, nts_uv_timer_fired, ms, 0) != 0) {
    nts_uv_fail("could not start a timer");
  }
  if (nts_uv_scheduled) {
    nts_uv_scheduled();
  }
  return nts_uv_slot_id(timer->slot);
}

static void nts_uv_cancel_delayed(void *state, NtsTimerId id) {
  (void)state;
  nts_uv_require_owner("cancel_delayed");
  NtsUvTimer *timer = nts_uv_slot_find(id);
  if (!timer) {
    return;
  }
  uv_timer_stop(&timer->handle);
  NtsTask task = timer->task;
  nts_uv_timer_retire(timer);
  /* Cancelling gives the reference back. */
  if (task.drop) {
    task.drop(task.state);
  }
  nts_uv_dropped++;
}

static void nts_uv_timer_refer(void *state, NtsTimerId id, bool referenced) {
  (void)state;
  NtsUvTimer *timer = nts_uv_slot_find(id);
  if (!timer)
    return;
  uv_handle_t *handle = (uv_handle_t *)&timer->handle;
  if (referenced) {
    uv_ref(handle);
  } else {
    uv_unref(handle);
  }
}

static bool nts_uv_run_foreign(void) {
  /* Move the whole batch out under the lock, then run it without one: a task
   * runs compiled code, which can post again from this thread, and holding
   * the lock across that would deadlock on the first one. */
  NtsUvQueue batch;
  uv_mutex_lock(&nts_uv_foreign_lock);
  batch = nts_uv_foreign;
  memset(&nts_uv_foreign, 0, sizeof(nts_uv_foreign));
  uv_mutex_unlock(&nts_uv_foreign_lock);

  bool ran = batch.len != 0;
  NtsTask task;
  while (nts_uv_queue_pop(&batch, &task)) {
    nts_task_run(task);
  }
  nts_storage_free(batch.items);
  return ran;
}

/* Operations the program awaits: while any is outstanding, the cross-thread
 * handle is referenced, so `uv_run` waits for the completion that will come
 * through it instead of returning with nothing registered. */
static uint32_t nts_uv_pending;

static void nts_uv_pending_change(void *state, int delta) {
  (void)state;
  uint32_t before = nts_uv_pending;
  nts_uv_pending = (uint32_t)((int)nts_uv_pending + delta);
  if (before == 0 && nts_uv_pending > 0) {
    uv_ref((uv_handle_t *)&nts_uv_async);
  } else if (before > 0 && nts_uv_pending == 0) {
    uv_unref((uv_handle_t *)&nts_uv_async);
  }
}

static void nts_uv_drain_foreign(uv_async_t *async) {
  (void)async;
  (void)nts_uv_run_foreign();
}

static void nts_uv_post_from_any_thread(void *state, NtsTask task) {
  (void)state;
  /* The one operation with no owner assertion: being callable from a
   * completion thread is its entire purpose. Everything a foreign thread can
   * reach goes through here, which is what keeps heap mutation on one
   * thread. */
  uv_mutex_lock(&nts_uv_foreign_lock);
  nts_uv_queue_push(&nts_uv_foreign, task);
  nts_uv_wakeup(&nts_uv_async);
  uv_mutex_unlock(&nts_uv_foreign_lock);
}

/* --- Installation and teardown ---------------------------------------------
 */

static NtsHostPumpResult nts_uv_pump_one(void *state) {
  (void)state;
  nts_uv_require_owner("pump_one");
  if (nts_uv_running) {
    return NTS_HOST_PUMP_BUSY;
  }
  nts_uv_running = true;
  // An unreferenced async handle alone cannot make uv_run dispatch even an
  // already queued completion. Take that batch before deciding to block.
  if (nts_uv_run_foreign()) {
    nts_uv_running = false;
    return NTS_HOST_PUMP_TURN;
  }
  if (!uv_loop_alive(nts_uv_loop)) {
    nts_uv_running = false;
    return NTS_HOST_PUMP_IDLE;
  }
  (void)uv_run(nts_uv_loop, UV_RUN_ONCE);
  nts_uv_running = false;
  return NTS_HOST_PUMP_TURN;
}

/* These cold callbacks are replaced once, rather than adding an activation
 * check to every task, timer and pending-operation hot path. */
static void nts_uv_start_task(void *state, NtsTask task) {
  nts_uv_require_owner("post_task");
  nts_uv_activate();
  nts_uv_post_task(state, task);
}

static NtsTimerId nts_uv_start_delayed(void *state, NtsTask task,
                                       double delay_ms, bool repeating) {
  nts_uv_require_owner("post_delayed");
  nts_uv_activate();
  return nts_uv_post_delayed(state, task, delay_ms, repeating);
}

static void nts_uv_start_pending(void *state, int delta) {
  nts_uv_require_owner("pending");
  nts_uv_activate();
  nts_uv_pending_change(state, delta);
}

static NtsHostPumpResult nts_uv_start_pump(void *state) {
  nts_uv_require_owner("pump_one");
  if (nts_uv_running) {
    return NTS_HOST_PUMP_BUSY;
  }
  nts_uv_running = true;
  bool ran = nts_uv_run_foreign();
  nts_uv_running = false;
  if (ran) {
    return NTS_HOST_PUMP_TURN;
  }
  return nts_uv_active ? nts_uv_pump_one(state) : NTS_HOST_PUMP_IDLE;
}

static uv_loop_t *nts_uv_native_loop(void *state) {
  (void)state;
  return nts_uv_host_loop();
}

static double nts_uv_timer_now(void *state) {
  return (double)uv_now(nts_uv_native_loop(state));
}

static const NtsHost nts_uv_host = {
    .post_task = nts_uv_post_task,
    .post_delayed = nts_uv_post_delayed,
    .cancel_delayed = nts_uv_cancel_delayed,
    .timer_now = nts_uv_timer_now,
    .timer_refer = nts_uv_timer_refer,
    .post_from_any_thread = nts_uv_post_from_any_thread,
    .is_owner_thread = nts_uv_is_owner,
    .enqueue_microtask = 0,
    .pump_one = nts_uv_pump_one,
    .pending = nts_uv_pending_change,
    .state = 0,
    .loop = nts_uv_native_loop,
};

static void nts_uv_activate(void) {
  uv_mutex_lock(&nts_uv_foreign_lock);
  if (!nts_uv_loop) {
    nts_uv_loop = uv_default_loop();
    if (!nts_uv_loop) {
      nts_uv_fail("could not create the default loop");
    }
  }
  if (uv_idle_init(nts_uv_loop, &nts_uv_idle) != 0) {
    nts_uv_fail("could not create the task handle");
  }
  if (uv_async_init(nts_uv_loop, &nts_uv_async, nts_uv_drain_foreign) != 0) {
    nts_uv_fail("could not create the cross-thread handle");
  }
  /* The unreferenced wakeup does not keep a program alive by itself. Pending
   * operations reference it before starting a worker that will complete. */
  uv_unref((uv_handle_t *)&nts_uv_async);
  nts_uv_active = true;
  nts_uv_wakeup = uv_async_send;
  if (nts_uv_foreign.len != 0) {
    uv_async_send(&nts_uv_async);
  }
  uv_mutex_unlock(&nts_uv_foreign_lock);
  nts_host_activate(&nts_uv_host);
}

void nts_uv_host_install(uv_loop_t *loop) {
  if (nts_uv_installed) {
    nts_uv_fail("installed twice");
  }
  nts_uv_loop = loop;
  nts_uv_owner = uv_thread_self();
  nts_uv_dropped = 0;
  nts_uv_pending = 0;
  nts_uv_active = false;
  nts_uv_wakeup = nts_uv_no_wakeup;

  if (uv_mutex_init(&nts_uv_foreign_lock) != 0) {
    nts_uv_fail("could not create the foreign-post lock");
  }
  NtsHost host = nts_uv_host;
  host.post_task = nts_uv_start_task;
  host.post_delayed = nts_uv_start_delayed;
  host.pump_one = nts_uv_start_pump;
  host.pending = nts_uv_start_pending;
  nts_host_install(&host);
  nts_uv_installed = true;
  if (loop) {
    nts_uv_activate();
  }
}

int nts_uv_host_run(void) {
  nts_uv_require_owner("run");
  if (nts_uv_running) {
    nts_uv_fail("recursive loop entry");
  }
  nts_uv_running = true;
  (void)nts_uv_run_foreign();
  int alive = nts_uv_active ? uv_run(nts_uv_loop, UV_RUN_DEFAULT) : 0;
  nts_uv_running = false;
  return alive;
}

/* One non-blocking turn that polls even when nothing else is alive.
 *
 * The cross-thread handle is unreferenced, so a program with nothing left to
 * do exits, and `uv_run` with nothing alive returns without polling. Two
 * things are then left undone that a foreign loop watching the backend
 * descriptor depends on. A handle's descriptor is registered with the backend
 * on a poll, not when the handle starts, so until one has polled a post from
 * another thread wakes nothing the foreign loop can see. And the wakeup a post
 * leaves is consumed by a poll: until it is, the handle stays marked sent and
 * no later post writes another, so an edge-triggered watcher (CoreFoundation's
 * `CFFileDescriptor`) never hears of a post again and the run loop sleeps with
 * the task queued, while a level-triggered one (GLib's) spins. Held for the
 * turn, the handle makes the loop alive, and the turn polls. Afterwards it is
 * held only if an awaited operation holds it. */
static void nts_uv_turn(void) {
  uv_ref((uv_handle_t *)&nts_uv_async);
  (void)uv_run(nts_uv_loop, UV_RUN_NOWAIT);
  if (nts_uv_pending == 0) {
    uv_unref((uv_handle_t *)&nts_uv_async);
  }
}

int nts_uv_host_backend_fd(void) {
  nts_uv_require_owner("backend_fd");
  if (!nts_uv_active) {
    nts_uv_activate();
  }
  /* Asked by a foreign loop about to watch it: registered now, so a post
   * made before that loop's first pump is one it sees. */
  if (!nts_uv_running) {
    nts_uv_running = true;
    nts_uv_turn();
    nts_uv_running = false;
  }
  return uv_backend_fd(nts_uv_loop);
}

int nts_uv_host_backend_timeout(void) {
  nts_uv_require_owner("backend_timeout");
  if (!nts_uv_active) {
    nts_uv_activate();
  }
  /* The loop's cached "now" is from its last iteration, and the timeout is
   * measured from it; without the update a foreign loop that ran for a while
   * would be told to sleep for time that has already passed. */
  uv_update_time(nts_uv_loop);
  /* libuv answers 0 for a loop with nothing alive -- "run me now", which is
   * what `uv_run` wants to hear, since it would return at once. A foreign loop
   * hears it as "always ready" and spins, and at GLib's default priority that
   * starved every idle source: a click posted with `g_idle_add` never ran.
   * Nothing alive means nothing due; a post from another thread still arrives,
   * because the async handle wakes the backend descriptor. */
  if (!uv_loop_alive(nts_uv_loop)) {
    return -1;
  }
  return uv_backend_timeout(nts_uv_loop);
}

uv_loop_t *nts_uv_host_loop(void) {
  nts_uv_require_owner("loop");
  if (!nts_uv_active) {
    nts_uv_activate();
  }
  return nts_uv_loop;
}

void nts_uv_host_on_schedule(void (*scheduled)(void)) {
  nts_uv_require_owner("on_schedule");
  nts_uv_scheduled = scheduled;
}

void nts_uv_host_pump(void) {
  nts_uv_require_owner("pump");
  if (nts_uv_running) {
    return;
  }
  nts_uv_running = true;
  (void)nts_uv_run_foreign();
  if (nts_uv_active) {
    nts_uv_turn();
  }
  nts_uv_running = false;
}

/* Every timer this host started and the program never cancelled.
 *
 * Over the slot table rather than `uv_walk`, which was the first version and
 * was wrong: it identified a timer as "a `UV_TIMER` on this loop" and cast it
 * to one of ours. The loop is not necessarily ours -- an embedder passes its
 * own -- so a timer belonging to anything else would have been read as an
 * `NtsUvTimer` and its `slot` used as an index. The slot table is the thing
 * that actually knows, and it costs one pass either way.
 *
 * Found by this suite's watchdog, which is a `uv_timer_t` the host did not
 * start. */
static void nts_uv_close_timers(void) {
  for (uint32_t index = 0; index < nts_uv_slots_len; index++) {
    NtsUvTimer *timer = nts_uv_slots[index].timer;
    if (!timer) {
      continue;
    }
    uv_timer_stop(&timer->handle);
    NtsTask task = timer->task;
    /* Releases the slot, so the next iteration reads a null. */
    nts_uv_timer_retire(timer);
    if (task.drop) {
      task.drop(task.state);
    }
    nts_uv_dropped++;
  }
}

void nts_uv_host_shutdown(void) {
  if (!nts_uv_installed) {
    return;
  }
  nts_uv_require_owner("shutdown");

  if (nts_uv_active) {
    uv_idle_stop(&nts_uv_idle);
    uv_close((uv_handle_t *)&nts_uv_idle, 0);
    uv_close((uv_handle_t *)&nts_uv_async, 0);
    nts_uv_close_timers();
  }

  nts_uv_queue_drop(&nts_uv_tasks);
  uv_mutex_lock(&nts_uv_foreign_lock);
  nts_uv_queue_drop(&nts_uv_foreign);
  uv_mutex_unlock(&nts_uv_foreign_lock);

  /* Let the close callbacks run, which is what frees the timers. */
  if (nts_uv_active) {
    uv_run(nts_uv_loop, UV_RUN_NOWAIT);
    uv_run(nts_uv_loop, UV_RUN_NOWAIT);
  }

  uv_mutex_destroy(&nts_uv_foreign_lock);
  nts_storage_free(nts_uv_slots);
  nts_uv_slots = 0;
  nts_uv_slots_len = 0;
  nts_uv_slots_capacity = 0;
  nts_uv_free_slot = NTS_UV_NO_SLOT;
  nts_uv_installed = false;
}

uint32_t nts_uv_host_dropped(void) { return nts_uv_dropped; }

NTS_RUNTIME_SYMBOLS_END
