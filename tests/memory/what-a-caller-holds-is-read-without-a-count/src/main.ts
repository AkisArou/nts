// The control of tests/programs/an-owner-outlives-what-is-borrowed-from-it: the
// box is the caller's for the whole call, so what is read out of it needs no
// reference of its own and the box needs no hold.
class Item {
  value: number;
  constructor(value: number) { this.value = value; }
}

class Box {
  item: Item;
  constructor(value: number) { this.item = new Item(value); }
}

function twice(value: number): number { return value * 2; }

function look(box: Box, n: number): number {
  const item = box.item;
  if (n > 100) return look(box, n - 1);
  let total = 0;
  for (let i = 0; i < n; i++) total += twice(i) + item.value;
  return total;
}

export function work(n: number): number {
  const boxes = [new Box(n), new Box(n + 1), new Box(n + 2)];
  let total = 0;
  for (const box of boxes) total += look(box, 4);
  return total;
}
