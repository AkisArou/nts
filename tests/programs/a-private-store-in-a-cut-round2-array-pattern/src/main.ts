let count = 10;
let unrelated = 11;

const replacement = { get a(): number { count = 7; return 1; } };

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #objects: { readonly a: number }[] = [{ a: 1 }];

  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }

    let value = 0;
    [this.#objects[0]] = [replacement];
    for ({ a: value } of this.#objects) {}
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
