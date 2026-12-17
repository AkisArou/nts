let count = 10;
let unrelated = 11;
const numeric = { valueOf(): number { count = 7; return 0; } };
class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #nums: number[] = [1, 2];
  #fn: () => void = () => {};
  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }
    void this.#nums.includes(1, numeric as unknown as number);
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
