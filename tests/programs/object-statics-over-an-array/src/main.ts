// `Object.values` and `Object.entries` of an array and of a
// typed array: one element per index it has. A hole is not one, an element
// holding `undefined` is.

export function entriesOfNamedIndices(n: number): string {
  const values = { 0: { at: n }, 1: { at: n * 2 } };
  const parts: string[] = [];
  for (const [key, value] of Object.entries(values)) parts.push(`${key}:${value.at}`);
  return parts.join(" ");
}

export function valuesOfStrings(n: number): string {
  const values = [`a${n}`, `b${n}`];
  const copy = Object.values(values);
  values[0] = "changed";
  return copy.join("|");
}

export function entriesOfObjects(n: number): string {
  const values = [{ at: n }, { at: n * 2 }];
  const parts: string[] = [];
  for (const [key, value] of Object.entries(values)) parts.push(`${key}:${value.at}`);
  return parts.join(" ");
}

export function holesAreNoKeys(n: number): string {
  const values: (number | string | undefined)[] = [n, "x", , , undefined];
  const entries: string[] = [];
  for (const [key, value] of Object.entries(values)) entries.push(`${key}=${String(value)}`);
  return `${Object.values(values).length} ${entries.join(" ")}`;
}

export function typedArray(n: number): string {
  const view = new Uint8Array([n, n + 255, 7]);
  const pairs: string[] = [];
  for (const [key, value] of Object.entries(view)) pairs.push(key + value);
  return `${Object.values(view).join(",")} ${pairs.join(",")}`;
}

export function fullWidthView(n: number): string {
  const view = new Float64Array([n, 0.5, 0]);
  return Object.values(view).join(",");
}

export function none(n: number): number {
  const values: number[] = [];
  return n + Object.values(values).length + Object.entries(values).length;
}
