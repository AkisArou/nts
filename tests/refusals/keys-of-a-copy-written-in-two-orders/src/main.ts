// expect: in an order other than its layout's
//
// Two literals write the same keys in two orders, one after a spread and one
// before it. One layout has one order, so listing the keys of either is refused.
// Counting them is not: `tests/programs/how-many-keys-a-copy-has`.

function given(n: number): { a: number; b: number } {
  return { a: n, b: n + 1 };
}

export function after(n: number): string {
  const copy = { ...given(n), d: n, c: "c" };
  return Object.keys(copy).join();
}

export function before(n: number): string {
  const copy = { c: "c", d: n, ...given(n) };
  return Object.keys(copy).join();
}
