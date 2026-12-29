/* Checkpoint. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* --- Tasks, the host seam, and the checkpoint ------------------------------
 *
 * See docs/language/async.md. The short version: the runtime owns the two
 * queues and the checkpoint because their ordering is observable, and the host
 * owns the loop because it is the platform's. The vtable is what makes a
 * deterministic test host possible, which is why it is a vtable rather than a
 * compile-time choice.
 */

void nts_host_install(const NtsHost *host) {
  nts_env->host = *host;
  nts_env->host_installed = true;
  nts_env->node_timer = 0;
}

static void nts_require_host(const char *what) {
  if (!nts_env->host_installed) {
    fprintf(stderr, "nts: %s before a host was installed\n", what);
    abort();
  }
}

void nts_host_activate(const NtsHost *host) {
  nts_require_host("host activation");
  if (!nts_env->host.is_owner_thread || !nts_is_owner_thread()) {
    fprintf(stderr,
            "nts: host activation from a thread that does not own it\n");
    abort();
  }
  nts_env->host.post_task = host->post_task;
  nts_env->host.post_delayed = host->post_delayed;
  nts_env->host.cancel_delayed = host->cancel_delayed;
  nts_env->host.pump_one = host->pump_one;
  nts_env->host.pending = host->pending;
}

struct uv_loop_s *nts_host_loop(void) {
  if (!nts_env->host_installed || !nts_env->host.loop) {
    return NULL;
  }
  if (!nts_is_owner_thread()) {
    fprintf(stderr, "nts: host loop from a thread that does not own it\n");
    abort();
  }
  return nts_env->host.loop(nts_env->host.state);
}

/* A growable ring of tasks.
 *
 * A ring rather than a list because the drain is FIFO and the whole point is
 * that it stays FIFO: reaction order is what the specification pins. Its
 * capacity is a power of two -- sixteen, doubled -- so a position wraps with a
 * mask: every `await` pushes and shifts once, and the two divisions `%` cost
 * were a twentieth of `event-loop-promises`. */

/* Doubling, out of line: it runs a few times in a program's life, and inline
 * it kept the push -- once per `await` -- from being inlined where it is
 * queued. */
static NTS_NOINLINE void nts_queue_grow(NtsQueue *queue) {
  uint32_t capacity = queue->capacity ? queue->capacity * 2u : 16u;
  NtsTask *items =
      (NtsTask *)nts_heap_alloc((size_t)capacity * sizeof(NtsTask), 0);
  if (!items) {
    fprintf(stderr, "nts: out of memory growing a task queue\n");
    abort();
  }
  /* Unrolled into the new order, so the ring starts at zero again. */
  for (uint32_t i = 0; i < queue->len; i++) {
    items[i] = queue->items[(queue->head + i) & (queue->capacity - 1u)];
  }
  nts_heap_free(queue->items);
  queue->items = items;
  queue->head = 0;
  queue->capacity = capacity;
}

static inline void nts_queue_push(NtsQueue *queue, NtsTask task) {
  if (__builtin_expect(queue->len == queue->capacity, 0)) {
    nts_queue_grow(queue);
  }
  queue->items[(queue->head + queue->len) & (queue->capacity - 1u)] = task;
  queue->len++;
}

static bool nts_queue_shift(NtsQueue *queue, NtsTask *out) {
  if (queue->len == 0) {
    return false;
  }
  *out = queue->items[queue->head];
  queue->head = (queue->head + 1u) & (queue->capacity - 1u);
  queue->len--;
  return true;
}

void nts_enqueue_microtask(NtsTask task) {
  /* A host that owns checkpointing owns the queue with it, so there is one
   * ordering rather than two interleaved. */
  if (nts_env->host_installed && nts_env->host.enqueue_microtask) {
    nts_env->host.enqueue_microtask(nts_env->host.state, task);
    return;
  }
  nts_queue_push(&nts_env->microtask_queue, task);
}

void nts_enqueue_tick(NtsTask task) {
  nts_queue_push(&nts_env->tick_queue, task);
}

bool nts_has_pending_work(void) {
  return nts_env->microtask_queue.len != 0 || nts_env->tick_queue.len != 0;
}

/* The checkpoint.
 *
 *     do {
 *         while (tick = ticks.shift())  tick()
 *         drain microtasks until empty
 *     } while (ticks is not empty)
 *
 * Two queues, because `process.nextTick`'s runs ahead of the microtask queue
 * and a tick enqueued *by* a microtask runs in a second pass of the same
 * checkpoint rather than in the next macrotask. A profile that never enqueues
 * a tick makes the inner loop a no-op and this is exactly the ECMAScript
 * checkpoint -- it generalizes rather than special-cases, which is why it is
 * here from the start rather than retrofitted around programs that would then
 * change order.
 *
 * The drain runs to fixpoint, so a program can starve the host loop. That is
 * the specified behaviour and the alternative reorders observable output;
 * starvation is a program bug rather than a scheduling policy.
 *
 * Named for what a stack trace should call it. */
/* A collection where the program has gone quiet.
 *
 * Candidates are otherwise only examined when the buffer fills -- ten thousand
 * roots -- so a program that ends before that ends holding every dead cycle it
 * made. A hundred async calls held four hundred promises that one forced pass
 * reclaimed to nothing, which from the outside is indistinguishable from a
 * leak.
 *
 * The end of a checkpoint is the natural place: both queues are empty by
 * construction when it runs, so the program is between jobs and holding nothing
 * it is in the middle of. It costs one comparison when nothing is buffered,
 * which is the common case, and 50,000 async calls went from 14ms holding 44
 * objects to 9ms holding none -- faster, because memory reused promptly beats
 * memory that grows.
 *
 * It could not go in until `Promise.all` stopped freeing its result array three
 * times. Running the collector disturbs the allocator, and freed memory nobody
 * has reused still holds the right numbers: the bug was invisible until
 * something else wanted the same bytes.
 *
 * Not a replacement for the threshold. A program that never reaches a
 * checkpoint -- no promises, no timers -- still relies on the buffer filling,
 * and one that makes cycles far faster than it checkpoints still wants the
 * bound the threshold gives it. */
/* A node as a candidate root, the way a release makes an object one. */
static void nts_holder_root(NtsHeader *node) {
  nts_paint(node, NTS_PURPLE);
  nts_buffer_root(node);
}

static void nts_collect_at_checkpoint(void) {
  if (nts_env->collecting || nts_env->draining) {
    return;
  }
  /* And a foreign object that let go of something on its own side -- a window
   * destroyed, dropping its child -- which released nothing of ours, so its
   * cycle is looked at only if someone asks. */
  for (uint32_t family = 0; family < NTS_FAMILIES; family++) {
    if (nts_holders[family] != NULL) {
      nts_holders[family]->fallen(nts_holder_root);
    }
  }
  if (nts_env->roots_len == 0) {
    return;
  }
  nts_collect_cycles();
}

/* The candidate list's first capacity, and its least after a look for handled
   ones. */
#define NTS_REJECTED_ROOM 32u

static NtsPromise **nts_rejected_room(uint32_t capacity) {
  NtsPromise **room =
      (NtsPromise **)nts_heap_alloc((size_t)capacity * sizeof *room, 0);
  if (!room) {
    fprintf(stderr, "nts: out of memory recording a rejected promise\n");
    abort();
  }
  return room;
}

/* Let go of the candidates that have a handler by now, in a job of its own.
 *
 * A loop that catches a rejected `await` each turn makes one candidate a turn
 * and is one checkpoint from start to end, so a list that only the checkpoint
 * clears held every promise and reason the loop ever made: 2 GB for ten
 * million, where node holds none.
 *
 * **A job, and not part of the rejection that fills the list.** Letting go of a
 * promise can be the end of its reason, and a foreign object's release may run
 * program code, which settling a promise never does: the compiler moves reads
 * of the program's bindings across a settlement on that ground
 * (`runtime::settles_private_promise`). A job is where program code runs
 * anyway, and the order of the program's own jobs does not see one more.
 *
 * The list is replaced before anything is released, so a release that rejects,
 * subscribes or checkpoints finds it whole. What stays keeps its order, which
 * is the order of the reports. At least half of the new room is free, so a
 * look at n candidates follows n / 2 rejections: a constant for each, and
 * nothing on the path that attaches a handler. */
static void nts_drop_handled_rejections(void *state) {
  (void)state;
  NtsPromise **held = nts_env->rejected;
  uint32_t end = nts_env->rejected_len;
  uint32_t kept = 0;
  for (uint32_t at = nts_env->rejected_at; at < end; at++) {
    kept += !held[at]->handled;
  }
  if (kept == end - nts_env->rejected_at) {
    return;
  }
  uint32_t capacity = NTS_REJECTED_ROOM;
  while (capacity / 2u < kept) {
    capacity *= 2u;
  }
  NtsPromise **room = nts_rejected_room(capacity);
  uint32_t handled = 0;
  kept = 0;
  for (uint32_t at = nts_env->rejected_at; at < end; at++) {
    if (held[at]->handled) {
      held[handled++] = held[at];
    } else {
      room[kept++] = held[at];
    }
  }
  nts_env->rejected = room;
  nts_env->rejected_at = 0;
  nts_env->rejected_len = kept;
  nts_env->rejected_cap = capacity;
  for (uint32_t at = 0; at < handled; at++) {
    nts_release((NtsHeader *)held[at]);
  }
  nts_heap_free(held);
}

/* A promise that rejected with nothing listening, remembered until the
   checkpoint can decide. Retained: the program may hold no other reference to
   it, and the report needs its reason. */
static void nts_rejection_candidate(NtsPromise *promise) {
  if (nts_env->rejected_len == nts_env->rejected_cap) {
    uint32_t held = nts_env->rejected_len;
    uint32_t capacity = held == 0 ? NTS_REJECTED_ROOM : held * 2u;
    NtsPromise **room = nts_rejected_room(capacity);
    if (held != 0) {
      memcpy(room, nts_env->rejected, (size_t)held * sizeof *room);
      nts_enqueue_microtask((NtsTask){.run = nts_drop_handled_rejections});
    }
    nts_heap_free(nts_env->rejected);
    nts_env->rejected = room;
    nts_env->rejected_cap = capacity;
  }
  nts_retain((NtsHeader *)promise);
  nts_env->rejected[nts_env->rejected_len++] = promise;
}

/* **The half `nts_process_ticks_and_rejections` was named for and did not do.**
 *
 * Node's `processTicksAndRejections` drains the queues and then reports every
 * rejection still unhandled; this runtime borrowed the name and only ever
 * drained. The cost was the worst shape a defect has: an `async` entry point
 * that threw printed nothing and exited **0**, so every failing async program
 * read as a clean run. It was found by a WinRT fixture whose missing line
 * looked like a missing feature.
 *
 * After the drain, because that is the rule: a handler attached during the turn
 * -- `p.catch(...)` on the next line, an `await` in a task the queue held --
 * handles the rejection, and one attached later does not.
 *
 * `nts_uncaught` is the reporter rather than a sentence of its own: node ends
 * an unhandled rejection exactly as it ends an uncaught throw, an embedder that
 * wants the value gets it through the same path, and the exit status is 1 for
 * the same reason. The descriptor carries the reason's fixed string-message
 * projection, so the shared reporter describes the original value without
 * a separate promise-side representation of its message. */
static void nts_report_unhandled_rejections(void) {
  while (nts_env->rejected_at < nts_env->rejected_len) {
    /* Out of the list before its release or its report, either of which can
       come back here: a release may run program code that checkpoints, and an
       embedder that survives the report finds the ones after it next time. */
    NtsPromise *promise = nts_env->rejected[nts_env->rejected_at++];
    if (promise->state == NTS_PROMISE_REJECTED && !promise->handled) {
      NtsValue reason = nts_promise_reason(promise);
      nts_value_retain(reason);
      nts_release((NtsHeader *)promise);
      nts_uncaught(reason, 0);
    }
    nts_release((NtsHeader *)promise);
  }
  nts_env->rejected_at = nts_env->rejected_len = 0;
}

/* What a checkpoint does after its drain, whoever drained: this runtime
   (`nts_process_ticks_and_rejections`) or a host that owns the queue
   (`nts_host_checkpoint_end`). `previous` is whether a checkpoint was already
   running when this one began. */
static void nts_finish_checkpoint(bool previous) {
  nts_collect_at_checkpoint();
  nts_env->checkpoint_active = previous;
  /* Only the outermost checkpoint reports. A nested one -- a capability that
     re-enters compiled code and checkpoints inside its own work -- has not
     finished the turn, so a handler still to be attached would be called
     unhandled. */
  if (!previous && nts_env->rejected_len != 0) {
    nts_report_unhandled_rejections();
  }
}

static void nts_process_ticks_and_rejections(void) {
  bool previous = nts_env->checkpoint_active;
  nts_env->checkpoint_active = true;
  NtsTask task;
  do {
    while (nts_queue_shift(&nts_env->tick_queue, &task)) {
      task.run(task.state);
    }
    while (nts_queue_shift(&nts_env->microtask_queue, &task)) {
      task.run(task.state);
    }
  } while (nts_env->tick_queue.len != 0);
  nts_finish_checkpoint(previous);
}
