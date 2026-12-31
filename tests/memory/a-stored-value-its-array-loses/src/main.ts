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
function overwrite(items: Item[], other: Item, again: number): void {
  // The recursion keeps this a call.
  if (again > 0) return overwrite(items, other, again - 1);
  items[0] = other;
}
function byCallee(n: number): number {
  const item = new Item(n);
  const items = [item];
  overwrite(items, fresh(n + 50), 1);
  fresh(n + 60);
  return item.value;
}
function byPop(n: number): number {
  const item = new Item(n);
  const items = [item];
  items.pop();
  return fresh(n + 50).value + item.value * 3;
}
function bySplice(n: number): number {
  const item = new Item(n);
  const items = [item];
  items.splice(0, 1);
  return fresh(n + 50).value + item.value * 5;
}
function byLength(n: number): number {
  const item = new Item(n);
  const items = [item];
  items.length = 0;
  return fresh(n + 50).value + item.value * 7;
}
function byFill(n: number): number {
  const item = new Item(n);
  const items = [item];
  items.fill(fresh(n + 50));
  return fresh(n + 60).value + item.value * 11;
}
export function work(n: number): number {
  const sum = byCallee(n) + byPop(n) + bySplice(n) + byLength(n) + byFill(n);
  latest = null;
  return sum;
}
