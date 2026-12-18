// WeakRef deliberately cuts the statement after the call to Owner.run.
// Replay still has to account for the implicit conversion in that call.
let count = 10;
let unrelated = 11;
const numeric = { valueOf(): number { count = 7; return 3; } };
const numberSource = 3;
const typed = numberSource as unknown as number | undefined;

class Owner {
  #value = 3;
  #fn: () => void = () => {};

  run(): void {
    this.#value--;
    if (typed !== undefined) void (typed + 1);
  }
}

new Owner().run(), new WeakRef({});

export function readCount(): number {
  return count;
}

export function readUnrelated(): number {
  return unrelated;
}

export function writeBindings(n: number): number {
  count = n;
  unrelated = n + 1;
  return n;
}
