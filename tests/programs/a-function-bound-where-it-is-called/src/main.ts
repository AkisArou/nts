// `f.bind(r, ...bound)()`: a function bound and called in one expression.
//
// The checker gives `f.bind(r)` the declaration of `f`, since bind keeps its
// signature, and the call took that declaration as its callee: it called `f`
// directly, without the bound `this` or the bound arguments. A callee that is
// computed, rather than a name of its function, is a value, and calling it
// calls that value. `(count(), f)()` had the same cause: `count()` never ran.
//
// Found by test262's function-code/10.4.3-1-77-s.js and 10.4.3-1-79-s.js
// (`f.bind(null)()` and `f.bind(o)()` in a strict function).
//
// **The controls** are the callees that do name their function, which stay
// direct calls: a parenthesized, asserted or instantiated name, an imported
// name, a namespace import's function, a const alias, a known class's method.

import { shifted } from "./other.js";
import * as other from "./other.js";

function receiver(this: unknown): unknown {
  return this;
}

function isNull(this: unknown): boolean {
  return this === null;
}

class Point {
  x: number;
  constructor(x: number) {
    this.x = x;
  }
  plus(by: number): number {
    return this.x + by;
  }
}

function xOf(this: Point, add: number): number {
  return this.x + add;
}

function sum(a: number, b: number, c: number): number {
  return a * 100 + b * 10 + c;
}

function identity<T>(value: T): T {
  return value;
}

const alias = sum;
let ran = 0;

function count(): number {
  ran += 1;
  return ran;
}

export function aNullThisBoundAndCalled(n: number): boolean {
  return isNull.bind(null)() && receiver.bind(null)() === null && n === n;
}

export function anObjectThisBoundAndCalled(n: number): boolean {
  const o = { n };
  return receiver.bind(o)() === o;
}

export function anInstanceThisBoundAndCalled(n: number): number {
  return xOf.bind(new Point(n))(1) + xOf.bind(new Point(n), 10)();
}

export function argumentsBoundAndCalled(n: number): number {
  return sum.bind(null, n)(2, 3) + sum.bind(null, 1, n)(3) + sum.bind(null, 1, 2, n)();
}

export function aCommaCalleeRunsItsLeftOperand(n: number): number {
  const before = ran;
  const result = (count(), sum)(n, 0, 0);
  return result + (ran - before);
}

export function calleesThatNameTheirFunction(n: number): number {
  return (sum)(n, 0, 0) + sum!(0, n, 0) + (sum as typeof sum)(0, 0, n) + identity<number>(n)
    + shifted(n) + other.doubled(n) + alias(n, n, n) + new Point(n).plus(1);
}
