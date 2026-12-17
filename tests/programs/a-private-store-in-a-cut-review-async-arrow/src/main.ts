let count = 10;
let unrelated = 11;
const thenable = { then(done: (n: number) => void): void { count = 7; done(1); } };
class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #nums: number[] = [1, 2];
  #fn: () => void = () => {};
  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }
    void (async () => thenable)();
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
