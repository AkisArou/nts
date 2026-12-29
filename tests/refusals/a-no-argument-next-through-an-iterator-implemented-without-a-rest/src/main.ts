// expect: a call through an interface method with a rest parameter, implemented by `Count#next` without one
//
// `it.next()` with no argument still packs `Iterator`'s rest (`...[value]: [] | [TNext]`) into
// one array, an empty one, and `Count#next` declares no position for it: the slot, declared
// from `Count#next`'s own parameters, would take one argument fewer than the call passes
// (invalid HIR). Refused by name until the slot has one calling convention every
// implementation adapts to. Node prints `10 31 63` for n = 0, 1, 3.
//
// The control, `tests/programs/a-no-argument-next-through-an-iterator-with-its-rest-type`,
// differs in one thing: `Count#next` takes the rest as the interface types it.

class Count implements Iterator<number> {
  n = 0;
  next(): IteratorResult<number> {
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
