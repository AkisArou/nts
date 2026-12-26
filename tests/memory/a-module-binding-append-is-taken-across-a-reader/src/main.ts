// `a-module-binding-append-is-taken` with a callee between the load of `out`
// and the append that reads `out`.
//
// JavaScript loads `out` before it calls `lengthOfOut`, and the string the
// load took is still to be appended to when the callee runs, so the binding
// names a live string and the callee reads what node reads. The callee stores
// nothing, so the take stands and the append is in place.
//
// A callee that reads the binding after the taken value's last use, and before
// the store, is what ends a take (`tests/programs/a-taken-slot-read-after-its-
// value-died`).

let out = "";

function lengthOfOut(): number {
  return out.length;
}

export function work(n: number): number {
  out = "";
  for (let i = 0; i < 16 + n; i = i + 1) {
    out = out + "xy".charAt(lengthOfOut() & 1);
  }
  return out.length;
}
