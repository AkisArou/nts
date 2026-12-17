let count = 10;
let unrelated = 11;

const replacement = {
  deref(): object | undefined { count = 7; return undefined; },
} as unknown as WeakRef<object>;

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;

  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }

    [this.#unsupported[0]] = [replacement];
    for (const reference of this.#unsupported) void reference.deref();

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
