class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}

export function work(n: number): number {
  const points: Point[] = [];
  for (let i = 0; i < 24; i++) points.push(new Point(n + i, 2 * i));
  const first = points[0]!;
  const read = () => first.x;
  points[0] = new Point(n + 11, 0);
  return read() * 10 + points[0]!.x;
}
