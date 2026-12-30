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
  // The store below overwrites parent.child, so this load takes the slot's
  // reference, and its last read gives that reference back.
  const child = parent.child;
  if (child === null) return 0;
  const value = child.value;
  // parent.child still names the child here and no longer counts it. The
  // child's one count is held's, not the slot's: parent and child look like a
  // closed pair to a test that trusts the slot.
  slots[0] = next;
  parent.child = null;
  return value + parent.value;
}
export function work(n: number): number {
  const slots = [pair(n)];
  const held = slots[0].child!;
  const got = detach(held, slots, pair(n + 50));
  return got + held.value + slots[0].value;
}
