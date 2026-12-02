/*---
description: A spread operand crosses the boundary from a capturing parameter default to the body.
features: [ts-call-route-shape, ts-functions, ts-arrays, ts-rest-parameters]
---*/
type Callback = (...ns: number[]) => number;

function rest(...ns: number[]): number {
  return ns.length * 10 + ns[0];
}

function split(xs: number[], n: number, f: () => number = () => n): number {
  const callbacks: Callback[] = [rest];
  return callbacks[0](...xs) + f();
}

function constantDefault(xs: number[], n: number, f: () => number = () => 3): number {
  const callbacks: Callback[] = [rest];
  return callbacks[0](...xs) + f();
}

assert.sameValue(split([1, 2], 3), 24);
assert.sameValue(constantDefault([1, 2], 3), 24);
