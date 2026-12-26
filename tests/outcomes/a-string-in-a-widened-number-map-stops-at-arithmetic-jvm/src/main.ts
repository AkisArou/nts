// run: check
// backend: jvm
//
// `outcomes/a-string-in-a-widened-number-map-stops-at-arithmetic`, on the JVM.
// A string stored through a wide alias of a `Map<string, number>`, read back
// through the narrow view in a loop and added to: node concatenates
// (`"s3" + 1` is `"s31"`). The view's `number` is a claim no proof licenses,
// so the read keeps its run-time type (`hir::claims`), and arithmetic, which
// needs a number, tests its tag: a string stops by name, "an erased value read
// as a number, which it is not" -- the rule `lower::claimed_reads` applies.
// Before, it added 1 to the string's address read as a double.
//
// The control, `aNumberStoredThenAdded`, differs in one thing: the wide alias
// stores the number `n`, so every writer stores a number and it agrees.

export function aStringStoredThenAdded(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", "s" + String(n));
  let result = "";
  for (const value of narrow.values()) result += String(value + 1);
  return result;
}

export function aNumberStoredThenAdded(n: number): string {
  const narrow = new Map<string, number>();
  const wide: Map<string, unknown> = narrow;
  wide.set("key", n);
  let result = "";
  for (const value of narrow.values()) result += String(value + 1);
  return result;
}
