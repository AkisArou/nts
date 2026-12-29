// expect: NTS1001 an array of Float { bits: 64 } where an array of Erased is wanted, whose slots are not this program's to choose: a `??` or a `?.` takes an element of it as never absent
//
// `values` is a `number[]` the program also writes through as an `unknown[]`,
// so its slots hold any value and `values[1]` is `undefined` here. The `??`
// was compiled from the element's type, which has no absence, with nothing
// for one. The control is the same read tested with `=== undefined`, which
// asks the element (`tests/programs/a-number-array-seen-as-unknown`).
export function defaulted(seed: number): number {
  const values: number[] = [seed, seed + 1];
  const wide: unknown[] = values;
  wide[1] = undefined;
  return (values[1] ?? 5) + 1;
}
