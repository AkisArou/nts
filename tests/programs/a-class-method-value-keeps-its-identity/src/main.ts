// Direct private calls also exercise the control in
// a-private-method-a-subclass-names-apart, whose layout needs no method values.
class Counter {
  x: number;
  constructor(x: number) {
    this.x = x;
  }
  #step(add: number): number {
    return this.x + add;
  }
  get #stepValue(): (add: number) => number {
    return this.#step;
  }
  read(): (add: number) => number {
    return this.#stepValue;
  }
  readFrom(other: unknown): (add: number) => number {
    return (other as Counter).#step;
  }
  direct(add: number): number {
    return this.#step(add);
  }
  #receiver(): unknown {
    return this;
  }
  readReceiver(): () => unknown {
    return this.#receiver;
  }
  static #twice(n: number): number {
    return n * 2;
  }
  static read(): (n: number) => number {
    return Counter.#twice;
  }
}

export function instanceIdentity(n: number): string {
  const a = new Counter(n);
  const b = new Counter(n + 1);
  return String(a.read() === a.read()) + "," + String(a.read() === b.read()) + "," + a.direct(1);
}

export function staticIdentity(n: number): string {
  const twice = Counter.read();
  return String(twice === Counter.read()) + "," + twice(n);
}

export function erasedReceiver(n: number): string {
  const c = new Counter(n);
  const f = c.readReceiver();
  return typeof ((n & 1) === 0 ? f.call(c) : f());
}

export function brand(n: number): string {
  const a = new Counter(n);
  const other: unknown = (n & 1) === 0 ? a : {x: n};
  try {
    return String(a.readFrom(other) === a.read());
  } catch (e) {
    return (e as Error).name;
  }
}

let beforeRead = 0;
class Callback {
  x: number;
  saved: (add: number) => number;
  constructor(x: number) {
    this.x = x;
    this.saved = this.#step;
  }
  #step(add: number): number {
    beforeRead += 1;
    return this.x + add;
  }
}

function callBare(callback: (add: number) => number, add: number): number {
  return callback(add);
}

export function storedCallback(n: number): string {
  beforeRead = 0;
  const holder = new Callback(7);
  try {
    return String((n & 1) === 0 ? holder.saved(n) : callBare(holder.saved, n));
  } catch (e) {
    return beforeRead + "," + (e as Error).name + ": " + (e as Error).message;
  }
}

class Base {
  x = 7;
  step(n: number): number {
    return this.x + n;
  }
  protected readX(): number {
    return this.x;
  }
}

class Derived extends Base {
  override step(n: number): number {
    return super.readX() + n + 10;
  }
  readBase(): (n: number) => number {
    return super.step;
  }
}

function readPublic(receiver: Base): (n: number) => number {
  return receiver.step;
}

export function publicIdentity(n: number): string {
  const a = new Base();
  const b = new Derived();
  const f = readPublic(a);
  const g = readPublic(b);
  return String(f === readPublic(a)) + "," +
    String(g === readPublic(new Derived())) + "," + String(f === g) + "," +
    f.call(b, n) + "," + g.apply(new Derived(), [n]) + "," + g.bind(new Derived())(n);
}

export function prototypeIdentity(): boolean {
  return new Derived().readBase() === Base.prototype.step;
}

export function bareOverride(n: number): string {
  const instance = new Derived();
  const bare = readPublic(instance);
  try {
    return String((n & 1) === 0 ? instance.step(n) : bare(n));
  } catch (e) {
    return (e as Error).name + ": " + (e as Error).message;
  }
}
