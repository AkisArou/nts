// JSON writes the values stored through the row's unknown[] view by their
// current tags. The control stores only numbers through the same view.
export function stringified(seed: number): string {
  const rows: number[][] = [[seed, 1.5, 2, 3, 4, 5], [2]];
  const wide: unknown[] = rows[0];
  wide[1] = true;
  wide[2] = undefined;
  wide[3] = "text";
  wide[4] = { score: seed };
  wide[5] = [false, "nested"];
  return JSON.stringify(rows);
}
