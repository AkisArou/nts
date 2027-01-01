type Tree = Tree[];

function grow(tree: Tree, child: Tree): void {
  tree.push(child);
}

export function work(count: number): number {
  let total = 0;
  for (let i = 0; i < count + 4; i++) {
    const tree: Tree = [];
    grow(tree, tree);
    total += tree.length;
  }
  return total;
}
