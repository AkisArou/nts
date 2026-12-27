// run: check
// The alias keeps its string representation, so the pushed value is a string.
class Holder {
  items: string[];
  constructor(items: string[]) {
    this.items = items;
  }
}

export function readWidened(n: number): string {
  const parts: string[] = ["a", "b"];
  const holder = new Holder(parts);
  const wide: string[] = parts;
  wide.push(holder.items[0]);
  const third: unknown = parts[2];
  return `${n}:${parts.length}:${typeof third}:${third === holder}`;
}
