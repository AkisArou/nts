class Point {
  #hidden = 8;
  x: number;
  constructor(x: number) { this.x = x; }
  method(): number { return this.#hidden; }
}

class LabelledPoint extends Point {
  label = "origin";
}

class Empty {}

class GridPoint extends Point {}

export function instance(n: number): number {
  console.log(new Point(n));
  return n;
}

export function instanceControl(n: number): number {
  console.log("Point { x:", n, "}");
  return n;
}

export function nested(n: number): number {
  const values = new Map<string, Point>();
  values.set("point", new LabelledPoint(n | 0));
  console.log({ values });
  return n;
}

export function nestedControl(n: number): number {
  console.log("{\n  values: Map(1) { 'point' => LabelledPoint { x: " + String(n | 0) + ", label: 'origin' } }\n}");
  return n;
}

export function cutoff(n: number): number {
  const thing = { point: new Point(n), empty: new Empty() };
  console.log([[thing]]);
  return n;
}

export function cutoffControl(): number {
  console.log("[ [ { point: [Point], empty: Empty {} } ] ]");
  return 0;
}

export function constructorIdentity(n: number): number {
  const values = new Set<Point>();
  values.add(n > 0 ? new GridPoint(1) : new Point(1));
  console.log(values);
  return n;
}

export function constructorIdentityControl(n: number): number {
  console.log(n > 0 ? "Set(1) { GridPoint { x: 1 } }" : "Set(1) { Point { x: 1 } }");
  return n;
}
