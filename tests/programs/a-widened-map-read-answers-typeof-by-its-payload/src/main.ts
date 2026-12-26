// run: check
// `typeof` of a read through a Map's narrow view, after a wider alias stored
// a string. The view's `number` is a claim (`hir::claims`), so `typeof`
// answers from the payload's tag: node says "string". Before, it folded the
// view's type and answered "number" for a string.
//
// Each control differs in one thing: the wide alias stores a number. Where
// the contents proof gives the read one tag (both values, the number keys)
// `typeof` is that tag's constant; where it gives two (the mixed keys) the
// tag is read at run time.

export function aStringValueAsked(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", "s" + String(n));
  let kinds = "";
  for (const value of narrow.values()) kinds += typeof value + ";";
  return kinds;
}

export function aNumberValueAsked(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n);
  let kinds = "";
  for (const value of narrow.values()) kinds += typeof value + ";";
  return kinds;
}

function writeKey(target: Map<number | string, number>, key: number | string, value: number): void {
  target.set(key, value);
}

export function aStringKeyCompared(n: number): number {
  const narrow = new Map<number, number>();
  writeKey(narrow, n, 1);
  writeKey(narrow, "k" + String(n), 2);
  let numbers = 0;
  for (const key of narrow.keys()) if (typeof key === "number") numbers += 1;
  return numbers;
}

function writeNumberKey(target: Map<number | string, number>, key: number, value: number): void {
  target.set(key, value);
}

export function aNumberKeyCompared(n: number): number {
  const narrow = new Map<number, number>();
  writeNumberKey(narrow, n, 1);
  writeNumberKey(narrow, n + 1, 2);
  let numbers = 0;
  for (const key of narrow.keys()) if (typeof key === "number") numbers += 1;
  return numbers;
}

// The read held as `unknown` first: its tag is the payload's too, not the
// view's `number` seen through the erasure.
export function aStringKeyHeld(n: number): string {
  const narrow = new Map<number, number>();
  writeKey(narrow, n, 1);
  writeKey(narrow, "k" + String(n), 2);
  let kinds = "";
  for (const key of narrow.keys()) {
    const held: unknown = key;
    kinds += typeof held + ";";
  }
  return kinds;
}
