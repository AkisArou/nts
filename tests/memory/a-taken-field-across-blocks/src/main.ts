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
function detach(held: Link, slots: Link[], next: Link): number {
  const parent = held.parent;
  if (parent === null) return 0;
  const child = parent.child;
  // The last read of the child is this test, and the store that overwrites
  // the slot is in the block after it.
  if (child === null) return 0;
  slots[0] = next;
  parent.child = null;
  return parent.value;
}
export function work(n: number): number {
  const slots = [pair(n)];
  const held = slots[0].child!;
  const got = detach(held, slots, pair(n + 50));
  return got + held.value + slots[0].value;
}
