class Link {
  parent: Link | null = null;
  child: Link | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}

export function work(n: number): number {
  const parents: Link[] = [];
  const children: Link[] = [];
  let total = 0;
  for (let i = 0; i < 8; i++) {
    const parent = new Link(n + i);
    const child = new Link(n + i + 1);
    parent.child = child;
    child.parent = parent;
    parents.push(parent);
    children.push(child);
    total += parents[i].child!.value + children[i].parent!.value;
    child.parent = null;
  }
  return total;
}
