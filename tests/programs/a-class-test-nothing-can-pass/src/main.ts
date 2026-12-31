// A class test whose class nothing makes answers `false`, and its arm is not
// compiled. The subjects are such tests, each beside a control of the same
// shape whose class something does make: a class kept in an array, the copies
// of a generic, a class made only in the arm another class reaches, a class
// extending a typed array, and the errors this program never writes `new` for
// and the runtime raises.

class Base {
  held: number;
  constructor(held: number) {
    this.held = held;
  }
  score(): number {
    return this.held;
  }
}
class Never extends Base {
  override score(): number {
    return this.held * 1000;
  }
}
class Apart extends Base {}
class Kept extends Base {
  override score(): number {
    return this.held * 10;
  }
}

function pick(n: number): Base {
  return n > 3 ? new Kept(n) : new Base(n);
}

function kind(value: unknown): number {
  if (value instanceof Never) return 1 + value.score();
  if (value instanceof Apart) return 2 + value.held;
  if (value instanceof Kept) return 3 + value.score();
  return value instanceof Base ? 4 : 0;
}

export function oneShape(n: number): string {
  const apart = new Apart(n);
  const all: unknown[] = [pick(n), pick(0), n, "text", null, undefined, { held: n }];
  return `${apart.held + 1}:${all.map((value) => kind(value)).join()}`;
}

// The first link's only maker is in the arm the second one reaches, and the
// other pair is the same with a first link that is made.
class First extends Base {}
class Second extends Base {}
class MadeFirst extends Base {}
class MadeSecond extends Base {}

function follow(value: Base): Base {
  if (value instanceof First) return new Second(value.held + 1);
  if (value instanceof MadeFirst) return new MadeSecond(value.held + 1);
  return value;
}

export function chained(n: number): string {
  const seen: number[] = [];
  for (const start of [pick(n), new MadeFirst(n)]) {
    const next = follow(start);
    seen.push(next instanceof Second ? 1 : 0, next instanceof MadeSecond ? 1 : 0, next.held);
  }
  return seen.join();
}

class Box<T> {
  value: T;
  constructor(value: T) {
    this.value = value;
  }
}
class ApartBox<T> {
  value: T;
  constructor(value: T) {
    this.value = value;
  }
}

export function generic(n: number): string {
  const apart = new ApartBox(n);
  const all: unknown[] = [new Box(n), new Box(`${n}`), n];
  const kinds = all.map((value) =>
    value instanceof ApartBox ? "apart" : value instanceof Box ? "box" : "none",
  );
  return `${apart.value + 1}:${kinds.join()}`;
}

class Bytes extends Uint8Array {}
class NeverBytes extends Uint8Array {}

export function views(n: number): string {
  const all: unknown[] = [new Bytes(n & 7), new Uint8Array(n & 7)];
  return all
    .map((value) => {
      const own = value instanceof Bytes ? value.length : -1;
      return `${own} ${value instanceof NeverBytes} ${value instanceof Uint8Array}`;
    })
    .join();
}

class NeverError extends Error {}

function raised(attempt: () => unknown): string {
  try {
    return `no ${attempt()}`;
  } catch (error) {
    if (error instanceof NeverError) return "never";
    if (error instanceof RangeError) return "range";
    if (error instanceof SyntaxError) return "syntax";
    return error instanceof TypeError ? "type" : error instanceof Error ? "error" : "other";
  }
}

export function raisedByTheRuntime(n: number): string {
  const digits = (n & 7) + 200;
  const text = n > 3 ? "{" : "[1]";
  return [
    raised(() => (1.5).toFixed(digits)),
    raised(() => "ab".repeat(-digits)),
    raised(() => JSON.parse(text)),
  ].join();
}
