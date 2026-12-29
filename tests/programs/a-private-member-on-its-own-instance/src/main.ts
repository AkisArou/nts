// The control for `a-private-member-on-another-object`: the same methods,
// taken as values and called on an instance of their own class, where every
// access finds its brand.

class Counter {
  #count = 1;
  #step(): number {
    return 2;
  }
  get #doubled(): number {
    return this.#count * 2;
  }
  set #reset(value: number) {
    this.#count = value;
  }
  readCount(): number {
    return this.#count;
  }
  writeCount(value: number): number {
    return (this.#count = value);
  }
  bump(): number {
    return (this.#count += 1);
  }
  callStep(): number {
    return this.#step();
  }
  readDoubled(): number {
    return this.#doubled;
  }
  writeReset(value: number): number {
    return (this.#reset = value);
  }
}

class Greeter {
  #greet(): number {
    return 3;
  }
  get #name(): number {
    return 4;
  }
  greet(): number {
    const self = this;
    return self.#greet();
  }
  name(): number {
    const read = (): number => this.#name;
    return read();
  }
}

function attempt(run: () => number): number {
  try {
    return run();
  } catch (error) {
    if (!(error instanceof TypeError)) return -1;
    const message = error.message;
    if (message === "Cannot read private member #count from an object whose class did not declare it") return 100;
    if (message === "Cannot write private member #count to an object whose class did not declare it") return 200;
    if (message === "Receiver must be an instance of class Counter") return 300;
    if (message === "Receiver must be an instance of class Greeter") return 400;
    return -2;
  }
}

function receiver(): Counter {
  return new Counter();
}

/** Each form of access to `Counter`'s members, on an instance. */
export function counterForms(n: number): number {
  const counter = new Counter();
  const other = receiver();
  return (
    attempt(() => counter.readCount.call(other)) +
    attempt(() => counter.writeCount.call(other, n)) +
    attempt(() => counter.bump.call(other)) +
    attempt(() => counter.callStep.call(other)) +
    attempt(() => counter.readDoubled.call(other)) +
    attempt(() => counter.writeReset.call(other, n))
  );
}

/** `Greeter`'s, on an instance. */
export function greeterForms(n: number): number {
  const greeter = new Greeter();
  const other = new Greeter();
  return attempt(() => greeter.greet.call(other)) + attempt(() => greeter.name.call(other)) + n;
}
