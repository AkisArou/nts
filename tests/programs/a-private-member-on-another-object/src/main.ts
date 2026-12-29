// A private member reached on an object that does not carry its class's brand
// throws node's `TypeError` for the access's form. TypeScript makes a class
// with a private member nominal, so only an object of another identity typed
// as the class can arrive: here, through a method taken as a value and called
// on it. `Counter` has a field, so the other object fails the body's layout
// test before the body runs; `Greeter` has none, so a literal shares its
// layout, and the test at the access decides. The control,
// `a-private-member-on-its-own-instance`, calls each on an instance.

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

class Other {
  count = 5;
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

function receiver(n: number): object {
  return n % 2 === 0 ? {} : new Other();
}

/** Each form of access to `Counter`'s members, on another object. */
export function counterForms(n: number): number {
  const counter = new Counter();
  const other = receiver(n);
  return (
    attempt(() => counter.readCount.call(other)) +
    attempt(() => counter.writeCount.call(other, n)) +
    attempt(() => counter.bump.call(other)) +
    attempt(() => counter.callStep.call(other)) +
    attempt(() => counter.readDoubled.call(other)) +
    attempt(() => counter.writeReset.call(other, n))
  );
}

/** `Greeter`'s, where the access itself tests the receiver. */
export function greeterForms(n: number): number {
  const greeter = new Greeter();
  const other = {};
  return attempt(() => greeter.greet.call(other)) + attempt(() => greeter.name.call(other)) + n;
}
