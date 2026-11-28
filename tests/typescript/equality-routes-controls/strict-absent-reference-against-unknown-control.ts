/*---
description: Control for strict-absent-reference-against-unknown; the references are present, so every comparison is between two objects.
features: [ts-equality-route-strict, ts-unions, ts-objects, ts-null-undefined, ts-arrays, ts-functions, ts-control-flow-route-switch]
---*/
// Control: the same comparisons with present `Box | undefined` and `Box | null` references; node prints strict-absent-reference-against-unknown:ok.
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
compare(9);
console.log("strict-absent-reference-against-unknown:ok");
