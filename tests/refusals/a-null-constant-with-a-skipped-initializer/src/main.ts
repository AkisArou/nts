// expect: NTS1003 `sentinelRead` cannot be compiled because it reads `X`, which a module statement evaluation skips would have assigned
//
// `X = null` compiles on its own. Its whole statement is cut (NTS1005) because
// its sibling declarator calls `Reflect.apply`, so `X` is stale: the statement
// evaluation skips would have assigned it. This fixture pins that wording. A
// reader of a stale binding names the skipped statement, not a failed
// initializer of its own.
//
// The module-evaluation integration test also checks the readers in main.ts
// and reader.ts after putting published in its own declaration.
interface Pair {
  a: number;
  b: { c: number };
}

function make(): Pair {
  return { a: 1, b: { c: 2 } };
}

const { a, b: { c } }: Pair = Reflect.apply(make, undefined, []), X = null;

export function sentinelRead(n: number): unknown { return n > 0 ? X : n; }
export function readPattern(n: number): number { return a + c + n; }

const { a: d, b: { c: e } }: Pair = Reflect.apply(make, undefined, []), published = null;
export { published as slot };

export function publishedRead(n: number): unknown { return n > 0 ? published : n; }
export function readSecondPattern(n: number): number { return d + e + n; }

const dependent: unknown = X;
export function dependentRead(n: number): unknown { return n > 0 ? dependent : n; }

const kept = null;
export function control(n: number): unknown { return n > 0 ? kept : n; }
