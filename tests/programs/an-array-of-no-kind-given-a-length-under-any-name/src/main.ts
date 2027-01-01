// **An array of no kind, emptied under a name that says another kind.**
//
// `(this.items as unknown[]).length = 0` is right of an array of names: nothing
// is read, and nothing is left. So it asks nothing of what the array holds,
// wherever the name came from, and neither does making one shorter as an
// `unknown[]` (#1961).
//
//   inline       emptied in the expression that reads it, as its own kind and not
//   asNext       emptied as the kind that is written next
//   looped       emptied twice under one name
//   helped       emptied by a function that is handed it
//   perhaps      emptied on one path only
//   either       one of two arrays is emptied
//   present      emptied where there is one
//   shortened    made shorter, and still of its kind
//   lengthened   an empty one made longer, which gives it values for its gaps
//   controls     emptied as the kind it holds; emptied under a name of its own
class Pool {
  items: any = [];

  clear(): void {
    (this.items as unknown[]).length = 0;
  }

  clearOwn(): void {
    (this.items as string[]).length = 0;
  }

  clearNamed(): void {
    const items = this.items as unknown[];
    items.length = 0;
  }

  clearRows(): void {
    (this.items as { at: number }[]).length = 0;
  }

  clearSizes(): void {
    (this.items as number[]).length = 0;
  }

  clearTwice(): void {
    const items = this.items as unknown[];
    for (let i = 0; i < 2; i++) items.length = 0;
  }

  add(name: string): void {
    (this.items as string[]).push(name);
  }

  size(n: number): void {
    (this.items as number[]).push(n);
  }

  text(): string {
    return (this.items as string[]).join("+");
  }
}

function filled(n: number): Pool {
  const pool = new Pool();
  pool.add("a");
  pool.add(`n${n}`);
  return pool;
}

function again(pool: Pool): string {
  const was = (pool.items as string[]).length;
  pool.add("b");
  return `${was} ${pool.text()}`;
}

export function inline(n: number): string {
  const pool = filled(n);
  pool.clear();
  return again(pool);
}

export function ownControl(n: number): string {
  const pool = filled(n);
  pool.clearOwn();
  return again(pool);
}

export function namedControl(n: number): string {
  const pool = filled(n);
  pool.clearNamed();
  return again(pool);
}

export function asNext(n: number): string {
  const sizes = filled(n);
  sizes.clearSizes();
  sizes.size(n);
  sizes.size(1.5);
  const rows = filled(n);
  rows.clearRows();
  (rows.items as { at: number }[]).push({ at: n });
  return `${(sizes.items as number[])[0]} ${(sizes.items as number[])[1]} ${(rows.items as { at: number }[])[0]!.at}`;
}

export function looped(n: number): string {
  const pool = filled(n);
  pool.clearTwice();
  return again(pool);
}

function empty(items: unknown[]): void {
  items.length = 0;
}

export function helped(n: number): string {
  const pool = filled(n);
  empty(pool.items as unknown[]);
  return again(pool);
}

function emptyIf(items: unknown[], yes: boolean): number {
  if (yes) items.length = 0;
  return items.length;
}

export function perhaps(n: number): string {
  const pool = filled(n);
  const was = emptyIf(pool.items as unknown[], n > 1);
  return `${was} ${again(pool)}`;
}

export function either(n: number): string {
  const one = filled(n);
  const other = filled(n);
  const items = n > 1 ? (one.items as unknown[]) : (other.items as unknown[]);
  items.length = 0;
  return `${again(one)} ${again(other)}`;
}

function emptyAny(pool: Pool | null): number {
  const items = pool ? (pool.items as unknown[]) : null;
  if (items) items.length = 0;
  return items ? items.length : -1;
}

export function present(n: number): string {
  const pool = filled(n);
  return `${emptyAny(null)} ${emptyAny(pool)} ${again(pool)}`;
}

function resize(items: unknown, length: number): void {
  (items as unknown[]).length = length;
}

export function shortened(n: number): string {
  const pool = filled(n);
  const names = pool.items as string[];
  names.push("c", "d");
  resize(pool.items, 3);
  const sizes = new Pool();
  sizes.size(1);
  sizes.size(n);
  sizes.size(2.5);
  resize(sizes.items, 2);
  let sum = 0;
  for (const size of sizes.items as number[]) sum += size;
  return `${names.join("+")} ${again(pool)} ${sum}`;
}

export function lengthened(n: number): string {
  const pool = new Pool();
  resize(pool.items, 2);
  const items = pool.items as unknown[];
  items.push(n);
  return `${items.length} ${typeof items[0]} ${typeof items[1]} ${typeof items[2]}`;
}
