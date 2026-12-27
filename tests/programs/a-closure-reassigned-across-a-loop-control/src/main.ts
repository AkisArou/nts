// The control for #1826 (tests/refusals/a-closure-reassigned-across-a-loop on
// the JVM, tests/outcomes/a-closure-reassigned-across-a-loop-calls-the-first-body
// on C and LLVM): the same loop, with the binding declared without a closure
// initializer.
export function readsTheLastRound(n: number): number {
  let reader!: () => number;
  for (let round = 0; round < 3; round++) {
    const xs: number[] = [round, n];
    reader = () => xs.length + xs[0]!;
  }
  return reader();
}
