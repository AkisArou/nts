import { seed } from "./main.ts";

export const ready: number = seed(40);

export function onlyInDependency(n: number): number {
  return n - 1;
}
