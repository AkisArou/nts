class Link {
  value: number;
  child: Link | null = null;
  parent: Link | null = null;
  constructor(value: number) { this.value = value; }
}

export function work(n: number): number {
  const ring: Link[] = [];
  let total = 0;
  const held: Link[] = [];
  for (let i = 0; i < 3; i++) {
    const parent = new Link(n + i);
    const child = new Link(n + i + 1);
    parent.child = child;
    child.parent = parent;
    held.push(child);
    if (i === 0) ring.push(parent);
    else ring[0] = parent;
    total += ring[0].child!.value + ring[0].child!.parent!.value;
  }
  total += held[0].value;
  return total;
}
