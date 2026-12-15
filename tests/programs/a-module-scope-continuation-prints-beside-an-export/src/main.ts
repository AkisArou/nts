// A continuation queued at module scope, in a program that also has an export
// for the differential to call.
//
// Node's driver loads the module with `await import()`, so the `.then` below
// runs before the first case and `later` is printed. The JVM's differential
// entry, `nts.rt.Check`, ran the module initializer and not the checkpoint
// after it, which `nts.rt.NtsMain` runs: the continuation never ran there, and
// the JVM printed nothing where node printed `later` (#1595, found by #1467's
// string-views). Both entries now start the module through
// `NtsEnv.evaluateModule`.
//
// What runs before the first case is the checkpoint, not the loop: a timer the
// module armed has not fired when node's driver makes its first call, so
// `timerFired` answers 0 for every case. A module start that ran the loop to
// quiescence would answer 1.
//
// The control is `a-module-scope-print-beside-an-export`: the same print made
// synchronously, which every entry ran all along.

let fired = 0;
setTimeout(() => { fired = 1; }, 0);
Promise.resolve("later").then((value) => console.log(value));

export function next(n: number): number {
  return n + 1;
}

export function timerFired(n: number): number {
  return fired + n * 0;
}
