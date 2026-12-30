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
  const values = new Map<number, number>([[0, slots[0].child!.value]]);
  const keys = new Map<number, number>([[slots[1].child!.value, n]]);
  slots[0] = pair(n + 50);
  slots[1] = pair(n + 60);
  let total = values.get(0)!;
  for (const key of keys.keys()) total += key;
  return total;
}
