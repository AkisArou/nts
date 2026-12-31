class Item {
  next: Item | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}
// What takes a freed item's memory, and stays.
let latest: Item | null = null;
function fresh(value: number): Item {
  const item = new Item(value);
  if (latest !== item) latest = item;
  return item;
}
class Pair { left: Item | null = null; right: Item | null = null; }
function swapOut(pair: Pair, other: Item, again: number): void {
  // The recursion keeps this a call.
  if (again > 0) return swapOut(pair, other, again - 1);
  pair.right = other;
}
function given(pair: Pair, n: number, again: number): number {
  if (again > 0) return given(pair, n, again - 1);
  const item = new Item(n);
  // The caller holds the pair, and nothing holds what its field lets go.
  pair.left = item;
  swapOut(pair, fresh(n + 50), 1);
  fresh(n + 60);
  return item.value;
}
function cut(n: number): number {
  let tail = new Item(n);
  let sum = 0;
  for (let i = 0; i < 3; i++) {
    const link = new Item(n + i);
    tail.next = link;
    if (tail.next === null) sum += 1;
    sum += fresh(n + 50).value + link.value * 3;
    tail = link;
  }
  return sum + tail.value;
}
export function work(n: number): number {
  const sum = given(new Pair(), n, 1) + cut(n);
  latest = null;
  return sum;
}
