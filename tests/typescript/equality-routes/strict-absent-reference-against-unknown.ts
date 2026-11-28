/*---
description: A reference typed with one absence and holding it is strictly equal to, SameValue with, and a switch match for an unknown holding the same absence.
features: [ts-equality-route-strict, ts-unions, ts-objects, ts-null-undefined, ts-arrays, ts-functions, ts-control-flow-route-switch]
---*/
// Route: `Box | undefined` and `Box | null` hold their absence as a null reference; each meets an `unknown` under ===, !==, Object.is, switch and a search. Node prints strict-absent-reference-against-unknown:ok.
type Box = { id: number };
function maybe(n: number): Box | undefined { return n > 5 ? { id: n } : undefined; }
function orNull(n: number): Box | null { return n > 5 ? { id: n } : null; }
function caseOf(value: unknown, missing: Box | undefined, empty: Box | null): string {
  switch (value) { case missing: return "missing"; case empty: return "empty"; default: return "other"; }
}
function matches(value: Box | undefined, label: unknown): string {
  switch (value) { case label: return "matched"; default: return "other"; }
}
function compare(seed: number): void {
  const missing = maybe(seed), empty = orNull(seed);
  const values: readonly unknown[] = [missing, empty];
  assert.sameValue(missing === values[0], true);
  assert.sameValue(values[0] === missing, true);
  assert.sameValue(missing !== values[0], false);
  assert.sameValue(values[0] !== missing, false);
  assert.sameValue(missing === values[1], false);
  assert.sameValue(missing !== values[1], true);
  assert.sameValue(empty === values[1], true);
  assert.sameValue(empty !== values[1], false);
  assert.sameValue(empty === values[0], false);
  assert.sameValue(Object.is(missing, values[0]), true);
  assert.sameValue(Object.is(values[0], missing), true);
  assert.sameValue(Object.is(missing, values[1]), false);
  assert.sameValue(Object.is(empty, values[1]), true);
  assert.sameValue(Object.is(empty, values[0]), false);
  assert.sameValue(caseOf(values[0], missing, empty), "missing");
  assert.sameValue(caseOf(values[1], missing, empty), "empty");
  assert.sameValue(caseOf(0, missing, empty), "other");
  assert.sameValue(matches(missing, values[0]), "matched");
  assert.sameValue(matches(missing, values[1]), "other");
  const boxes: (Box | undefined)[] = [missing];
  assert.sameValue(boxes.indexOf(values[0] as Box | undefined), 0);
  assert.sameValue(boxes.includes(values[0] as Box | undefined), true);
}
compare(1);
console.log("strict-absent-reference-against-unknown:ok");
