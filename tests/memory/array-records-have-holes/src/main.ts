class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}

export function work(n: number): number {
  const points = new Array<Point>(2);
  points[1] = new Point(n, 6);
  return (points[0]?.x ?? -1) + points[1]!.x;
}
