// Every way to store a module `var` before its declaration ends its
// `undefined`.
//
// A var some access can read before its declaration has a readiness flag, and
// a read typed `number` stops by name until it is set. So every store has to
// set it, not only the declaration: an assignment, a compound one, an
// increment, both destructuring forms and a default in one, a `for...of`
// head, a `for` loop's initializer, and a store inside a closure. One store
// that missed the flag would stop a program node runs.
//
// **The control** is `untouched`, which no store reaches before its
// declaration and nothing reads early.

function readA(): number {
  return a;
}
function readB(): number {
  return b;
}
function readC(): number {
  return c;
}
function readD(): number {
  return d;
}
function readE(): number {
  return e;
}
function readF(): number {
  return f;
}
function readG(): number {
  return g;
}
function readH(): number {
  return h;
}
function readI(): number {
  return i;
}
function readJ(): number {
  return j;
}

function stores(): void {
  a = 0;
  a++;
  b = 2;
  b *= 3;
  [c] = [1];
  ({ d } = { d: 1 });
  for (e of [1, 2]) {}
  const set = (): void => {
    f = 1;
  };
  set();
  [g = 1] = [];
  ({ x: h } = { x: 1 });
  for (i = 0; i < 2; i++) {}
  j = 0;
  ++j;
}

const seen: string[] = [];
stores();
seen.push(
  [readA(), readB(), readC(), readD(), readE(), readF(), readG(), readH(), readI(), readJ()].join(" "),
);
var a = 5, b = 5, c = 5, d = 5, e = 5, f = 5, g = 5, h = 5, i = 5, j = 5;
var untouched = 6;
seen.push(
  [readA(), readB(), readC(), readD(), readE(), readF(), readG(), readH(), readI(), readJ()].join(" "),
  String(untouched),
);

export function observed(n: number): string {
  return `${seen.join(",")}:${n}`;
}

export function afterEvaluation(n: number): number {
  return a + j + untouched + n;
}
