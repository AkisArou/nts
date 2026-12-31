class Tree {
  kids: Tree[] = [];
  value: number;
  constructor(value: number) { this.value = value; }
}
export function work(n: number): number {
  const tree = new Tree(n);
  const other = new Tree(n + 1);
  other.kids.push(tree);
  return n + other.kids.length;
}
