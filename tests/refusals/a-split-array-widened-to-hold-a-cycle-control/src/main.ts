// expect: nothing refused
// The same split array is shared through a string[] alias.
class Holder {
  items: string[];
  constructor(items: string[]) {
    this.items = items;
  }
}

export function work(n: number): number {
  const parts: string[] = "a,b".split(",");
  const holder = new Holder(parts);
  const wide: string[] = parts;
  wide.push(holder.items[0]!);
  return parts.length + holder.items.length + n;
}
