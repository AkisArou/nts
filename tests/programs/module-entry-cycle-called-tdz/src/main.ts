import { observed } from "./a.ts";

let state = 42;

export function readState(): number {
  return state;
}

// The same function is callable after the initialization guard has opened.
export function check(n: number): number {
  return observed + readState() + n;
}
