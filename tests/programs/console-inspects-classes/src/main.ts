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
  values.set("point", new LabelledPoint(n));
  console.log({ values });
  return n;
}

export function nestedControl(n: number): number {
  console.log("{\n  values: Map(1) { 'point' => LabelledPoint { x: " + (Object.is(n, -0) ? "-0" : String(n)) + ", label: 'origin' } }\n}");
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
