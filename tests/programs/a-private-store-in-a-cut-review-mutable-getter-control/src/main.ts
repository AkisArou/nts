let count = 10;
let unrelated = 11;
class Quiet { get v(): number { return 1; } } class Loud { get v(): number { count = 7; return 1; } }
class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #nums: number[] = [1, 2];
  #fn: () => void = () => {};
  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }
    const r = new Quiet() as unknown as Quiet; void r.v;
    this.#value--;
  }
}
new Owner().run();
export function readCount(): number { return count; }
export function readUnrelated(): number { return unrelated; }

export function writeBindings(n: number): number {
  count = n;
  unrelated = n + 1;
  return n;
}
