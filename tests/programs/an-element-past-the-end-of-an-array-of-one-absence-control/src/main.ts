// The control of `an-element-past-the-end-of-an-array-of-one-absence`: every
// index read is one the array has.

export function inside(seed: number): string {
  const values: null[] = [null, null, null];
  const at = seed > 0 ? 2 : 1;
  return `${typeof values[at]} ${values[at] === undefined} ${values[at] === null} ${values[at] !== null} ${values[at] == null}`;
}
