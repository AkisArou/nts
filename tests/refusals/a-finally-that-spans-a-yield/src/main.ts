// expect: nothing refused
//
// A generator whose `finally` spans a `yield` compiles, and leaving a walk of
// it early runs that `finally`: synchronously by resuming the frame to return
// (#1857), and for an async generator by a close the walk awaits (#1848). Each
// kind is walked to its end and left by `break`; `viaCatch` is the control,
// whose `catch` has nothing to run on the way out.
//
// All six places the corpus wrote this shape are `async function*`:
// node's `fs/promises` `watch`, `timers/promises` `setInterval` and four in
// `stream`.

let closed = 0;

function* guarded(limit: number): Generator<number> {
  try {
    for (let i = 0; i < limit; i++) yield i;
  } finally {
    closed = closed + 1;
  }
}

/** Walked to its end. */
export function toExhaustion(n: number): number {
  closed = 0;
  let total = 0;
  for (const v of guarded(n & 3)) total += v;
  return total * 10 + closed;
}

/** Left early: the `finally` runs. */
export function leftByBreak(n: number): number {
  closed = 0;
  let total = 0;
  for (const v of guarded(8)) {
    if (v > (n & 3)) break;
    total += v;
  }
  return total * 10 + closed;
}

function* caught(limit: number): Generator<number> {
  try {
    for (let i = 0; i < limit; i++) yield i;
  } catch {
    closed = closed + 100;
  }
}

/** Control: a `catch` spanning a `yield`. */
export function viaCatch(n: number): number {
  closed = 0;
  let total = 0;
  for (const v of caught(n & 3)) total += v;
  return total * 10 + closed;
}

async function* guardedAsync(limit: number): AsyncGenerator<number> {
  try {
    for (let i = 0; i < limit; i++) yield i;
  } finally {
    closed = closed + 1;
  }
}

/** The shape all six corpus sites have, walked to its end. */
export async function asyncToExhaustion(n: number): Promise<number> {
  closed = 0;
  let total = 0;
  for await (const v of guardedAsync(n & 3)) total += v;
  return total * 10 + closed;
}

/** The same, left early: the walk awaits the close. */
export async function asyncLeftByBreak(n: number): Promise<number> {
  closed = 0;
  let total = 0;
  for await (const v of guardedAsync(8)) {
    if (v > (n & 3)) break;
    total += v;
  }
  return total * 10 + closed;
}
