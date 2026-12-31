class Point {
  x: number;
  enabled: boolean;
  y: number;
  constructor(x: number, enabled: boolean, y: number) {
    this.x = x;
    this.enabled = enabled;
    this.y = y;
  }
}

export function work(n: number): number {
  const points: Point[] = [];
  let length = 0;
  for (let i = 0; i < 24; i++) length = points.push(new Point(n + i, (i & 1) === 0, i / 2));
  let total = length;
  for (const point of points) if (point.enabled) total += point.x - point.y;
  return total;
}
