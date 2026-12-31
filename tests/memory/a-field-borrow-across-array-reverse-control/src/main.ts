class Item {
  value: number;
  constructor(value: number) { this.value = value; }
}

class Holder {
  items: Item[];
  constructor(items: Item[]) { this.items = items; }
}

function read(holder: Holder, index: number, again: number): number {
  if (again > 0) return read(holder, index, again - 1);
  const items = holder.items;
  holder.items = [];
  return items[index].value + items.length;
}

export function work(n: number): number {
  return read(new Holder([new Item(n), new Item(n + 50)]), 0, 1);
}
