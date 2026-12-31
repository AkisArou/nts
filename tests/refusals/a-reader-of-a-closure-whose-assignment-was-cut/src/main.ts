// expect: NTS1003 `useSay` cannot be compiled because it reads `say`, whose initializer was not compiled
//
// `reset(...)` is skipped, so `t` is unset from there on and `say`'s body,
// which reads it, is refused. Evaluation then has nothing to assign to `say`:
// it is unset too, and so is what a reader of `say` would call. Readers were
// checked once, before that second binding was lost, so `useSay` was compiled
// and called through a null pointer (#1955).
//
// The control is `untouched`, whose binding nothing skipped writes: it compiles.
let t = "";
const say = (x: string): string => {
  t += x + " ";
  return t;
};
const plain = (x: string): string => x + ".";

function reset(v: object): void {
  t = String(v === null);
}

reset(Object.setPrototypeOf({}, null));

export function useSay(n: number): string {
  return say(String(n));
}

export function untouched(n: number): string {
  return plain(String(n));
}
