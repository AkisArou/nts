function at<T>(xs: T[], i: number): T {
  return xs[i]!;
}

function atControl<T>(xs: T[], i: number): T {
  return xs[i] as T;
}

export function taggedElements(n: number): string {
  return String(at<number | undefined>([n, undefined], 1)) + " " +
    String(at<number | null>([n, null], 1));
}

export function taggedElementsControl(n: number): string {
  return String(atControl<number | undefined>([n, undefined], 1)) + " " +
    String(atControl<number | null>([n, null], 1));
}

interface Cell {
  id: number;
}

class Grid<T> {
  private cells: T[];

  constructor(n: number, fill: T) {
    this.cells = [];
    for (let i = 0; i < n; i++) this.cells.push(fill);
  }

  get(i: number): T {
    return this.cells[i]!;
  }

  getControl(i: number): T {
    return this.cells[i] as T;
  }

  set(i: number, v: T): void {
    this.cells[i] = v;
  }
}

export function nullableObjects(id: number): string {
  const grid = new Grid<Cell | null>(3, null);
  grid.set(1, { id });
  let full = 0;
  for (let i = 0; i < 3; i++) {
    const cell = grid.get(i);
    if (cell !== null) full += cell.id;
  }
  return full + " " + (grid.get(0) === null);
}

export function nullableObjectsControl(id: number): string {
  const grid = new Grid<Cell | null>(3, null);
  grid.set(1, { id });
  let full = 0;
  for (let i = 0; i < 3; i++) {
    const cell = grid.getControl(i);
    if (cell !== null) full += cell.id;
  }
  return full + " " + (grid.getControl(0) === null);
}

function swap<T>(xs: T[]): void {
  const saved = xs[0]!;
  xs[0] = xs[1]!;
  xs[1] = saved;
}

function swapControl<T>(xs: T[]): void {
  const saved = xs[0] as T;
  xs[0] = xs[1] as T;
  xs[1] = saved;
}

function pair<T>(xs: T[]): [number, T] {
  return [0, xs[1]!];
}

function pairControl<T>(xs: T[]): [number, T] {
  return [0, xs[1] as T];
}

export function taggedStores(n: number): string {
  const values: (number | null)[] = [null, n];
  swap(values);
  return JSON.stringify(pair(values));
}

export function taggedStoresControl(n: number): string {
  const values: (number | null)[] = [null, n];
  swapControl(values);
  return JSON.stringify(pairControl(values));
}

function optionalAt<T>(xs: T[], i: number): T | undefined {
  return xs[i]!;
}

function optionalAtControl<T>(xs: T[], i: number): T | undefined {
  return xs[i] as T;
}

function readOr<T>(xs: T[], fallback: T): string {
  const absent = xs[1]! === undefined;
  return String(xs[1]! || fallback) + " " + absent;
}

function readOrControl<T>(xs: T[], fallback: T): string {
  const absent = (xs[1] as T) === undefined;
  return String((xs[1] as T) || fallback) + " " + absent;
}

export function taggedAndNullableConsumers(n: number): string {
  return String(optionalAt<number | null>([n, null], 1)) + " " +
    readOr<string | undefined>([String(n), undefined], "fallback");
}

export function taggedAndNullableConsumersControl(n: number): string {
  return String(optionalAtControl<number | null>([n, null], 1)) + " " +
    readOrControl<string | undefined>([String(n), undefined], "fallback");
}
