interface Source {
  get: () => (() => number);
}

export function stored(n: number): number {
  const source: Source = { get: () => (): number => n + 1 };
  const cells: (() => number)[] = [];
  cells.push(source.get());
  return cells[0]();
}

export function stillRead(n: number): number {
  const cell = (): number => n + 2;
  const source: Source = { get: () => cell };
  const cells: (() => number)[] = [];
  cells.push(source.get());
  return cell() + cells[0]();
}

function storeArgument(cells: (() => number)[], cell: () => number): void {
  const source: Source = { get: () => cell };
  cells.push(source.get());
}

export function callerArgument(n: number): number {
  const cell = (): number => n + 3;
  const cells: (() => number)[] = [];
  storeArgument(cells, cell);
  return cell() - cells[0]();
}

export function looped(n: number): number {
  const cell = (): number => n + 4;
  const source: Source = { get: () => cell };
  const cells: (() => number)[] = [];
  for (let i = 0; i < 4; i++) {
    cells.push(source.get());
  }
  return cells[0]() + cells[3]();
}
