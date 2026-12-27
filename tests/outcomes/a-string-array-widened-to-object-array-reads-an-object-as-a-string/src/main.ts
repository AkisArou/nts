// run: check
// The push is visible through `parts`, and its result is the same object.
class Holder {
  items: string[];
  constructor(items: string[]) {
    this.items = items;
  }
}

export function readWidened(n: number): string {
  const parts: string[] = ["a", "b"];
  const holder = new Holder(parts);
  const wide: Object[] = parts;
  wide.push(holder);
  const third: unknown = parts[2];
  return `${n}:${parts.length}:${typeof third}:${third === holder}`;
}
