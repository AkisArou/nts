// A module `var` declared with no initializer holds `undefined` until a store.
//
// `var count: number;` assigns nothing, so a read after the declaration, in a
// function that runs before the function that assigns it, is `undefined`.
// The declaration counted as the var's readiness and its slot started at the
// type's zero: `0` where node says `undefined`.
//
// Such a var is read early unless a statement of the module's own list
// assigns it first, so its readiness flag is set by a store and never by the
// declaration.
//
// **The control** is `settled`, declared the same way and assigned by the
// statement after its declaration, before anything reads it: nothing can
// read it early, and it needs no flag.

const seen: string[] = [];

function setCount(): void {
  count = 1;
}

function readCount(): number | undefined {
  return count;
}

function kindOfCount(): string {
  return typeof count;
}

seen.push(String(readCount()), kindOfCount());
var count: number;
seen.push(String(readCount()), kindOfCount());
setCount();
seen.push(String(readCount()), kindOfCount());

var settled: number;
settled = 4;

function readSettled(): number {
  return settled;
}

seen.push(String(readSettled()));

export function observed(n: number): string {
  return `${seen.join(",")}:${n}`;
}

export function afterEvaluation(n: number): number {
  return count + settled + n;
}
