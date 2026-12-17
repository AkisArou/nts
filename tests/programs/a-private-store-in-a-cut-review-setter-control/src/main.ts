let count = 10;
let unrelated = 11;
class Quiet { set v(n: number) {} } class Loud { set v(n: number) { count = n; } }
class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #nums: number[] = [1, 2];
  #fn: () => void = () => {};
  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }
    const receiver = new Quiet();
    receiver.v = 7;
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
