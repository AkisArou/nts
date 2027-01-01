// run: check
// backend: jvm
//
// **Every reader of an empty array of numbers keeps its numbers one way.**
//
// An array kept as `any` is made empty, and one of its `number[]` readers joins
// it, splices into it or keeps it in a typed field, which takes flat numbers.
// Another only pushes or reads, and could take tagged values. They meet at one
// array, so they agree: where the first filled it with values, the second
// stopped (#1961).
// The JVM holds numbers in a class of their own, which an array already made is
// not, so it stops by name where it threw a `ClassCastException`.
//
// The controls make the array as a `number[]`, and only sum it.
class Bag {
  items: any = [];
}

class TypedBag {
  items: any = [] as number[];
}

function put(bag: Bag, n: number): void {
  (bag.items as number[]).push(n);
}

function name(bag: Bag, text: string): void {
  (bag.items as string[]).push(text);
}

export function joined(n: number): string {
  const sizes = new Bag();
  const names = new Bag();
  put(sizes, n);
  put(sizes, 1);
  name(names, "q");
  return `${(sizes.items as number[]).join()} ${(names.items as string[]).join()}`;
}

function putTyped(bag: TypedBag, n: number): void {
  (bag.items as number[]).push(n);
}

export function joinedControl(n: number): string {
  const sizes = new TypedBag();
  const names = new Bag();
  putTyped(sizes, n);
  putTyped(sizes, 1);
  name(names, "q");
  return `${(sizes.items as number[]).join()} ${(names.items as string[]).join()}`;
}

export function summedControl(n: number): string {
  const sizes = new Bag();
  const names = new Bag();
  put(sizes, n);
  put(sizes, 1);
  name(names, "q");
  let sum = 0;
  for (const size of sizes.items as number[]) sum += size;
  return `${sum} ${(names.items as string[]).join()}`;
}

class Scores {
  all: any = [];

  add(n: number): void {
    const all = this.all as number[];
    let at = 0;
    while (at < all.length && all[at]! < n) at++;
    all.splice(at, 0, n);
  }
}

export function inserted(n: number): string {
  const scores = new Scores();
  scores.add(3);
  scores.add(n);
  scores.add(1);
  const all = scores.all as number[];
  return `${all[0]} ${all.join(" ")}`;
}

class Stack<T> {
  constructor(private readonly items: T[]) {}

  push(item: T): void {
    this.items.push(item);
  }

  top(): T | undefined {
    return this.items[this.items.length - 1];
  }
}

export function stacked(n: number): string {
  const names = new Bag();
  const sizes = new Bag();
  const words = new Stack<string>(names.items as string[]);
  const numbers = new Stack<number>(sizes.items as number[]);
  words.push("a");
  numbers.push(n);
  numbers.push(3.5);
  return `${words.top()} ${numbers.top()} ${(sizes.items as number[])[0]}`;
}
