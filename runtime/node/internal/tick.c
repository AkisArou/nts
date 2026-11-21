#include "nts_node.h"

/* `process.nextTick`'s queue is the runtime's own.
 *
 * `nts_enqueue_tick` is the queue every checkpoint drains ahead of the
 * microtasks, to a fixpoint: a tick queued by a microtask runs in the same
 * checkpoint's next pass, before anything the loop does next. That is node's
 * order, and `internal/tick.ts` relies on it rather than keeping a queue of
 * its own.
 *
 * The callback crosses as the closure handle, as `nts_node_enqueue_microtask`'s
 * does, and runs once: `nts_callback_task` with `repeating` false gives the
 * reference back by running. It takes nothing, because the runtime calls a
 * closure through `nts_closure_call_slot` alone; the arguments `nextTick` was
 * given are captured by the closure that `tick.ts` passes here. */
void nts_next_tick(NtsHeader *callback) {
    nts_enqueue_tick(nts_callback_task(callback, nts_closure_call_slot, false));
}
