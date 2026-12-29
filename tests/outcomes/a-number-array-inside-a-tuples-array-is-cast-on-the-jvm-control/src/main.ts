// run: check
// backend: jvm
//
// `a-number-array-inside-a-tuples-array-is-cast-on-the-jvm` with the rows
// written where their type is the wider one, so they hold erased values from
// the start.

type Item = number | string | undefined;

const inner: readonly (readonly Item[])[] = [[1, 3], [3]];
const rows: readonly [string, readonly (readonly Item[])[]][] = [["a", inner]];

export function read(seed: number): string {
  let out = `${seed}`;
  for (const [name, inner] of rows) {
    for (const row of inner) out += `${name}${row.length}:${row[0]} `;
  }
  return out;
}
