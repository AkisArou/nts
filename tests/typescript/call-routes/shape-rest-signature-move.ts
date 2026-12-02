/*---
description: Erased calls preserve supplied arguments when a rest closure reaches them through another signature.
features: [ts-call-route-shape, ts-functions, ts-function-types, ts-arrays, ts-rest-parameters]
---*/
type Empty = (head: number) => string;
type Middle = (head: number, a: unknown) => string;
type Wide = (head: number, a: unknown, b: unknown, c: unknown, d: unknown) => string;

function target(head: number, ...tail: unknown[]): string {
  if (tail.length === 0) return `${head}:0`;
  if (tail.length === 1) return `${head}:1:${tail[0] === undefined}`;
  return `${head}:${tail.length}:${tail[0] === undefined}:${tail[1]}:${tail[3]}`;
}

function extend(fn: Empty): Middle { return fn; }
function widen(fn: Middle): Wide { return fn; }

function run(): void {
  const start: Empty[] = [target];
  const empty = start[0];
  const middle = [extend(empty)];
  const wide = [widen(middle[0])];
  assert.sameValue(empty(7), "7:0");
  assert.sameValue(middle[0](7, undefined), "7:1:true");
  assert.sameValue(wide[0](7, undefined, 2, 3, 4), "7:4:true:2:4");
  assert.sameValue(target(7), "7:0");
  assert.sameValue(target(7, undefined, 2, 3, 4), "7:4:true:2:4");
}
run();
