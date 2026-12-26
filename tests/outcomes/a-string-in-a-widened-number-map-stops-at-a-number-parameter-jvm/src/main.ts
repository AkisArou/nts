// run: check
// backend: jvm
//
// `outcomes/a-string-in-a-widened-number-map-stops-at-a-number-parameter`, on the JVM.
// A string stored through a wide alias of a `Map<string, number>`, read back
// through the narrow view in a loop and passed to a `number` parameter: node
// computes `"s3" * 2`, NaN. The view's `number` is a claim no proof
// licenses, so the read keeps its run-time type (`hir::claims`), and the
// argument, which needs a number, tests its tag: a string stops by name, "an
// erased value read as a number, which it is not". Before, the callee doubled
// the string's address read as a double.
//
// The control, `aNumberStoredThenPassed`, differs in one thing: the wide
// alias stores the number `n`, so every writer stores a number and it agrees.

function doubled(x: number): number {
  return x * 2;
}

export function aStringStoredThenPassed(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", "s" + String(n));
  let result = "";
  for (const value of narrow.values()) result += String(doubled(value));
  return result;
}

export function aNumberStoredThenPassed(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n);
  let result = "";
  for (const value of narrow.values()) result += String(doubled(value));
  return result;
}
