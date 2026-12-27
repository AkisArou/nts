// run: check
// The control for a-push-only-array-licenses-a-map-key adds a same-value
// length write. Its runtime results agree while its Map key keeps the check.
// expect-ir: all: count tagof in keyLength >= 1

const dense: string[] = [];
for (let i = 0; i < 8; i++) {
  dense.push("key" + i);
}

export function keyLength(seed: number): number {
  dense.length = dense.length;
  const map = new Map<string, number>();
  const key = dense[seed & 7];
  map.set(key, seed);
  let total = 0;
  for (const [name, value] of [...map.entries()]) {
    total += name.length + value;
  }
  return total;
}
