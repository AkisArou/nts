// The numeric column carries f64 values. The one erasure tests the callback's class.
// `scalar` has no cycle, so it gets no whole-number copy
// (`guards::worth_guarding`); the facts hold in its own body.
// expect-ir: all: count erase in scalar == 1
// expect-ir: all: call Closure0#call in scalar takes 1 f64 array.get
// expect-ir: all: call Closure1#call in scalar takes 1 f64 array.get
// expect-ir: all: no erase in choose<f64>#Closure7
// expect-ir: all: call Closure7#call in choose<f64>#Closure7 takes 1 f64 array.get
// expect-ir: all: count erase in choose<str>#Closure8 == 2

// Keep the erased path when identity, mutation, or absence is observable.
// expect-ir: all: returnedArray returns managed<[erased]>
// expect-ir: all: count tagof in mixed == 1
// expect-ir: all: count call.closure in unknownCallee == 1
// expect-ir: all: count call.extern(nts_array_set_length_value) in lengthChange == 1
// expect-ir: all: count call.extern(nts_array_element) in uncheckedIndex == 1
// expect-ir: all: count array.new in aliasWrite == 2
// expect-ir: all: count call.extern(nts_array_element) in captureWrite == 1
// expect-ir: all: count tagof in hole == 1

export function scalar(seed: number): number {
  const values: any[] = [seed + 0.25, seed + 1.5];
  const callbacks: ((value: any) => number)[] = [
    (value: number) => value * 2,
    (value: number) => value - 3,
  ];
  return callbacks[seed & 1](values[(seed + 1) & 1]);
}

function returnedArray(seed: number): any[] {
  const values: any[] = [seed + 0.25, seed + 1.5];
  const picked = values[seed & 1];
  return picked === seed + 0.25 ? values : [picked];
}

export function escaping(seed: number): string {
  return typeof returnedArray(seed)[1];
}

export function mixed(seed: number): string {
  const values: any[] = [seed + 0.25, "text"];
  return typeof values[seed & 1];
}

export function unknownCallee(seed: number): string {
  const values: any[] = [seed + 0.25, seed + 1.5];
  const callbacks: ((array: any[]) => void)[] = [
    array => { array[0] = "changed"; },
    array => { array[0] = false; },
    array => { array[0] = 4; },
    array => { array[0] = 5; },
  ];
  callbacks[seed & 3](values);
  return typeof values[0];
}

export function lengthChange(seed: number): string {
  const values: any[] = [seed + 0.25, seed + 1.5];
  values.length = 1;
  return typeof values[seed & 1];
}

export function uncheckedIndex(seed: number): string {
  const values: any[] = [seed + 0.25, seed + 1.5];
  return typeof values[(seed >>> 0) % 3];
}

export function aliasWrite(seed: number): string {
  const values: any[] = [seed + 0.25, seed + 1.5];
  const other: any[] = [seed + 0.5, seed + 1.25];
  const alias = seed & 1 ? values : other;
  alias[1] = seed + 2.5;
  return typeof values[1] === "number" && values[1] === seed + 2.5 ? "new" : "old";
}

export function captureWrite(seed: number): string {
  const values: any[] = [seed + 0.25, seed + 1.5];
  const change = () => { values[0] = "changed"; };
  change();
  return typeof values[seed & 1];
}

export function hole(seed: number): string {
  const values: any[] = [seed + 0.25, ,];
  return typeof values[seed & 1];
}

function choose<T>(index: number, left: T, right: T, consume: (value: any) => number): number {
  const values: any[] = [left, right];
  return consume(values[index & 1]);
}

export function genericCopies(seed: number): number {
  return choose<number>(seed, seed + 0.25, seed + 1.5, (value: number) => value * 2)
    + choose<string>(seed, "a", "bbb", (value: string) => value.length);
}
