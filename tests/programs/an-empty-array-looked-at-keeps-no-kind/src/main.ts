// **Looking at an empty array says nothing of what goes in it.**
//
// `items: any = []` is made of no kind, and what is first written says which. The
// first name that read it did at first, so a loop over an empty field as an
// `unknown[]` left the push of a string after it to stop by name, where the
// compiler before had answered (#1961).
//
//   walked, spread, copied   read as one kind while empty, then filled as another
//   offered                  a function that may push, and does not
//   rounds                   a loop that pushes, run no times
//   inside                   the body of a loop over it fills it
//   stored                   filled by a store at its length
//   flags                    read as a `boolean[]`
//   shared                   one empty default, read by many and filled by none
//   aliased                  a name kept while another of its kind fills it
//   controls                 its length alone asked; another empty one looked at;
//                            a default made each time
//
// Filled as another kind than a name that still reads it, it stops by name:
// tests/outcomes/a-name-kept-while-its-empty-array-takes-another-kind.
class Bag {
  items: any = [];
}

function show(value: unknown): string {
  let out = "<";
  for (const x of value as unknown[]) out += String(x);
  return `${out}>`;
}

function add(bag: Bag, text: string): void {
  (bag.items as string[]).push(text);
}

function joined(bag: Bag): string {
  return (bag.items as string[]).join("+");
}

export function walked(n: number): string {
  const bag = new Bag();
  const before = show(bag.items);
  add(bag, "q");
  add(bag, `w${n}`);
  return `${before} ${joined(bag)}`;
}

export function lengthControl(n: number): string {
  const bag = new Bag();
  const before = (bag.items as unknown[]).length;
  add(bag, "q");
  add(bag, `w${n}`);
  return `${before} ${joined(bag)}`;
}

export function otherControl(n: number): string {
  const bag = new Bag();
  add(bag, `q${n}`);
  return `${show(new Bag().items)} ${joined(bag)}`;
}

export function spread(n: number): string {
  const bag = new Bag();
  const copy = [...(bag.items as unknown[])];
  add(bag, `k${n}`);
  return `${copy.length} ${joined(bag)}`;
}

export function copied(n: number): string {
  const bag = new Bag();
  const more = (bag.items as string[]).concat(["x", `y${n}`]);
  const same = (bag.items as string[]).slice();
  const mapped = (bag.items as string[]).map((text) => `${text}!`);
  same.push("s");
  (bag.items as number[]).push(n);
  return `${more.join()} ${same.join()} ${mapped.length} ${(bag.items as number[])[0]! + 1}`;
}

function offer(texts: string[], more: string | undefined): string {
  let out = "";
  for (const text of texts) out += text;
  if (more !== undefined) texts.push(more);
  return out;
}

export function offered(n: number): string {
  const bag = new Bag();
  const out = offer(bag.items as string[], undefined);
  (bag.items as number[]).push(n);
  const filled = new Bag();
  offer(filled.items as string[], "a");
  return `[${out}] ${(bag.items as number[])[0]! + 1} ${offer(filled.items as string[], `b${n}`)} ${joined(filled)}`;
}

function fill(bag: Bag, count: number): void {
  const numbers = bag.items as number[];
  for (let i = 0; i < count; i++) numbers.push(i);
}

export function rounds(n: number): string {
  const none = new Bag();
  const some = new Bag();
  fill(none, 0);
  fill(some, (n & 3) + 1);
  add(none, "s");
  let sum = 0;
  for (const x of some.items as number[]) sum += x;
  return `${sum} ${joined(none)}`;
}

export function inside(n: number): string {
  const bag = new Bag();
  let count = 0;
  for (const x of bag.items as unknown[]) {
    count++;
    if (count < 3) (bag.items as string[]).push(String(x));
  }
  add(bag, `q${n}`);
  for (const text of bag.items as string[]) {
    count++;
    if (count < 3) (bag.items as string[]).push(`${text}!`);
  }
  return `${count} ${joined(bag)}`;
}

function put(bag: Bag, text: string): void {
  const texts = bag.items as string[];
  texts[texts.length] = text;
}

export function stored(n: number): string {
  const bag = new Bag();
  const before = show(bag.items);
  put(bag, "a");
  put(bag, `b${n}`);
  return `${before} ${joined(bag)}`;
}

function some(flags: boolean[]): boolean {
  for (const flag of flags) if (flag) return true;
  return false;
}

export function flags(n: number): string {
  const bag = new Bag();
  const none = some(bag.items as boolean[]);
  add(bag, `q${n}`);
  const set = new Bag();
  (set.items as boolean[]).push(n > 0, true);
  return `${none} ${joined(bag)} ${some(set.items as boolean[])}`;
}

const EMPTY: any[] = [];

function listed<T>(value: unknown): T[] {
  return (value ?? EMPTY) as T[];
}

function fresh<T>(value: unknown): T[] {
  return (value ?? []) as T[];
}

export function shared(n: number): string {
  const all = listed<string>(["x", `y${n}`]).join();
  return `${all} [${listed<string>(undefined).join()}] ${show(listed<unknown>(null))}`;
}

export function freshControl(n: number): string {
  const all = fresh<string>(["x", `y${n}`]).join();
  return `${all} [${fresh<string>(undefined).join()}] ${show(fresh<unknown>(null))}`;
}

export function aliased(n: number): string {
  const bag = new Bag();
  const texts = bag.items as string[];
  let out = "";
  for (const text of texts) out += text;
  add(bag, `k${n}`);
  for (const text of texts) out += text;
  return `${out} ${texts.length} ${texts[0]}`;
}
