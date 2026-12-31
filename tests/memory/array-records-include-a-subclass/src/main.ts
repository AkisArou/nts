class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}
class Larger extends Point {
  z = 11;
  constructor(x: number, y: number) { super(x, y); }
}

export function work(n: number): number {
  const points: Point[] = [new Point(-1, 0), new Larger(n, 6)];
  return points[0]!.x + points[1]!.x;
}
