let count = 10;
let unrelated = 11;

const writer = (): void => { count = 7; };

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #cbs: (() => void)[] = [() => {}];

  run(): void {
    this.#unsupported.push(new WeakRef({}));
    for (const reference of this.#unsupported) { void reference; }

    ({ a: this.#cbs[0] } = { a: writer });
    for (const cb of this.#cbs) cb?.();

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
