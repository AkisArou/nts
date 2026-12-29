// A wide name's array that skips a slot, walked through a `number[]` name: what
// was never stored is not visited, and reads as `undefined`. The control stores
// into every slot.

export function walks(seed: number): string {
  const wide: unknown[] = new Array(4);
  wide[0] = seed;
  wide[1] = seed + 1;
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

/** The narrow name allocates, and a wide one asks which slots were stored. */
export function allocated(seed: number): string {
  const size = (seed & 3) + 3;
  const narrow: number[] = new Array<number>(size);
  for (let i = 0; i < size; i++) {
    if (i === 1) continue;
    narrow[i] = i * 2 + seed;
  }
  const filled: number[] = new Array<number>(3).fill(seed);
  return `${present(narrow)} ${present(filled)}`;
}
