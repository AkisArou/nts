// expect: emit-c --napi -> NTS1001 a C function pointer needs a function declared with `function`: an inline function expression is allocated as a closure object, and if it captures anything there is nowhere to put that in a bare code pointer is not supported by this lowering yet
//
// The control for `a-tick-binding-takes-the-closure-handle`, differing in one
// thing: the binding has no `@ntsAbi managed`. Under the native ABI a
// callback parameter is a bare C function pointer, which a capturing closure
// cannot be (a C callback with a context is a `Closure<F>`). The same missing
// tag refused `internal/tick.ts`'s `nextTick` in every runtime corpus (#893),
// there worded for its `(...args: Args) => void` parameter, which has no C
// type at all. This refusal is the native ABI's rule, not a gap.

declare function nts_next_tick(callback: () => void): void;

const seen: string[] = [];

function nextTick<A extends unknown[]>(callback: (...args: A) => void, ...args: A): void {
  nts_next_tick(() => {
    callback(...args);
  });
}

export function order(): string {
  nextTick(() => {
    seen.push("tick");
  });
  return seen.join(",");
}
