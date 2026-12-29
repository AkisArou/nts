// Shortening an array, or overwriting its elements with `fill`, gives up the
// array's hold on them and nobody else's
// (`runtime/c/nts_runtime_part_array_methods.h`). Under the provider that does
// not count, the array holds nothing to give up: it once destroyed them.
//
// The control empties an array of numbers.

class Box {
  readonly tag: string;
  readonly items: number[];
  constructor(tag: string) {
    this.tag = tag;
    this.items = [1, 2, 3];
  }
}

export function control(n: number): number {
  const xs = [n, n + 1];
  xs.length = 0;
  xs.push(n);
  return xs.length + (xs[0] ?? 0);
}

export function erased(n: number): string {
  const kept = new Map<string, number>([["a", n], ["b", 2]]);
  const box = new Box("t" + n);
  const xs: unknown[] = [kept, box, "s" + n];
  xs.length = 1;
  xs.length = 0;
  const other = new Map<string, number>([["a", -1]]);
  return `${kept.get("a")},${kept.size},${other.get("a")}` + box.tag + box.items.join();
}

export function references(n: number): string {
  const box = new Box("t" + n);
  const xs: Box[] = [box, box, box];
  xs.length = 1;
  xs.length = 0;
  const other = new Box("later");
  return box.tag + box.items.join() + other.tag;
}

export function filled(n: number): string {
  const box = new Box("t" + n);
  const other = new Box("o" + n);
  const xs: Box[] = [box, box];
  xs.fill(other);
  const later = new Box("later");
  return box.tag + box.items.join() + xs.map((each) => each.tag).join() + later.tag;
}
