// Two callback classes, reached through a signature wider than either body.
// The local any[] holds only numbers. Its typed loads feed the written
// callback entries. The companion default row supplies numbers to defaulted
// parameters.
export function work(seed: number): number {
  const values: any[] = [seed, seed + 1];
  const listeners: ((a: any, b: any, c: any) => number)[] = [
    (a: number, b: number, c: number): number => a + b - c + 3,
    (a: number, b: number, c: number): number => a - b + c - 3,
  ];
  let total = 0;
  for (let i = 0; i < 1024; i++) {
    const callback = listeners[i & 1];
    total += callback(values[i & 1], values[(i + 1) & 1], values[i & 1]);
  }
  return total;
}
export const seed = 5;

// The call through `listeners[i & 1]` is a test per closure class and a
// direct call (`class_sets`): two classes, and no dispatch left in the loop.
// expect-ir: all: no call.closure in work#whole
// expect-ir: all: count instanceof in work#whole == 2
// expect-ir: all: count erase in hot work#whole == 1
// expect-ir: all: call Closure0#call in work#whole takes 3 f64 array.get
// expect-ir: all: call Closure1#call in work#whole takes 3 f64 array.get
// expect-ir: all: count tagof in Closure0#erased_call == 3
// expect-ir: all: count tagof in Closure1#erased_call == 3
