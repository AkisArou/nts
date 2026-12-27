// run: check
// Each call from the initializer reads the slot its preceding push wrote.
// The helper can also run after initialization, so its body cannot assume
// every call sees the final length. A separate read after initialization can.
// expect-ir: all: count tagof in earlyKey >= 1
// expect-ir: all: no tagof in finishedKey

const keys: string[] = [];
let early = "";
for (let i = 0; i < 8; i++) {
  keys.push("key" + i);
  early = duringInitialization(i);
}

export function duringInitialization(index: number): string {
  return keys[index & 7];
}

export function earlyKey(seed: number): number {
  const map = new Map<string, number>();
  map.set(early, seed);
  let total = 0;
  for (const [name, value] of [...map.entries()]) {
    total += name.length + value;
  }
  return total;
}

export function finishedKey(seed: number): number {
  const map = new Map<string, number>();
  map.set(keys[seed & 7], seed);
  let total = 0;
  for (const [name, value] of [...map.entries()]) {
    total += name.length + value;
  }
  return total;
}
