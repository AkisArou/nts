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
let held: Item | null = null;
let other: Item | null = null;
function drop(again: number): void {
  // The recursion keeps this a call.
  if (again > 0) return drop(again - 1);
  if (held !== other) other = null;
}
function byCallee(n: number): number {
  const item = new Item(n);
  held = item;
  drop(1);
  return fresh(n + 50).value + item.value * 3;
}
function here(n: number): number {
  const item = new Item(n);
  held = item;
  other = fresh(n + 50);
  return fresh(n + 60).value + item.value * 5;
}
export function work(n: number): number {
  const sum = byCallee(n) + here(n);
  held = null;
  other = null;
  latest = null;
  return sum;
}
