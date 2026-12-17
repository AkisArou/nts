let count = 10;
let unrelated = 11;

const make = <T>(): T | undefined => undefined;

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;

  #inspect(input: { active: boolean }): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }
    void (input.active ? make : make)<number>;
    if (input.active) this.#value--;
  }

  run(): void {
    this.#inspect({ active: true });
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
