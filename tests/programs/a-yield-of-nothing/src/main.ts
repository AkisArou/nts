// **`yield;` hands a walk `undefined`**, in every slot an element can have.
//
// It was refused by name -- "a `yield` of nothing" -- because a generator that
// yields nothing else had no room for an `undefined`: its element is `void`,
// and `suspend::yielded_slot` gave that slot a number. Lowered into that slot,
// `for (const v of nothing()) seen(v)` read `0`.
//
//   nothing      the element is only ever `undefined`
//   mixed        a number, an `undefined`, a number: an erased slot
//   text, box    a reference, whose slot holds a null pointer
//   closed       a walk left at a bare `yield` runs the `finally`
//   sent         driven by what `next(v)` passes, and never read out of
//   assigned     `[,] = g()` steps `g`, which it did not: the elision was
//                skipped as a hole over an array is
//   control      the same generator, yielding `n`: right before and after
let trace = "";

function seen(value: unknown): void {
  trace += value === undefined ? "u" : String(value);
}

function* nothing(): Generator<undefined, void, unknown> {
  yield;
  yield;
}

export function onlyUndefined(n: number): string {
  trace = "";
  for (const value of nothing()) seen(value);
  return `${trace}${n}`;
}

function* mixed(n: number): Generator<number | undefined, void, unknown> {
  yield n;
  yield;
  yield n + 1;
}

export function besideNumbers(n: number): string {
  trace = "";
  for (const value of mixed(n)) seen(value);
  return trace;
}

function* text(n: number): Generator<string | undefined, void, unknown> {
  yield `<${n}>`;
  yield;
}

export function besideStrings(n: number): string {
  trace = "";
  for (const value of text(n)) seen(value);
  return trace;
}

function* box(n: number): Generator<{ held: number } | undefined, void, unknown> {
  yield { held: n };
  yield;
}

export function besideObjects(n: number): string {
  trace = "";
  for (const value of box(n)) seen(value?.held);
  return trace;
}

function* closed(n: number): Generator<undefined, void, unknown> {
  try {
    yield;
    trace += "resumed";
  } finally {
    trace += `closed${n}`;
  }
}

export function leftAtABareYield(n: number): string {
  trace = "";
  for (const value of closed(n)) {
    seen(value);
    break;
  }
  return trace;
}

function* driven(): Generator<void, void, string> {
  yield;
  yield;
}

export function drivenByItsCaller(n: number): number {
  const steps = driven();
  let count = n & 3;
  while (!steps.next("in").done) count += 1;
  return count;
}

function* counted(n: number): Generator<number, void, unknown> {
  trace += `a${n}`;
  yield n;
  trace += "b";
  yield n + 1;
}

export function assignedElisions(n: number): string {
  trace = "";
  [,] = counted(n);
  trace += ";";
  [, ,] = counted(n);
  return trace;
}

export function control(n: number): string {
  trace = "";
  for (const value of counted(n)) seen(value);
  return trace;
}
