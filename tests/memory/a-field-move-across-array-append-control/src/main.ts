class Item {
  value: number;
  constructor(value: number) { this.value = value; }
}

class Holder {
  item: Item | null = null;
}

// Keep the append behind a call summary and cross both growth paths.
function append(holder: Holder, items: number[], remaining: number): void {
  if (remaining > 0) append(holder, items, remaining - 1);
  items.push(remaining);
  holder.item = null;
}

function make(n: number, again: number): Item {
  if (again > 0) return make(n, again - 1);
  return new Item(n);
}

function store(holder: Holder, items: number[], n: number): number {
  const item = make(n, 1);
  holder.item = item;
  append(holder, items, 9);
  return item.value + items[9] + items.length;
}

export function work(n: number): number {
  const holder = new Holder();
  return store(holder, [], n);
}
