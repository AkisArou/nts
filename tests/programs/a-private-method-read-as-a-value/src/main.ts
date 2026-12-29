// A private method read as a value is one function, whichever instance it is
// read from and however often: `#m` lives with the class, not with the object
// (test262 `private-method-comparison.js`). Calling the value passes the
// call's `this`, as for any function read off an object; one that reads
// `this` checks the brand, and one that does not runs with any receiver.
//
// The control, `a-private-member-on-its-own-instance`, calls each private method
// directly, where no function value is made.

class Counter {
  #start: number;
  constructor(start: number) {
    this.#start = start;
  }
  #step(k: number): number {
    return this.#start + k;
  }
  #twice(k: number): number {
    return k * 2;
  }
  get step(): (k: number) => number {
    return this.#step;
  }
  get twice(): (k: number) => number {
    return this.#twice;
  }
}

/** Read from two instances: the same function, both times. */
export function sameAcrossInstances(n: number): number {
  const a = new Counter(10);
  const b = new Counter(20);
  return (a.step === b.step ? 1000 : 0) + a.step.call(b, n);
}

/** Read twice from one instance: the same function. */
export function sameTwice(n: number): number {
  const a = new Counter(n);
  return (a.twice === a.twice ? 1000 : 0) + a.step.call(a, 1);
}

/** A body that does not read `this` runs with none. */
export function calledBare(n: number): number {
  const twice = new Counter(0).twice;
  return twice(n);
}
