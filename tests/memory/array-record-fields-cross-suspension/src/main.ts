class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}
function* read(x: number, y: number): Generator<number, void, unknown> {
  yield x;
  yield y;
}

export function work(n: number): number {
  const points: Point[] = [];
  for (let i = 0; i < 24; i++) points.push(new Point(n + i, 2 * i));
  let total = 0;
  for (const value of read(points[0]!.x, points[0]!.y)) total += value;
  return total;
}
