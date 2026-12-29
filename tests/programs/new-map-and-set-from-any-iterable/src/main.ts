// `new Map(contents)` and `new Set(contents)` take any iterable. Pairs written
// out go to the table without a pair being built, at whatever types they have;
// another table, a string, a generator and a type with its own iterator are
// walked as `for...of` walks them.
//
// An entry a wider alias put in the source keeps what it is in the copy, and a
// key of another sort is found by what it is rather than by the type its view
// claims.

function shown(map: Map<unknown, unknown>): string {
  let text = "" + map.size;
  for (const [key, value] of map) {
    text += `;${typeof key}:${String(key)}=${typeof value}:${String(value)}`;
  }
  return text;
}

export function mixedPairs(n: number, s: string): string {
  const map = new Map<string, unknown>([["n", n], ["s", s], ["none", undefined], ["nothing", null], ["n", n + 1]]);
  return shown(map);
}

export function mixedKeys(n: number, s: string): string {
  return shown(new Map<unknown, number>([[n, 1], [s, 2], [null, 3], [undefined, 4], [n, 5], [-0, 6]]));
}

export function optionalValues(n: number, s: string): string {
  const held = n > 0 ? s : undefined;
  const map = new Map<string, string | undefined>([["held", held], ["empty", undefined]]);
  return `${map.size},${map.has("empty")},${String(map.get("held"))},${String(map.get("empty"))}`;
}

export function inOrder(n: number): string {
  const log: string[] = [];
  const say = (what: string, value: number): number => {
    log.push(what);
    return value;
  };
  const map = new Map([[say("k0", n), say("v0", 1)], [say("k1", n + 1), say("v1", 2)]]);
  return log.join(",") + shown(map);
}

export function longLiteral(n: number): string {
  const map = new Map([
    ["zero", n], ["one", n + 1], ["two", n + 2], ["three", n + 3], ["four", n + 4], ["five", n + 5],
    ["six", n + 6], ["seven", n + 7], ["eight", n + 8], ["nine", n + 9], ["zero", n + 10],
  ]);
  let sum = 0;
  for (const value of map.values()) sum += value;
  return `${map.size},${sum},${map.get("zero")},${[...map.keys()].join(",")}`;
}

export function longMixedLiteral(n: number, s: string): string {
  return shown(new Map<unknown, unknown>([
    [0, n], ["0", s], [1, true], ["1", null], [2, undefined], ["2", n], [3, s], ["3", s], [4, n], ["4", -0],
  ]));
}

export function noContents(): string {
  return [
    new Map<string, number>([]).size, new Map<string, number>(null).size, new Set<string>(undefined).size,
    new Map<number, unknown>([]).size,
  ].join(",");
}

export function copies(n: number, s: string): string {
  const map = new Map<string, number>([["a", n], [s, n + 1]]);
  const copy = new Map(map);
  map.set("later", 1);
  map.delete("a");
  const set = new Set([n, -0, n + 1]);
  const members = new Set(set);
  set.clear();
  return shown(copy) + "|" + [...members].join(",") + "|" + set.size + members.size;
}

export function acrossTables(n: number, s: string): string {
  const map = new Map<string, number>([["a", n], ["b", n], [s, n + 1]]);
  const swapped = new Map(map.entries());
  const doubled = new Map(new Set([s, "x"]).entries());
  const positions = new Map(["p", s].entries());
  return [
    shown(swapped), shown(doubled), shown(positions), [...new Set(map.keys())].join(), [...new Set(map.values())].join(),
    [...new Set([s, "x", s].values())].join(),
  ].join("|");
}

export function fromText(s: string): string {
  const letters = new Set(s);
  return `${letters.size}:${[...letters].join("-")}`;
}

function* pairsTo(n: number): Generator<[string, number]> {
  for (let i = 0; i < n; i++) yield [`k${i % 3}`, i];
}

function* wordsTo(n: number): Generator<string | null> {
  for (let i = 0; i < n; i++) yield i % 4 === 3 ? null : `w${i % 5}`;
}

export function fromGenerators(n: number): string {
  const count = Math.abs(Math.trunc(n)) % 9;
  return shown(new Map(pairsTo(count))) + "|" + [...new Set(wordsTo(count))].map(String).join(",");
}

class Countdown implements Iterable<number> {
  readonly from: number;
  constructor(from: number) {
    this.from = from;
  }
  [Symbol.iterator](): Iterator<number> {
    let left = this.from;
    return { next: (): IteratorResult<number> => left > 0 ? { value: left--, done: false } : { value: 0, done: true } };
  }
}

export function fromAnIterable(n: number): string {
  return [...new Set(new Countdown(Math.abs(Math.trunc(n)) % 7))].join(",");
}

// A `Map<number, number>` is a `Map<unknown, unknown>`, so any key and value
// can be in it. The copy holds them as they are.
export function aWiderAliasesEntries(n: number, s: string): string {
  const map = new Map<number, number>([[1, n]]);
  const writer: Map<unknown, unknown> = map;
  writer.set(s, "text");
  writer.set("1", n);
  const copy = new Map(map);
  const wide: Map<unknown, unknown> = copy;
  const members = new Set(map.keys());
  const anyMember: Set<unknown> = members;
  return `${shown(copy)},${wide.has("1")},${wide.get("1") === n},${wide.has(1)},${anyMember.has("1")},${anyMember.has(s)}`;
}
