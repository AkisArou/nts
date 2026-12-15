// The control for `a-module-scope-continuation-prints-beside-an-export`: the
// same module-scope print beside the same exports, made synchronously, so it
// needs no job to run after module evaluation. It agreed on every backend
// before #1595 and after it.

let fired = 0;
setTimeout(() => { fired = 1; }, 0);
console.log("later");

export function next(n: number): number {
  return n + 1;
}

export function timerFired(n: number): number {
  return fired + n * 0;
}
