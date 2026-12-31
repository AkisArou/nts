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
  for (let i = 0; i < items.length; i++) other.value += items[i].value;
}
function sameArray(n: number): number {
  const item = new Item(n);
  const items = [item, item];
  overwrite(items, fresh(n + 50), 1);
  return fresh(n + 60).value + item.value * 3;
}
function twoArrays(n: number): number {
  const item = new Item(n);
  const left = [item];
  const right = [item];
  overwrite(left, fresh(n + 50), 1);
  const seen = item.value;
  overwrite(right, fresh(n + 60), 1);
  return fresh(n + 70).value + seen + item.value * 5;
}
export function work(n: number): number {
  const sum = sameArray(n) + twoArrays(n);
  latest = null;
  return sum;
}
