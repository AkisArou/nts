// A record, a map or a set reads an entry back at one layout, so what is
// stored there has to have it. Each of these does.

interface Cell {
  value: number;
  enumerable: boolean;
}

interface Holder {
  text: Record<string, Cell>;
}

// `tests/refusals/a-record-value-laid-out-as-its-own-literal` is this one with
// a `value` that may be absent, which the literal's own type does not say.
function make(empty: boolean): Holder {
  return empty ? { text: {} } : { text: { tail: { value: 11, enumerable: true } } };
}

export function anArmWhoseFieldsMatch(n: number): string {
  const { text } = make(n !== n);
  return Object.keys(text).map((key) => key + text[key]!.value + text[key]!.enumerable).join();
}

interface Open {
  count: number | undefined;
  shown: boolean;
}

function returned(empty: boolean): Record<string, Open> {
  if (empty) return {};
  return { tail: { count: 11, shown: true } };
}

export function returnedDirectly(n: number): string {
  const text = returned(n !== n);
  return Object.keys(text).map((key) => key + text[key]!.count + text[key]!.shown).join();
}

export function storedDirectly(n: number): string {
  const byName: Record<string, Open> = {};
  byName["a"] = { count: n, shown: true };
  const open: Open = { count: undefined, shown: false };
  byName["b"] = open;
  const map = new Map<string, Open>([["c", { count: n + 1, shown: true }]]);
  map.set("d", open);
  return byName["a"].count + " " + byName["b"].shown + " " + map.get("c")!.count + " " + map.get("d")!.shown;
}

class Base {
  x = 1;
}

class Derived extends Base {
  y = 2;
}

export function aSubclass(n: number): number {
  const record: Record<string, Base> = { a: new Derived() };
  const map = new Map<string, Base>([["b", new Derived()]]);
  let total = n + record["a"]!.x + map.get("b")!.x;
  for (const one of new Set<Base>([new Derived()])) total += one.x;
  return total;
}

function onlyKeysRead(empty: boolean): Record<string, Open> {
  return empty ? {} : { tail: { count: 11, shown: true }, one: { count: 1, shown: true } };
}

export function keys(n: number): string {
  return Object.keys(onlyKeysRead(n > 5)).join();
}
