// run: check
//
// A `typeof Shape` value chosen at run time, held in a local, a field or a type
// argument, answers for the class it holds. The parameters that hold a class
// named at the call are tests/programs/a-class-held-in-a-value-answers-for-its-own-statics.
// Kept apart because the JVM declines storing a subclass's constructor in a slot
// declared `typeof Shape` when it reaches more than one such slot (NTS4001,
// #867).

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

function pick(n: number): typeof Shape {
  const at = Math.abs(Math.trunc(n)) % 4;
  return at === 0 ? Shape : at === 1 ? Square : at === 2 ? Tile : Blob;
}

export function parameter(n: number): string {
  const read = (shape: typeof Shape): string => shape.sides + shape.label + shape.twice;
  return read(Shape) + "," + read(Square) + "," + read(Tile) + "," + read(Blob) + "," + read(pick(n));
}

export function calls(n: number): string {
  const shape = pick(n);
  try {
    return shape.describe() + shape.area(n);
  } catch (error) {
    return (error as Error).message;
  }
}

function bound<T extends typeof Shape>(shape: T, n: number): string {
  return shape.describe() + shape.area(n);
}

export function generic(n: number): string {
  return bound(Shape, n) + "," + bound(Square, n) + "," + bound(Tile, 3);
}

class Holder {
  constructor(readonly shape: typeof Shape) {}
  describe(): string {
    return this.shape.describe() + this.shape.sides;
  }
}

export function held(n: number): string {
  return new Holder(pick(n)).describe() + new Holder(Square).describe();
}

class Named extends Shape {
  static self(): typeof Shape {
    return this;
  }
}
class Renamed extends Named {
  static override label = "renamed";
}

export function returned(): string {
  return Named.self().describe() + Renamed.self().describe() + String(Renamed.self() === Renamed);
}
