// expect: `JSON.parse(text) as T` where T is `a recursive array type`, which has no representation
type Tree = Tree[];

export function parse(text: string): number {
  const tree = JSON.parse(text) as Tree;
  return tree.length;
}

// An interface gives the recursion a representable object boundary.
interface Node { children: Node[] }
export function control(): number {
  const node: Node = { children: [{ children: [] }] };
  return node.children.length;
}
