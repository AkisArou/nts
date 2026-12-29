// The control for `a-rejected-await-in-a-generator-walk-closes-it`: the same
// walk, left by a `throw` written in its body rather than a rejected `await`.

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
  closed = 0;
  let caught = 0;
  for (let i = 0; i < n; i++) {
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
