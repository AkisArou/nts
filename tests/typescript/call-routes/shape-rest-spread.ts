/*---
description: A spread supplies both the fixed prefix and the rest of the implementation reached by a function value.
features: [ts-call-route-shape, ts-functions, ts-function-types, ts-arrays, ts-rest-parameters]
---*/
type Callback = (...args: number[]) => number;
type Predicate = (...args: number[]) => boolean;

function rest(head: number, ...tail: number[]): number {
  if (tail.length === 0) return head;
  return head + tail.length * 10 + tail[0] * 100 + tail[1] * 1000;
}

function fixed(head: number): number { return head * 2; }
function predicate(head: number): boolean { return head === 1; }

function run(): void {
  const callbacks: Callback[] = [rest, fixed];
  const values = [1, 2, 3];
  assert.sameValue(callbacks[0](...values), 3221);
  assert.sameValue(callbacks[1](...values), 2);
  assert.sameValue(callbacks[0](...values.slice(0, 1)), 1);
  const predicates: Predicate[] = [predicate];
  assert.sameValue(predicates[0](...values), true);
}
run();
