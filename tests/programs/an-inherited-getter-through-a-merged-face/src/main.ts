// The inherited getter needs a supplier that casts its receiver to Shape.
// The control drops the interface merge, so the read uses class dispatch.

interface Shape { tag?: number; }
class Shape {
  get a(): number {
    return 1;
  }
}

class Square extends Shape {
  get a(): number {
    return 20;
  }
}

class Circle extends Shape {
  radius = 3;
}

function pick(n: number): Shape {
  return n > 0 ? new Square() : new Circle();
}

export function readA(n: number): number {
  return pick(n).a;
}
