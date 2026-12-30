// The control of json-of-a-row-another-kind-was-stored-in stores numbers
// through the same unknown[] view.
export function stringified(seed: number): string {
  const rows: number[][] = [[seed, 1.5, 2, 3, 4, 5], [2]];
  const wide: unknown[] = rows[0];
  wide[1] = 4;
  wide[2] = 5;
  wide[3] = 6;
  wide[4] = 7;
  wide[5] = 8;
  return JSON.stringify(rows);
}
