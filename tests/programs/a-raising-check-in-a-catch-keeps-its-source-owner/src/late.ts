import "./cycle.ts";
import { present } from "./raise.ts";
import { note, visits } from "./visits.ts";

const flags: number[] = [];
let lost = 0;
try {
  if (flags.length > 0) throw 1;
} catch {
  try { lost = present(1); } catch { lost = 98; }
}

note();
console.log("lazy loaded");
export function answer(): number { return visits; }
