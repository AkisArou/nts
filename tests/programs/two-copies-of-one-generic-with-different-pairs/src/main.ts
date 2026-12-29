// A pair of a type parameter, `[string, V]`, in two copies of one generic. Each
// copy's pair holds what its own `V` is: a boolean in one, a tagged number or
// null in the other. Both once read the layout of whichever copy came first, so
// a null read as `undefined` and a number as nothing.
//
// The control writes the same pairs with no type parameter.

function pairs<V>(key: string, value: V): [string, V][] {
  return [[key, value]];
}

function first<V>(entries: [string, V][]): [string, V] {
  return entries[0]!;
}

function table<V>(entries: [string, V][]): Map<string, V> {
  return new Map(entries);
}

function frozen<V>(key: string, value: V): readonly [string, V] {
  return [key, value];
}

function boxed<V>(key: string, value: V): { entry: [string, V]; all: [string, V][] } {
  return { entry: [key, value], all: [[key, value]] };
}

/** The pair is the second generic's whole parameter. */
function same<T>(value: T): T {
  return value;
}

function through<V>(key: string, value: V): [string, V] {
  return same<[string, V]>([key, value]);
}

function nullable(n: number): number | null {
  return n > 2 ? n : null;
}

function shown(...values: string[]): string {
  return values.join();
}

export function handedOut(n: number): string {
  const flag: [string, boolean] = first(pairs("b" + n, n > 1));
  const count: [string, number | null] = first(pairs<number | null>("n" + n, nullable(n)));
  const text: [string, string] = first(pairs("s" + n, "t" + n));
  return shown(flag[0], String(flag[1]), count[0], String(count[1]), text[0], text[1]);
}

export function tables(n: number): string {
  const flags = table([["b", n > 1]]);
  const counts = table<number | null>([
    ["n", nullable(n)],
    ["m", n],
  ]);
  return shown(
    String(flags.get("b")),
    String(counts.get("n")),
    String(counts.get("m")),
    String(counts.has("n")),
  );
}

export function readonlyPairs(n: number): string {
  const flag: readonly [string, boolean] = frozen("b", n > 1);
  const count: readonly [string, number | null] = frozen<number | null>("n", nullable(n));
  return shown(flag[0], String(flag[1]), count[0], String(count[1]));
}

export function nestedInObjects(n: number): string {
  const flags = boxed("b", n > 1);
  const counts = boxed<number | null>("n", nullable(n));
  const texts = boxed("s", "t" + n);
  return shown(
    String(flags.entry[1]),
    String(flags.all[0]![1]),
    String(counts.entry[1]),
    String(counts.all[0]![1]),
    texts.entry[1],
    texts.all[0]![1],
  );
}

export function throughASecondGeneric(n: number): string {
  return shown(
    String(through("b", n > 1)[1]),
    String(through<number | null>("n", nullable(n))[1]),
    String(through("d", n + 0.5)[1]),
    through("s", "t" + n)[1],
    String(through<[string, number | null]>("o", ["i", nullable(n)])[1][1]),
  );
}

export function control(n: number): string {
  const flags: [string, boolean][] = [["b", n > 1]];
  const counts: [string, number | null][] = [["n", nullable(n)]];
  return shown(String(flags[0]![1]), String(counts[0]![1]), String(new Map(counts).get("n")));
}
