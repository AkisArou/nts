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
function check(value: number): void {
  if (value % 2 === 0) throw new Error("even");
}
function detach(held: Link, slots: Link[], next: Link): number {
  const parent = held.parent;
  if (parent === null) return 0;
  const child = parent.child;
  if (child === null) return 0;
  const value = child.value;
  try {
    check(value);
    parent.child = null;
  } catch (error) {
    // parent.child still holds the child, and counts it.
    slots[0] = next;
    return parent.child === null ? -1 : parent.child.value;
  }
  slots[0] = next;
  return value + parent.value;
}
export function work(n: number): number {
  const slots = [pair(n)];
  const held = slots[0].child!;
  const got = detach(held, slots, pair(n + 50));
  return got + held.value + slots[0].value;
}
