class Link {
  value: number;
  child: Link | null = null;
  parent: Link | null = null;
  constructor(value: number) { this.value = value; }
}

function* read(child: Link): Generator<number, void, unknown> {
  yield child.value;
  yield child.parent!.value;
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
    for (const value of read(ring[0].child!)) total += value;
  }
  return total;
}
