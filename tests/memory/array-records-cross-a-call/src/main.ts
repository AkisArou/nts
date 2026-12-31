class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}
function read(points: Point[]): number {
  return points[0]!.x;
}

export function work(n: number): number {
  const points: Point[] = [];
  for (let i = 0; i < 24; i++) points.push(new Point(n + i, 2 * i));
  return read(points);
}
