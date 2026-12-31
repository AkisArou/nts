class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}

export function work(n: number): number {
  const points: Point[] = [];
  for (let i = 0; i < 24; i++) points.push(new Point(n + i, 2 * i));
  const first = points[0]!;
  let same = 0;
  for (const point of points) if (point.x === first.x) same++;
  return first.x + same;
}
