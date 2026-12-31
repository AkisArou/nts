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
class Holder { items: Item[] = []; }
function clear(rows: Item[][], again: number): void {
  // The recursion keeps this a call.
  if (again > 0) return clear(rows, again - 1);
  rows[0] = [];
}
function nested(n: number): number {
  const item = new Item(n);
  const rows = [[item]];
  clear(rows, 1);
  return fresh(n + 50).value + item.value * 3;
}
function moved(n: number): number {
  const item = new Item(n);
  const inner = [item];
  const outer = [inner];
  outer[0] = [];
  return fresh(n + 50).value + item.value * 5 + outer.length;
}
function loaded(holder: Holder, n: number, again: number): number {
  if (again > 0) return loaded(holder, n, again - 1);
  const item = new Item(n);
  holder.items[0] = item;
  holder.items = [];
  return fresh(n + 50).value + item.value * 7;
}
export function work(n: number): number {
  const holder = new Holder();
  holder.items.push(new Item(1));
  const sum = nested(n) + moved(n) + loaded(holder, n, 1);
  latest = null;
  return sum;
}
