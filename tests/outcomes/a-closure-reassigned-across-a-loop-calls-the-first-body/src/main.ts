// **Fixed, and kept as a guard:** a closure binding reassigned inside a loop
// called its first literal's body. `reader` starts as `() => n` and each round
// assigns `() => xs.length + xs[0]!`, which captures that round's array. Node
// answers 4 (the last round's `[2, n]` has length 2 and first element 2). The
// loop's join was typed as the first literal's own class, so C and LLVM read
// the array's pointer as `n` and answered a denormal such as 4.6e-310, and the
// JVM declined the store. The join is at the binding's declared type now
// (`hir/lower/branch_values.rs`, `carried_type`). #1826.
//
// The other joins are tests/programs/a-closure-reassigned-across-a-loop.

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
