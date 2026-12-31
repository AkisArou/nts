class Link {
  parent: Link | null = null;
  child: Link | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}
class Box {
  link: Link;
  sizes: number[];
  constructor(link: Link, sizes: number[]) { this.link = link; this.sizes = sizes; }
}
function pair(n: number): Link {
  const parent = new Link(n);
  const child = new Link(n + 1);
  parent.child = child;
  child.parent = parent;
  return parent;
}
function detach(held: Link, boxes: Box[], next: Box): number {
  const parent = held.parent;
  if (parent === null) return 0;
  const child = parent.child;
  if (child === null) return 0;
  const value = child.value;
  // No cycle passes through a Box or its array of numbers, and the box dies
  // here: its death gives up a link, and the drain ends by asking for a
  // collection.
  boxes[0] = next;
  parent.child = null;
  return value + parent.value;
}
export function work(n: number): number {
  const boxes = [new Box(pair(n), [n, n + 1])];
  const held = boxes[0].link.child!;
  const got = detach(held, boxes, new Box(pair(n + 50), [n]));
  return got + held.value + boxes[0].link.value + boxes[0].sizes.length;
}
