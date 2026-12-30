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

// Walking the field passes an empty packed array to the iterator slot.
export function walked(): number {
  let total = 0;
  for (const value of new Holder().it) total += value;
  return total;
}
