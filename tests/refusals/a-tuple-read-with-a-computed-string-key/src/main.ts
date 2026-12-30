// expect: NTS1001 an array or tuple element read with a computed string key is not supported by this lowering yet
// numericIndex changes the type of the key on the same tuple.

export function stringIndex(n: number): number {
  const point: [number, number] = [n, n + 1];
  const index = n < 0 ? "0" : "1";
  return point[index];
}

export function numericIndex(n: number): number {
  const point: [number, number] = [n, n + 1];
  const index = n < 0 ? 0 : 1;
  return point[index];
}
