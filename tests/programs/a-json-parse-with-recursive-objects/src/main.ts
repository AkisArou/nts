interface Tree {
  value: number;
  children: Tree[];
  caption?: string;
}

interface Leaf {
  value: number;
  children: { value: number }[];
}

function walk(text: string): number {
  let tree: Tree = JSON.parse(text);
  let depth = 0;
  while (tree.children.length > 0) {
    tree = tree.children[0];
    depth++;
  }
  return depth + tree.value;
}

export function deep(): number {
  const depth = 100000;
  return walk('{"value":1,"children":['.repeat(depth)
    + '{"value":7,"children":[]}' + "]}".repeat(depth));
}

export function siblings(): number {
  const tree: Tree = JSON.parse('{"value":1,"children":[{"value":2,"children":[{"value":3,"children":[]}]},{"value":4,"children":[]}]}');
  return tree.children[0].children[0].value * 10 + tree.children[1].value;
}

export function optional(): number {
  const tree: Tree = JSON.parse('{"value":1,"children":[{"value":2,"children":[],"caption":"x"},{"value":3,"children":[]}]}');
  const withCaption = tree.children[0];
  const withoutCaption = tree.children[1];
  return ("caption" in withCaption ? 10 : 0) + ("caption" in withoutCaption ? 0 : 1);
}

export function control(): number {
  const leaf: Leaf = JSON.parse('{"value":1,"children":[{"value":2}]}');
  return leaf.children[0].value;
}
