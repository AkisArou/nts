// Each push constructs a cell owned by its slot. The reading loop borrows
// the cell's value before another operation can move the array storage.

class Cell {
  value: number;
  constructor(v: number) { this.value = v; }
}

export function work(n: number): number {
  const cells: Cell[] = [];
  for (let i = 0; i < 16 + n; i++) {
    cells.push(new Cell(i));
  }
  let total = 0;
  for (let i = 0; i < cells.length; i++) {
    total = total + cells[i].value;
  }
  return total;
}
