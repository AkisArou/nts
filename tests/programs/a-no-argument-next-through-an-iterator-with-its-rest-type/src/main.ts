// A no-argument `it.next()` through a field typed `Iterator<number>`, on a class whose `next`
// takes the rest exactly as the interface types it (`[] | [any]`): the packed empty array is
// the one the slot declares, so the call dispatches. The control of
// `tests/refusals/a-no-argument-next-through-an-iterator-implemented-without-a-rest` (no rest)
// and `tests/refusals/a-no-argument-next-through-an-iterator-with-another-rest-type`
// (`[] | [number]`).
//
// Each count stops at 8: the generated cases pass n up to 2^53 - 1, and every
// behaviour shows within a few rounds. Zero, negative and NaN keep their meaning.

class Count implements Iterator<number> {
  n = 0;
  next(...[]: [] | [any]): IteratorResult<number> {
    this.n++;
    return this.n > 3 ? { value: 0, done: true } : { value: this.n * 10, done: false };
  }
}

class Holder {
  it: Iterator<number> = new Count();
}

export function stepped(n: number): number {
  const count = Math.min(n, 8);
  const it = new Holder().it;
  let total = n;
  for (let i = 0; i < count + 1; i++) {
    const r = it.next();
    if (!r.done) total += r.value;
  }
  return total;
}
