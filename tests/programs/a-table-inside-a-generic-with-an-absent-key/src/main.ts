// A `Set<T>` or `Map<K, V>` made inside a generic, where the caller's type
// argument admits `null` or `undefined`. The table's key says nothing about an
// absence as `T`; what the caller gave for it does. The copy once built a table
// of plain strings, which its caller read as one of tagged keys.
//
// The control writes the same tables with no type parameter.

function unique<T>(items: T[]): Set<T> {
  return new Set(items);
}

function through<T>(items: T[]): Set<T> {
  return unique(items);
}

function spread<T>(items: T[]): T[] {
  return [...new Set(items)];
}

function later<T>(items: T[]): () => Set<T> {
  return () => new Set(items);
}

function byDefault<T = string | undefined>(...items: T[]): Set<T> {
  return new Set<T>(items);
}

function table<V>(entries: [string, V][]): Map<string, V> {
  return new Map(entries);
}

class Seen<T> {
  readonly items = new Set<T>();
  add(item: T): void {
    this.items.add(item);
  }
}

class Names extends Seen<string | null> {
  count(): number {
    return this.items.size;
  }
}

class Memo<K, V> {
  readonly found = new Map<K, V>();
  put(key: K, value: V): void {
    this.found.set(key, value);
  }
  get(key: K): V | undefined {
    return this.found.get(key);
  }
}

function orUndefined(n: number): string | undefined {
  return n > 2 ? "s" + n : undefined;
}

function orNull(n: number): string | null {
  return n > 2 ? "s" + n : null;
}

function shown(set: Set<string | undefined>, item: string | undefined): string {
  return `${set.size} ${set.has(undefined)} ${set.has(item)} ${set.has("none")}`;
}

export function keysOfACopy(n: number): string {
  const items = [orUndefined(n), "a", orUndefined(n), "a"];
  return [
    shown(unique(items), items[0]),
    shown(through(items), items[0]),
    shown(later(items)(), items[0]),
    shown(byDefault(items[0], "a"), items[0]),
  ].join();
}

export function keysOfAClass(n: number): string {
  const seen = new Names();
  seen.add(orNull(n));
  seen.add("a");
  seen.add(null);
  return `${seen.count()} ${seen.items.has(null)} ${seen.items.has(orNull(n))} ${seen.items.has("b")}`;
}

/** `T | undefined` in the copy for `T | null` has two absences to tell apart. */
function first<T>(items: T[], skip: number): T | undefined {
  return skip < items.length ? items[skip] : undefined;
}

export function anAbsenceBesideTheParameters(n: number): string {
  const items = [orNull(n), null];
  return `${first(items, 0) === null} ${first(items, 1) === null} ${first(items, 1) === undefined} ${first(items, 2) === undefined}`;
}

export function bothHalves(n: number): string {
  const memo = new Memo<string | null, string | null>();
  memo.put(null, "none");
  memo.put("k", orNull(n));
  return `${String(memo.get(null))} ${String(memo.get("k"))} ${memo.get("j") === undefined} ${memo.found.size}`;
}

/** `get` answers `undefined` for a stored one and for a missing one; `has` does not. */
export function values(n: number): string {
  const counts = table<number | undefined>([
    ["one", n],
    ["gone", undefined],
  ]);
  const texts = table<string | null>([
    ["one", orNull(n)],
    ["gone", null],
  ]);
  let walked = "";
  for (const [key, value] of counts) walked += `${key}=${String(value)};`;
  counts.forEach((value, key) => {
    walked += `${key}~${String(value)};`;
  });
  for (const value of counts.values()) walked += `${String(value)};`;
  return `${counts.has("gone")} ${counts.has("never")} ${String(counts.get("gone"))} ${String(texts.get("gone"))} ${walked}`;
}

export function spreads(n: number): string {
  const items = spread([orUndefined(n), "a", undefined, "a"]);
  const names = spread([orNull(n), "a", null]);
  return `${items.length} ${String(items[0])} ${String(items[1])} ${names.length} ${String(names[0])}`;
}

function uniqPresentFirst<T>(items: T[]): T[] {
  return [...new Set(items)];
}

function uniqAbsentFirst<T>(items: T[]): T[] {
  return [...new Set(items)];
}

export function spreadInBothCallOrders(n: number): string {
  const present = ["a", "b", "a"];
  const absent = [orNull(n), "a", null, orNull(n)];
  const presentFirst = uniqPresentFirst<string>(present);
  const absentSecond = uniqPresentFirst<string | null>(absent);
  const absentFirst = uniqAbsentFirst<string | null>(absent);
  const presentSecond = uniqAbsentFirst<string>(present);
  return `${presentFirst.join()} ${absentSecond.length} ${String(absentSecond[0])} ${absentFirst.length} ${String(absentFirst[0])} ${presentSecond.join()}`;
}

function describeAbsences<T>(value: T): string {
  return `${value === null} ${value === undefined} ${typeof value}`;
}

function passAbsences<T>(value: T): string {
  return describeAbsences<T | null>(value) + describeAbsences<T | null>(null)
    + describeAbsences<T | undefined>(value) + describeAbsences<T | undefined>(undefined);
}

function passArrayAndNull<T>(value: T): string {
  return passAbsences<T | null>(value) + "/" + passAbsences<T[]>([value]);
}

export function nestedCopy(n: number): string {
  return passArrayAndNull(orUndefined(n)) + "/" + passArrayAndNull(orNull(n));
}

export function directAbsences(n: number): string {
  const value = orUndefined(n);
  return describeAbsences<string | null | undefined>(value)
    + describeAbsences<string | null | undefined>(null)
    + describeAbsences<string | undefined>(value)
    + describeAbsences<string | undefined>(undefined);
}

export function control(n: number): string {
  const items = [orUndefined(n), "a", orUndefined(n), "a"];
  const spreadOut = [...new Set(items)];
  const memo = new Map<string | null, string | null>();
  memo.set(null, "none");
  memo.set("k", orNull(n));
  return `${shown(new Set(items), items[0])} ${spreadOut.length} ${String(spreadOut[0])} ${String(memo.get(null))} ${String(memo.get("k"))}`;
}
