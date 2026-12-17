// The unused WeakRef array makes the allocation unlowerable. Replay of the
// authored call still determines which module bindings might have changed.
let count = 10;
let unrelated = 11;

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #fn: () => void = () => {};

  run(): void {
    this.#unsupported.push(new WeakRef({}));
    let callback: (() => void) | undefined;
    for (const reference of this.#unsupported) {
      void reference;
      callback = () => { count = 7; };
    }
    callback?.();
  }
}

new Owner().run();

export function writeBindings(n: number): number {
  count = n;
  unrelated = n + 1;
  return n;
}

export function readCount(): number {
  return count;
}

export function readUnrelated(): number {
  return unrelated;
}
