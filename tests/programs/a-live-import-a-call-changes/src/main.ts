import { flag, set } from "./state.ts";
import * as C from "./state.ts";

export function subject(n: number): number {
  set(0);
  if (flag === false) {
    set(n);
    return flag ? 1 : 0;
  }
  return -1;
}

// Widen the read's type without changing the value the expression tests.
export function control(n: number): number {
  set(0);
  if (flag === false) {
    set(n);
    return (flag as boolean) ? 1 : 0;
  }
  return -1;
}

// The same live export reached through its module namespace.
export function subject_namespace(n: number): number {
  C.set(0);
  if (C.flag === false) {
    C.set(n);
    return C.flag ? 1 : 0;
  }
  return -1;
}
