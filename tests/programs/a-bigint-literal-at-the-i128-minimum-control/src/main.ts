// The control for a-bigint-literal-at-the-i128-minimum: one more than the
// least, whose digits alone fit too.

export function written(n: number): string {
  const least = -170141183460469231731687303715884105727n;
  return `${least} ${least + BigInt(n & 7)}`;
}
