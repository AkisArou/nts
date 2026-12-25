// The control of `a-closure-only-typed-beside-a-printed-closure`, one change
// away: the two closures the fixture only types are also called, so they are
// made, and their entries are kept and named. It compiles under
// `-Wall -Wextra -Werror` before and after #1789.
//
// The printed text is compared as the sweep compares it: nts prints a
// function as a built-in by decision (`docs/language/boundaries.md`), so the
// three conversions must agree with each other, not with node's source text.

export function onlyAsked(n: number): string {
  const v: (x: number) => number = (x: number): number => x + n;
  return typeof v + v(1);
}

function spellings(v: (x: number) => number): string {
  return String(v) === `${v}` && String(v) === "" + v ? "one text" : "three";
}

export function printed(n: number): string {
  return spellings((x: number): number => x + n);
}

export function onlyAskedLater(n: number): string {
  const v: (s: string) => string = (s: string): string => s + n;
  return typeof v + v("a");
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
