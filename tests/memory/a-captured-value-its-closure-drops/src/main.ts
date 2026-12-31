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
const hooks: (() => number)[] = [];
function dropped(n: number): number {
  const item = new Item(n);
  hooks.push(() => item.value);
  const seen = hooks[0]();
  hooks.pop();
  return seen + fresh(n + 50).value + item.value * 3;
}
function run(tasks: (() => number)[], again: number): number {
  // The recursion keeps this a call.
  if (again > 0) return run(tasks, again - 1);
  const seen = tasks[0]();
  tasks[0] = () => 1;
  return seen;
}
function replaced(n: number): number {
  const item = new Item(n);
  const tasks = [() => item.value];
  return run(tasks, 1) + fresh(n + 50).value + item.value * 5;
}
export function work(n: number): number {
  const sum = dropped(n) + replaced(n);
  latest = null;
  hooks.length = 0;
  return sum;
}
