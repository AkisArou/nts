const key = Symbol("marked");

interface OptionalMark {
  [key]?: number | undefined;
}

export function optionalSymbol(n: number): number {
  const values: OptionalMark = {};
  if ((n | 0) > 0) {
    values[key] = undefined;
  }
  console.log(values);
  return n;
}

export function optionalSymbolControl(n: number): number {
  console.log((n | 0) > 0 ? "{ Symbol(marked): undefined }" : "{}");
  return n;
}

export function enumerableTag(n: number): number {
  console.log({ [Symbol.toStringTag]: "Record", a: n | 0 });
  return n;
}

export function enumerableTagControl(n: number): number {
  console.log("{ a: " + String(n | 0) + ", Symbol(Symbol.toStringTag): 'Record' }");
  return n;
}
