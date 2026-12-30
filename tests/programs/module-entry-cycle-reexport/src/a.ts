import { seed } from "./main.ts";

const ready = seed(40);

export function read(n: number): number {
  return ready + n;
}
