class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}

export function work(n: number): number {
  const points: Point[] = [];
  for (let i = 0; i < 24; i++) {
    points.push(new Point(n + i, 2 * i));
    points.push(new Point(n + i, 2 * i));
  }
  points[0]!.x += 7;
  return points[1]!.x;
}
