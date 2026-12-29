// A `var` a `for...of` or `for...in` head declares at module scope is the
// module's variable, which a function reads.
//
// The loop bound the head's name as a local of the module's evaluation, and
// the module's global for it was never written: a function reading `k`
// during or after `for (var k of xs)` answered `0` where node answers the
// element, and for a string name (`for (var p in o)`) it read the null slot
// and crashed. A destructuring head was refused, its names having no global.
// Found by the cause 2 questions on #1849.
//
// The head now stores each element in the global, as a `var` statement does.
//
// **The control** is the plain `for (var i = 0; ...)` beside them, whose
// declaration already stored the global and was always right, and the same
// `for...of` inside a function, whose `var` is the function's own.

const seen: string[] = [];

function readK(): number {
  return k;
}
function readP(): string {
  return p;
}
function readSum(): number {
  return a + b;
}
function readX(): number {
  return x;
}
function readEntry(): string {
  return key + "=" + value;
}
function readI(): number {
  return i;
}

let during = "";
for (var k of [1, 2]) {
  during += " " + readK();
}
for (var p in { q: 1, r: 2 }) {
  during += " " + readP();
}
for (var [a, b] of [[1, 2], [3, 4]]) {
  during += " " + readSum();
}
for (var { x } of [{ x: 5 }, { x: 6 }]) {
  during += " " + readX();
}
for (var [key, value] of new Map([["m", 7], ["n", 8]])) {
  during += " " + readEntry();
}
for (var i = 0; i < 3; i++) {
  during += " " + readI();
}
const closures: (() => number)[] = [];
for (var c of [10, 20]) {
  closures.push(() => c);
}
seen.push(during.trim());
seen.push([readK(), readP(), readSum(), readX(), readEntry(), readI()].join(" "));
seen.push(closures.map((f) => f()).join(" "));

function local(): string {
  let out = "";
  for (var j of [3, 4]) {
    out += " " + j;
  }
  return out.trim();
}
seen.push(local());

export function observed(n: number): string {
  return `${seen.join(",")}:${n}`;
}

export function afterEvaluation(n: number): number {
  return k + a + b + x + i + c + n;
}
