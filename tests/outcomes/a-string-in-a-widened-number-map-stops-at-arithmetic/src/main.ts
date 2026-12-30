// run: check
// A string stored through a wide alias of a `Map<string, number>`, read back
// through the narrow view in a loop and added to: node concatenates
// (`"s3" + 1` is `"s31"`). The view's `number` is a claim no proof licenses,
// so the read keeps its run-time type (`hir::claims`). Addition reads the
// string tag of that payload and concatenates it with the numeric operand.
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
