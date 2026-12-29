// run: check
//
// JSON of a `number[][]` one of whose rows was written through an `unknown[]`
// name. JSON's writer takes each element as a number, which this one is not, so
// the program stops by name where node writes `true`. A writer of a value by its
// tag would answer as node does (docs/language/types.md). The control stores a
// number through the same name. Issue #1850.

export function stringified(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2]];
  const wide: unknown[] = rows[0];
  wide[1] = true;
  return JSON.stringify(rows);
}
