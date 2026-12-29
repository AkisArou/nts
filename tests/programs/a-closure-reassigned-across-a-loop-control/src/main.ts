// The control for a-closure-reassigned-across-a-loop (#1826): the same loop,
// with the binding declared without a closure initializer.
export function readsTheLastRound(n: number): number {
  let reader!: () => number;
  for (let round = 0; round < 3; round++) {
    const xs: number[] = [round, n];
    reader = () => xs.length + xs[0]!;
  }
  return reader();
}
