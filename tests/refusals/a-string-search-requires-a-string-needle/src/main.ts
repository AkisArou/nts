// expect: nothing refused -- FIXED, kept as a guard
// String search converts its needle to text and its position to a number.
export function work(n: number): number {
  const needle = n;
  return "a1a".indexOf(needle as any, n);
}
