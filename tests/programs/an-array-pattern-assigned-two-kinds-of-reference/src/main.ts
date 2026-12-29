// `[a, b] = [b, a]` where the two are different reference types. The pair is an
// array of erased values, and each position is read back at the type it is
// declared with (`hir/lower/destructuring.rs`, `at_its_tuple_position`), as
// `pair[0]` is. The assignment was refused: "an erased value where a concrete
// representation is wanted". Two function types are two types, so swapping two
// closures was refused as well.
//
// The controls assign a pair of one class, whose array holds that class, and
// bind the same two kinds with `const`.

class Square {
  side: number;
  constructor(side: number) {
    this.side = side;
  }
  area(): number {
    return this.side * this.side;
  }
}

class Word {
  text: string;
  constructor(text: string) {
    this.text = text;
  }
  size(): number {
    return this.text.length;
  }
}

export function control(n: number): number {
  let one = new Square(n);
  let other = new Square(n + 1);
  [one, other] = [other, one];
  return one.area() * 100 + other.area();
}

export function boundInstead(n: number): number {
  const [square, word] = [new Square(n), new Word("abc" + n)];
  return square.area() * 100 + word.size();
}

export function twoClasses(n: number): number {
  let square = new Square(1);
  let word = new Word("");
  [square, word] = [new Square(n), new Word("abc" + n)];
  return square.area() * 100 + word.size();
}

export function aStringAndAClass(n: number): string {
  let text = "";
  let square = new Square(1);
  [text, square] = ["abc" + n, new Square(n)];
  return text + square.area();
}

export function fromAPairInAVariable(n: number): string {
  const pair: [string, Square] = ["abc" + n, new Square(n)];
  let text = "";
  let square = new Square(1);
  [text, square] = pair;
  return text + square.area() + pair[0];
}

export function pastAHole(n: number): number {
  let square = new Square(1);
  [, square] = ["abc" + n, new Square(n)];
  return square.area();
}

export function maybeNull(n: number): string {
  let text: string | null = "";
  let square = new Square(1);
  [text, square] = [n > 1 ? "abc" + n : null, new Square(n)];
  return (text === null ? "none" : text) + square.area();
}

export function intoFields(n: number): string {
  const word = new Word("");
  const into = { square: new Square(1) };
  [word.text, into.square] = ["abc" + n, new Square(n)];
  return word.text + into.square.area();
}

export function swappedClosures(n: number): number {
  const text = "abc" + n;
  let one = (): number => n;
  let other = (): number => text.length;
  [one, other] = [other, one];
  return one() * 100 + other();
}
