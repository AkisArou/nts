// expect: into an array typed as the interface declares the rest, and the implementations take another array type
//
// `it.next()` with no argument packs `Iterator<number>`'s rest, `[] | [any]`, into an array of
// erased values, and `Count#next` takes `[] | [number]`, an array of numbers: the slot,
// declared from `Count#next`'s own parameters, would receive an array of another type
// (invalid HIR). Refused by name until the slot adapts the packed array to what its
// implementations take. Node prints `10 31 63` for n = 0, 1, 3.
//
// The control, `tests/programs/a-no-argument-next-through-an-iterator-with-its-rest-type`,
// differs in one thing: `Count#next` takes the rest as `[] | [any]`, the interface's own type.

class Count implements Iterator<number> {
  n = 0;
  next(...[]: [] | [number]): IteratorResult<number> {
    this.n++;
    return this.n > 3 ? { value: 0, done: true } : { value: this.n * 10, done: false };
  }
}

class Holder {
  it: Iterator<number> = new Count();
}

export function stepped(n: number): number {
  const it = new Holder().it;
  let total = n;
  for (let i = 0; i < n + 1; i++) {
    const r = it.next();
    if (!r.done) total += r.value;
  }
  return total;
}
