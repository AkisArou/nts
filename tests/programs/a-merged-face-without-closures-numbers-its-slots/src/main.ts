// The program of `a-merged-face-getter-keeps-its-own-slot` with no closure, so
// no uniform slot follows the members.
//
// `Shape` is a class merged with an interface of its own name, so its getters
// were numbered twice: once by `hierarchy::number_slots` and again by the
// access families, whose re-insert left the map's length unchanged and gave
// that length to every later key. With nothing after the members, that index
// lay one past the table, and the compiler panicked building a subclass's
// table (`member_layouts.rs`: "index out of bounds: the len is 3 but the
// index is 3"). The control (`-control`) is this file without the
// `interface Shape` declaration.

interface Shape {
  tag?: number;
}
class Shape {
  get a(): number {
    return 1;
  }
  get b(): number {
    return 2;
  }
  get c(): number {
    return 3;
  }
}

class Square extends Shape {
  get a(): number {
    return 10;
  }
  get b(): number {
    return 20;
  }
  get c(): number {
    return 30;
  }
}

class Circle extends Shape {
  get a(): number {
    return 100;
  }
  get b(): number {
    return 200;
  }
  get c(): number {
    return 300;
  }
}

function pick(n: number): Shape {
  return n > 0 ? new Square() : new Circle();
}

/** Through the merged type: a `Square` or a `Circle`, held as `Shape`. */
export function readA(n: number): number {
  return pick(n).a;
}

export function readB(n: number): number {
  return pick(n).b;
}

export function readC(n: number): number {
  return pick(n).c;
}

/** All three from one receiver, so a shared entry cannot agree by luck. */
export function readAll(n: number): number {
  const shape = pick(n);
  return shape.a * 10000 + shape.b * 100 + shape.c;
}

/** Through each subclass's own static type, beside the merged face. */
export function readOwn(n: number): number {
  const square = new Square();
  const circle = new Circle();
  return n > 0 ? square.a + square.b + square.c : circle.a + circle.b + circle.c;
}
