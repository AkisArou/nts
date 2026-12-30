import { ready } from "./a.ts";

export function seed(n: number): number {
  return n + 1;
}

// This read happens while main evaluates, after a has called the hoisted seed.
const answer = ready + 1;

export function value(n: number): number {
  return answer + n;
}
