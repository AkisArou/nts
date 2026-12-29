// A `Map`'s walk and an `entries()` produce two values, and a head that binds
// both by name takes them as they are. One that takes the pair itself is given
// one: a bare name, a pattern with a pair or a default inside it, or a target
// that already exists. Brackets with one name take the first value and no pair.

function shown(value: unknown): string {
  return typeof value === "object" && value !== null ? "object" : `${typeof value}:${String(value)}`;
}

export function aMapsEntries(n: number, s: string): string {
  const map = new Map<string, number>([["a", n], [s, n + 1]]);
  let text = "";
  for (const entry of map) text += `${entry.length}${shown(entry[0])}${shown(entry[1])};`;
  for (const entry of map.entries()) text += entry[0] + entry[1];
  return text;
}

export function anArraysEntries(n: number): string {
  let total = 0;
  const pairs: [number, number][] = [];
  for (const pair of [1, 2, n].entries()) {
    total += pair[0] * pair[1];
    pairs.push(pair);
  }
  return `${total},${pairs.map((pair) => pair.join(":")).join(",")}`;
}

export function aSetsEntries(s: string): string {
  let text = "";
  for (const pair of new Set(["x", s]).entries()) text += `${pair[0] === pair[1]}${pair[0]};`;
  return text;
}

export function eachPairIsItsOwn(n: number): string {
  const kept: [string, number][] = [];
  const map = new Map<string, number>([["a", n], ["b", n]]);
  for (const entry of map) {
    entry[1] += kept.length;
    kept.push(entry);
  }
  return `${kept[0] === kept[1]},${kept.map((entry) => entry[1]).join(",")},${map.get("b")}`;
}

export function oneNameInBrackets(n: number, s: string): string {
  const map = new Map<string, number>([["a", n], [s, n + 1]]);
  let keys = "";
  for (const [key] of map) keys += key + ";";
  for (const [index] of [s, "y"].entries()) keys += index;
  for (const [, value] of map) keys += value;
  return keys;
}

export function aPairInsideAPair(n: number): string {
  const map = new Map<string, [number, number]>([["a", [n, 1]], ["b", [2, n]]]);
  let total = 0;
  let names = "";
  for (const [name, [left, right]] of map) {
    names += name;
    total += left * 10 + right;
  }
  return `${names}${total}`;
}

export function handedTheTable(n: number, s: string): string {
  const map = new Map<string, number>([["a", n], [s, 2], ["c", 3]]);
  let text = "";
  map.forEach((value, key, table) => {
    if (key === "a") table.delete("c");
    text += `${key}${value}${table.size};`;
  });
  const set = new Set([n, 1]);
  set.forEach((value, again, table) => {
    if (table.size < 5) table.add(value + 100);
    text += `${value === again};`;
  });
  let count = 0;
  map.forEach(() => {
    count++;
  });
  return `${text}${count}${set.size}${map.size}`;
}
