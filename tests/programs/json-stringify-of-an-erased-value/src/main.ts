// `JSON.stringify` of a value whose kind is known only while it is written
// (`hir/lower/json/walk.rs`): `unknown`, `any` and mixed unions, by their tag;
// objects by their layout, arrays by what they hold, records by their keys;
// and recursive types, whose cycles throw V8's message.
//
// The control is the same data with every type stated.

interface Leaf {
  id: number;
  label: string;
}

interface Tree {
  value: number;
  left: Tree | null;
  right: Tree | null;
}

interface Node2 {
  name: string;
  next?: Node2;
  kids: Node2[];
}

class Point {
  x: number;
  y: number;
  constructor(x: number, y: number) {
    this.x = x;
    this.y = y;
  }
  sum(): number {
    return this.x + this.y;
  }
}

class Point3 extends Point {
  z: unknown;
  constructor(x: number, y: number, z: unknown) {
    super(x, y);
    this.z = z;
  }
}

interface Holder {
  first?: unknown;
  kind: string | number | null;
  payload: unknown;
  list: unknown[];
}

function pick(n: number): unknown {
  const k = (n | 0) & 15;
  if (k === 0) return n;
  if (k === 1) return "text \"" + n + "\"\n";
  if (k === 2) return n > 2;
  if (k === 3) return null;
  if (k === 4) return { id: n, label: "leaf" };
  if (k === 5) return [n, n + 0.5, NaN];
  if (k === 6) return ["a", "b" + n];
  if (k === 7) return [{ id: 1, label: "x" }, { id: n, label: "y" }];
  if (k === 8) return new Point(n, -n);
  if (k === 9) return new Point3(n, 0, [new Point(1, 2), undefined, null]);
  if (k === 10) return [[1], [], [n, 3]];
  if (k === 11) return [true, n === 11];
  if (k === 12) return new Map([["a", n]]);
  if (k === 13) return new Set([n]);
  if (k === 14) return -0;
  return [n, "mixed", null, undefined, { id: n, label: "in" }, () => n];
}

/** The control: every type stated. */
export function stated(n: number): string {
  const leaf: Leaf = { id: n, label: "leaf" };
  return JSON.stringify([leaf, { id: 1, label: "x" }]);
}

export function erased(n: number): string {
  return JSON.stringify(pick(n));
}

export function members(n: number): string {
  const holder: Holder = { kind: n > 3 ? "k" : n > 1 ? n : null, payload: pick(n + 1), list: [pick(n), pick(n + 2)] };
  const first: Holder = { first: n > 5 ? undefined : pick(n), kind: 1, payload: undefined, list: [] };
  const called: Holder = { first: pick, kind: "f", payload: Symbol("s"), list: [pick, undefined] };
  return JSON.stringify(holder) + JSON.stringify(first) + JSON.stringify(called);
}

export function records(n: number): string {
  const counts: Record<string, number> = {};
  counts["b"] = n;
  counts["10"] = 1;
  counts["a"] = 2;
  counts["2"] = 3;
  const mixed: Record<string, unknown> = { x: pick(n), y: undefined, "q\"": [counts] };
  const empty: Record<string, string> = {};
  return JSON.stringify(counts) + JSON.stringify(mixed) + JSON.stringify(empty) + JSON.stringify([mixed, empty] as unknown);
}

export function tuples(n: number): string {
  const pair: [number, string | null] = [n, n > 4 ? "s" : null];
  const mixed: [string, unknown] = ["k", pair];
  const rows: [number, Leaf][] = [[n, { id: n, label: "row" }]];
  return JSON.stringify(pair) + JSON.stringify(mixed) + JSON.stringify(rows) + JSON.stringify(pick(n) === n ? pair : (rows as unknown));
}

function build(depth: number, value: number): Tree | null {
  return depth <= 0 ? null : { value, left: build(depth - 1, value * 2), right: build(depth - 2, value + 0.5) };
}

export function recursive(n: number): string {
  const shared: Leaf = { id: n, label: "twice" };
  const twice: unknown = [shared, shared, [shared]];
  return JSON.stringify(build(((n | 0) & 3) + 1, n)) + JSON.stringify(twice);
}

function attempt(value: () => string): string {
  try {
    return value();
  } catch (error) {
    return error instanceof TypeError ? "TypeError: " + error.message : "other";
  }
}

export function cycles(n: number): string {
  const length = ((n | 0) & 7) + 1;
  const start: Node2 = { name: "n0", kids: [] };
  let last = start;
  for (let i = 1; i < length; i++) {
    const node: Node2 = { name: "n" + i, kids: [] };
    if (i % 2 === 0) last.kids.push({ name: "side", kids: [] }, node);
    else last.kids.push(node);
    last = node;
  }
  const open = attempt(() => JSON.stringify(start));
  last.kids.push(start);
  const outer: unknown = { id: n, label: "outer", start };
  const point = new Point3(1, 2, null);
  point.z = { point };
  return open + attempt(() => JSON.stringify(start)) + attempt(() => JSON.stringify(outer)) + attempt(() => JSON.stringify(point));
}

export function throwsForBigInt(n: number): string {
  const big: unknown = n > 3 ? 10n : "small";
  const list: unknown[] = [n, big];
  return attempt(() => JSON.stringify(big)) + attempt(() => JSON.stringify({ list: list, after: n }));
}
