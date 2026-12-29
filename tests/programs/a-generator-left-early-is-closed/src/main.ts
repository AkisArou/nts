// A generator left before its end is closed (`IteratorClose`): its next
// `next()` answers done, and the `finally` around the `yield` it stopped at
// runs. Before #1857 a `break`, a short array pattern and `return()` left it
// suspended, so `next()` resumed it, and the `finally` never ran. The control,
// `a-generator-run-to-its-end`, walks each one to its end instead.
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

/** Closed by a `break`, by `const [,]` and by `return()`: done afterwards. */
export function closes(n: number): number {
  const count = Math.min(n, 8);
  let finished = 0;
  for (let i = 0; i < count; i++) {
    const left = counting();
    for (const step of left) {
      if (step === 1) break;
    }
    if (left.next().done) finished += 1;
    const unpacked = counting();
    const [,] = unpacked;
    if (unpacked.next().done) finished += 10;
    const returned = counting();
    returned.next();
    if (returned.return(undefined).done && returned.next().done) finished += 100;
  }
  return finished;
}

/** The `finally` a close crosses runs, once per close. */
export function cleansUp(n: number): number {
  const count = Math.min(n, 8);
  cleaned = 0;
  for (let i = 0; i < count; i++) {
    for (const step of guarded()) {
      if (step === 1) break;
    }
    const [,] = guarded();
    const returned = guarded();
    returned.next();
    returned.return(undefined);
  }
  return cleaned;
}
