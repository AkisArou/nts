// The unused WeakRef array makes the allocation unlowerable. Replay of the
// authored call still determines which module bindings might have changed.
let count = 10;
let unrelated = 11;
let alternate = 12;
class Quiet { write(): void { alternate = 8; } }
class Loud extends Quiet { override write(): void { count = 7; } }
const choose = true;

class Owner {
  #unsupported: WeakRef<object>[] = [];
  #value = 3;
  #fn: () => void = () => {};

  run(): void {
    this.#value--;
    const receiver = choose ? new Loud() : new Quiet();
    receiver.write();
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

export function readAlternate(): number {
  return alternate;
}
