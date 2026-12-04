import { runRichards } from "./workload.js";

export function work(n: number): number {
  let completed = 0;
  for (let i = 0; i < n; i++) {
    // The pinned program throws unless its queue and hold counts agree.
    runRichards();
    completed++;
  }
  return completed;
}

export const seed = 1;
