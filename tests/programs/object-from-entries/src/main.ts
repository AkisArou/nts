// `Object.fromEntries` makes the record that `o[k] = v` for each pair makes:
// own data properties under every name, a later pair over an earlier one, and
// the keys converted after all the pairs were evaluated.

function shown(record: Record<string, unknown>): string {
  return Object.keys(record).map((key) => `${key}=${typeof record[key]}:${String(record[key])}`).join(";");
}

export function writtenPairs(n: number, s: string): string {
  return shown(Object.fromEntries([["a", n], [s, n + 1], ["a", n + 2]]));
}

export function mixedValues(n: number, s: string): string {
  return shown(Object.fromEntries<unknown>([["n", n], ["s", s], ["none", undefined], ["nothing", null], ["yes", n > 1]]));
}

export function specialNames(n: number): string {
  const record: Record<string, number> = Object.fromEntries([["__proto__", n], ["constructor", 1], ["toString", 2]]);
  return `${shown(record)},${record["__proto__"] === n},${Object.hasOwn(record, "__proto__")}`;
}

export function numberKeys(n: number): string {
  const pairs: [number, string][] = [[10, "ten"], [2, "two"], [n, "n"], [1.5, "half"], [-0, "zero"]];
  return shown(Object.fromEntries(pairs)) + "|" + shown(Object.fromEntries([[n, 1], [2, 2]]));
}

export function fromAMap(n: number, s: string): string {
  const map = new Map<string, number>([["a", n], [s, n + 1]]);
  const numbers = new Map<number, string>([[3, "c"], [n, s], [1, "a"]]);
  return shown(Object.fromEntries(map)) + "|" + shown(Object.fromEntries(map.entries())) + "|" + shown(Object.fromEntries(numbers));
}

function* squares(n: number): Generator<[string, number]> {
  for (let i = 0; i < n; i++) yield [`k${i % 4}`, i * i];
}

export function fromAGenerator(n: number): string {
  return shown(Object.fromEntries(squares(Math.abs(Math.trunc(n)) % 7)));
}

export function roundTrip(n: number): string {
  const prices = { apple: n, pear: n * 2 };
  const doubled = Object.fromEntries(Object.entries(prices).map(([fruit, price]): [string, number] => [fruit, price * 2]));
  return shown(doubled);
}

export function longList(n: number): string {
  return shown(Object.fromEntries([
    ["a", n], ["b", n + 1], ["c", n + 2], ["d", n + 3], ["e", n + 4], ["f", n + 5], ["3", n + 6], ["g", n + 7], ["1", n + 8], ["a", 0],
  ]));
}
