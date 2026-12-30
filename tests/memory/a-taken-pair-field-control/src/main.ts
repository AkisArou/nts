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
  // Nothing overwrites parent.child, so the slot keeps its reference and
  // the layout keeps its test: the child has two counts at the store below.
  const child = parent.child;
  if (child === null) return 0;
  const value = child.value;
  slots[0] = next;
  return value + parent.value;
}
export function work(n: number): number {
  const slots = [pair(n)];
  const held = slots[0].child!;
  const got = detach(held, slots, pair(n + 50));
  return got + held.value + slots[0].value;
}
