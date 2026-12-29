// `Object.entries` and `Object.values` read an object literal at its own type.
// Their parameter is declared as a table or an array-like, and a literal laid
// out as that table has no field for the walk to read.

export function entries(n: number): string {
  return Object.entries({ first: n, second: n + 1 })
    .map(([key, value]) => `${key}=${value}`)
    .join();
}

export function values(n: number): string {
  return Object.values({ first: n, second: n + 1 }).join();
}

export function chosen(n: number): string {
  return Object.values(n > 2 ? { a: n } : { a: -n }).join();
}

export function nested(n: number): string {
  return Object.entries({ outer: { inner: n } })
    .map(([key, value]) => `${key}=${value.inner}`)
    .join();
}

/** Control: the literal is held first, so no call is its destination. */
export function held(n: number): string {
  const object = { first: n, second: n + 1 };
  return Object.values(object).join();
}

console.log(entries(1), values(1), chosen(1), chosen(3), nested(4), held(1));
