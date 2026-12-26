// expect: emit-c --napi -> NTS2009 `BroadcastWriter#@symbol0` cannot be emitted because it calls `BroadcastWriter#fail`

// Reduced from BroadcastWriter's disposal path in runtime/node/stream/src/iter/broadcast.ts
// and the EventTarget listener's weak resource in runtime/web-platform/src/core/events.ts.
// Async disposal calls fail, pending reject and then signal cleanup. NTS2006
// refuses cleanup's removeEventListener call, and NTS2009 takes the callers.
// codegen/c's backend_refusals_leave_no_unused_declarations checks both codes.
// The control omits the call to fail(), so disposal still reads the initialized
// promise and there is no set-only initializer store. Signal cleanup still
// has the same NTS2006 refusal in both projects.

interface AbortSignalLike {
  removeEventListener(type: "abort", listener: () => void): void;
}

interface ListenerRecord {
  readonly weakResource: WeakRef<object> | null;
}

class EventTarget {
  readonly #listeners: ListenerRecord[] = [];

  removeEventListener(type: "abort", listener: () => void): void {
    void type;
    void listener;
    for (const item of this.#listeners) item.weakResource?.deref();
  }
}

class AbortSignal extends EventTarget implements AbortSignalLike {}

let initializers = 0;
function makeResolved(): Promise<void> {
  initializers++;
  return Promise.resolve();
}
const resolvedVoid = makeResolved();

class PendingBroadcastWrite {
  readonly #signal: AbortSignalLike;
  readonly #onAbort: () => void;

  constructor(signal: AbortSignalLike, onAbort: () => void) {
    this.#signal = signal;
    this.#onAbort = onAbort;
  }

  reject(): void {
    this.#cleanupSignal();
  }

  #cleanupSignal(): void {
    this.#signal.removeEventListener("abort", this.#onAbort);
  }
}

export class BroadcastWriter {
  readonly #pending: PendingBroadcastWrite;

  constructor(signal: AbortSignalLike, onAbort: () => void) {
    this.#pending = new PendingBroadcastWrite(signal, onAbort);
  }

  fail(): void {
    this.#pending.reject();
  }

  [Symbol.asyncDispose](): Promise<void> {
    this.fail();
    return resolvedVoid;
  }
}

// Exercise the compiled module, including its initializer, in both projects.
export function surviving(n: number): number { return n + initializers; }
