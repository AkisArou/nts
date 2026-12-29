// run: check
// backend: jvm
//
// An array of numbers written inside a tuple's array of a wider element type.
// The tuple's slots are erased, so the literal is laid out as the `number[][]`
// it looks like, and the read through the tuple's type casts each inner array
// to one of erased values: a `ClassCastException`. C and LLVM read the element
// kind off the array and answer as node does. The push, which makes the arrays
// growable, is what gives the two kinds a class each. The control writes the
// same rows through a binding of the wider type. Issue #1870.

type Item = number | string | undefined;

const rows: readonly [string, readonly (readonly Item[])[]][] = [["a", [[1, 3], [3]]]];

export function read(seed: number): string {
  let out = `${seed}`;
  for (const [name, inner] of rows) {
    for (const row of inner) out += `${name}${row.length}:${row[0]} `;
  }
  return out;
}
