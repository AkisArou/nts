// The unused WeakRef array makes the allocation unlowerable. Replay of the
// authored call still determines which module bindings might have changed.
let count = 10;
let unrelated = 11;

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #fn: () => void = () => {};

  run(again: boolean): void {
    this.#value--;
    if (again) this.run(false);
  }
}

new Owner().run(true);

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
