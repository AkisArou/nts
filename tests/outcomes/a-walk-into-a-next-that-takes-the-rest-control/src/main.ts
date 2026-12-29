// The control for a-walk-into-a-next-that-takes-the-rest: the same walk over
// the same field, with `next` taking no rest, so the slot takes the receiver
// alone as the walk passes it. Node prints walked=60.
class Count implements IterableIterator<number> {
  n = 0;
  [Symbol.iterator](): IterableIterator<number> {
    return this;
  }
  next(): IteratorResult<number> {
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
