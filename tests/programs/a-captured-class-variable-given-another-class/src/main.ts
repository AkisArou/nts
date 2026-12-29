// A variable that starts as one class and is given another by a closure calls
// the method of the object it holds. The cell a captured variable lives in was
// typed by the first object put in it, so a call through it went straight to
// that class's method (`hir/lower/closure_values.rs`, `open_cell`).
//
// The control is given only its own class.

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
}

class Strip extends Shape {
  constructor(readonly text: string) {
    super();
  }
  area(): number {
    return this.text.length;
  }
}

export function control(n: number): number {
  let shape: Shape = new Square(n);
  const replace = (): void => {
    shape = new Square(n + 1);
  };
  replace();
  return shape.area();
}

export function givenAnother(n: number): number {
  let shape: Shape = new Square(n);
  const replace = (): void => {
    shape = new Strip("abc" + n);
  };
  const before = shape.area();
  replace();
  return before * 100 + shape.area();
}

export function readByTheClosure(n: number): number {
  let shape: Shape = new Square(n);
  const area = (): number => shape.area();
  const before = area();
  shape = new Strip("abcd");
  return before * 100 + area();
}

export function inALoop(n: number): number {
  let shape: Shape = new Square(n);
  let total = 0;
  const replace = (text: string): void => {
    total += shape.area();
    shape = new Strip(text);
  };
  for (let i = 0; i < 3; i++) replace("ab" + i);
  return total * 100 + shape.area();
}
