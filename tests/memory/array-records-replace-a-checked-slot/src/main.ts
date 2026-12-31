class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) { this.x = x; this.y = y; }
}

export function work(n: number): number {
  const points: Point[] = [];
  let total = 0;
  for (let i = 0; i < (n & 7) + 8; i++) {
    const at = i & 3;
    if (i >= 4) total += points[at]!.x;
    const point = new Point(n + i, 2 * i);
    if (i < 4) points.push(point);
    else points[at] = point;
  }
  return total + points[0]!.y;
}
