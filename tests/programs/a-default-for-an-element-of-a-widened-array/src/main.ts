// `values` is a `number[]` the program also writes through as an `unknown[]`,
// so its slots hold any value and `values[1]` is `undefined` here: the `??`
// asks the element, not the element's type, which has no absence. `asked` is
// the control: the same read tested with `=== undefined`.

export function defaulted(seed: number): number {
  const values: number[] = [seed, seed + 1];
  const wide: unknown[] = values;
  wide[1] = undefined;
  return (values[1] ?? 5) + 1;
}

export function asked(seed: number): number {
  const values: number[] = [seed, seed + 1];
  const wide: unknown[] = values;
  wide[1] = undefined;
  return values[1] === undefined ? 6 : -1;
}
