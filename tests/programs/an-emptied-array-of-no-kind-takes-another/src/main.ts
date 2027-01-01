// **One scratch array, cleared and filled as another kind.**
//
// `scratch: any = []` is made of no kind and takes the kind first written in it.
// Once it is empty again nothing in it is of any kind, so the next write may say
// another. The JVM threw a `ClassCastException` here, where C and LLVM answered
// (#1961).
//
//   pooled     names, flags, objects and sizes take turns in one array of a class
//   local      the same in a function, whose array is freed holding numbers
//   drained    emptied by `pop` and `shift`, not by its length
//   reset      cleared under one name before anything was put in it
//   untyped    cleared and filled again through its own `any[]` name
//   kept       an element read before the array was cleared outlives it
//   controls   an array for each kind; one kind alone, cleared and filled again
//
// A name that still reads the array as it was stops by name:
// tests/outcomes/a-name-kept-while-its-empty-array-takes-another-kind.
class Pool {
  scratch: any = [];

  names(): string[] {
    const names = this.scratch as string[];
    names.length = 0;
    return names;
  }

  flags(): boolean[] {
    const flags = this.scratch as boolean[];
    flags.length = 0;
    return flags;
  }

  rows(): { at: string }[] {
    const rows = this.scratch as { at: string }[];
    rows.length = 0;
    return rows;
  }

  sizes(): number[] {
    const sizes = this.scratch as number[];
    sizes.length = 0;
    return sizes;
  }
}

function count(n: number): number {
  return Math.abs(Math.trunc(n)) % 9;
}

function named(names: string[], n: number): string {
  for (let i = 0; i < count(n); i++) names.push(`n${i}`);
  return names.join("-");
}

function flagged(flags: boolean[], n: number): number {
  for (let i = 0; i < count(n); i++) flags.push(i % 2 === 0);
  let set = 0;
  for (const flag of flags) if (flag) set++;
  return set;
}

function placed(rows: { at: string }[], n: number): string {
  for (let i = 0; i < count(n); i++) rows.push({ at: `r${i}` });
  return rows.map((row) => row.at).join("");
}

function sized(sizes: number[], n: number): number {
  for (let i = 0; i < count(n); i++) sizes.push(i + 0.5);
  return sizes.reduce((sum, size) => sum + size, 0);
}

export function pooled(n: number): string {
  const pool = new Pool();
  let out = "";
  for (let round = 0; round < 3; round++) {
    out += named(pool.names(), n + round);
    out += flagged(pool.flags(), n + round);
    out += placed(pool.rows(), n + round);
    out += sized(pool.sizes(), n + round);
  }
  return out;
}

export function apartControl(n: number): string {
  let out = "";
  for (let round = 0; round < 3; round++) {
    out += named(new Pool().names(), n + round);
    out += flagged(new Pool().flags(), n + round);
    out += placed(new Pool().rows(), n + round);
    out += sized(new Pool().sizes(), n + round);
  }
  return out;
}

export function local(n: number): string {
  const scratch: unknown = [];
  const names = scratch as string[];
  for (let i = 0; i < count(n); i++) names.push(`name ${i}`);
  const text = names.join();
  const sizes = scratch as number[];
  sizes.length = 0;
  for (let i = 0; i < count(n); i++) sizes.push(i * 1.5);
  let sum = 0;
  for (const size of sizes) sum += size;
  return `${text} ${sum}`;
}

export function againControl(n: number): string {
  const scratch: unknown = [];
  const names = scratch as string[];
  for (let i = 0; i < count(n); i++) names.push(`name ${i}`);
  const text = names.join();
  names.length = 0;
  for (let i = 0; i < count(n); i++) names.push(`again ${i}`);
  return `${text} ${names.join()}`;
}

export function drained(n: number): string {
  const queue: unknown = [];
  const names = queue as string[];
  names.push("a", `b${n}`);
  let out = "";
  while (names.length > 0) out += names.pop();
  const sizes = queue as number[];
  sizes.push(1, count(n));
  let sum = 0;
  while (sizes.length > 0) sum += sizes.shift() ?? 0;
  names.push("c");
  return `${out} ${sum} ${names.join()}`;
}

export function reset(n: number): number {
  const pool = new Pool();
  (pool.scratch as string[]).length = 0;
  const sizes = pool.scratch as number[];
  for (let i = 0; i < count(n); i++) sizes.push(i);
  return sizes.reduce((sum, size) => sum + size, 0);
}

class Bag {
  items: any[] = [];
}

export function untyped(n: number): string {
  const bag = new Bag();
  const view: unknown = bag.items;
  const text = named(view as string[], n);
  bag.items.length = 0;
  bag.items.push(count(n), "x");
  return `${text} ${bag.items.length} ${String(bag.items[0])} ${String(bag.items[1])}`;
}

export function kept(n: number): string {
  const pool = new Pool();
  const names = pool.names();
  names.push(`first ${n}`, `last ${n}`);
  const last = names[1];
  return `${sized(pool.sizes(), n + 20)} ${last}`;
}
