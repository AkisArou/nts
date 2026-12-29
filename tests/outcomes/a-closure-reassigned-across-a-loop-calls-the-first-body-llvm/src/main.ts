// run: check
// backend: llvm
//
// The LLVM twin of a-closure-reassigned-across-a-loop-calls-the-first-body
// (which runs C), fixed with it and kept as a guard. #1826.

export function readsTheLastRound(n: number): number {
  let reader = (): number => n;
  for (let round = 0; round < 3; round++) {
    const xs: number[] = [round, n];
    reader = () => xs.length + xs[0]!;
  }
  return reader();
}
