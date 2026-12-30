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

/** Under test: the same pair is written during lazy initialization. */
export function holdingLazy(n: number): string {
  let pairs: [string, string | undefined][] | undefined;
  pairs ??= [["a", undefined], ["b", "z" + n]];
  return pairs[0]![0] + String(pairs[0]![1]) + String(pairs[1]![1]);
}

/** Control: lazy initialization with a string in both halves. */
export function filledLazy(n: number): string {
  let pairs: [string, string | undefined][] | undefined;
  pairs ??= [["a", "y"], ["b", "z" + n]];
  return pairs[0]![0] + String(pairs[0]![1]) + String(pairs[1]![1]);
}
