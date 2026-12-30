// Both re-export forms publish the same underlying function through a cycle.
export * from "./a.ts";
export { read as named } from "./a.ts";

export function seed(n: number): number {
  return n + 1;
}
