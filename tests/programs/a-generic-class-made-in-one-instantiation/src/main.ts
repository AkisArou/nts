// A generic class made in one instantiation only, called through its base.
// Each instantiation has its own layout; reachability keeps the row of the
// one that is made, and the call through the base lands in it.

abstract class Holder {
  abstract size(n: number): number;
}

class Box<T> extends Holder {
  constructor(readonly value: T) {
    super();
  }

  size(n: number): number {
    return n + 1;
  }

  get(): T {
    return this.value;
  }
}

function measure(h: Holder, n: number): number {
  return h.size(n);
}

export function madeAsNumbers(n: number): number {
  const b = new Box<number>(n * 2);
  return measure(b, n) + b.get();
}
