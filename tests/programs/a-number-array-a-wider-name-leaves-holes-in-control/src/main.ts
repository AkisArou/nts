// `a-number-array-a-wider-name-leaves-holes-in` with every slot stored into.

export function walks(seed: number): string {
  const wide: unknown[] = new Array(4);
  wide[0] = seed;
  wide[1] = seed + 1;
  wide[2] = undefined;
  wide[3] = 7;
  const values = wide as number[];
  let visited = 0;
  let total = 0;
  values.forEach((value) => {
    visited++;
    total += value;
  });
  return `${visited} ${total} ${values.length} ${2 in values} ${3 in values} ${values.indexOf(7)} ${values.some((value) => value === undefined)} ${typeof values[2]}`;
}

function present(array: readonly unknown[]): string {
  let out = "";
  for (let i = 0; i < array.length; i++) out += `${i in array}:${String(array[i])},`;
  return out;
}

export function allocated(seed: number): string {
  const size = (seed & 3) + 3;
  const narrow: number[] = new Array<number>(size);
  for (let i = 0; i < size; i++) {
    narrow[i] = i * 2 + seed;
  }
  const filled: number[] = new Array<number>(3).fill(seed);
  return `${present(narrow)} ${present(filled)}`;
}
