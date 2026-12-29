// The control for a-constant-published-by-an-export-list: each constant
// carries its own `export`.

import { ABSENT, COUNT, DOUBLE, READY } from "./values.ts";
import * as values from "./values.ts";

export function named(n: number): number {
  return n * COUNT + DOUBLE;
}

export function throughTheNamespace(n: number): number {
  return values.COUNT - n + values.bump(n);
}

export function others(n: number): string {
  return `${READY} ${ABSENT === null} ${n}`;
}

export { COUNT } from "./values.ts";
