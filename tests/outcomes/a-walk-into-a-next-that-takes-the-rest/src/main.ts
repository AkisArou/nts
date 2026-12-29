// run: build
//
// A `for...of` over a field typed `IterableIterator<number>`, holding a class
// whose `next` takes `IterableIterator`'s rest as the interface types it
// (`...[]: [] | [any]`). The walk calls the interface slot with the receiver
// alone, and the slot, declared from `Count#next`'s own parameters, takes the
// rest array too, so the verifier rejects the program: "invalid HIR:
// CallArgumentCount { callee: \"IterableIterator<9>#next\", expected: 2,
// found: 1 }". Node prints walked=60. Found in #1857 (main 5dbc63609b09 gives
// the same); the fix is a walk that passes an empty packed array of the
// slot's rest type, under the same rule as a packed call through the slot (#1871).
// The control, a-walk-into-a-next-that-takes-the-rest-control, differs only in
// `next` taking no rest, and agrees.
class Count implements IterableIterator<number> {
  n = 0;
  [Symbol.iterator](): IterableIterator<number> {
    return this;
  }
  next(...[]: [] | [any]): IteratorResult<number> {
    this.n++;
    return this.n > 3 ? { value: 0, done: true } : { value: this.n * 10, done: false };
  }
}
class Holder {
  it: IterableIterator<number> = new Count();
}
let total = 0;
for (const v of new Holder().it) total += v;
observe("walked", String(total));
done();
