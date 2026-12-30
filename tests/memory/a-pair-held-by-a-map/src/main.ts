class Link {
  parent: Link | null = null;
  child: Link | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}

function pair(n: number): Link {
  const parent = new Link(n);
  const child = new Link(n + 1);
  parent.child = child;
  child.parent = parent;
  return parent;
}

export function work(n: number): number {
  const slots = [pair(n), pair(n + 10)];
  const values = new Map<number, Link>([[0, slots[0].child!]]);
  const keys = new Map<Link, number>([[slots[1].child!, n]]);
  slots[0] = pair(n + 50);
  slots[1] = pair(n + 60);
  let total = values.get(0)!.parent!.value;
  for (const key of keys.keys()) total += key.parent!.value;
  return total;
}
