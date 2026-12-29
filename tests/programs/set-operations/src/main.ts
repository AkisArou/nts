// The seven `Set` methods that take another collection of keys. Which of the
// two is walked depends on their sizes, and the result's order shows it.

type Item = number | string;

function shown(set: ReadonlySet<Item>): string {
  let text = `${set.size}:`;
  for (const item of set) text += `${typeof item === "string" ? "s" : "n"}${String(item)},`;
  return text;
}

function numbers(from: number, count: number): Set<number> {
  const set = new Set<number>();
  for (let i = 0; i < count; i++) set.add(from + i * 2);
  return set;
}

function joined(parts: unknown[]): string {
  let text = "";
  for (const part of parts) text += String(part) + " ";
  return text;
}

function all(left: Set<number>, right: ReadonlySet<number>): string {
  return joined([
    shown(left.union(right)), shown(left.intersection(right)), shown(left.difference(right)),
    shown(left.symmetricDifference(right)), left.isSubsetOf(right), left.isSupersetOf(right), left.isDisjointFrom(right),
  ]);
}

export function overlapping(n: number): string {
  return all(new Set([n, 1, 2, NaN, -0]), new Set([NaN, 2, n]));
}

export function byTheSmaller(n: number): string {
  const few = new Set([n + 4, n]);
  const many = numbers(n, 6);
  return all(few, many) + "|" + all(many, few);
}

export function apart(n: number): string {
  return all(numbers(n, 3), numbers(n + 1, 4)) + "|" + all(new Set<number>(), numbers(n, 2)) + "|" + all(numbers(n, 2), new Set<number>());
}

export function withItself(n: number): string {
  const set = numbers(n, 4);
  return all(set, set);
}

export function ofStrings(s: string): string {
  const left = new Set([s, "a", "b"]);
  const right = new Set(["b", "c" + s, "a"]);
  return joined([shown(left.union(right)), shown(left.intersection(right)), shown(right.difference(left)), left.isDisjointFrom(right)]);
}

// Keys of another type: none is in the other set, whatever its text is.
export function ofOtherKeys(n: number): string {
  const left = new Set<number>([n, 1]);
  const right = new Set<string>([String(n), "1", "x"]);
  const both: Set<Item> = left.union(right);
  return joined([shown(both), left.intersection(right).size, shown(left.symmetricDifference(right)), left.isDisjointFrom(right)]);
}

export function withAMap(n: number): string {
  const map = new Map<number, string>([[1, "one"], [n, "n"], [3, "three"]]);
  const set = new Set([n, 2]);
  return joined([shown(set.union(map)), shown(set.intersection(map)), shown(set.difference(map)), set.isSubsetOf(map)]);
}

export function theResultIsNew(n: number): string {
  const left = new Set([n]);
  const result = left.union(new Set([n]));
  result.add(n + 1);
  return `${left.size},${result.size},${result === left}`;
}
