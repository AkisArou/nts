// A no-argument `it.next()` on an object literal held at its own type: the call names the
// literal's `next`, which takes no argument, and none is packed. The control of
// `tests/refusals/a-no-argument-next-through-an-iterator-an-object-literal-answers`, where
// `counter` returns the same literal as `Iterator<number>`.
//
// Each count stops at 8: the generated cases pass n up to 2^53 - 1, and every
// behaviour shows within a few rounds. Zero, negative and NaN keep their meaning.

function counter(): { next(): IteratorResult<number> } {
  let n = 0;
  return {
    next(): IteratorResult<number> {
      n++;
      return n > 3 ? { value: 0, done: true } : { value: n * 10, done: false };
    },
  };
}

export function stepped(n: number): number {
  const count = Math.min(n, 8);
  const it = counter();
  let total = n;
  for (let i = 0; i < count + 1; i++) {
    const r = it.next();
    if (!r.done) total += r.value;
  }
  return total;
}
