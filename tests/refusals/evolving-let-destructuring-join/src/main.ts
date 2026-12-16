// expect: NTS1001 an unannotated `let` whose paths join holding an object and an object, which no one storage holds
//
// An unannotated `let` (TypeScript's evolving declaration) written on one arm
// through a pattern: a write whose value no node carries, so the storage owner
// (`FuncBuilder::evolving_storage`) settles nothing, and each write keeps its
// own value's type. The merge of a `Square` and a `Box` -- no class either
// extends -- then has no type to be, and is refused by name rather than
// typed as either arm.
//
// Control, one difference: `destructuringUpcast` in
// `tests/programs/awfy-evolving-let-abstract-null`, the same merge with a
// `Shape` in place of the `Box`, which joins at the base class `Shape` and
// agrees with node.
abstract class Shape {
  abstract area(): number;
}

class Square extends Shape {
  declare side: number;

  constructor(side: number) {
    super();
    this.side = side;
  }

  area(): number {
    return this.side * this.side;
  }
}

class Circle extends Shape {
  declare r: number;

  constructor(r: number) {
    super();
    this.r = r;
  }

  area(): number {
    return 3 * this.r * this.r + 1;
  }
}

class Box {
  declare size: number;

  constructor(size: number) {
    this.size = size;
  }
}

function shapeOf(seed: number): Shape {
  return seed % 2 === 0 ? new Circle(seed) : new Square(seed);
}

export function unrelatedWithDestructuring(seed: number): number {
  let x;
  if (seed > 3) {
    x = new Square(seed);
  } else {
    [x] = [new Box(seed)];
  }
  return x instanceof Square ? x.area() : x.size;
}
