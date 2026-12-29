// run: check
//
// The control of `json-of-a-row-another-kind-was-stored-in`: what is stored
// through the `unknown[]` name is a number, and JSON writes it.

export function stringified(seed: number): string {
  const rows: number[][] = [[seed, 1.5], [2]];
  const wide: unknown[] = rows[0];
  wide[1] = 4;
  return JSON.stringify(rows);
}
