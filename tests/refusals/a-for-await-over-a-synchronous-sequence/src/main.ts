// expect: nothing refused
//
// `for await (const v of [1, 2])` awaits each element, so the loop gives other
// work a turn even where nothing in it is a promise. The elements, their order
// and their sum are the same as a plain `for...of`'s: only the order against
// other work tells them apart, which is what every arm records.
// `tests/programs/a-for-await-over-a-synchronous-sequence` holds the exact
// microtasks.

let log = 0;
function note(digit: number): void {
  log = log * 10 + digit;
}

/** Suspends once, then writes a 9 from the microtask queue. */
async function otherWork(): Promise<number> {
  await Promise.resolve(0);
  note(9);
  return 0;
}

/** Under test: an array. */
export async function overAnArray(n: number): Promise<number> {
  log = 0;
  const held = otherWork();
  for await (const v of [1, 2]) note(v);
  await held;
  return log + (n & 0);
}

function* two(): Generator<number> {
  yield 1;
  yield 2;
}

/** Under test: a synchronous generator, which refuses for the same reason. */
export async function overASyncGenerator(n: number): Promise<number> {
  log = 0;
  const held = otherWork();
  for await (const v of two()) note(v);
  await held;
  return log + (n & 0);
}

/** Control: the same loop without `await`, which claims no suspension. */
export async function plainForOf(n: number): Promise<number> {
  log = 0;
  const held = otherWork();
  for (const v of [1, 2]) note(v);
  await held;
  return log + (n & 0);
}

async function* asyncTwo(): AsyncGenerator<number> {
  yield 1;
  yield 2;
}

/** Control: `for await` over an async generator, which does suspend. */
export async function overAnAsyncGenerator(n: number): Promise<number> {
  log = 0;
  const held = otherWork();
  for await (const v of asyncTwo()) note(v);
  await held;
  return log + (n & 0);
}
