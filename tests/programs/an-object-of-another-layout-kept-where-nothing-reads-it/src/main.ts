// A table gives an entry back at its own entry type, and an object of another
// layout may be kept in it: it is found, counted, compared, listed and read
// back at the type it was made at, all of which go by the object. Only a field
// read through the wider type depends on where that type keeps it, and no
// function here has one.
//
// `tests/refusals/a-table-entry-read-at-a-type-it-is-passed-to` is
// `passedOnUnread` with the field read.

interface Entry {
  key: string;
  busy: boolean;
  weight: number;
}

interface Weighed {
  weight: number;
}

interface State {
  count: number;
  kind: string;
}

function entry(n: number): Entry {
  return { key: "k" + (n % 3), busy: n > 2, weight: n };
}

export function aSetAsked(n: number): string {
  const held = entry(n);
  const all = new Set<Weighed>();
  all.add(held);
  return all.size + " " + all.has(held) + " " + all.has(entry(n));
}

export function keysOfAnEntry(n: number): string {
  const all = new Set<Weighed>();
  all.add(entry(n));
  let out = "";
  for (const one of all) out += Object.keys(one).join();
  return out;
}

export function aMapGivesTheObjectBack(n: number): string {
  const held = entry(n);
  const all = new Map<string, Weighed>([["first", held]]);
  all.set("second", held);
  return (all.get("first") === held) + " " + all.size + " " + [...all.keys()].join();
}

export function aMapKeyedByTheObject(n: number): string {
  const held = entry(n);
  const all = new Map<Weighed, number>();
  all.set(held, n + 1);
  return all.get(held) + " " + all.has(entry(n));
}

export function aRecordGivesTheObjectBack(n: number): string {
  const held = entry(n);
  const all: Record<string, Weighed> = { first: held };
  all["second"] = held;
  return (all["second"] === held) + " " + Object.keys(all).join();
}

export function readBackThroughTheNarrowSet(n: number): string {
  const entries = new Set<Entry>();
  const wide: Set<Weighed> = entries;
  wide.add(entry(n));
  let out = "";
  for (const one of entries) out += one.key + one.busy + one.weight;
  return out;
}

export function readBackThroughTheNarrowMap(n: number): string {
  const entries = new Map<string, Entry>();
  const wide: Map<string, Weighed> = entries;
  wide.set("a", entry(n));
  const one = entries.get("a")!;
  one.weight += 1;
  return one.key + one.busy + one.weight;
}

export function readBackThroughTheNarrowRecord(n: number): string {
  const entries: Record<string, Entry> = {};
  const wide: Record<string, Weighed> = entries;
  wide["a"] = entry(n);
  return entries["a"]!.key + entries["a"]!.weight;
}

function same(one: Weighed, other: Weighed): boolean {
  return one === other;
}

export function passedOnUnread(n: number): string {
  const held = entry(n);
  const all = new Set<Weighed>();
  all.add(held);
  let out = "";
  for (const one of all) out += same(one, held);
  return out;
}

const states = new Map<string, State>();

function fill(n: number): void {
  const state: Partial<State> = {};
  state.count = n;
  state.kind = "k";
  states.set("a", state as State);
}

export function aPartialFilledThenKept(n: number): string {
  fill(n);
  return states.size + " " + states.has("a") + " " + states.has("b");
}

// The entry type is written nowhere else, so nothing makes an object of it.
export function keptThroughAWiderView(n: number): string {
  const own = new Set<Entry>();
  const wide: Set<{ weight: number }> = own;
  wide.add(entry(n));
  let out = "";
  for (const held of own) out += held.key + " " + held.weight;
  return out;
}
