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
  const slots = [pair(n)];
  const child = slots[0].child!;
  const value = child.parent!.value;
  // Nothing reads the child after this store.
  slots[0] = pair(n + 50);
  return value + slots[0].value;
}
