// A closure nothing makes any more keeps no code.
//
// `typeof v` answers "function" without the closure, so the fold leaves each
// `onlyAsked` closure with no allocation. A closure of the same signature is
// handed to the runtime beside it -- printed by `spellings`, scheduled by
// `scheduled` -- and the runtime calls back only into an instance compiled
// code made. So the typed-only closures' entries are unreachable, and kept
// anyway they were C `static`s nothing names, which `-Wall -Wextra -Werror`
// rejects (`-Wunused-function`, #1789): a `#call`, an `#erased_call` and an
// `#erased_call@raises`, one of each kind the runtime-callback edge kept. The
// control calls the two typed-only closures, which makes and keeps them.
//
// The printed text is compared as the sweep compares it: nts prints a
// function as a built-in by decision (`docs/language/boundaries.md`), so the
// three conversions must agree with each other, not with node's source text.

export function onlyAsked(n: number): string {
  const v: (x: number) => number = (x: number): number => x + n;
  return typeof v;
}

function spellings(v: (x: number) => number): string {
  return String(v) === `${v}` && String(v) === "" + v ? "one text" : "three";
}

export function printed(n: number): string {
  return spellings((x: number): number => x + n);
}

export function onlyAskedLater(n: number): string {
  const v: (s: string) => string = (s: string): string => s + n;
  return typeof v;
}

function scheduled(v: (s: string) => string): void {
  setTimeout((): void => {
    v("a");
  }, 0);
}

export function handed(n: number): number {
  scheduled((s: string): string => s + n);
  return n;
}
