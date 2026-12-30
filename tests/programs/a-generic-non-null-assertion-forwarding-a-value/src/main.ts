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

function assigned<T>(xs: T[]): T {
  let value;
  value = xs[1]!;
  return value;
}


function assignedControl<T>(xs: T[]): T {
  let value;
  value = (xs[1] as T);
  return value;
}

function picked<T>(xs: T[], first: boolean): T {
  let value;
  if (first) value = xs[0]!;
  else value = xs[1]!;
  return value;
}


function pickedControl<T>(xs: T[], first: boolean): T {
  let value;
  if (first) value = (xs[0] as T);
  else value = (xs[1] as T);
  return value;
}

function lastAssigned<T>(xs: T[]): T {
  let best;
  best = xs[0]!;
  for (let i = 1; i < xs.length; i++) best = xs[i]!;
  return best;
}


function lastAssignedControl<T>(xs: T[]): T {
  let best;
  best = (xs[0] as T);
  for (let i = 1; i < xs.length; i++) best = (xs[i] as T);
  return best;
}

function popped<T>(xs: T[]): T {
  let value = xs[0]!;
  value = xs.pop()!;
  return value;
}


function poppedControl<T>(xs: T[]): T {
  let value: T = xs[0]!;
  value = xs.pop()!;
  return value;
}

function shifted<T>(xs: T[]): T {
  let value = xs[0]!;
  while (xs.length > 0) value = xs.shift()!;
  return value;
}


function shiftedControl<T>(xs: T[]): T {
  let value: T = xs[0]!;
  while (xs.length > 0) value = xs.shift()!;
  return value;
}

function assignedFromMap<T>(xs: T[], map: Map<string, T>): T {
  let value = xs[0]!;
  value = map.get("key")!;
  return value;
}


function assignedFromMapControl<T>(xs: T[], map: Map<string, T>): T {
  let value = (xs[0] as T);
  value = (map.get("key") as T);
  return value;
}

function writtenByClosure<T>(xs: T[]): T {
  let value = xs[0]!;
  const set = (index: number): void => { value = xs[index]!; };
  set(1);
  return value;
}


function writtenByClosureControl<T>(xs: T[]): T {
  let value = (xs[0] as T);
  const set = (index: number): void => { value = (xs[index] as T); };
  set(1);
  return value;
}

interface Holder<T> { value?: T }

function walkAndCopyMap<T extends number[] | null>(map: Map<string, T>): string {
  let sum = 0;
  for (const element of map.get("key")!) sum += element;
  const copy = [...map.get("key")!, 1];
  return sum + " " + copy.join();
}


function walkAndCopyMapControl<T extends number[] | null>(map: Map<string, T>): string {
  const value = (map.get("key") as T);
  if (value === null) return "absent";
  let sum = 0;
  for (const element of value) sum += element;
  const copy = [...value, 1];
  return sum + " " + copy.join();
}

function walkAndCopyField<T extends number[] | null>(holder: Holder<T>): string {
  let sum = 0;
  for (const element of holder.value!) sum += element;
  const copy = [...holder.value!, 1];
  const [head] = holder.value!;
  return sum + " " + copy.join() + " " + head;
}


function walkAndCopyFieldControl<T extends number[] | null>(holder: Holder<T>): string {
  const value = (holder.value as T);
  if (value === null) return "absent";
  let sum = 0;
  for (const element of value) sum += element;
  const copy = [...value, 1];
  const [head] = value;
  return sum + " " + copy.join() + " " + head;
}

export function assignmentsWithoutInitializer(n: number): string {
  return String(assigned<number | null>([n, null])) + " " +
    assigned<number | undefined>([n, undefined]) + " " +
    assigned<boolean | null>([true, null]) + " " +
    picked<number | null>([n, null], false) + " " + picked<number | null>([n, null], true) + " " +
    lastAssigned<number | null>([n, 2, null]);
}


export function assignmentsWithoutInitializerControl(n: number): string {
  return String(assignedControl<number | null>([n, null])) + " " +
    assignedControl<number | undefined>([n, undefined]) + " " +
    assignedControl<boolean | null>([true, null]) + " " +
    pickedControl<number | null>([n, null], false) + " " + pickedControl<number | null>([n, null], true) + " " +
    lastAssignedControl<number | null>([n, 2, null]);
}

export function optionalWrites(n: number): string {
  const map = new Map<string, string | null>();
  map.set("key", null);
  return String(popped<string | null>([String(n), null])) + " " +
    shifted<string | null>([String(n), null]) + " " +
    assignedFromMap<string | null>([String(n)], map);
}


export function optionalWritesControl(n: number): string {
  const map = new Map<string, string | null>();
  map.set("key", null);
  return String(poppedControl<string | null>([String(n), null])) + " " +
    shiftedControl<string | null>([String(n), null]) + " " +
    assignedFromMapControl<string | null>([String(n)], map);
}

export function capturedWrites(n: number): string {
  return String(writtenByClosure<number | null>([n, null])) + " " +
    writtenByClosure<string | null>([String(n), null]) + " " +
    writtenByClosure<string | undefined>([String(n), undefined]);
}


export function capturedWritesControl(n: number): string {
  return String(writtenByClosureControl<number | null>([n, null])) + " " +
    writtenByClosureControl<string | null>([String(n), null]) + " " +
    writtenByClosureControl<string | undefined>([String(n), undefined]);
}

export function walksOfOptionalSources(n: number): string {
  const values = [n, 2];
  const map = new Map<string, number[] | null>();
  map.set("key", values);
  return walkAndCopyMap<number[] | null>(map) + " " +
    walkAndCopyField<number[] | null>({ value: values });
}


export function walksOfOptionalSourcesControl(n: number): string {
  const values = [n, 2];
  const map = new Map<string, number[] | null>();
  map.set("key", values);
  return walkAndCopyMapControl<number[] | null>(map) + " " +
    walkAndCopyFieldControl<number[] | null>({ value: values });
}

function visitIndex(visits: number[], index: number): number {
  visits.push(index);
  return index;
}

function readIndex<T extends number[] | null>(map: Map<string, T>, visits: number[], index: number): number {
  try {
    return map.get("missing")![visitIndex(visits, index)] ?? -2;
  } catch {
    return -1;
  }
}

function readIndexControl<T extends number[] | null>(map: Map<string, T>, visits: number[], index: number): number {
  const value = map.get("missing") as T;
  const at = visitIndex(visits, index);
  return value == null ? -1 : value[at] ?? -2;
}

export function indexEvaluationOrder(n: number): string {
  const visits: number[] = [];
  const value = readIndex(new Map<string, number[] | null>(), visits, n);
  return value + " " + visits.join();
}

export function indexEvaluationOrderControl(n: number): string {
  const visits: number[] = [];
  const value = readIndexControl(new Map<string, number[] | null>(), visits, n);
  return value + " " + visits.join();
}

function compareAbsences<T>(xs: T[]): string {
  const value = xs[1]!;
  return String(value === null) + " " + (xs[1]! == null);
}

function compareAbsencesControl<T>(xs: T[]): string {
  const value = xs[1] as T;
  return String(value === null) + " " + ((xs[1] as T) == null);
}

export function observedAbsences(n: number): string {
  return compareAbsences<string | null>([String(n), null]) + " " +
    compareAbsences<string | undefined>([String(n), undefined]) + " " +
    compareAbsences<number | null>([n, null]);
}

export function observedAbsencesControl(n: number): string {
  return compareAbsencesControl<string | null>([String(n), null]) + " " +
    compareAbsencesControl<string | undefined>([String(n), undefined]) + " " +
    compareAbsencesControl<number | null>([n, null]);
}

function mapValue<T>(map: Map<string, T>, key: string): T {
  return map.get(key)!;
}

function mapValueOr<T>(map: Map<string, T>, key: string, fallback: T): T {
  try {
    return map.get(key)!;
  } catch {
    return fallback;
  }
}

class Registry<T> {
  private readonly values = new Map<string, T>();
  set(key: string, value: T): void { this.values.set(key, value); }
  get(key: string): T { return this.values.get(key)!; }
  getControl(key: string): T { return this.values.get(key) as T; }
}

type Handler = (value: number) => number;

export function functionPayloads(n: number): string {
  const plain = mapValue<(() => number) | null>(new Map([["key", () => 5]]), "key");
  const registry = new Registry<Handler | null>();
  registry.set("inc", x => x + 1);
  registry.set("off", null);
  const handler = registry.get("inc");
  const caught = mapValueOr<Handler | null>(new Map<string, Handler | null>([
    ["key", x => x + 1],
  ]), "key", null);
  return (plain === null ? 0 : plain()) + " " +
    (handler === null ? -1 : handler(n)) + " " + (registry.get("off") === null) + " " +
    (caught === null ? -1 : caught(n));
}

export function functionPayloadsControl(n: number): string {
  const plain = popped<(() => number) | null>([() => 5]);
  const registry = new Registry<Handler | null>();
  registry.set("inc", x => x + 1);
  registry.set("off", null);
  const handler = registry.getControl("inc");
  const caught = mapValueOr<Handler | undefined>(new Map<string, Handler | undefined>([
    ["key", x => x + 1],
  ]), "key", undefined);
  return (plain === null ? 0 : plain()) + " " +
    (handler === null ? -1 : handler(n)) + " " + (registry.getControl("off") === null) + " " +
    (caught === undefined ? -1 : caught(n));
}

function lookupInCaller<T>(map: Map<string, T>, key: string): string {
  try {
    const value = mapValue(map, key);
    return value == null ? "none" : String(value);
  } catch {
    return "caught";
  }
}

function lookupFinally<T>(map: Map<string, T>, key: string, visits: string[]): T {
  try {
    return map.get(key)!;
  } finally {
    visits.push("finally");
  }
}

function lookupThroughLocal<T>(map: Map<string, T>, key: string, fallback: T): T {
  try {
    const value = map.get(key)!;
    const stored: T[] = [value];
    return stored[0]!;
  } catch {
    return fallback;
  }
}

function readCell(registry: Registry<Cell | undefined>, key: string): string {
  try {
    const value = registry.get(key);
    return value === undefined ? "none" : String(value.id);
  } catch {
    return "caught";
  }
}

// Missing reads in these copies can keep undefined. The outcome fixture
// exercises a missing read into a slot that only carries null.
export function missingLookups(n: number): string {
  const map = new Map<string, string | undefined>([["key", String(n)]]);
  const visits: string[] = [];
  const registry = new Registry<Cell | undefined>();
  registry.set("key", { id: n });
  return lookupInCaller(map, "missing") + " " +
    String(mapValueOr(map, "missing", "caught")) + " " +
    String(lookupFinally(map, "missing", visits)) + " " + visits.join() + " " +
    String(lookupThroughLocal(map, "missing", "caught")) + " " +
    readCell(registry, "key") + " " + readCell(registry, "missing");
}

export function missingLookupsControl(n: number): string {
  const map = new Map<string, number | null>([["key", n]]);
  const visits: string[] = [];
  const registry = new Registry<Cell | undefined>();
  registry.set("key", { id: n });
  return lookupInCaller(map, "missing") + " " +
    String(mapValueOr(map, "missing", n)) + " " +
    String(lookupFinally(map, "missing", visits)) + " " + visits.join() + " " +
    String(lookupThroughLocal(map, "missing", n)) + " " +
    readCell(registry, "key") + " " + readCell(registry, "missing");
}

class MapText {
  constructor(readonly n: number) {}
  valueOf(): number { return this.n; }
  toString(): string { return "mapped " + this.n; }
}

export function mapObjectConversion(n: number): string {
  const registry = new Registry<MapText | null>();
  registry.set("key", new MapText(n));
  const value = registry.get("key");
  return value === null ? "missing" : String(value);
}

export function mapObjectConversionControl(n: number): string {
  const registry = new Registry<MapText | null>();
  registry.set("key", new MapText(n));
  const value = registry.getControl("key");
  return value === null ? "missing" : String(value);
}
