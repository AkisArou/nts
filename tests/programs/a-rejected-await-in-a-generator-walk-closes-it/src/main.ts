// A rejected `await` inside a walk of a generator reaches the `catch` around
// the walk, and closes the generator on its way there. A rejection reaches
// only the innermost handler, so a walk that put its close on the exit stack
// without a handler inside it sent the rejection to the function's promise:
// the `catch` never ran and the generator was never closed. The control,
// `a-thrown-error-in-a-generator-walk-closes-it`, throws instead of awaiting.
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

async function failing(): Promise<number> {
  throw new Error("rejected");
}

/** Caught around the walk, and the generator closed: once per call. */
export async function caughtAndClosed(n: number): Promise<number> {
  const count = Math.min(n, 8);
  closed = 0;
  let caught = 0;
  for (let i = 0; i < count; i++) {
    try {
      for (const _ of numbers()) {
        await failing();
      }
    } catch {
      caught += 1;
    }
  }
  return closed * 1000 + caught;
}
