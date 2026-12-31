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
class Keeper {
  kept: Item;
  seen: number;
  // The keeper takes over the count of the item it keeps, and reads the same
  // item through its other parameter once it has let it go.
  constructor(kept: Item, read: Item, other: Item, again: number) {
    this.kept = kept;
    this.kept = other;
    fresh(again);
    this.seen = read.value;
  }
}
const keepers: Keeper[] = [];
export function work(n: number): number {
  const item = new Item(n);
  keepers.push(new Keeper(item, new Item(n), new Item(n + 50), 7));
  const sum = keepers[0].seen;
  keepers.length = 0;
  latest = null;
  return sum;
}
