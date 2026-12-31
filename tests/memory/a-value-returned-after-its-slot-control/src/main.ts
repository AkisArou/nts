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
function make(n: number): Item {
  const item = new Item(n);
  const items = [item];
  items.indexOf(fresh(n + 50));
  fresh(n + 60);
  return item;
}
export function work(n: number): number {
  const item = make(n);
  const sum = item.value * 3 + fresh(n + 70).value;
  latest = null;
  return sum;
}
