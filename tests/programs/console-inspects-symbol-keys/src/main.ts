const key = Symbol("key");

export function symbolKeys(n: number): number {
  console.log({ [key]: n | 0, field: 1 });
  return n;
}

export function symbolKeysControl(n: number): number {
  console.log("{ field: 1, Symbol(key): " + String(n | 0) + " }");
  return n;
}
