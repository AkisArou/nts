// expect: a tuple laid out as fields where an array is wanted
//
// A pair written into an array of pairs is laid out from its own type,
// `[string, undefined]`, and not from the pair the array holds.

/** Under test: the first pair's second half is only `undefined`. */
export function holding(n: number): string {
  const pairs: [string, string | undefined][] = [["a", undefined], ["b", "z" + n]];
  return pairs[0]![0] + String(pairs[0]![1]) + String(pairs[1]![1]);
}

/** Control: the same array, with a string in both halves. */
export function filled(n: number): string {
  const pairs: [string, string | undefined][] = [["a", "y"], ["b", "z" + n]];
  return pairs[0]![0] + String(pairs[0]![1]) + String(pairs[1]![1]);
}
