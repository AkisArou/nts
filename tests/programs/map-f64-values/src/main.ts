// expect-ir: c llvm: count call.extern(nts_map_new_f64) in numericUpdate >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in numericUpdate == 0
// expect-ir: c llvm: count call.extern(nts_map_entry_get_f64) in numericUpdate >= 1
// expect-ir: c llvm: count call.extern(nts_map_entry_set_f64) in numericUpdate >= 1
// expect-ir: c llvm: count call.extern(nts_map_value_at_f64) in numericUpdate >= 1
// expect-ir: jvm: count call.extern(nts_map_new_f64) in numericUpdate == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in cursorWhileMutating >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in cursorWhileMutating == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in numericThroughUnknown == 1
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in widenedNumericAlias == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in managedWriter == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in undefinedWriter == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in widenedCall == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in widenedField == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in capturedWriter == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in fromEntries >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in fromEntries == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in fromWideEntries == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in made == 0
// expect-ir: c llvm: count call.extern(nts_map_set_f64) in returnedMap == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in inlineClosureWriter == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in forEachNumeric >= 1
// expect-ir: c llvm: count call.extern(nts_map_value_at_f64) in forEachNumeric >= 1
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in forEachMutating >= 1
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in spreadValues >= 1
// expect-ir: c llvm: count call.extern(nts_map_values_into) in spreadValues >= 1
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in spreadIntoErased >= 1
// expect-ir: c llvm: count call.extern(nts_map_values_into) in spreadIntoErased >= 1
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in inArray == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in inMapValue == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in generated__resume == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in awaited__resume == 0
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in numberKeys >= 1
// expect-ir: c llvm: count call.extern(nts_map_get_f64) in numberKeys >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in fromWideEntries >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in made >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in inlineClosureWriter >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in inArray >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in inMapValue >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in generated__resume >= 1
// expect-ir: c llvm: count call.extern(nts_map_new) in awaited__resume >= 1
// expect-ir: c llvm: count call.extern(nts_map_set) in returnedMap >= 1
// expect-ir: c llvm: count call.extern(nts_map_new_f64) in wideAliasWriter == 0
// expect-ir: c llvm: count call.extern(nts_map_new) in wideAliasWriter >= 1
// expect-ir: jvm: count call.extern(nts_map_new_f64) in spreadValues == 0
//
// The rows above are the routes a Map value is written by or escapes
// through, each with its layout. A route the lowering refuses today never
// reaches the layout pass: `Map.prototype.set.call`/`.apply` (prototype
// reflection), `values.set.bind`, `m.values()`/`m.entries()` as a value,
// `new Map(otherMap)`, and `Map.groupBy`.

export function numericUpdate(seed: number): number {
  const counts = new Map<string, number>();
  for (let i = 0; i < 3 + (seed & 7); i++) {
    const key = (i & 1) === 0 ? "even" : "odd";
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  let answer = 0;
  for (const [key, value] of counts) {
    answer = answer * 7 + value + key.length;
  }
  return answer;
}

export function numericAbsence(seed: number): number {
  const values = new Map<number, number>();
  values.set(1, -0);
  values.set(2, NaN);
  const missing = values.get(0);
  const zero = values.get(1);
  const nan = values.get(2);
  return (missing === undefined ? 1 : 0) +
    (zero !== undefined && Object.is(zero, -0) ? 2 : 0) +
    (nan !== undefined && Number.isNaN(nan) ? 4 : 0) +
    (values.get(seed & 3) === undefined ? 8 : 0);
}

export function cursorWhileMutating(seed: number): number {
  const values = new Map<number, number>();
  values.set(0, seed);
  values.set(1, seed + 1);
  let answer = 0;
  for (const [key, value] of values) {
    answer = (answer * 7 + key + value) | 0;
    if (key === 0) {
      for (let i = 2; i < 40; i++) values.set(i, seed + i);
      values.delete(1);
    } else if (key === 2) {
      values.clear();
      values.set(1, seed + 1);
    }
  }
  return answer;
}

class Box {
  constructor(readonly value: number) {}
}

export function managedWriter(seed: number): number {
  const values = new Map<string, Box>();
  values.set("key", new Box(seed));
  const held = values.get("key");
  values.set("key", new Box(seed + 1));
  let answer = held === undefined ? 0 : held.value;
  values.forEach((value) => {
    answer += value.value;
    values.delete("key");
  });
  return answer + values.size;
}

export function undefinedWriter(seed: number): number {
  const values = new Map<string, number | undefined>();
  values.set("key", seed);
  if (seed < 0) values.set("key", undefined);
  return (values.get("key") ?? 0) + (values.has("key") ? 1 : 0);
}

export function numericThroughUnknown(seed: number): string {
  const values = new Map<string, unknown>();
  values.set("key", seed);
  return typeof values.get(seed < 0 ? "missing" : "key");
}

export function widenedNumericAlias(seed: number): string {
  const values = new Map<string, number>();
  const wide: Map<string, unknown> = values;
  wide.set("key", seed);
  return typeof wide.get(seed < 0 ? "missing" : "key");
}

export function wideAliasWriter(seed: number): string {
  const values = new Map<string, number>();
  values.set("key", seed);
  const wide: Map<string, unknown> = values;
  if (seed < 0) wide.set("key", "str");
  const read = values.get("key");
  return typeof read + typeof wide.get("key");
}

function writeWide(values: Map<string, unknown>, seed: number): void {
  if (seed < 0) values.set("key", "str");
}

export function widenedCall(seed: number): string {
  const values = new Map<string, number>();
  values.set("key", seed);
  writeWide(values, seed);
  const wide: Map<string, unknown> = values;
  return typeof wide.get("key");
}

interface Holder {
  values: Map<string, unknown>;
}

export function widenedField(seed: number): string {
  const values = new Map<string, number>();
  values.set("key", seed);
  const holder: Holder = { values };
  if (seed < 0) holder.values.set("key", "str");
  return typeof holder.values.get("key");
}

function writer(values: Map<string, number>): (value: number) => void {
  return value => { values.set("key", value); };
}

export function capturedWriter(seed: number): number {
  const values = new Map<string, number>();
  values.set("key", seed);
  const update = writer(values);
  update(seed + 2);
  return values.get("key") ?? 0;
}

export function fromEntries(seed: number): number {
  const values = new Map<string, number>([["a", seed], ["b", seed + 1]]);
  values.set("a", (values.get("a") ?? 0) + 1);
  let answer = 0;
  for (const [key, value] of values) answer = answer * 7 + value + key.length;
  return answer;
}

export function fromWideEntries(seed: number): string {
  const entries: [string, unknown][] = [["a", seed], ["b", seed < 0 ? "str" : seed]];
  const values = new Map<string, unknown>(entries);
  return typeof values.get("b");
}

function made(seed: number): Map<string, number> {
  const values = new Map<string, number>();
  values.set("key", seed);
  return values;
}

export function returnedMap(seed: number): number {
  const values = made(seed);
  values.set("other", seed + 1);
  return (values.get("key") ?? 0) + (values.get("other") ?? 0);
}

export function inlineClosureWriter(seed: number): number {
  const values = new Map<string, number>();
  const add = (value: number) => { values.set("key", value); };
  add(seed);
  add(seed + 3);
  return values.get("key") ?? -1;
}

export function forEachNumeric(seed: number): number {
  const values = new Map<string, number>();
  values.set("a", seed);
  values.set("bb", seed + 1);
  let sum = 0;
  values.forEach((value, key) => { sum = sum * 7 + value + key.length; });
  return sum;
}

export function forEachMutating(seed: number): number {
  const values = new Map<number, number>();
  values.set(0, seed);
  values.set(1, seed + 1);
  let sum = 0;
  values.forEach((value, key) => {
    sum = (sum * 7 + key + value) | 0;
    if (key === 0) {
      for (let i = 2; i < 30; i++) values.set(i, seed * i);
      values.delete(1);
    }
  });
  return sum + values.size;
}

export function spreadValues(seed: number): number {
  const values = new Map<string, number>();
  values.set("a", seed);
  values.set("b", -0);
  values.set("c", NaN);
  const spread = [...values.values()];
  const from = Array.from(values.values());
  const pairs = Array.from(values);
  return spread.length * 100 + from.length * 10 + pairs.length +
    (Object.is(spread[1], -0) ? 1000 : 0) + (Number.isNaN(from[2]) ? 2000 : 0) + pairs[0][1];
}

export function spreadIntoErased(seed: number): string {
  const values = new Map<string, unknown>();
  values.set("a", seed);
  values.set("b", seed + 0.5);
  const out = Array.from(values.values());
  const spread = [...values.values()];
  return typeof out[1] + String(out[0]) + String(spread[1]) + typeof spread[0];
}

export function inArray(seed: number): number {
  const values = new Map<string, number>();
  values.set("a", seed);
  const list = [values];
  list[0].set("a", seed + 5);
  return values.get("a") ?? -1;
}

export function inMapValue(seed: number): number {
  const values = new Map<string, number>();
  values.set("a", seed);
  const outer = new Map<string, Map<string, number>>();
  outer.set("inner", values);
  outer.get("inner")?.set("a", seed + 9);
  return values.get("a") ?? -1;
}

function* generated(seed: number): Generator<number> {
  const values = new Map<string, number>();
  values.set("a", seed);
  yield values.get("a") ?? -1;
  values.set("a", seed + 1);
  yield values.get("a") ?? -1;
}

export function generatorWriter(seed: number): number {
  let answer = 0;
  for (const value of generated(seed)) answer = answer * 7 + value;
  return answer;
}

async function awaited(seed: number): Promise<number> {
  const values = new Map<string, number>();
  values.set("a", seed);
  await Promise.resolve(0);
  values.set("a", (values.get("a") ?? 0) + 1);
  return values.get("a") ?? -1;
}

export async function asyncWriter(seed: number): Promise<number> {
  return await awaited(seed);
}

export function numberKeys(seed: number): number {
  const values = new Map<number, number>();
  for (let i = 0; i < 20; i++) values.set(i % 7, (values.get(i % 7) ?? 0) + seed + i);
  values.set(-0, 1);
  let answer = 0;
  for (const [key, value] of values) answer = (answer * 7 + key + value) | 0;
  return answer + (values.has(0) ? 1 : 0);
}
