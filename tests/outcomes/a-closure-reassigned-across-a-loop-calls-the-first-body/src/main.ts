// **A closure binding reassigned inside a loop calls its first literal's
// body.** `reader` starts as `() => n` and each round assigns `() => xs.length
// + xs[0]!`, which captures that round's array. Node answers 4 (the last
// round's `[2, n]` has length 2 and first element 2). C calls the first
// literal's body on the loop literal's environment and reads the array's
// pointer as `n`: it answers a denormal such as 4.6e-310. Only the first
// literal's closure has a dispatch table, so the call is devirtualized to it.
// LLVM answers the same way (`-llvm` twin); the JVM declines the binding
// (tests/refusals/a-closure-reassigned-across-a-loop). #1826.
//
// The control, tests/programs/a-closure-reassigned-across-a-loop-control,
// declares the binding without a closure initializer, so it only ever holds
// the loop's literal, and agrees on every backend. Pre-existing on main
// 79fdb41b18. Found by #1126's route probe for a returned closure.

function readsTheLastRound(n: number): number {
  let reader = (): number => n;
  for (let round = 0; round < 3; round++) {
    const xs: number[] = [round, n];
    reader = () => xs.length + xs[0]!;
  }
  return reader();
}

observe("reassigned in a loop", String(readsTheLastRound(7)));
done();
