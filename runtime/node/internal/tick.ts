// The shared implementation behind `process.nextTick` and internal users.
//
// A callback that must run after the current operation finishes but before any
// I/O. Node keeps its own queue, drained between phases of the event loop;
// keeping that queue below `node:process` avoids making every core module depend
// on the public Process object and prevents an events/process initialization
// cycle. The public method delegates here, so there is still exactly one queue.

import { AsyncContextFrame } from "./async-context.ts";
import {
  emitAfter,
  emitBefore,
  emitDestroy,
  emitInit,
  getDefaultTriggerAsyncId,
  initHooksExist,
  newAsyncId,
} from "./async-hooks.ts";

/**
 * Queue `callback` on the runtime's tick queue, which drains ahead of the
 * microtasks at every checkpoint (`tick.c`).
 *
 * The callback takes nothing: the runtime calls a closure through its call
 * slot alone, and only the program knows a callback's parameters, so the
 * arguments travel in the closure rather than beside it.
 */
/** @ntsAbi managed */
declare function nts_next_tick(callback: () => void): void;

/**
 * Queue `callback`, carrying the current context to it.
 *
 * The wrapper is not free and is not optional. A tick is a gap the engine does
 * not bridge: unlike a promise continuation, nothing links the callback to the
 * code that scheduled it, so the asynchronous context has to be picked up here
 * and put back there by hand. Anything reading `AsyncLocalStorage` inside a
 * `nextTick` depends on this, and so does every hook that wants to see one.
 *
 * The same closure carries the arguments. It exists for the context anyway,
 * so holding `args` costs one more capture, not a second allocation; the
 * array itself is the rest parameter's, never copied.
 */
export function nextTick<A extends unknown[]>(
  callback: (...args: A) => void,
  ...args: A
): void {
  const asyncId = newAsyncId();
  const trigger = getDefaultTriggerAsyncId();
  const frame = AsyncContextFrame.current();

  // Node calls this a TickObject and hands it to hooks as the resource. It
  // carries the work. Its identity remains in this statically typed closure;
  // Node's private Symbol slots are an internal observation, not public API.
  const resource = {
    callback,
    args,
  };
  if (initHooksExist()) emitInit(asyncId, "TickObject", trigger, resource);

  nts_next_tick(() => {
    const prior = AsyncContextFrame.exchange(frame);
    emitBefore(asyncId, trigger, resource);
    try {
      callback(...args);
    } finally {
      // In this order: `after` closes the scope the callback ran in, and
      // `destroy` says the tick is finished. Reversing them would report a
      // resource destroyed while its own scope was still open.
      emitAfter(asyncId);
      emitDestroy(asyncId);
      AsyncContextFrame.setCurrent(prior);
    }
  });
}

/**
 * Report an error that has nowhere to go.
 *
 * A subscriber that throws must not take down the publisher -- the publisher
 * did nothing wrong -- but the error must not vanish either. Node re-raises it
 * on the next tick, where it becomes an uncaught exception with the usual
 * handling.
 */
export function triggerUncaughtException(err: unknown): void {
  nextTick(() => {
    throw err;
  });
}
