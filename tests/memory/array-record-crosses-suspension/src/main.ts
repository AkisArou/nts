class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}
function* read(point: Point): Generator<number, void, unknown> {
  yield point.x;
  yield point.y;
}

export function work(n: number): number {
  const points: Point[] = [];
  for (let i = 0; i < 24; i++) points.push(new Point(n + i, 2 * i));
  let total = 0;
  for (const value of read(points[0]!)) total += value;
  return total;
}
