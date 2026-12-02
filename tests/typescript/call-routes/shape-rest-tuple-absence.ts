/*---
description: Erased spreads preserve tagged absences and single-absence pointer storage.
features: [ts-call-route-shape, ts-functions, ts-function-types, ts-arrays, ts-tuples, ts-rest-parameters]
---*/
type Nullable = (...xs: (string | null)[]) => number;
type Optional = (...xs: (string | undefined)[]) => number;
type Mixed = (...xs: [] | [string | null, string | undefined]) => number;
type TaggedTuple = [string | null, { value: number } | undefined];
type Tagged = (...xs: TaggedTuple) => number;
type NullablePair = [string | null, string | null];
type NullableFixed = (...xs: NullablePair) => number;

function first(...xs: unknown[]): number {
  return xs.length * 100 + (xs[0] === null ? 10 : 0) + (xs[0] === undefined ? 1 : 0);
}

function both(...xs: unknown[]): number {
  return xs.length * 100 + (xs[0] === null ? 10 : 0) + (xs[1] === undefined ? 1 : 0);
}

function last(...xs: unknown[]): number {
  return xs.length * 100 + (xs[2] === null ? 10 : 0) + (xs[2] === undefined ? 1 : 0);
}

function run(): void {
  const nullable: Nullable[] = [first];
  const optional: Optional[] = [first];
  const mixed: Mixed[] = [both];
  const tuple: [string | null] = [null];
  const array: (string | null)[] = [null];
  const missing: [string | undefined] = [undefined];
  assert.sameValue(nullable[0](...tuple), 110);
  assert.sameValue(nullable[0].apply(undefined, tuple), 110);
  assert.sameValue(nullable[0](...array), 110);
  assert.sameValue(nullable[0](tuple[0]), 110);
  assert.sameValue(optional[0](...missing), 101);
  assert.sameValue(mixed[0](...tuple, ...missing), 211);

  const tagged: Tagged[] = [first];
  const pair: TaggedTuple = [null, undefined];
  assert.sameValue(tagged[0](...pair), 210);
  const slots: (string | { value: number } | null | undefined)[] = pair;
  slots[0] = slots[1];
  assert.sameValue(tagged[0](...pair), 201);
  assert.sameValue(tagged[0].apply(undefined, pair), 201);

  const nullableFixed: NullableFixed[] = [last];
  const nullablePair: NullablePair = ["a", "b"];
  nullablePair.push(null);
  assert.sameValue(nullableFixed[0](...nullablePair), 310);
}
run();
