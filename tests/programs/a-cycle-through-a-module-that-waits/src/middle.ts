import { top } from "./main.ts";
import "./leaf.ts";

console.log("middle");
export function readsTop(): string { return top; }
function attempt(where: string): void {
  try { console.log("read", where, readsTop()); } catch (error) { console.log("read", where, String(error)); }
}
setTimeout(() => attempt("in a timer"));
await new Promise<void>((resolve) => { setTimeout(() => resolve(), 5); });
attempt("after the wait");
setTimeout(() => attempt("at the end"), 5);
export const middle = "middle";
