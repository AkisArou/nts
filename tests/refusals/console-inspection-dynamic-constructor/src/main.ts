// expect: console inspection of a constructor without its class identity

class Point { constructor() {} }
class ColoredPoint extends Point {}

export function probe(n: number): number {
  const c: typeof Point = n > 0 ? ColoredPoint : Point;
  console.log(c);
  return n;
}

export function control(n: number): number {
  console.log(n > 0 ? "[class ColoredPoint extends Point]" : "[class Point]");
  return n;
}
