// `new shapes.Point(…)` names the class its module exports, as `new Point(…)`
// does.
import * as shapes from "./shapes.ts";
import { Point } from "./shapes.ts";

namespace Inner {
  export class Positive {
    readonly value: number;

    constructor(value: number) {
      if (!(value >= 0)) throw new RangeError("negative");
      this.value = value;
    }
  }
}

export function throughAModule(n: number): string {
  const point = new shapes.Point(n, 2);
  return `${point.x + point.y} ${point instanceof shapes.Point} ${shapes.Point.origin().x}`;
}

class Sum extends shapes.Point {
  sum(): number {
    return this.x + this.y;
  }
}

export function asABase(n: number): number {
  return new Sum(n, 4).sum();
}

export function aGenericClass(n: number): number {
  return new shapes.Box<number>(n).item + new shapes.Box("ab").item.length;
}

export function throughANamespace(n: number): number {
  try {
    return new Inner.Positive(n).value;
  } catch (error) {
    return error instanceof RangeError ? -1 : -2;
  }
}

export function controlByItsName(n: number): string {
  const point = new Point(n, 2);
  return `${point.x + point.y} ${point instanceof Point} ${Point.origin().x}`;
}
