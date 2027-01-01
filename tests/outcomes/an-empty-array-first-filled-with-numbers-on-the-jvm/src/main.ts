// run: check
// backend: jvm
//
// **An empty array kept as `any`, first filled as a `number[]`, holds numbers.**
//
// Two fields of one class are made empty and filled under two kinds. Neither
// says at its making what it will hold, so each takes the kind of what is first
// written in it. `shared` is one empty default, which a reader of strings and
// one of numbers each loop over and nothing fills.
// The JVM holds numbers in a class of their own, which an array already made is
// not, so it stops by name where it threw a `ClassCastException` (#1961).
//
// The controls type the arrays where they are made, and make the default each
// time. The same over strings and objects, which every backend answers, is
// tests/programs/an-empty-array-takes-the-kind-first-written-in-it.
class Bag {
  items: any = [];
  counts: any = [];
}

class TypedBag {
  items: any = [] as string[];
  counts: any = [] as number[];
}

export function numbers(n: number): string {
  const bag = new Bag();
  (bag.items as string[]).push("q");
  (bag.counts as number[]).push(n);
  return `${(bag.items as string[])[0]} ${(bag.counts as number[])[0]! + 1}`;
}

export function numbersControl(n: number): string {
  const bag = new TypedBag();
  (bag.items as string[]).push("q");
  (bag.counts as number[]).push(n);
  return `${(bag.items as string[])[0]} ${(bag.counts as number[])[0]! + 1}`;
}

const EMPTY: any[] = [];

function listed<T>(value: unknown): T[] {
  return (value ?? EMPTY) as T[];
}

function fresh<T>(value: unknown): T[] {
  return (value ?? []) as T[];
}

function letters(texts: string[]): string {
  let out = "";
  for (const text of texts) out += text;
  return out;
}

function total(numbers: number[]): number {
  let sum = 0;
  for (const x of numbers) sum += x;
  return sum;
}

export function shared(n: number): string {
  const given = `${letters(listed<string>(["x", "y"]))} ${total(listed<number>([1, n]))}`;
  return `${given} [${letters(listed<string>(undefined))}] ${total(listed<number>(undefined))}`;
}

export function sharedControl(n: number): string {
  const given = `${letters(fresh<string>(["x", "y"]))} ${total(fresh<number>([1, n]))}`;
  return `${given} [${letters(fresh<string>(undefined))}] ${total(fresh<number>(undefined))}`;
}
