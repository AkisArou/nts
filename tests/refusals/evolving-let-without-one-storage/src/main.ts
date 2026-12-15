// expect: NTS1001 an unannotated `let` whose paths join holding values no one storage holds
//
// An unannotated `let` (TypeScript's evolving declaration) for which no one
// storage exists, so every route that would need one stays refused by name.
// The storage is the representation every read agrees on, where every write
// fits it (`FuncBuilder::evolving_storage`); the program rows that have one
// are `tests/programs/awfy-evolving-let-abstract-null`, each beside its
// annotated control.
//
// - `siblingsWithDestructuring` writes one arm through a pattern, a write
//   whose value no node carries, so the owner settles nothing. Its merge of a
//   `Square` and a `Shape` then has no type to be, and is refused. On the
//   compiler before this the merge took the first arm's type and called
//   `Square#area` for a `Circle`: 0 and 4 where node answers 1 and 13. Its
//   control is `mergeSiblings` in the program fixture, the same merge with a
//   plain `=` on both arms.
// - `numberOrString` is read as a number and as a string, so the reads agree on
//   no storage, and its merge of a double and a string is refused the same way.
// - `numberOrNullNarrowed` is read whole (`number | null`, erased) and narrowed
//   (`number`), so its reads disagree too; the `null` it is written has nothing
//   to be a null of and is refused there, with ``null` or `undefined` where
//   what it stands in for is not a reference``. Its control is
//   `branchNumberWhole`, whose every read is the whole value.
// - `closureWritesUnrelated` writes a `Box` from a closure into a name every
//   read sees as a `Square`, which does not fit: no storage, so the closure's
//   cell has no type and is refused as `a captured variable of unrepresentable
//   type`. Its control is `closureClass`.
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

export function siblingsWithDestructuring(seed: number): number {
  let x;
  if (seed > 3) {
    x = new Square(seed);
  } else {
    [x] = [shapeOf(seed)];
  }
  return x.area();
}

export function numberOrString(seed: number): number {
  let x;
  if (seed > 3) {
    x = seed;
  } else {
    x = "s" + seed;
  }
  return typeof x === "string" ? x.length : x;
}

export function numberOrNullNarrowed(seed: number): number {
  let x;
  if (seed > 3) {
    x = seed;
  } else {
    x = null;
  }
  return x === null ? -1 : x;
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
