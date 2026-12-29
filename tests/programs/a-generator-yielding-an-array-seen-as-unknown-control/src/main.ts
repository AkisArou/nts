// The control of `a-generator-yielding-an-array-seen-as-unknown`: the arrays it
// yields are only ever a `number[]`.

function* rows(seed: number): Generator<number[]> {
  const row: number[] = [seed, seed + 1];
  const wide: number[] = row;
  wide[0] = seed * 2;
  yield row;
  row.push(seed + 2);
  yield row;
}

export function walked(seed: number): string {
  let text = "";
  for (const row of rows(seed)) {
    text += `${row.length}:${row.map((item) => typeof item).join()}:${row[1]};`;
  }
  return text;
}
