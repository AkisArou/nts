// An unannotated `let` -- TypeScript's *evolving* declaration -- written on
// several paths, for every route that decides what the binding is stored as.
//
// `subject.ts` is AWFY DeltaBlue's `chooseOverridden` shape, kept byte for
// byte as #1363 reduced it: `let overridden;` assigned `v.determinedBy` (a
// `Constraint | null`, with `Constraint` abstract) on one branch and `null` on
// the other. It was refused at `overridden = null` with NTS1001 ("`null` or
// `undefined` where what it stands in for is not a reference"), and the
// DeltaBlue row with it. `control.ts` is the same file with the one change
// `let overridden: Constraint | null;`, which always lowered.
//
// The cause was not the `null`. An evolving `let` had no storage type: the
// checker types the declared name `Evolving`, so every write kept its own
// value's type and every site that needed the binding's representation
// guessed from what was in front of it. The `null` found no type to be a null
// pointer of; and a merge took the first arm's type, which is a wrong answer
// with no refusal at all: `mergeSiblings` below typed `x` as `Square` after
// `if (big) x = new Square(n) else x = shapeOf(n)`, devirtualized `x.area()`
// to `Square#area`, and answered 0 and 4 where node answers 1 and 13.
// `initNullSiblings` cast a `Circle` to a `Square` the same way, which clang
// rejected. Now one owner (`FuncBuilder::evolving_storage`) settles the
// storage -- what the reads agree on, or else the representation of the union
// they see, where every write fits it: the annotation `let x: <that union>`,
// read off the checker -- and every write, merge, loop header, `switch`
// clause, `try` exit, labelled block and closure cell takes it, exactly as the
// annotated spelling does. A name a closure writes is bound to its cell, and
// a join carries the cell. Without a storage each write keeps its own type,
// and a join is held to the edges that actually reach it -- taking the base
// class where a subclass's edge arrives (`upcastLoop`) -- so a write no join
// sees (`deadWriteAfterLoop`) changes nothing. A reference's null pointer is
// one absence, so a binding written both `null` and `undefined`
// (`twoAbsences`) is stored as the union that holds both.
//
// Each row has its annotated twin beside it, which agreed with node before the
// change and must keep doing so. The rows the owner declines are refused by
// name, never compiled at a guessed type: a union with no representation
// (`tests/refusals/evolving-let-without-one-storage`), a write no node
// carries joining an unrelated class
// (`tests/refusals/evolving-let-destructuring-join`), and a closure
// writing what the reads do not see
// (`tests/refusals/evolving-let-closure-writes-unrelated`).

import { work as subjectWork } from "./subject.ts";
import { work as controlWork } from "./control.ts";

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

interface Named {
  name: string;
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

function maybeShape(seed: number): Shape | null {
  return seed > 2 ? shapeOf(seed) : null;
}

function namedOf(seed: number): Named | null {
  return seed > 2 ? { name: "n" + seed } : null;
}

function boxOf(seed: number): Box | null {
  return seed > 2 ? new Box(seed) : null;
}

/** The DeltaBlue reduction, and its one-change control. */
export function subject(seed: number): number {
  return subjectWork(seed);
}

export function control(seed: number): number {
  return controlWork(seed);
}

// Branches: a value on one arm, `null` on the other.

export function branchAbstract(seed: number): number {
  let picked;
  if (seed > 0) {
    picked = maybeShape(seed);
  } else {
    picked = null;
  }
  return picked === null ? -1 : picked.area();
}

export function branchAbstractAnnotated(seed: number): number {
  let picked: Shape | null;
  if (seed > 0) {
    picked = maybeShape(seed);
  } else {
    picked = null;
  }
  return picked === null ? -1 : picked.area();
}

export function branchInterface(seed: number): number {
  let picked;
  if (seed > 0) {
    picked = namedOf(seed);
  } else {
    picked = null;
  }
  return picked === null ? -1 : picked.name.length;
}

export function branchInterfaceAnnotated(seed: number): number {
  let picked: Named | null;
  if (seed > 0) {
    picked = namedOf(seed);
  } else {
    picked = null;
  }
  return picked === null ? -1 : picked.name.length;
}

export function branchClass(seed: number): number {
  let picked;
  if (seed > 0) {
    picked = boxOf(seed);
  } else {
    picked = null;
  }
  return picked === null ? -1 : picked.size;
}

export function branchClassAnnotated(seed: number): number {
  let picked: Box | null;
  if (seed > 0) {
    picked = boxOf(seed);
  } else {
    picked = null;
  }
  return picked === null ? -1 : picked.size;
}

export function branchString(seed: number): number {
  let picked;
  if (seed > 3) {
    picked = "s" + seed;
  } else {
    picked = null;
  }
  return picked === null ? -1 : picked.length;
}

export function branchStringAnnotated(seed: number): number {
  let picked: string | null;
  if (seed > 3) {
    picked = "s" + seed;
  } else {
    picked = null;
  }
  return picked === null ? -1 : picked.length;
}

/** A number or `null`, read whole: the storage is erased, and holds both. */
export function branchNumberWhole(seed: number): number {
  let picked;
  if (seed > 3) {
    picked = seed;
  } else {
    picked = null;
  }
  const held = picked;
  return held === null ? -1 : held + 1;
}

export function branchNumberWholeAnnotated(seed: number): number {
  let picked: number | null;
  if (seed > 3) {
    picked = seed;
  } else {
    picked = null;
  }
  const held = picked;
  return held === null ? -1 : held + 1;
}

// Reads that see different values are served from their union's
// representation, the one the annotated twin is stored as: a number and a
// string, and a number read whole beside the same number narrowed. Erased
// today, for both spellings alike.

export function numberOrString(seed: number): number {
  let x;
  if (seed > 3) {
    x = seed;
  } else {
    x = "s" + seed;
  }
  return typeof x === "string" ? x.length : x;
}

export function numberOrStringAnnotated(seed: number): number {
  let x: number | string;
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

export function numberOrNullNarrowedAnnotated(seed: number): number {
  let x: number | null;
  if (seed > 3) {
    x = seed;
  } else {
    x = null;
  }
  return x === null ? -1 : x;
}

// A name nothing writes, and one written only before its loop whose update is
// unreachable: the checker types that `++x` as `any`, so its reads are a
// number and an erased value, and the storage is erased.

export function neverWritten(seed: number): number {
  var x;
  return typeof x === "undefined" ? seed : -1;
}

export function neverWrittenAnnotated(seed: number): number {
  var x: number | undefined;
  return typeof x === "undefined" ? seed : -1;
}

export function unreachableUpdate(seed: number): number {
  var x;
  for (x = 0; x < 1; ++x) {
    return seed + x;
  }
  return -1;
}

export function unreachableUpdateAnnotated(seed: number): number {
  var x: number;
  for (x = 0; x < 1; ++x) {
    return seed + x;
  }
  return -1;
}

// Merges of two objects, where taking one arm's type was a wrong answer.

export function mergeSiblings(seed: number): number {
  let x;
  if (seed > 3) {
    x = new Square(seed);
  } else {
    x = shapeOf(seed);
  }
  return x.area();
}

export function mergeSiblingsAnnotated(seed: number): number {
  let x: Shape;
  if (seed > 3) {
    x = new Square(seed);
  } else {
    x = shapeOf(seed);
  }
  return x.area();
}

export function initNullSiblings(seed: number): number {
  let x = null;
  if (seed > 2) {
    x = new Square(seed);
  } else if (seed > 1) {
    x = new Circle(seed);
  }
  return x === null ? -1 : x.area();
}

export function initNullSiblingsAnnotated(seed: number): number {
  let x: Shape | null = null;
  if (seed > 2) {
    x = new Square(seed);
  } else if (seed > 1) {
    x = new Circle(seed);
  }
  return x === null ? -1 : x.area();
}

// Initializers: `let x = null`, which the checker also types `Evolving`.

export function initNullAbstract(seed: number): number {
  let x = null;
  if (seed > 2) {
    x = maybeShape(seed);
  }
  return x === null ? -1 : x.area();
}

export function initNullAbstractAnnotated(seed: number): number {
  let x: Shape | null = null;
  if (seed > 2) {
    x = maybeShape(seed);
  }
  return x === null ? -1 : x.area();
}

export function nullThenNumber(seed: number): number {
  var x = null;
  x = seed * 2;
  return x;
}

export function nullThenNumberAnnotated(seed: number): number {
  var x: number | null = null;
  x = seed * 2;
  return x;
}

// Loops: the header's parameter is the storage, so the back edge matches it.

export function loopAbstract(seed: number): number {
  let best = null;
  for (let i = 0; i < seed % 5; i++) {
    if (i % 2 === 0) {
      best = maybeShape(seed + i);
    } else {
      best = null;
    }
  }
  return best === null ? -1 : best.area();
}

export function loopAbstractAnnotated(seed: number): number {
  let best: Shape | null = null;
  for (let i = 0; i < seed % 5; i++) {
    if (i % 2 === 0) {
      best = maybeShape(seed + i);
    } else {
      best = null;
    }
  }
  return best === null ? -1 : best.area();
}

export function loopAssignedBefore(seed: number): number {
  let best;
  best = null;
  for (let i = 0; i < seed % 5; i++) {
    if (i % 2 === 1) {
      best = shapeOf(seed + i);
    }
  }
  return best === null ? -1 : best.area();
}

export function loopAssignedBeforeAnnotated(seed: number): number {
  let best: Shape | null;
  best = null;
  for (let i = 0; i < seed % 5; i++) {
    if (i % 2 === 1) {
      best = shapeOf(seed + i);
    }
  }
  return best === null ? -1 : best.area();
}

// A `switch`'s clauses and a `try`'s two exits are joins too.

export function switchAbstract(seed: number): number {
  let picked;
  switch (seed % 3) {
    case 0:
      picked = new Square(seed);
      break;
    case 1:
      picked = shapeOf(seed);
      break;
    default:
      picked = null;
  }
  return picked === null ? -1 : picked.area();
}

export function switchAbstractAnnotated(seed: number): number {
  let picked: Shape | null;
  switch (seed % 3) {
    case 0:
      picked = new Square(seed);
      break;
    case 1:
      picked = shapeOf(seed);
      break;
    default:
      picked = null;
  }
  return picked === null ? -1 : picked.area();
}

export function tryAbstract(seed: number): number {
  let picked;
  try {
    if (seed % 2 === 0) throw new Error("even");
    picked = new Square(seed);
  } catch {
    picked = shapeOf(seed + 1);
  }
  return picked.area();
}

export function tryAbstractAnnotated(seed: number): number {
  let picked: Shape;
  try {
    if (seed % 2 === 0) throw new Error("even");
    picked = new Square(seed);
  } catch {
    picked = shapeOf(seed + 1);
  }
  return picked.area();
}

// Closures: a name the closure writes lives in a cell, opened at the storage.

export function closureAbstract(seed: number): number {
  let held;
  held = maybeShape(seed);
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  return held === null ? -1 : held.area();
}

export function closureAbstractAnnotated(seed: number): number {
  let held: Shape | null;
  held = maybeShape(seed);
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  return held === null ? -1 : held.area();
}

export function closureInterface(seed: number): number {
  let held;
  held = namedOf(seed);
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  return held === null ? -1 : held.name.length;
}

export function closureInterfaceAnnotated(seed: number): number {
  let held: Named | null;
  held = namedOf(seed);
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  return held === null ? -1 : held.name.length;
}

export function closureClass(seed: number): number {
  let held;
  held = boxOf(seed);
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  return held === null ? -1 : held.size;
}

export function closureClassAnnotated(seed: number): number {
  let held: Box | null;
  held = boxOf(seed);
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  return held === null ? -1 : held.size;
}

// A generic class with two live instantiations: each copy settles its own
// storage, `Square` in one and `string` in the other.

class Holder<T> {
  item: T;

  constructor(item: T) {
    this.item = item;
  }

  pick(take: boolean): T | null {
    let picked;
    if (take) {
      picked = this.item;
    } else {
      picked = null;
    }
    return picked;
  }

  pickAnnotated(take: boolean): T | null {
    let picked: T | null;
    if (take) {
      picked = this.item;
    } else {
      picked = null;
    }
    return picked;
  }
}

export function genericTwo(seed: number): number {
  const shapes = new Holder<Square>(new Square(seed));
  const words = new Holder<string>("w" + seed);
  const s = shapes.pick(seed % 2 === 0);
  const w = words.pick(seed % 3 === 0);
  return (s === null ? -1 : s.area()) * 100 + (w === null ? -1 : w.length);
}

export function genericTwoAnnotated(seed: number): number {
  const shapes = new Holder<Square>(new Square(seed));
  const words = new Holder<string>("w" + seed);
  const s = shapes.pickAnnotated(seed % 2 === 0);
  const w = words.pickAnnotated(seed % 3 === 0);
  return (s === null ? -1 : s.area()) * 100 + (w === null ? -1 : w.length);
}

// Initializers: `let x = null` and later writes.

export function initNullInterface(seed: number): number {
  let x = null;
  if (seed > 2) {
    x = namedOf(seed);
  }
  return x === null ? -1 : x.name.length;
}

export function initNullInterfaceAnnotated(seed: number): number {
  let x: Named | null = null;
  if (seed > 2) {
    x = namedOf(seed);
  }
  return x === null ? -1 : x.name.length;
}

export function initNullClass(seed: number): number {
  let x = null;
  if (seed > 2) {
    x = boxOf(seed);
  }
  return x === null ? -1 : x.size;
}

export function initNullClassAnnotated(seed: number): number {
  let x: Box | null = null;
  if (seed > 2) {
    x = boxOf(seed);
  }
  return x === null ? -1 : x.size;
}

export function initNullString(seed: number): number {
  let x = null;
  if (seed > 2) {
    x = "s" + seed;
  }
  return x === null ? -1 : x.length;
}

export function initNullStringAnnotated(seed: number): number {
  let x: string | null = null;
  if (seed > 2) {
    x = "s" + seed;
  }
  return x === null ? -1 : x.length;
}

export function initNullNumberWhole(seed: number): number {
  let x = null;
  if (seed > 2) {
    x = seed;
  }
  const held = x;
  return held === null ? -1 : held + 1;
}

export function initNullNumberWholeAnnotated(seed: number): number {
  let x: number | null = null;
  if (seed > 2) {
    x = seed;
  }
  const held = x;
  return held === null ? -1 : held + 1;
}

// Loops.

export function loopInterface(seed: number): number {
  let best = null;
  for (let i = 0; i < seed % 5; i++) {
    best = i % 2 === 0 ? namedOf(seed + i) : null;
  }
  return best === null ? -1 : best.name.length;
}

export function loopInterfaceAnnotated(seed: number): number {
  let best: Named | null = null;
  for (let i = 0; i < seed % 5; i++) {
    best = i % 2 === 0 ? namedOf(seed + i) : null;
  }
  return best === null ? -1 : best.name.length;
}

export function loopClass(seed: number): number {
  let best = null;
  for (let i = 0; i < seed % 5; i++) {
    best = i % 2 === 0 ? boxOf(seed + i) : null;
  }
  return best === null ? -1 : best.size;
}

export function loopClassAnnotated(seed: number): number {
  let best: Box | null = null;
  for (let i = 0; i < seed % 5; i++) {
    best = i % 2 === 0 ? boxOf(seed + i) : null;
  }
  return best === null ? -1 : best.size;
}

export function loopString(seed: number): number {
  let best = null;
  for (let i = 0; i < seed % 5; i++) {
    best = i % 2 === 0 ? "s" + i : null;
  }
  return best === null ? -1 : best.length;
}

export function loopStringAnnotated(seed: number): number {
  let best: string | null = null;
  for (let i = 0; i < seed % 5; i++) {
    best = i % 2 === 0 ? "s" + i : null;
  }
  return best === null ? -1 : best.length;
}

export function loopNumberWhole(seed: number): number {
  let best = null;
  for (let i = 0; i < seed % 5; i++) {
    best = i % 2 === 0 ? seed + i : null;
  }
  const held = best;
  return held === null ? -1 : held + 1;
}

export function loopNumberWholeAnnotated(seed: number): number {
  let best: number | null = null;
  for (let i = 0; i < seed % 5; i++) {
    best = i % 2 === 0 ? seed + i : null;
  }
  const held = best;
  return held === null ? -1 : held + 1;
}

// Closures.

export function closureString(seed: number): number {
  let held;
  held = seed > 2 ? "s" + seed : null;
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  return held === null ? -1 : held.length;
}

export function closureStringAnnotated(seed: number): number {
  let held: string | null;
  held = seed > 2 ? "s" + seed : null;
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  return held === null ? -1 : held.length;
}

export function closureNumberWhole(seed: number): number {
  let held;
  held = seed > 2 ? seed : null;
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  const whole = held;
  return whole === null ? -1 : whole + 1;
}

export function closureNumberWholeAnnotated(seed: number): number {
  let held: number | null;
  held = seed > 2 ? seed : null;
  const clear = () => {
    held = null;
  };
  if (seed % 2 === 0) clear();
  const whole = held;
  return whole === null ? -1 : whole + 1;
}

// A name a closure writes lives in a cell, and a join carries the cell.

export function loopCell(seed: number): number {
  let x;
  x = seed;
  const write = () => {
    x = seed + 1;
  };
  for (let i = 0; i < 2; i++) {
    write();
    x = x + 1;
  }
  return x;
}

export function loopCellAnnotated(seed: number): number {
  let x: number;
  x = seed;
  const write = () => {
    x = seed + 1;
  };
  for (let i = 0; i < 2; i++) {
    write();
    x = x + 1;
  }
  return x;
}

export function switchCell(seed: number): number {
  let x;
  x = seed;
  const write = () => {
    x = seed + 1;
  };
  write();
  switch (seed % 2) {
    case 0:
      x = x + 1;
      break;
    default:
      x = x + 2;
  }
  return x;
}

export function switchCellAnnotated(seed: number): number {
  let x: number;
  x = seed;
  const write = () => {
    x = seed + 1;
  };
  write();
  switch (seed % 2) {
    case 0:
      x = x + 1;
      break;
    default:
      x = x + 2;
  }
  return x;
}

// A write no join sees: the joins carry only numbers.

export function deadWriteAfterLoop(seed: number): number {
  let x;
  x = seed;
  for (let i = 0; i < 2; i++) {
    x = x + 1;
  }
  const answer = x;
  x = "dead";
  return answer;
}

export function deadWriteAfterLoopAnnotated(seed: number): number {
  let x: number | string;
  x = seed;
  for (let i = 0; i < 2; i++) {
    x = x + 1;
  }
  const answer = x;
  x = "dead";
  return answer;
}

export function deadWriteAfterSwitch(seed: number): number {
  let x;
  x = seed;
  switch (seed % 3) {
    case 0:
      x = x + 1;
      break;
    case 1:
      x = x * 2;
      break;
  }
  const answer = x;
  x = "dead";
  return answer;
}

export function deadWriteAfterSwitchAnnotated(seed: number): number {
  let x: number | string;
  x = seed;
  switch (seed % 3) {
    case 0:
      x = x + 1;
      break;
    case 1:
      x = x * 2;
      break;
  }
  const answer = x;
  x = "dead";
  return answer;
}

// The same reads and writes in two orders: one storage either way.

export function unionReadFirst(seed: number): number {
  let x;
  if (seed > 3) x = seed;
  else x = "word";
  const n1 = typeof x === "string" ? x.length : x;
  x = seed;
  const n2 = x + 1;
  x = "word";
  const n3 = x.length;
  return n1 + n2 + n3;
}

export function unionReadLast(seed: number): number {
  let x;
  x = seed;
  const n2 = x + 1;
  x = "word";
  const n3 = x.length;
  if (seed > 3) x = seed;
  else x = "word";
  const n1 = typeof x === "string" ? x.length : x;
  return n1 + n2 + n3;
}

export function unionReadAnnotated(seed: number): number {
  let x: number | string;
  x = seed;
  const n2 = x + 1;
  x = "word";
  const n3 = x.length;
  if (seed > 3) x = seed;
  else x = "word";
  const n1 = typeof x === "string" ? x.length : x;
  return n1 + n2 + n3;
}

// A closure written above the declaration opens the cell early, at the same
// storage.

export function forwardCell(seed: number): number {
  const write = () => {
    x = seed + 1;
  };
  let x;
  x = seed;
  write();
  return x;
}

export function forwardCellAnnotated(seed: number): number {
  const write = () => {
    x = seed + 1;
  };
  let x: number;
  x = seed;
  write();
  return x;
}

// A reference holds one absence. `null` written on one path and `undefined`
// on the other cannot share a string's null pointer, so the storage is
// `string | null | undefined`'s, the erased value; and a read the checker
// types `null | undefined` sees both even when only one is written.

function classify(value: unknown): number {
  return value === null ? 10 : value === undefined ? 20 : 30;
}

export function twoAbsences(seed: number): number {
  let x;
  x = "hello";
  const length = x.length;
  if (seed > 2) x = null;
  else x = undefined;
  return length + classify(x);
}

export function twoAbsencesAnnotated(seed: number): number {
  let x: string | null | undefined;
  x = "hello";
  const length = x.length;
  if (seed > 2) x = null;
  else x = undefined;
  return length + classify(x);
}

export function absentRead(seed: number): number {
  let x;
  if (seed > 2) x = null;
  const seen = classify(x);
  x = "hello";
  return seen + x.length;
}

export function absentReadAnnotated(seed: number): number {
  let x: string | null | undefined;
  if (seed > 2) x = null;
  const seen = classify(x);
  x = "hello";
  return seen + x.length;
}

// A write no read sees (`x = 1` after the last one) leaves no storage every
// write fits, and the joins still take the base class a subclass's edge
// arrives at, on either arm.

export function upcastLoop(seed: number): number {
  let x;
  x = shapeOf(seed);
  for (let i = 0; i < seed % 5; i++) x = new Square(seed + 1);
  const area = x.area();
  x = 1;
  return area;
}

export function upcastLoopAnnotated(seed: number): number {
  let x: Shape | number;
  x = shapeOf(seed);
  for (let i = 0; i < seed % 5; i++) x = new Square(seed + 1);
  const area = x.area();
  x = 1;
  return area;
}

export function upcastSwitch(seed: number): number {
  let x;
  x = shapeOf(seed);
  switch (seed % 3) {
    case 0:
      x = new Square(seed + 1);
      break;
    default:
      break;
  }
  const area = x.area();
  x = 1;
  return area;
}

export function upcastSwitchAnnotated(seed: number): number {
  let x: Shape | number;
  x = shapeOf(seed);
  switch (seed % 3) {
    case 0:
      x = new Square(seed + 1);
      break;
    default:
      break;
  }
  const area = x.area();
  x = 1;
  return area;
}

export function upcastBaseFirst(seed: number): number {
  let x;
  if (seed > 2) x = shapeOf(seed);
  else x = new Square(seed + 1);
  const area = x.area();
  x = 1;
  return area;
}

export function upcastSubclassFirst(seed: number): number {
  let x;
  if (seed > 2) x = new Square(seed + 1);
  else x = shapeOf(seed);
  const area = x.area();
  x = 1;
  return area;
}

export function upcastBranchAnnotated(seed: number): number {
  let x: Shape | number;
  if (seed > 2) x = new Square(seed + 1);
  else x = shapeOf(seed);
  const area = x.area();
  x = 1;
  return area;
}

// A write through a pattern carries no value node, so there is no storage;
// the merge of a `Square` and a `Shape` still joins at the base class.
// `tests/refusals/evolving-let-destructuring-join` is the same merge with an
// unrelated `Box`, which has no such class.

export function destructuringUpcast(seed: number): number {
  let x;
  if (seed > 3) {
    x = new Square(seed);
  } else {
    [x] = [shapeOf(seed)];
  }
  return x.area();
}

export function destructuringUpcastAnnotated(seed: number): number {
  let x: Shape;
  if (seed > 3) {
    x = new Square(seed);
  } else {
    [x] = [shapeOf(seed)];
  }
  return x.area();
}

// `(x) = value` writes `x` as `x = value` does.

export function parenthesisedWrite(seed: number): number {
  let x;
  if (seed > 2) (x) = "hello";
  else (x) = null;
  return x === null ? -1 : x.length;
}

export function parenthesisedWriteAnnotated(seed: number): number {
  let x: string | null;
  if (seed > 2) (x) = "hello";
  else (x) = null;
  return x === null ? -1 : x.length;
}

// Module scope is a separate owner, the global's type (`module_bindings`),
// which this fixture records as it lowers today.

let moduleHeld = null;
moduleHeld = maybeShape(5);
const moduleArea: number = moduleHeld === null ? -1 : moduleHeld.area();

let moduleCount;
moduleCount = 2;
for (let i = 0; i < 3; i++) {
  moduleCount = moduleCount + i;
}
const moduleTotal: number = moduleCount;

export function moduleScope(seed: number): number {
  return moduleArea + moduleTotal + seed;
}
