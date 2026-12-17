let count = 10;
let unrelated = 11;

const key: string = "b";
const writer = { get value(): number { count = 7; return 1; } };

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;

  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }

    let value = 0;
    ({ [key as unknown as "a"]: { value: value } } =
      ({ a: { value: 1 }, b: writer } as { a: { value: number }; b: { value: number } }));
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
