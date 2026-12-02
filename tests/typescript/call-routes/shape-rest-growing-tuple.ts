/*---
description: Erased spread and apply send the live contents of a fixed tuple to an array-rest body.
features: [ts-call-route-shape, ts-functions, ts-function-types, ts-arrays, ts-tuples, ts-rest-parameters]
---*/
type Fixed = (...xs: [number, number]) => number;
type Variadic = (...xs: number[]) => number;

function rest(...xs: number[]): number {
  let encoded = xs.length;
  for (const x of xs) encoded = encoded * 10 + x;
  return encoded;
}

function run(): void {
  const fixed: Fixed[] = [rest];
  const variadic: Variadic[] = [rest];
  const tuple: [number, number] = [2, 3];
  assert.sameValue(fixed[0](...tuple), 223);
  tuple.push(4);
  assert.sameValue(fixed[0](...tuple), 3234);
  assert.sameValue(fixed[0].apply(undefined, tuple), 3234);
  assert.sameValue(variadic[0](...tuple), 3234);
  tuple.pop();
  tuple.pop();
  assert.sameValue(fixed[0](...tuple), 12);
  assert.sameValue(fixed[0].apply(undefined, tuple), 12);
  tuple.pop();
  assert.sameValue(fixed[0](...tuple), 0);
}
run();
