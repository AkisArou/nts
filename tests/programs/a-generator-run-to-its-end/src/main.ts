// The control for `a-generator-left-early-is-closed`: each generator is walked
// to its end rather than left early, so nothing has to close it, and every
// answer agrees with node before and after #1857.
//
// Each count stops at 8: the generated cases pass n up to 2^53 - 1, and every
// behaviour shows within a few rounds. Zero, negative and NaN keep their meaning.

function* counting(): Generator<number> {
  yield 1;
  yield 2;
}

let cleaned = 0;

function* guarded(): Generator<number> {
  try {
    yield 1;
    yield 2;
  } finally {
    cleaned += 1;
  }
}

/** Run to the end by a walk, by `const [, , ,]` and by `next()`: done afterwards. */
export function closes(n: number): number {
  const count = Math.min(n, 8);
  let finished = 0;
  for (let i = 0; i < count; i++) {
    const left = counting();
    for (const step of left) {
      if (step === 3) break;
    }
    if (left.next().done) finished += 1;
    const unpacked = counting();
    const [, , ,] = unpacked;
    if (unpacked.next().done) finished += 10;
    const returned = counting();
    returned.next();
    if (returned.next().done === false && returned.next().done) finished += 100;
  }
  return finished;
}

/** The `finally` runs once per walk, at its end. */
export function cleansUp(n: number): number {
  const count = Math.min(n, 8);
  cleaned = 0;
  for (let i = 0; i < count; i++) {
    for (const step of guarded()) {
      if (step === 3) break;
    }
    const [, , ,] = guarded();
    const returned = guarded();
    returned.next();
    returned.next();
    returned.next();
  }
  return cleaned;
}

let walked: Generator<number> = counting();

/**
 * A walk over a generator made elsewhere, inside a walk that closes: the inner
 * step goes through the frame's slot, and only a `try` would make that a
 * refusal (test262 `for-of/nested.js`).
 */
export function nestedOverOneMadeElsewhere(n: number): number {
  const count = Math.min(n, 8);
  let sum = 0;
  for (let i = 0; i < count; i++) {
    for (const outer of counting()) {
      walked = counting();
      for (const inner of walked) {
        sum += outer * 10 + inner;
      }
    }
  }
  return sum;
}
