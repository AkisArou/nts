// expect: an array of `string` where an array of `Object` is wanted, whose representation is unknown
// The widened alias would let a split array hold the Holder that owns it.
class Holder {
  items: string[];
  constructor(items: string[]) {
    this.items = items;
  }
}

export function work(n: number): number {
  const parts: string[] = "a,b".split(",");
  const holder = new Holder(parts);
  const wide: Object[] = parts;
  wide.push(holder);
  return parts.length + holder.items.length + n;
}
