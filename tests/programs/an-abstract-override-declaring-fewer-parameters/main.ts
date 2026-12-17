// An abstract class redeclaring a method with fewer parameters than the one it
// overrides, implemented below it and called through the root. On the JVM the
// shorter declaration is a second method, and the abstract class is where the
// bridge to the root's descriptor has to be: a concrete subclass that agrees
// with its abstract parent gets none of its own.
abstract class Shape {
  abstract describe(width: number): string;

  measure(width: number): number {
    return this.describe(width).length;
  }
}

abstract class Fixed extends Shape {
  count = 0;

  abstract describe(): string;
}

class Dot extends Fixed {
  describe() {
    this.count += 2;
    return "dot";
  }
}

class Point extends Fixed {
  describe() {
    this.count += 3;
    return "point!";
  }
}

class Line extends Shape {
  describe(width: number): string {
    return width > 3 ? "long line" : "line";
  }
}

export function measured(width: number): number {
  let total = 0;
  for (const shape of [new Dot(), new Point(), new Line()] as Shape[]) {
    total = total * 10 + shape.measure(width);
  }
  return total;
}

// The control: the same hierarchy with every parameter declared.
abstract class Whole extends Shape {
  abstract describe(width: number): string;
}

class Square extends Whole {
  describe(width: number) {
    return width > 2 ? "square" : "sq";
  }
}

export function control(width: number): number {
  let total = 0;
  for (const shape of [new Square(), new Line()] as Shape[]) {
    total = total * 10 + shape.measure(width);
  }
  return total;
}
