// The control for `a-merged-face-getter-keeps-its-own-slot`: the same file
// without the `interface Shape` declaration merged into the class. With no
// interface face there is no access family, so one pass numbers the slots,
// and this agreed with node before the fix as after it.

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

const apply = (f: (k: number) => number, k: number): number => f(k);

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

export function viaClosure(n: number): number {
  return apply((k) => k * 2, n);
}
