/*---
description: A fixed target keeps positional tuple reads even when a rest body can reach its signature.
features: [ts-call-route-shape, ts-functions, ts-function-types, ts-arrays, ts-tuples, ts-rest-parameters]
---*/
type Pair = [string | null, string | undefined];
type Callback = (left: string | null, right: string | undefined) => number;

function fixed(left: string | null, right: string | undefined): number {
  return (left === null ? 10 : 0) + (right === undefined ? 1 : 0);
}

function rest(...xs: unknown[]): number {
  return xs.length;
}

function other(): Callback[] {
  return [rest];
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

function mixed(index: number, dense: boolean): number {
  const handlers: Callback[] = [fixed, rest];
  const pair: Pair = [null, undefined];
  if (dense) { pair[0] = "x"; pair[1] = "y"; }
  return handlers[index](...pair);
}

assert.sameValue(other().length, 1);
assert.sameValue(spread(false), 11);
assert.sameValue(apply(false), 11);
assert.sameValue(spread(true), 0);
assert.sameValue(apply(true), 0);
assert.sameValue(mixed(0, false), 11);
assert.sameValue(mixed(0, true), 0);
assert.sameValue(mixed(1, true), 2);
