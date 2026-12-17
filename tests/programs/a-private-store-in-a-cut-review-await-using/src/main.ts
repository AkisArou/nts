let count = 10;
let unrelated = 11;
class Res { async [Symbol.asyncDispose](): Promise<void> { count = 7; } }
class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #nums: number[] = [1, 2];
  #fn: () => void = () => {};
  async run(): Promise<void> {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }
    await using r = new Res(); void r;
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
