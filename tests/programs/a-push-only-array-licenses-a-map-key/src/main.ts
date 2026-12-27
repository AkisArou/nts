// run: check
// The private module array gets eight pushes before keyLength runs. The Map
// key is licensed from the presence of the slot this index names.
// a-length-written-array-keeps-its-map-key-check adds one length write.
// expect-ir: all: no tagof in keyLength

const dense: string[] = [];
for (let i = 0; i < 8; i++) {
  dense.push("key" + i);
}

export function keyLength(seed: number): number {
  const map = new Map<string, number>();
  const key = dense[seed & 7];
  map.set(key, seed);
  let total = 0;
  for (const [name, value] of [...map.entries()]) {
    total += name.length + value;
  }
  return total;
}
