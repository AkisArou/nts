// The control for `a-merged-face-accessor-pair-keeps-its-own-slots`: the same
// file without the `interface Shape` declaration merged into the class, so
// one pass numbers the slots. It agreed with node before the fix.

class Shape {
  stored = 0;
  get v(): number {
    return this.stored;
  }
  set v(value: number) {
    this.stored = value;
  }
}

class Square extends Shape {
  get v(): number {
    return this.stored * 2;
  }
  set v(value: number) {
    this.stored = value + 100;
  }
}

class Circle extends Shape {
  get v(): number {
    return this.stored * 3;
  }
  set v(value: number) {
    this.stored = value + 1000;
  }
}

function pick(n: number): Shape {
  return n > 0 ? new Square() : new Circle();
}

const apply = (f: (k: number) => number, k: number): number => f(k);

/** Written and read back through the merged type. */
export function writeThenRead(n: number): number {
  const shape = pick(n);
  shape.v = n;
  return shape.v * 100000 + shape.stored;
}

/** Read alone, so a getter reaching the setter's entry would show. */
export function readOnly(n: number): number {
  const shape = pick(n);
  shape.stored = n;
  return shape.v;
}

/** Written alone, so a setter reaching the getter's entry would show. */
export function writeOnly(n: number): number {
  const shape = pick(n);
  shape.v = n;
  return shape.stored;
}

/** Through each subclass's own static type, beside the merged face. */
export function writeOwn(n: number): number {
  const square = new Square();
  const circle = new Circle();
  square.v = n;
  circle.v = n;
  return square.v + circle.v;
}

export function viaClosure(n: number): number {
  return apply((k) => k * 2, n);
}
