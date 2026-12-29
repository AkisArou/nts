// `Object.entries` and `Object.values` read an object literal at its own type.
// Their parameter is declared as a table or an array-like, and a literal laid
// out as that table has no field for the walk to read.

export function entries(n: number): string {
  let text = "";
  for (const [key, value] of Object.entries({ first: n, second: n + 1 })) text += `${key}=${value};`;
  return text;
}

export function values(n: number): string {
  return Object.values({ first: n, second: n + 1 }).join();
}

export function chosen(n: number): string {
  return Object.values(n > 2 ? { a: n } : { a: -n }).join();
}

export function nested(n: number): string {
  let text = "";
  for (const [key, value] of Object.entries({ outer: { inner: n } })) text += `${key}=${value.inner};`;
  return text;
}

/** Control: the literal is held first, so no call is its destination. */
export function held(n: number): string {
  const object = { first: n, second: n + 1 };
  return Object.values(object).join();
}
