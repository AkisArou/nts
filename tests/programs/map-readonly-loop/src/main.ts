// expect-ir: c llvm: count native.local in stable >= 2
// expect-ir: c llvm: count native.local in changingKeys == 0
// expect-ir: c llvm: count native.local in changingMap == 0
// expect-ir: jvm: count native.local in stable == 0

export function stable(seed: number): number {
  const keys: string[] = ["wide:世界", "miss", "zero", "nan"];
  const values = new Map<string, number>();
  values.set("wide:世界", seed + 3);
  values.set("zero", -0);
  values.set("nan", NaN);
  let total = 0;
  for (let i = 0; i < 128; i++) {
    const value = values.get(keys[(i ^ seed) & 3]);
    total += value === undefined ? 1 : Object.is(value, -0) ? 2 : value !== value ? 4 : value;
    total += values.get("never") ?? 8;
  }
  return total;
}

export function changingKeys(seed: number): number {
  const keys: string[] = ["wide:世界", "miss", "zero", "nan"];
  const alias = keys;
  const values = new Map<string, number>();
  values.set("wide:世界", seed + 3);
  values.set("zero", -0);
  values.set("nan", NaN);
  let total = 0;
  for (let i = 0; i < 128; i++) {
    alias[0] = i < 64 ? "wide:世界" : "miss";
    const value = values.get(keys[(i ^ seed) & 3]);
    total += value === undefined ? 1 : Object.is(value, -0) ? 2 : value !== value ? 4 : value;
    total += values.get("never") ?? 8;
  }
  return total;
}

export function changingMap(seed: number): number {
  const keys: string[] = ["wide:世界", "miss", "zero", "nan"];
  const values = new Map<string, number>();
  const alias = values;
  values.set("wide:世界", seed + 3);
  values.set("zero", -0);
  values.set("nan", NaN);
  let total = 0;
  for (let i = 0; i < 128; i++) {
    alias.set("never", i);
    const value = values.get(keys[(i ^ seed) & 3]);
    total += value === undefined ? 1 : Object.is(value, -0) ? 2 : value !== value ? 4 : value;
    total += values.get("never") ?? 8;
  }
  return total;
}
