class Link {
  value: number;
  child: Link | null = null;
  parent: Link | null = null;
  constructor(value: number) { this.value = value; }
}

function* read(value: number, parent: number): Generator<number, void, unknown> {
  yield value;
  yield parent;
}

export function work(n: number): number {
  const ring: Link[] = [];
  let total = 0;
  for (let i = 0; i < 3; i++) {
    const parent = new Link(n + i);
    const child = new Link(n + i + 1);
    parent.child = child;
    child.parent = parent;
    if (i === 0) ring.push(parent);
    else ring[0] = parent;
    for (const value of read(ring[0].child!.value, ring[0].child!.parent!.value)) total += value;
  }
  return total;
}
