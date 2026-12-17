// A class merged with an interface of its own name, whose accessor pair is
// written and read through it, gives its getter and its setter a slot each.
//
// `hierarchy::number_slots` numbers `Shape#get v` and `Shape#set v`, and the
// access families number both again. The families' re-insert of `get v`
// left the map's length unchanged, so `set v` and the closure entry received
// the same index, and `verify` refused the whole program: "the default
// `Shape#set v@interface1@default` of selector 7 is not at its accessor ABI".
// The control (`-control`) is this file without the `interface Shape`
// declaration.

interface Shape {
  tag?: number;
}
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
