// A `typeof Shape` parameter may hold any class that extends Shape, or one that
// fits it, and a static read, written or called through it is that class's.

class Shape {
  static sides = 0;
  static label = "shape";
  static describe(): string {
    return this.label + this.sides;
  }
  static area(n: number): number {
    return n;
  }
  static get twice(): number {
    return this.sides * 2;
  }
  size = 1;
}
class Square extends Shape {
  static override sides = 4;
  static override label = "square";
  static override area(n: number): number {
    return n * n;
  }
}
class Tile extends Square {}
class Blob extends Shape {
  static override area(n: number): number {
    if (n > 2) throw new RangeError("blob" + n);
    return -n;
  }
}
// Extends nothing, and fits.
class Dot {
  static sides = 1;
  static label = "dot";
  static describe(): string {
    return "a dot";
  }
  static area(n: number): number {
    return n / 2;
  }
  static twice = 2;
  size = 0;
}

function read(shape: typeof Shape): string {
  return shape.sides + shape.label + shape.twice;
}

export function reads(): string {
  return [read(Shape), read(Square), read(Tile), read(Blob), read(Dot)].join();
}

function call(shape: typeof Shape, n: number): string {
  try {
    return shape.describe() + shape.area(n);
  } catch (error) {
    return error instanceof RangeError ? error.message : "other";
  }
}

export function calls(n: number): string {
  return [call(Shape, n), call(Square, n), call(Tile, n), call(Blob, n), call(Dot, n)].join();
}

class Gauge {
  static level = 1;
}
class Fine extends Gauge {
  static override level = 2;
}
class Rough extends Gauge {}

function raise(gauge: typeof Gauge, to: number): void {
  gauge.level = to;
  gauge.level += 1;
  gauge.level++;
}

export function writes(n: number): string {
  Gauge.level = 1;
  raise(Fine, n);
  const first = Gauge.level + "," + Fine.level + "," + Rough.level;
  raise(Rough, n + 1);
  return first + "|" + Gauge.level + "," + Fine.level + "," + Rough.level;
}
