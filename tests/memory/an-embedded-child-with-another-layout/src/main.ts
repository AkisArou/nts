class Link {
  value: number;
  child: Link | null = null;
  parent: Link | null = null;
  constructor(value: number) { this.value = value; }
}

class LongerLink extends Link { extra = 7; }

export function work(n: number): number {
  const ring: Link[] = [];
  let total = 0;
  for (let i = 0; i < 3; i++) {
    const parent = new Link(n + i);
    const child = n > 0 ? new LongerLink(n + i + 1) : new Link(n + i + 1);
    parent.child = child;
    child.parent = parent;
    if (i === 0) ring.push(parent);
    else ring[0] = parent;
    total += ring[0].child!.value + ring[0].child!.parent!.value;
  }
  return total;
}
