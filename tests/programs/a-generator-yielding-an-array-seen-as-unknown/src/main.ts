// A generator's frame holds what it yields, and an array it yields may be one
// the program also writes as an `unknown[]`. The control yields the same arrays
// and never gives them a second name.

function* rows(seed: number): Generator<number[]> {
  const row: number[] = [seed, seed + 1];
  const wide: unknown[] = row;
  wide[0] = `first${seed}`;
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
