// `JSON.parse(text)` with its type given by where it is written rather than by
// `as`: the checker types the call `any`, and the place says what the text is
// for (`hir/lower/json_parse/places.rs`). Each is the parser generated for
// that type.
//
// Before it, an annotation, a declared result, an argument and a field were
// refused, and a `const` cast after the parse, a cast through `unknown` and an
// `async` function's result read the untyped tree's storage as the object's
// fields: garbage, with no message.
//
// The control is `asserted`, the one form that was right.

interface Point {
  x: number;
  y: number;
}

interface Box<T> {
  data: T;
  count: number;
}

// Its keys in no type's order, and one no type declares.
function text(n: number): string {
  const x = Number.isFinite(n) ? n : 0;
  return '{"y":2.5,"z":[1,{}],"x":' + x + "}";
}

function show(point: Point): string {
  return point.x + "," + point.y;
}

export function asserted(n: number): string {
  return show(JSON.parse(text(n)) as Point);
}

export function annotated(n: number): string {
  const point: Point = JSON.parse(text(n));
  let other: Point;
  other = JSON.parse(text(1));
  return show(point) + " " + show(other);
}

function load(source: string): Point {
  return JSON.parse(source);
}
const arrow = (source: string): Point => JSON.parse(source);
export function returned(n: number): string {
  return show(load(text(n))) + " " + show(arrow(text(2)));
}

export function passed(n: number): string {
  const points: Point[] = [];
  points.push(JSON.parse(text(n)));
  const named = new Map<string, Point>();
  named.set("a", JSON.parse(text(3)));
  return show(JSON.parse(text(n))) + " " + show(points[0]) + " " + show(named.get("a")!);
}

class Holder {
  point: Point = JSON.parse(text(4));
  get parsed(): Point {
    return JSON.parse(text(5));
  }
}
export function field(n: number): string {
  const holder = new Holder();
  const before = show(holder.point);
  holder.point = JSON.parse(text(n));
  const literal: { point: Point } = { point: JSON.parse(text(n)) };
  return before + " " + show(holder.point) + " " + show(holder.parsed) + " " + show(literal.point);
}

export function named(n: number): string {
  const value = JSON.parse(text(n));
  const point = value as Point;
  const open: unknown = JSON.parse(text(6));
  const inner = (): Point => open as Point;
  return show(point) + " " + show(inner());
}

export function widened(n: number): string {
  return show(JSON.parse(text(n)) as unknown as Point);
}

let cached: Point | undefined;
export function lazily(n: number): string {
  if (cached === undefined) cached = JSON.parse(text(7));
  const chosen: Point = n > 0 ? JSON.parse(text(n)) : { x: 0, y: 1 };
  const present: Point = JSON.parse(n > 0 ? text(n) : "null") ?? { x: 8, y: 9 };
  return show(cached!) + " " + show(chosen) + " " + show(present);
}

function parse<T>(source: string): T {
  return JSON.parse(source);
}
function boxed<T>(source: string): Box<T> {
  return JSON.parse(source);
}
export function generic(n: number): string {
  const point = parse<Point>(text(n));
  const numbers = parse<number[]>("[1,2.5]");
  const box = boxed<Point>('{"count":3,"data":' + text(n) + "}");
  return show(point) + " " + (numbers[0] + numbers[1]) + " " + show(box.data) + " " + box.count;
}

export function rows(n: number): string {
  const points: Point[] = JSON.parse("[" + text(n) + "," + text(9) + "]");
  let out = "";
  for (const point of points) out += show(point) + ";";
  const nested = JSON.parse("[[1,2],[3]]") as number[][];
  return out + nested[0][1] + nested[1][0] + nested.length;
}
