// run: check
// backend: llvm
//
// The LLVM twin of a-closure-reassigned-across-a-loop-calls-the-first-body
// (which records C): a closure binding reassigned inside a loop calls its
// first literal's body on the loop literal's environment, so node answers 4
// and LLVM reads the captured array's pointer as `n`. #1826.

export function readsTheLastRound(n: number): number {
  let reader = (): number => n;
  for (let round = 0; round < 3; round++) {
    const xs: number[] = [round, n];
    reader = () => xs.length + xs[0]!;
  }
  return reader();
}
