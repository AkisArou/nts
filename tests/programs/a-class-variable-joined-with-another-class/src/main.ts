// A variable that starts as one class and is given another inside a loop, a
// `switch` or a labelled statement calls the method of the object it holds.
// The join's type was the entering value's exact class, so the call went
// straight to that class's method and read the other object's fields as its own
// (`hir/lower/branch_values.rs`, `carried_type`). An `if` was always right.
//
// The controls only ever hold one class. They keep it across the loop, and
// with it their direct calls.
//
// expect-ir: all: no call.virtual in sameClass
// expect-ir: all: no instanceof in sameClass
// expect-ir: all: no call.virtual in sameClassInASwitch
// expect-ir: all: no instanceof in sameClassInASwitch
// expect-ir: all: no call.virtual in nextOfTheSameClass
// expect-ir: all: no instanceof in nextOfTheSameClass

abstract class Shape {
  abstract area(): number;
}

class Square extends Shape {
  constructor(readonly side: number) {
    super();
  }
  area(): number {
    return this.side * this.side;
  }
  grown(): Square {
    return new Square(this.side + 1);
  }
}

class Strip extends Shape {
  constructor(readonly text: string) {
    super();
  }
  area(): number {
    return this.text.length;
  }
}

export function sameClass(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  for (let i = 0; i < 3; i++) {
    total += shape.area();
    shape = new Square(i);
  }
  return total + shape.area();
}

export function sameClassInASwitch(n: number): number {
  let shape: Shape = new Square(n);
  switch (n) {
    case 1:
      shape = new Square(10);
      break;
    case 2:
      shape = new Square(20);
  }
  return shape.area();
}

export function nextOfTheSameClass(n: number): number {
  let shape = new Square(n);
  for (let i = 0; i < 3; i++) shape = shape.grown();
  return shape.area();
}

export function throughFor(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  for (let i = 0; i < 3; i++) {
    total += shape.area();
    shape = new Strip("ab" + i);
  }
  return total * 100 + shape.area();
}

export function throughWhile(n: number): number {
  let shape: Shape = new Square(n);
  let i = 0;
  while (i < n && i < 3) {
    shape = new Strip("abc" + i);
    i++;
  }
  return shape.area();
}

export function throughDo(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  let i = 0;
  do {
    total += shape.area();
    shape = new Strip("abcd" + i);
    i++;
  } while (i < n && i < 3);
  return total * 100 + shape.area();
}

export function throughForOf(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  for (const word of ["a", "bcd"]) {
    total += shape.area();
    shape = new Strip(word);
  }
  return total * 100 + shape.area();
}

export function throughForEach(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  ["a", "bcd"].forEach((word) => {
    total += shape.area();
    shape = new Strip(word);
  });
  return total * 100 + shape.area();
}

export function throughASwitch(n: number): number {
  let shape: Shape = new Square(n);
  let seen = 0;
  switch (Math.abs(Math.trunc(n)) % 4) {
    case 0:
      shape = new Strip("zero");
    // falls through
    case 1:
      seen = shape.area();
      break;
    case 2:
      shape = new Strip("two");
  }
  return seen * 100 + shape.area();
}

export function throughALabelledContinue(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  outer: for (let i = 0; i < 3; i++) {
    total += shape.area();
    for (let j = 0; j < 3; j++) {
      if (j === 1) {
        shape = new Strip("abcde" + j);
        continue outer;
      }
    }
    shape = new Square(7);
  }
  return total * 100 + shape.area();
}

export function throughALabelledBlock(n: number): number {
  let shape: Shape = new Square(n);
  done: {
    if (n > 2) {
      shape = new Strip("abcdef");
      break done;
    }
    n = n + 1;
  }
  return shape.area() + n;
}

export function onlyTheInnerLoop(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  for (let i = 0; i < 2; i++) {
    total += shape.area();
    for (let j = 0; j < 2; j++) shape = new Strip("xyz" + j);
  }
  return total * 100 + shape.area();
}

export function throughATry(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  for (let i = 0; i < 3; i++) {
    try {
      total += shape.area();
      shape = new Strip("ab" + i);
      if (i === 1) throw new Error("stop");
      shape = new Square(i);
    } catch {
      total += shape.area() * 10;
    }
  }
  return total * 100 + shape.area();
}

export function throughASwap(n: number): number {
  let one: Shape = new Square(n);
  let other: Shape = new Strip("ab");
  for (let i = 0; i < 3; i++) [one, other] = [other, one];
  return one.area() * 100 + other.area();
}

export function throughAnObjectPattern(n: number): number {
  let shape: Shape = new Square(n);
  for (let i = 0; i < 2; i++) ({ shape } = { shape: new Strip("abc" + i) });
  return shape.area();
}
