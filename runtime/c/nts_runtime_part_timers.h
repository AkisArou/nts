/* Timers. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* --- Timers, as a program calls them (docs/records/notebooks/async.md 8, phase
 * C) -------------
 *
 * `setTimeout` and its family are a *capability*, not part of the host
 * contract: a host provides `post_delayed`, and this is the surface built on
 * it. That is why they live here rather than in a host -- both hosts get them
 * unchanged, which is what makes `setTimeout` ordering testable against node
 * on the deterministic one.
 *
 * The callback is a closure, which in this compiler is an object with a
 * method table, so calling it needs the object and a slot. `NtsTask` has room
 * for one state pointer, so the pair becomes a small managed object -- the
 * same shape a promise reaction uses, and traced the same way.
 */

typedef struct {
  NtsHeader header;
  NtsHeader *callback;
  uint32_t slot;
} NtsCallback;

static const uint32_t nts_callback_offsets[] = {
    (uint32_t)offsetof(NtsCallback, callback),
};

static const NtsDescriptor nts_desc_callback = {
    .kind = NTS_KIND_OBJECT,
    .size = (uint32_t)sizeof(NtsCallback),
    .references = 1u,
    .cyclic = 1u,
    .offsets = nts_callback_offsets,
    .name = "Callback",
    .element = NTS_ARRAY_UNKNOWN,
};

static void nts_callback_call(NtsCallback *entry) {
  NtsHeader *callback = entry->callback;
  /* The same cast the emitter makes at every closure call site: the table
   * stores untyped pointers and the caller spells the signature. A timer
   * callback takes nothing and returns nothing, so there is one signature
   * here rather than a family. */
  ((NtsManagedCallbackEntry)callback->descriptor->methods[entry->slot])(
      callback);
}

/* A one-shot: running it is the last thing that happens to it, so running is
 * also what gives the reference back. */
static void nts_callback_run_once(void *state) {
  NtsCallback *entry = (NtsCallback *)state;
  nts_callback_call(entry);
  nts_release((NtsHeader *)entry);
}

/* An interval: the host runs the same task again and again, so the reference
 * is given back once, by `drop`, when it is finally cancelled. Releasing here
 * would free it under the timer that is still holding it. */
static void nts_callback_run_repeating(void *state) {
  NtsCallback *entry = (NtsCallback *)state;
  /* The callback may cancel its own interval, and goes on after: held, so that
   * the drop does not free the closure whose captures it is still reading. */
  nts_retain((NtsHeader *)entry);
  nts_callback_call(entry);
  nts_release((NtsHeader *)entry);
}

static void nts_callback_drop(void *state) { nts_release((NtsHeader *)state); }

NtsTask nts_callback_task(NtsHeader *callback, double slot, bool repeating) {
  NtsCallback *entry = (NtsCallback *)nts_object_new(&nts_desc_callback);
  entry->callback = callback;
  nts_retain(callback);
  entry->slot = (uint32_t)slot;
  NtsTask task;
  task.run = repeating ? nts_callback_run_repeating : nts_callback_run_once;
  task.drop = nts_callback_drop;
  task.state = entry;
  return task;
}

void nts_enqueue_job(NtsHeader *callback, double slot) {
  nts_enqueue_microtask(nts_callback_task(callback, slot, false));
}

/* The delay `setTimeout` and `setInterval` ask a host for, by node's rule: one
 * millisecond for anything under it, `NaN` included, and for anything past
 * 2^31 - 1. So timers asked for 1 and then 0 fire in that order.
 *
 * Here and not in `nts_delay`, which every other caller of the host also goes
 * through and whose zero they may mean. */
static double nts_timeout_delay(double delay_ms) {
  return delay_ms >= 1.0 && delay_ms <= 2147483647.0 ? delay_ms : 1.0;
}

double nts_set_timeout(NtsHeader *callback, double slot, double delay_ms,
                       bool repeating) {
  return (double)nts_post_delayed(nts_callback_task(callback, slot, repeating),
                                  nts_timeout_delay(delay_ms), repeating);
}

void nts_clear_timeout(double id) {
  /* A timer that already fired, or an id from another turn: the host's slot
   * table says so and this is a no-op, which is what `clearTimeout`
   * specifies. */
  nts_cancel_delayed((NtsTimerId)id);
}

double nts_node_timer_now(void) {
  nts_require_host("Node timer clock");
  if (!nts_env->host.timer_now) {
    fprintf(stderr, "nts: this host does not supply a Node timer clock\n");
    abort();
  }
  return nts_env->host.timer_now(nts_env->host.state);
}

static void nts_node_timer_drain(void *state) {
  NtsCallback *entry = state;
  NtsHeader *callback = entry->callback;
  nts_env->node_timer = 0;
  void (*drain)(NtsHeader *, double) =
      (void (*)(NtsHeader *, double))callback->descriptor->methods[entry->slot];
  drain(callback, nts_node_timer_now());
  nts_callback_drop(state);
}

void nts_node_timer_refer(bool referenced) {
  if (nts_env->node_timer && nts_env->host.timer_refer) {
    nts_env->host.timer_refer(nts_env->host.state, nts_env->node_timer,
                              referenced);
  }
}

void nts_node_timer_disarm(void) {
  if (nts_env->node_timer) {
    NtsTimerId timer = nts_env->node_timer;
    nts_env->node_timer = 0;
    nts_cancel_delayed(timer);
  }
}

void nts_node_timer_arm(NtsHeader *drain, double slot, double delay,
                        bool referenced) {
  nts_node_timer_disarm();
  NtsTask task = nts_callback_task(drain, slot, false);
  task.run = nts_node_timer_drain;
  nts_env->node_timer = nts_post_delayed(task, delay, false);
  if (!referenced)
    nts_node_timer_refer(false);
}
