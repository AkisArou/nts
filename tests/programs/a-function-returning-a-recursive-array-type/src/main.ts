// Reduced from AWFY Storage. The class-node control is
// a-tree-built-from-class-nodes.

type ArrayTree = ArrayTree[];

function build(depth: number): ArrayTree {
  if (depth === 1) return new Array(2);
  const arr: ArrayTree = new Array(2);
  for (let i = 0; i < 2; i++) arr[i] = build(depth - 1);
  return arr;
}

export function run(seed: number): number {
  const t = build(3);
  return t.length + t[0].length + ((seed | 0) & 1);
}
