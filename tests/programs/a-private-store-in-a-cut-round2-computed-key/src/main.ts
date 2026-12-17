let count = 10;
let unrelated = 11;

const key = { toString(): string { count = 7; return "a"; } };

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;

  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }

    let value = 0;
    ({ [key as unknown as "a"]: value } = { a: 1 });
    void value;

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
