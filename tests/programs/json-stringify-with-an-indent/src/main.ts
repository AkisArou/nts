// `JSON.stringify(value, null, space)`: the same text with a line per element
// and `space` at every level. `space` is a number of spaces, truncated and held
// between 0 and 10, or a string's own first ten units; `null` and `undefined`
// ask for neither a replacer nor a gap. An empty object or array stays closed,
// and nothing inside a string is touched, whatever brackets it holds.

interface Leaf {
  name: string;
  "odd: {key}": number;
  note?: string;
}

interface Tree {
  id: number;
  leaves: Leaf[];
  grid: number[][];
  nothing: { gone?: string };
  empty: string[];
  one: Leaf | null;
}

function leaf(at: number): Leaf {
  const name = "l{e},[a]:f \"" + at + "\\";
  return {
    name,
    "odd: {key}": at,
    note: (at & 1) !== 0 ? undefined : at % 4 === 0 ? "plain" : "wide €",
  };
}

function tree(seed: number): Tree {
  const leaves: Leaf[] = [];
  const grid: number[][] = [];
  for (let at = 0; at < (seed & 3); at++) {
    leaves.push(leaf(at + seed));
    grid.push(at === 1 ? [] : [at, seed]);
  }
  return { id: seed, leaves, grid, nothing: {}, empty: [], one: (seed & 1) === 0 ? null : leaf(seed) };
}

function hash(text: string): number {
  let sum = text.length;
  for (let at = 0; at < text.length; at++) {
    sum = (Math.imul(sum, 31) + text.charCodeAt(at)) | 0;
  }
  return sum;
}

export function byNumber(seed: number, space: number): number {
  return hash(JSON.stringify(tree(seed & 7), null, space));
}

export function byString(seed: number, space: string): number {
  return hash(JSON.stringify(tree(seed & 7), undefined, space));
}

export function without(seed: number): boolean {
  const value = tree(seed & 7);
  const plain = JSON.stringify(value);
  return plain === JSON.stringify(value, null) && plain === JSON.stringify(value, undefined, undefined)
    && plain === JSON.stringify(value, null, 0) && plain === JSON.stringify(value, null, "");
}

console.log(JSON.stringify(tree(3), null, 2));
console.log(JSON.stringify(tree(2), null, "\t"));
console.log(JSON.stringify(tree(1), null, "more than ten"));
console.log(JSON.stringify(tree(1), null, "→ "));
for (const space of [-1, 0.9, 1.9, 11, NaN, Infinity]) {
  console.log(JSON.stringify({ positive: space > 0, items: [1] }, null, space));
}
console.log(JSON.stringify("a,b:{c}", null, 2) + JSON.stringify([] as number[], null, 2) + JSON.stringify({}, null, 2));
const untyped: unknown = { a: [1, { b: null }], c: "x" };
console.log(JSON.stringify(untyped, null, 4));
console.log(without(5));
