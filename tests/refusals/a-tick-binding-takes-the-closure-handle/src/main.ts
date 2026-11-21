// expect: emit-c --napi -> calls exports.order() === "tick:1a,tick,micro,tick-from-micro"
// control: typeof exports.order === "function"
//
// **Kept as a guard** for `process.nextTick`'s binding (#893), run in an addon
// linked with `runtime/node/internal/*.c`, so the call reaches `tick.c`.
//
// `internal/tick.ts` declared `nts_next_tick(callback, args)` without
// `@ntsAbi managed`. Under the native ABI a TypeScript function has no C type,
// so every runtime corpus refused `nextTick`, `triggerUncaughtException` and
// `Channel#publish` behind it; the sibling `-control` is that declaration and
// still refuses. The `args` tuple could not cross either: the runtime calls a
// closure through its call slot alone, so it cannot spread arguments whose
// types only the program knows. The binding takes a callback with no
// parameters, crossing as the closure handle as `nts_node_enqueue_microtask`'s
// does, and the generic wrapper captures the rest parameter, as `tick.ts`'s
// does.
//
// The order is node's: every tick before the microtasks, and a tick queued by
// a microtask in the same checkpoint's next pass. An addon export does not
// checkpoint on return, so the export runs one itself.

/** @ntsAbi managed */
declare function nts_next_tick(callback: () => void): void;

/** @ntsAbi managed */
declare function nts_node_enqueue_microtask(callback: () => void): void;

/** @ntsAbi intrinsic */
declare function nts_checkpoint(): void;

const seen: string[] = [];

function nextTick<A extends unknown[]>(callback: (...args: A) => void, ...args: A): void {
  nts_next_tick(() => {
    callback(...args);
  });
}

export function order(): string {
  nts_node_enqueue_microtask(() => {
    seen.push("micro");
    nextTick(() => {
      seen.push("tick-from-micro");
    });
  });
  nextTick(
    (n: number, s: string) => {
      seen.push(`tick:${n}${s}`);
    },
    1,
    "a",
  );
  nextTick(() => {
    seen.push("tick");
  });
  nts_checkpoint();
  return seen.join(",");
}
