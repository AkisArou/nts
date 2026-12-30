// expect: NTS1001 exponentiation of a string and a bigint is not supported by this lowering yet
//
// Node throws a TypeError. The control in a-string-base-of-a-power uses a
// Number exponent and returns the numeric power.
const seven = "7";
export function f(n: number): number {
  // @ts-expect-error The numeric kinds differ.
  return seven ** 2n + n;
}
