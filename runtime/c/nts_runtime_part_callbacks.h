/* Callbacks. */
#ifndef NTS_RUNTIME_ROOT
#error "Include this file through nts_runtime.c"
#endif

/* The process key, drawn unless it is drawn (below). */
static void nts_hash_key_draw(void);

/* A callback bridge is entering compiled code. Paired with `nts_callback_leave`
   around the call and nothing else, so the count is the number of foreign
   frames between here and the outermost landing. */
/* A C library calling back into compiled code, on the thread that owns this
 * environment.
 *
 * The check is the same one `nts_promise_join` makes, for the same reason:
 * everything below here -- `in_callback`, the reference counts, the heap -- is
 * plain memory reached through a `_Thread_local` pointer that *defaults to one
 * shared environment*. A second thread entering here increments `in_callback`
 * without synchronisation and allocates against another thread's heap.
 *
 * **What it catches and what it does not.** `nts_is_owner_thread` delegates to
 * a host, so an embedder that installed one gets a stop here instead of a
 * race. A standalone program has installed no host and the answer is
 * unconditionally true, so a foreign thread reaches this undetected -- the
 * runtime has no way of its own to know which thread owns it, and inventing
 * one here would be a second answer to a question the host already owns.
 * Stated rather than papered over. */
void nts_callback_enter(void) {
  /* A host can call a method of a class the product registered, or a
   * callback it was handed, from its own constructor. Either exists only once
   * the product's code or its registrars have run, and its start (103) runs
   * before both in the same object, the key and the literal table together.
   * Of the products that have callbacks, only a program without literals has
   * no start; for it the key is the whole of its hash state, which this draws
   * unless it is drawn. */
  nts_hash_key_draw();
  if (!nts_is_owner_thread()) {
    fprintf(stderr, "nts: a callback entered compiled code from a thread this "
                    "environment does not own\n");
    abort();
  }
  nts_environment_current()->in_callback++;
}
/* The task `nts_callback_leave` posts for a callback that returned to
 * compiled code: empty, since `nts_task_run`'s checkpoint around it is the
 * point. */
static void nts_posted_checkpoint(void *state) {
  (void)state;
  nts_environment_current()->checkpoint_posted = false;
}

void nts_callback_leave(void) {
  NtsEnvironment *environment = nts_environment_current();
  environment->in_callback--;
  /* A foreign loop handing control back: the outermost callback has returned
   * and no compiled task is running (`depth` 0), so this is the loop's turn
   * ending, and node checkpoints at every one of those. Entered from a task
   * instead -- a `g_signal_emit` inside a timer -- `depth` is not 0, and the
   * task's own `nts_leave` is the checkpoint, after it runs to completion. */
  if (environment->checkpoint_after_callbacks &&
      environment->in_callback == 0 && environment->depth == 0) {
    if (environment->returns_to_loop == NULL ||
        environment->returns_to_loop()) {
      nts_checkpoint();
    } else if (!environment->checkpoint_posted) {
      /* Compiled code below, which runs on first: the jobs at the loop's next
       * turn, or after module evaluation, whichever is first. */
      environment->checkpoint_posted = true;
      nts_post_task(
          (NtsTask){.run = nts_posted_checkpoint, .drop = NULL, .state = NULL});
    }
  }
}

bool nts_in_callback(void) {
  return nts_environment_current()->in_callback != 0;
}

void nts_checkpoint_after_callbacks(bool on) {
  nts_environment_current()->checkpoint_after_callbacks = on;
}

void nts_callbacks_return_to_loop_when(bool (*at_loop)(void)) {
  nts_environment_current()->returns_to_loop = at_loop;
}
