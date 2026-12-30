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

class Box<T> {
  constructor(public last: T) {}

  take(xs: T[], i: number): void {
    this.last = xs[i]!;
  }

  takeControl(xs: T[], i: number): void {
    this.last = xs[i] as T;
  }
}

export function assignField(n: number): string {
  const box = new Box<number | null>(n);
  box.take([n, null], 1);
  const object = new Box<Cell | null>({ id: n });
  object.take([{ id: n }, null], 1);
  return String(box.last) + " " + (object.last === null);
}

export function assignFieldControl(n: number): string {
  const box = new Box<number | null>(n);
  box.takeControl([n, null], 1);
  const object = new Box<Cell | null>({ id: n });
  object.takeControl([{ id: n }, null], 1);
  return String(box.last) + " " + (object.last === null);
}

function last<T>(xs: T[]): T {
  let best = xs[0]!;
  for (let i = 1; i < xs.length; i++) best = xs[i]!;
  const result = best;
  return result;
}

function lastControl<T>(xs: T[]): T {
  let best = (xs[0] as T);
  for (let i = 1; i < xs.length; i++) best = (xs[i] as T);
  const result = best;
  return result;
}

function rotate<T>(xs: T[]): T {
  let old = xs[0]!;
  xs[0] = xs[1]!;
  xs[1] = old;
  return xs[0]!;
}

function rotateControl<T>(xs: T[]): T {
  let old = (xs[0] as T);
  xs[0] = (xs[1] as T);
  xs[1] = old;
  return (xs[0] as T);
}

async function asyncAt<T>(xs: T[], i: number): Promise<T> {
  return xs[i]!;
}

async function asyncAtControl<T>(xs: T[], i: number): Promise<T> {
  return (xs[i] as T);
}

function indexOf<T>(xs: T[], needle: T): number {
  for (let i = 0; i < xs.length; i++) if (xs[i]! === needle) return i;
  return -1;
}

function indexOfControl<T>(xs: T[], needle: T): number {
  for (let i = 0; i < xs.length; i++) if ((xs[i] as T) === needle) return i;
  return -1;
}

function same<T>(a: T[], b: T[], needle: T): string {
  const x = a[1]!;
  return String(x === needle) + " " + (a[1]! !== b[1]!);
}

function sameControl<T>(a: T[], b: T[], needle: T): string {
  const x = (a[1] as T);
  return String(x === needle) + " " + ((a[1] as T) !== (b[1] as T));
}

function get<T>(map: Map<string, T>, key: string): T {
  return map.get(key)!;
}

function getControl<T>(map: Map<string, T>, key: string): T {
  return map.get(key) as T;
}

class OptionalCell<T> {
  private value: T | undefined;

  set(value: T): void {
    this.value = value;
  }

  get(): T {
    return this.value!;
  }

  getControl(): T {
    return this.value as T;
  }
}

function text<T>(xs: T[]): string {
  let out = `${xs[1]!}:`;
  for (let i = 0; i < xs.length; i++) out += xs[i]! + ",";
  return out;
}

function textControl<T>(xs: T[]): string {
  let out = `${(xs[1] as T)}:`;
  for (let i = 0; i < xs.length; i++) out += (xs[i] as T) + ",";
  return out;
}

function choose<T>(xs: T[], present: boolean): T | undefined {
  return present ? xs[1]! : undefined;
}

function chooseControl<T>(xs: T[], present: boolean): T | undefined {
  return present ? (xs[1] as T) : undefined;
}

export function mutableLocal(n: number): string {
  return String(last<number | null>([n, 2, null])) + " " +
    last<number | undefined>([n, undefined, 5]) + " " +
    rotate<number | null>([n, null]);
}

export function mutableLocalControl(n: number): string {
  return String(lastControl<number | null>([n, 2, null])) + " " +
    lastControl<number | undefined>([n, undefined, 5]) + " " +
    rotateControl<number | null>([n, null]);
}

export async function asyncReturn(n: number): Promise<number> {
  return (await asyncAt<number | null>([n, null], 1)) === null ? 1 : 0;
}

export async function asyncReturnControl(n: number): Promise<number> {
  return (await asyncAtControl<number | null>([n, null], 1)) === null ? 1 : 0;
}

export function equality(n: number): string {
  return indexOf<number | null>([n, null, n + 1], n + 1) + " " +
    indexOf<number | null>([n, null], null) + " " +
    same<number | null>([n, null], [n, n], null);
}

export function equalityControl(n: number): string {
  return indexOfControl<number | null>([n, null, n + 1], n + 1) + " " +
    indexOfControl<number | null>([n, null], null) + " " +
    sameControl<number | null>([n, null], [n, n], null);
}

export function optionalSource(n: number): string {
  const map = new Map<string, string | null>();
  map.set("a", null);
  map.set("b", String(n));
  const cell = new OptionalCell<string | null>();
  cell.set(null);
  return String(get(map, "a") === null) + " " + get(map, "b") + " " + (cell.get() === null);
}

export function optionalSourceControl(n: number): string {
  const map = new Map<string, string | null>();
  map.set("a", null);
  map.set("b", String(n));
  const cell = new OptionalCell<string | null>();
  cell.set(null);
  return String(getControl(map, "a") === null) + " " + getControl(map, "b") + " " + (cell.getControl() === null);
}

export function textConsumers(n: number): string {
  return text<number | null>([n, null]);
}

export function textConsumersControl(n: number): string {
  return textControl<number | null>([n, null]);
}

function folded<T>(xs: T[]): T | undefined {
  return true ? xs[1]! : undefined;
}

function foldedControl<T>(xs: T[]): T | undefined {
  return true ? (xs[1] as T) : undefined;
}

function chosenLocal<T>(xs: T[], present: boolean): T | undefined {
  const value = present ? xs[1]! : undefined;
  return value;
}

function chosenLocalControl<T>(xs: T[], present: boolean): T | undefined {
  const value = present ? (xs[1] as T) : undefined;
  return value;
}

export function twoAbsences(n: number): string {
  const xs: (string | null)[] = [String(n), null];
  const yes = choose(xs, true);
  const no = choose(xs, false);
  return String(yes === null) + " " + (yes === undefined) + " " + (no === undefined) +
    " " + (folded(xs) === null) + " " + (chosenLocal(xs, true) === null);
}

export function twoAbsencesControl(n: number): string {
  const xs: (string | null)[] = [String(n), null];
  const yes = chooseControl(xs, true);
  const no = chooseControl(xs, false);
  return String(yes === null) + " " + (yes === undefined) + " " + (no === undefined) +
    " " + (foldedControl(xs) === null) + " " + (chosenLocalControl(xs, true) === null);
}
