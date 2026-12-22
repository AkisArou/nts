// backend: llvm
// run: check
//
// A hole in a `string[]` grown by `length` arrives as `undefined` when a call
// spreads the array into a `string[]` rest parameter, which its type says it
// cannot be. The callee has already folded its uses of each element on that
// word, so the read of the hole stops by name instead of answering
// (docs/foundations/objects.md#holes), on every route a spread takes into a
// rest: a closure read from an array (`aClosureFromAnArray`), `apply`
// (`apply`) and a closure in a constant (`aClosureInAConstant`). Before the
// spread's absence told "admits neither" from "admits `undefined`", these
// three read the hole as a null string and crashed. It is to give
// `undefined` once a read may be undefined despite its type (#1742).
//
// The control, `aClosureFromAnArrayOfThePushed`, differs in one thing: its
// array has the same length and was grown by `push`, so it has no hole and
// agrees with node.

function lengths(...r: string[]): number {
  let n = 0;
  for (const s of r) {
    n += s.length;
  }
  return n;
}

const counted = (...r: string[]): number => {
  let n = 0;
  for (const s of r) {
    n += s.length;
  }
  return n;
};

const closures: ((...r: string[]) => number)[] = [counted];

function grown(n: number): string[] {
  const xs: string[] = ["a", "b"];
  xs.length = 4;
  xs[3] = "d" + n;
  return xs;
}

function pushed(n: number): string[] {
  const xs: string[] = ["a", "b"];
  xs.push("c");
  xs.push("d" + n);
  return xs;
}

export function aClosureFromAnArrayOfThePushed(n: number): number {
  return closures[n & 0](...pushed(n));
}

export function aClosureFromAnArray(n: number): number {
  return closures[n & 0](...grown(n));
}

export function apply(n: number): number {
  return lengths.apply(undefined, grown(n));
}

export function aClosureInAConstant(n: number): number {
  return counted(...grown(n));
}
