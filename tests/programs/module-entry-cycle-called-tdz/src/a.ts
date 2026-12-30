import { readState } from "./main.ts";

export let observed = 0;

// The function is hoisted. Its lexical read must still throw here.
try {
  observed = readState();
} catch {
  observed = 7;
}
