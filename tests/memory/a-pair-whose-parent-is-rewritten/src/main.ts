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
  const slots = [pair(n), new Link(n + 9)];
  slots[0].child!.parent = slots[1];
  const child = slots[0].child!;
  // The child names another parent: dropping the first frees it by counting.
  slots[0] = pair(n + 50);
  return child.parent!.value + slots[0].value;
}
