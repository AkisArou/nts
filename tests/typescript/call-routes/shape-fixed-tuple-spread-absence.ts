/*---
description: Fixed-target tuple spreads and apply retain positional null and undefined arguments.
features: [ts-call-route-shape, ts-functions, ts-function-types, ts-arrays, ts-tuples]
---*/
type Pair = [string | null, string | undefined];
type Callback = (left: string | null, right: string | undefined) => number;

function fixed(left: string | null, right: string | undefined): number {
  return (left === null ? 10 : 0) + (right === undefined ? 1 : 0);
}

function spread(dense: boolean): number {
  const handlers: Callback[] = [fixed];
  const pair: Pair = [null, undefined];
  if (dense) { pair[0] = "x"; pair[1] = "y"; }
  return handlers[0](...pair);
}

function apply(dense: boolean): number {
  const handlers: Callback[] = [fixed];
  const pair: Pair = [null, undefined];
  if (dense) { pair[0] = "x"; pair[1] = "y"; }
  return handlers[0].apply(undefined, pair);
}

function explicit(dense: boolean): number {
  const handlers: Callback[] = [fixed];
  const pair: Pair = [null, undefined];
  if (dense) { pair[0] = "x"; pair[1] = "y"; }
  return handlers[0](pair[0], pair[1]);
}

assert.sameValue(spread(false), 11);
assert.sameValue(apply(false), 11);
assert.sameValue(explicit(false), 11);
assert.sameValue(spread(true), 0);
assert.sameValue(apply(true), 0);
assert.sameValue(explicit(true), 0);
