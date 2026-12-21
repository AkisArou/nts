// run: check
//
// Are We Fast Yet's CD writes `this.x = x!` in a constructor whose `x` is an
// optional number, and builds `new Vector2D()` with no argument before writing
// both fields. In JavaScript the assertion checks nothing, so the field holds
// `undefined` until it is overwritten. Here the absent argument reaches the
// number field as an erased `undefined` read as a number, and the run stops by
// name ("an erased value read as a number, which it is not"). Found by #1421
// once awfy-cd's array growth no longer stopped it first; awfy-cd also needs
// #1282 (#1749).
//
// The control, `givenThenWritten`, differs in one thing: it passes the
// argument, and agrees with node.

class Point {
  declare x: number;

  constructor(x?: number) {
    this.x = x!;
  }
}

export function givenThenWritten(n: number): number {
  const p = new Point(0);
  p.x = n * 2;
  return p.x;
}

export function assertedThenWritten(n: number): number {
  const p = new Point();
  p.x = n * 2;
  return p.x;
}
