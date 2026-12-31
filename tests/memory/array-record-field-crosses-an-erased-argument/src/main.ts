class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}
function read(value: unknown): number {
  return typeof value === "number" ? value : (value as Point).x;
}

export function work(n: number): number {
  const points: Point[] = [];
  for (let i = 0; i < 24; i++) points.push(new Point(n + i, 2 * i));
  return read(points[0]!.x) + read(n * 2);
}
