// expect: nothing refused
// The same alias keeps its element type and extends both views of the array.
class Holder {
  items: string[];
  constructor(items: string[]) {
    this.items = items;
  }
}

export function work(n: number): number {
  const parts: string[] = ["a", "b"];
  const holder = new Holder(parts);
  const wide: string[] = parts;
  wide.push(holder.items[0]);
  return parts.length + holder.items.length + n;
}
