// A class merged with an interface of its own name, whose getters are read
// through it, gives each getter its own dispatch slot.
//
// Two passes number a member's slot: `hierarchy::number_slots` for a member
// the class hierarchy dispatches, and the access families for a field read
// through an interface face. Merging makes `Shape` both, so both reached
// `Shape#get a`. The families inserted it again at the map's length, which an
// overwrite does not grow, so every later key got that same index: `a`, `b`
// and `c` all dispatched through one entry, and every read answered `c`
// (300 300 300 where node answers 100 200 300). Found on JetStream WSL, where
// `Func#get origin` and `Func#get shaderType` shared slot 140.
//
// Every subclass declares all three getters, so each read reaches a getter
// its receiver's own class supplies. The control (`-control`) is this file
// without the `interface Shape` declaration: no face, no family, one
// numbering pass. The closure gives the program uniform slots after the
// members; without one the collision ran past the table
// (`a-merged-face-without-closures-numbers-its-slots`).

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
