// An optional property an object lacks, where another type of the same shape
// always has it (`hir/presence.rs`). `written` has a type of its own whose `m`
// is required; it is laid out as `Host` is, and reaches a `Host`. One bit
// answers for both.
//
// And a spread copies only what its source has: `{ p: fallback, ...source }`
// keeps `fallback` where `source` has no `p`, and has an own `undefined` where
// `source` does.
//
// The control asks about a property every type with it requires.

interface Host {
  tag: number;
  m?: number | null;
}

interface Both {
  tag?: number;
  m?: number | null;
}

function has(host: Host): boolean {
  return "m" in host;
}

function hasAny(host: object): boolean {
  return "m" in host;
}

function chosen(n: number): number | null | undefined {
  if (n % 3 === 1) return undefined;
  return n % 3 === 2 ? null : n;
}

export function control(n: number): string {
  const host: Host = { tag: n };
  const point = { x: n, y: 1 };
  return `${"tag" in host} ${"x" in (point as object)} ${"x" in (host as object)}`;
}

export function lacks(n: number): string {
  const host: Host = n % 2 === 0 ? { tag: 1 } : { tag: 1, m: chosen(n) };
  return `${"m" in host} ${has(host)} ${hasAny(host)} ${Object.hasOwn(host, "m")}`;
}

export function ofItsOwnType(n: number): string {
  const written = { tag: 1, m: chosen(n) };
  const host: Host = written;
  return `${has(host)} ${hasAny(host)} ${hasAny(written)} ${JSON.stringify(host)}`;
}

export function countedTheSame(n: number): string {
  const both: Both = n % 2 === 0 ? { m: chosen(n) } : { tag: n };
  return `${"tag" in both} ${"m" in both} ${hasAny(both)}`;
}

interface Options {
  depth?: number;
  name?: string;
  loose?: boolean | undefined;
}

export function overADefault(n: number): string {
  const options: Options = n % 2 === 0 ? { depth: n } : n % 3 === 0 ? { name: `n${n}` } : {};
  const settled = { depth: 2, name: "none", ...options };
  return `${settled.depth} ${settled.name}`;
}

export function overAnother(n: number): string {
  const first: Options = n % 2 === 0 ? { depth: n } : { name: "first" };
  const second: Options = n % 3 === 0 ? { depth: -n } : { name: "second", loose: undefined };
  const merged: Options = { ...first, ...second };
  return `${merged.depth} ${merged.name} ${"loose" in merged} ${Object.keys(merged).length}`;
}

function inACopy<T>(present: boolean, value: T): string {
  const source: { p?: T } = present ? { p: value } : {};
  const copy = { ...source };
  return `${"p" in source} ${"p" in copy} ${Object.hasOwn(copy, "p")}`;
}

export function inEveryCopy(n: number): string {
  const present = n % 2 === 0;
  return [
    inACopy(present, n), inACopy(present, `s${n}`), inACopy(!present, present),
    inACopy<{ id: number } | null | undefined>(present, n % 3 === 0 ? { id: n } : undefined),
  ].join(",");
}

console.log(control(3));
console.log(lacks(2));
console.log(lacks(5));
console.log(ofItsOwnType(4));
console.log(countedTheSame(1));
console.log(overADefault(1));
console.log(overADefault(6));
console.log(overAnother(1));
console.log(overAnother(6));
console.log(inEveryCopy(1));
console.log(inEveryCopy(6));
