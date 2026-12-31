class Link {
  parent: Link | null = null;
  child: Link | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}
class Cell {
  itself: Cell | null = null;
  link: Link | null = null;
}
function cell(): Cell {
  const made = new Cell();
  made.itself = made;
  return made;
}
function pair(n: number): Link {
  const parent = new Link(n);
  const child = new Link(n + 1);
  parent.child = child;
  child.parent = parent;
  return parent;
}
function detach(held: Link, cells: Cell[]): number {
  const parent = held.parent;
  if (parent === null) return 0;
  const child = parent.child;
  if (child === null) return 0;
  // The slot's reference moves on into the cell here, so from here to the
  // last store two slots name the child and one of them counts it.
  cells[0].link = child;
  // The cell holds itself, so only a collection frees it.
  cells[0] = cell();
  parent.child = null;
  return parent.value;
}
export function work(n: number): number {
  const slots = [pair(n)];
  const cells = [cell()];
  const held = slots[0].child!;
  slots[0] = pair(n + 50);
  const got = detach(held, cells);
  return got + held.value + slots[0].value;
}
