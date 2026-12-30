import { read as shorthand } from "./short.ts";
import { read as longhand } from "./long.ts";

export function subject(n: number): number {
  return shorthand(n);
}

export function control(n: number): number {
  return longhand(n);
}
