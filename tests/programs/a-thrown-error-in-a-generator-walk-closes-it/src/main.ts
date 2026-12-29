// The control for `a-rejected-await-in-a-generator-walk-closes-it`: the same
// walk, left by a `throw` written in its body rather than a rejected `await`.
//
// Each count stops at 8: the generated cases pass n up to 2^53 - 1, and every
// behaviour shows within a few rounds. Zero, negative and NaN keep their meaning.

let closed = 0;

function* numbers(): Generator<number> {
  try {
    yield 1;
    yield 2;
  } finally {
    closed += 1;
  }
}

/** Caught around the walk, and the generator closed: once per call. */
export async function caughtAndClosed(n: number): Promise<number> {
  const count = Math.min(n, 8);
  closed = 0;
  let caught = 0;
  for (let i = 0; i < count; i++) {
    try {
      for (const _ of numbers()) {
        throw new Error("thrown");
      }
    } catch {
      caught += 1;
    }
  }
  return closed * 1000 + caught;
}
