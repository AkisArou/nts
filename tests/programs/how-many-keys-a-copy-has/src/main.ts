// How many keys a copy has, where two literals write the same keys in two
// orders: no layout has both, and nobody who only counts them can tell.
//
// The control lists the keys of a copy only one literal writes.
// `tests/refusals/keys-of-a-copy-written-in-two-orders` lists these.

function given(n: number): { a: number; b: number } {
  return { a: n, b: n + 1 };
}

export function control(n: number): string {
  const copy = { ...given(n), only: n };
  return Object.keys(copy).join();
}

export function after(n: number): number {
  const copy = { ...given(n), d: n, c: "c" };
  return Object.keys(copy).length;
}

export function before(n: number): number {
  const copy = { c: "c", d: n, ...given(n) };
  return (Object.keys(copy)).length + Object.values(copy).length;
}

export function pairs(n: number): number {
  const copy = { d: n, ...given(n), c: "c", a: 1 };
  return Object.entries(copy).length;
}

for (const n of [0, 3]) {
  console.log(control(n));
  console.log(after(n));
  console.log(before(n));
  console.log(pairs(n));
}
