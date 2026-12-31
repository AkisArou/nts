class Item {
  next: Item | null;
  value: number;
  constructor(value: number, next: Item | null) { this.value = value; this.next = next; }
}
function replace(items: Item[], other: Item, again: number): void {
  // The recursion keeps this a call.
  if (again > 0) replace(items, other, again - 1);
  items[0] = other;
}
function cut(item: Item, items: Item[], other: Item): number {
  const next = item.next;
  if (next === null) return 0;
  const value = next.value;
  // Nothing else holds the next item, so it is gone once its value is read.
  // The callee gives item up, and a collection there walks item.next.
  replace(items, other, 1);
  item.next = null;
  return value + item.value;
}
export function work(n: number): number {
  const items = [new Item(n, new Item(n + 1, null))];
  const item = items[0];
  return cut(item, items, new Item(n + 50, null)) + items[0].value;
}
