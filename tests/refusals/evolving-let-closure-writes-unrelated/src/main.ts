// expect: NTS1001 an unannotated `let` a closure captures, whose writes no one storage holds
//
// An unannotated `let` (TypeScript's evolving declaration) that a closure
// writes a `Box` into, while every read outside the closure sees a `Square`:
// the checker types reads by the writes that reach them, and a closure's
// write is not among them. The `Box` does not fit the storage the reads ask
// for (`FuncBuilder::evolving_storage`), so there is none, and the closure's
// cell has no type to hold: refused by name rather than opened at the reads'
// `Square`, which the `Box` would then be read as.
//
// Control, one difference: `closureClass` in
// `tests/programs/awfy-evolving-let-abstract-null`, whose closure writes
// `null` -- which a `Box | null` storage holds -- and agrees with node.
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

class Box {
  declare size: number;

  constructor(size: number) {
    this.size = size;
  }
}

export function closureWritesUnrelated(seed: number): number {
  let held;
  held = new Square(seed);
  const swap = () => {
    held = new Box(seed);
  };
  if (seed % 2 === 0) swap();
  return held instanceof Square ? held.area() : -1;
}
